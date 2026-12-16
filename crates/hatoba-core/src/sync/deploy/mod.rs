//! Every step reads the current state before it writes, so running the steps again after a failure
//! continues the deployment, and [`Deployment::remove_created`] deletes only what this deployment
//! created.
//!
//! The API token or the access token of a sign-in, and the setup token, stay inside the
//! `Deployment` in zeroizing memory; nothing here logs them or a request body.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use serde_json::Value;
use zeroize::Zeroizing;

use crate::error::{Error, Result};
use crate::sync::backend::{ServerInfo, SyncBackend};
use crate::sync::cloudflare::is_identifier;
use crate::sync::compat::is_newer;
use crate::sync::worker::{WorkerBackend, normalize_worker_url};

pub mod bundle;
mod cloudflare;
pub mod oauth;

#[cfg(test)]
mod tests;

pub use super::cloudflare::CLOUDFLARE_API_BASE;
pub use bundle::WorkerBundle;
pub use cloudflare::Account;

/// The table in which wrangler records applied migrations.
pub(crate) const MIGRATIONS_TABLE: &str = "d1_migrations";
/// The Worker secret that `/v1/setup` checks.
const SETUP_TOKEN_SECRET: &str = "SETUP_TOKEN";
/// The service name `/v1/health` reports.
const SERVICE_NAME: &str = "hatoba-sync";
const MAX_DATABASE_SUFFIX: u32 = 20;

/// What a deployment needs in the account: of an API token as the permission named here, of a
/// sign-in as the user's role.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    /// Account · Workers Scripts · Edit.
    WorkersScripts,
    /// Account · D1 · Edit.
    D1,
}

impl fmt::Display for Permission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::WorkersScripts => "Workers Scripts Edit",
            Self::D1 => "D1 Edit",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Verify = 1,
    /// Read only, apart from creating a missing workers.dev subdomain.
    Inspect,
    CreateDatabase,
    Migrate,
    Upload,
    SetupToken,
    Route,
    Wait,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepStatus {
    Running,
    Done,
    Skipped,
}

#[derive(Debug)]
pub struct StepFailure {
    pub step: Step,
    pub error: Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The Worker answers `/v1/health` with the bundled version: with no vault after a
    /// deployment, and with its vault after an upgrade.
    Ready,
    /// The Worker did not answer in time, usually while a new workers.dev subdomain's DNS
    /// propagates. [`Deployment::check_ready`] tries again.
    Waiting,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenInfo {
    pub account_owned: bool,
    /// The accounts a user token or a sign-in reaches. Empty for an account-owned token, and when
    /// Cloudflare does not list them.
    pub accounts: Vec<Account>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub account_id: String,
    pub worker_name: String,
    pub database_name: String,
    pub subdomain: Option<String>,
}

impl Target {
    pub fn validate(&self) -> Result<()> {
        if !is_identifier(&self.account_id) {
            return Err(Error::InvalidItem("account_id".into()));
        }
        if !is_dns_label(&self.worker_name) {
            return Err(Error::InvalidItem("worker_name".into()));
        }
        // Leaves room for the `-N` suffix.
        let db = &self.database_name;
        if db.is_empty()
            || db.len() > 60
            || !db
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        {
            return Err(Error::InvalidItem("database_name".into()));
        }
        if self.subdomain.as_deref().is_some_and(|s| !is_dns_label(s)) {
            return Err(Error::InvalidItem("subdomain".into()));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpgradeTarget {
    pub account_id: String,
    pub worker_name: String,
    pub url: String,
}

impl UpgradeTarget {
    fn validate(&self) -> Result<String> {
        if !is_identifier(&self.account_id) {
            return Err(Error::InvalidItem("account_id".into()));
        }
        if !is_dns_label(&self.worker_name) {
            return Err(Error::InvalidItem("worker_name".into()));
        }
        normalize_worker_url(&self.url).map_err(|_| Error::InvalidItem("url".into()))
    }
}

fn is_dns_label(s: &str) -> bool {
    (1..=63).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !s.starts_with('-')
        && !s.ends_with('-')
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkerPlan {
    Create,
    Update,
    /// A Hatoba Worker whose database holds a vault: deploy nothing; a device joins it (flow C).
    HasVault,
    Foreign,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DatabasePlan {
    Create { name: String },
    Use { id: String, name: String },
    Bound { id: String, name: String },
}

impl DatabasePlan {
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Create { name } | Self::Use { name, .. } | Self::Bound { name, .. } => name,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpgradeWorker {
    Ready {
        database_id: String,
        database_name: String,
    },
    Missing,
    Foreign,
    NoVault,
    /// The Worker reports a newer version than the bundled one, which the app never replaces.
    Newer,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpgradeInspection {
    pub worker: UpgradeWorker,
    pub migrations: usize,
    pub route: bool,
    pub version: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inspection {
    pub subdomain: Option<String>,
    pub worker: WorkerPlan,
    pub database: Option<DatabasePlan>,
    /// For [`WorkerPlan::HasVault`]: the workers.dev URL a device joins it on (flow C), or `None`
    /// when the account has no subdomain or the Worker's workers.dev route is off.
    pub vault_url: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DatabaseState {
    /// No tables apart from SQLite's and D1's internal ones.
    Empty,
    Migrated,
    /// `meta` has the vault row.
    HasVault,
    Other,
}

#[derive(Clone, Copy, Debug)]
pub struct Polling {
    pub interval: Duration,
    pub timeout: Duration,
}

impl Default for Polling {
    fn default() -> Self {
        Self {
            interval: Duration::from_secs(3),
            timeout: Duration::from_secs(120),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Created {
    pub worker: Option<(String, String)>,
    pub database: Option<(String, String)>,
}

impl Created {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.worker.is_none() && self.database.is_none()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deployed {
    pub account_id: String,
    pub worker_name: String,
    pub url: String,
}

pub struct Deployment {
    api: cloudflare::Client,
    /// The sign-in whose access token `api` sends, until [`Deployment::sign_out`] revokes it.
    grant: Option<oauth::Grant>,
    bundle: Arc<WorkerBundle>,
    /// Replaces `https://{name}.{subdomain}.workers.dev` for the health checks (tests).
    worker_origin: Option<String>,
    polling: Polling,
    created: Created,
    deployed: Option<Deployed>,
    upgrading: bool,
    setup_token: Option<Zeroizing<String>>,
}

impl fmt::Debug for Deployment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Deployment")
            .field("created", &self.created)
            .field("deployed", &self.deployed)
            .finish_non_exhaustive()
    }
}

fn at(step: Step) -> impl FnOnce(Error) -> StepFailure {
    move |error| StepFailure { step, error }
}

impl Deployment {
    pub fn new(api_token: &str, bundle: Arc<WorkerBundle>) -> Result<Self> {
        Self::with_endpoints(CLOUDFLARE_API_BASE, None, api_token, bundle)
    }

    pub fn with_endpoints(
        api_base: &str,
        worker_origin: Option<&str>,
        api_token: &str,
        bundle: Arc<WorkerBundle>,
    ) -> Result<Self> {
        let api = cloudflare::Client::new(api_base, api_token, false)?;
        Ok(Self::with_client(api, None, worker_origin, bundle))
    }

    /// A deployment that acts as the user who signed in to Cloudflare.
    pub fn signed_in(grant: oauth::Grant, bundle: Arc<WorkerBundle>) -> Result<Self> {
        Self::signed_in_with_endpoints(CLOUDFLARE_API_BASE, None, grant, bundle)
    }

    pub fn signed_in_with_endpoints(
        api_base: &str,
        worker_origin: Option<&str>,
        grant: oauth::Grant,
        bundle: Arc<WorkerBundle>,
    ) -> Result<Self> {
        let api = cloudflare::Client::new(api_base, grant.token(), true)?;
        Ok(Self::with_client(api, Some(grant), worker_origin, bundle))
    }

    fn with_client(
        api: cloudflare::Client,
        grant: Option<oauth::Grant>,
        worker_origin: Option<&str>,
        bundle: Arc<WorkerBundle>,
    ) -> Self {
        Self {
            api,
            grant,
            bundle,
            worker_origin: worker_origin.map(str::to_owned),
            polling: Polling::default(),
            created: Created::default(),
            deployed: None,
            upgrading: false,
            setup_token: None,
        }
    }

    /// Continues with a new sign-in after Cloudflare stopped accepting the access token, keeping
    /// what the deployment has done so far.
    pub fn sign_in_again(&mut self, grant: oauth::Grant) -> Result<()> {
        if self.grant.is_none() {
            return Err(Error::CloudflareToken);
        }
        self.api.set_token(grant.token());
        self.grant = Some(grant);
        Ok(())
    }

    /// Forgets the token, and revokes the access token of a sign-in at Cloudflare.
    pub async fn sign_out(&mut self) {
        self.api.forget();
        if let Some(grant) = self.grant.take() {
            grant.revoke().await;
        }
    }

    pub fn set_polling(&mut self, polling: Polling) {
        self.polling = polling;
    }

    #[must_use]
    pub fn bundle(&self) -> &WorkerBundle {
        &self.bundle
    }

    #[must_use]
    pub fn created(&self) -> &Created {
        &self.created
    }

    #[must_use]
    pub fn deployed(&self) -> Option<&Deployed> {
        self.deployed.as_ref()
    }

    #[must_use]
    pub fn is_upgrade(&self) -> bool {
        self.upgrading
    }

    /// The setup token step 6 set, which the master password step passes to `/v1/setup`.
    #[must_use]
    pub fn setup_token(&self) -> Option<&str> {
        self.setup_token.as_deref().map(String::as_str)
    }

    pub async fn verify(&self, account_id: Option<&str>) -> Result<TokenInfo> {
        let account_id = account_id.map(str::trim).filter(|a| !a.is_empty());
        if account_id.is_some_and(|a| !is_identifier(a)) {
            return Err(Error::InvalidItem("account_id".into()));
        }
        let account_owned = self.grant.is_none() && self.api.verify_token(account_id).await?;
        let accounts = if account_owned {
            Vec::new()
        } else {
            self.api.accounts().await?
        };
        Ok(TokenInfo {
            account_owned,
            accounts,
        })
    }

    /// Reads from both Workers and D1, so a missing permission shows up here.
    pub async fn inspect(&self, target: &Target) -> Result<Inspection> {
        target.validate()?;
        let account = target.account_id.as_str();
        let subdomain = self.api.subdomain(account).await?;
        let worker = self
            .api
            .script_settings(account, &target.worker_name)
            .await?;
        let (plan, bound) = match worker {
            None => (WorkerPlan::Create, None),
            Some(settings) => match self.bound_database(&settings.bindings) {
                None => {
                    return Ok(Inspection {
                        subdomain,
                        worker: WorkerPlan::Foreign,
                        database: None,
                        vault_url: None,
                    });
                }
                Some(id) => (WorkerPlan::Update, Some(id)),
            },
        };
        // A bound database that was deleted gets replaced by a new one.
        if let Some(id) = bound
            && let Some(db) = self.api.database(account, &id).await?
        {
            if self.database_state(account, &db.uuid).await? == DatabaseState::HasVault {
                let vault_url = match &subdomain {
                    Some(s) if self.api.route_enabled(account, &target.worker_name).await? => {
                        Some(format!("https://{}.{s}.workers.dev", target.worker_name))
                    }
                    _ => None,
                };
                return Ok(Inspection {
                    subdomain,
                    worker: WorkerPlan::HasVault,
                    database: None,
                    vault_url,
                });
            }
            return Ok(Inspection {
                subdomain,
                worker: plan,
                database: Some(DatabasePlan::Bound {
                    id: db.uuid,
                    name: db.name,
                }),
                vault_url: None,
            });
        }
        let database = self.pick_database(account, &target.database_name).await?;
        Ok(Inspection {
            subdomain,
            worker: plan,
            database: Some(database),
            vault_url: None,
        })
    }

    pub async fn vault_worker_url(&self, target: &Target) -> Result<String> {
        match self.inspect(target).await? {
            Inspection {
                worker: WorkerPlan::HasVault,
                vault_url: Some(url),
                ..
            } => Ok(url),
            _ => Err(Error::WorkerNotFound),
        }
    }

    /// The ID of the database bound as `DB`, when the bindings are a Hatoba Worker's: a `d1`
    /// binding named `DB` and a `ratelimit` binding named `AUTH_LIMITER`.
    fn bound_database(&self, bindings: &[Value]) -> Option<String> {
        let find = |kind: &str, name: &str| {
            bindings.iter().find(|b| {
                b.get("type").and_then(Value::as_str) == Some(kind)
                    && b.get("name").and_then(Value::as_str) == Some(name)
            })
        };
        find("ratelimit", &self.bundle.ratelimit.name)?;
        let d1 = find("d1", &self.bundle.d1.binding)?;
        // `id` is the older name of `database_id`.
        d1.get("database_id")
            .or_else(|| d1.get("id"))
            .and_then(Value::as_str)
            .map(str::to_owned)
    }

    pub async fn inspect_upgrade(&self, target: &UpgradeTarget) -> Result<UpgradeInspection> {
        let url = target.validate()?;
        let account = target.account_id.as_str();
        let name = target.worker_name.as_str();
        let subdomain = self.api.subdomain(account).await?;
        let route = subdomain
            .is_some_and(|s| url.eq_ignore_ascii_case(&format!("https://{name}.{s}.workers.dev")));
        let stop = |worker| UpgradeInspection {
            worker,
            migrations: 0,
            route,
            version: None,
        };
        let Some(settings) = self.api.script_settings(account, name).await? else {
            return Ok(stop(UpgradeWorker::Missing));
        };
        let Some(id) = self.bound_database(&settings.bindings) else {
            return Ok(stop(UpgradeWorker::Foreign));
        };
        let Some(db) = self.api.database(account, &id).await? else {
            return Ok(stop(UpgradeWorker::NoVault));
        };
        if self.database_state(account, &db.uuid).await? != DatabaseState::HasVault {
            return Ok(stop(UpgradeWorker::NoVault));
        }
        let applied = self.applied_migrations(account, &db.uuid).await?;
        let migrations = self
            .bundle
            .migrations
            .iter()
            .filter(|m| !applied.contains(&m.name))
            .count();
        // A Worker that does not answer may be why the user upgrades, so only an answer with a
        // newer version stops the upgrade.
        let version = self.health_at(&url).await.map(|info| info.version);
        let worker = if version
            .as_deref()
            .is_some_and(|v| is_newer(v, &self.bundle.version))
        {
            UpgradeWorker::Newer
        } else {
            UpgradeWorker::Ready {
                database_id: db.uuid,
                database_name: db.name,
            }
        };
        Ok(UpgradeInspection {
            worker,
            migrations,
            route,
            version,
        })
    }

    async fn health_at(&self, url: &str) -> Option<ServerInfo> {
        let backend = WorkerBackend::new(self.worker_origin.as_deref().unwrap_or(url)).ok()?;
        backend
            .health()
            .await
            .ok()
            .filter(|info| info.service == SERVICE_NAME)
    }

    async fn applied_migrations(&self, account: &str, database: &str) -> Result<Vec<String>> {
        let table = self
            .column(
                account,
                database,
                &format!(
                    "SELECT name FROM sqlite_master WHERE type = 'table' AND name = '{MIGRATIONS_TABLE}'"
                ),
            )
            .await?;
        if table.is_empty() {
            return Ok(Vec::new());
        }
        self.column(
            account,
            database,
            &format!("SELECT name FROM \"{MIGRATIONS_TABLE}\" ORDER BY id"),
        )
        .await
    }

    /// The first of `{db}`, `{db}-2`, `{db}-3`, … that is free or holds nothing but an earlier
    /// attempt's migrations.
    async fn pick_database(&self, account: &str, name: &str) -> Result<DatabasePlan> {
        let existing = self.api.databases(account, name).await?;
        for n in 1..=MAX_DATABASE_SUFFIX {
            let candidate = if n == 1 {
                name.to_owned()
            } else {
                format!("{name}-{n}")
            };
            // The list is a search, so only an exact match counts.
            let Some(db) = existing.iter().find(|d| d.name == candidate) else {
                return Ok(DatabasePlan::Create { name: candidate });
            };
            if matches!(
                self.database_state(account, &db.uuid).await?,
                DatabaseState::Empty | DatabaseState::Migrated
            ) {
                return Ok(DatabasePlan::Use {
                    id: db.uuid.clone(),
                    name: db.name.clone(),
                });
            }
        }
        Err(Error::InvalidItem("database_name".into()))
    }

    async fn query(&self, account: &str, database: &str, sql: &str) -> Result<Vec<Value>> {
        let statements = self
            .api
            .query(account, database, sql)
            .await
            .map_err(|f| f.into_error(Permission::D1))?;
        Ok(statements
            .into_iter()
            .next_back()
            .map(|s| s.results.into_iter().map(Value::Object).collect())
            .unwrap_or_default())
    }

    async fn column(&self, account: &str, database: &str, sql: &str) -> Result<Vec<String>> {
        Ok(self
            .query(account, database, sql)
            .await?
            .iter()
            .filter_map(|row| row.get("name").and_then(Value::as_str).map(str::to_owned))
            .collect())
    }

    async fn database_state(&self, account: &str, database: &str) -> Result<DatabaseState> {
        let tables: Vec<String> = self
            .column(
                account,
                database,
                "SELECT name FROM sqlite_master WHERE type = 'table'",
            )
            .await?
            .into_iter()
            .map(|t| t.to_ascii_lowercase())
            .filter(|t| !t.starts_with("sqlite_") && !t.starts_with("_cf_"))
            .collect();
        if tables.is_empty() {
            return Ok(DatabaseState::Empty);
        }
        if tables.iter().any(|t| t == "meta") {
            match self
                .query(
                    account,
                    database,
                    "SELECT 1 AS present FROM meta WHERE id = 1",
                )
                .await
            {
                Ok(rows) if !rows.is_empty() => return Ok(DatabaseState::HasVault),
                Ok(_) => {}
                // D1 rejects the query (HTTP 400) for a `meta` table of some other shape.
                Err(Error::Cloudflare { status: 400, .. }) => return Ok(DatabaseState::Other),
                Err(e) => return Err(e),
            }
        }
        if !tables.iter().any(|t| t == MIGRATIONS_TABLE) {
            return Ok(DatabaseState::Other);
        }
        let applied = self
            .column(
                account,
                database,
                &format!("SELECT name FROM {MIGRATIONS_TABLE}"),
            )
            .await?;
        let bundled = |name: &String| self.bundle.migrations.iter().any(|m| &m.name == name);
        let owned = self.bundle.owned_tables();
        if applied.iter().all(bundled) && tables.iter().all(|t| owned.contains(t)) {
            Ok(DatabaseState::Migrated)
        } else {
            Ok(DatabaseState::Other)
        }
    }

    pub async fn deploy(
        &mut self,
        target: &Target,
        progress: &(dyn Fn(Step, StepStatus) + Send + Sync),
    ) -> std::result::Result<Outcome, StepFailure> {
        let account = target.account_id.clone();
        let name = target.worker_name.clone();

        progress(Step::Inspect, StepStatus::Running);
        let inspection = self.inspect(target).await.map_err(at(Step::Inspect))?;
        let database = match (inspection.worker.clone(), inspection.database) {
            (WorkerPlan::HasVault, _) => return Err(at(Step::Inspect)(Error::RemoteInitialized)),
            (WorkerPlan::Foreign, _) | (_, None) => {
                return Err(at(Step::Inspect)(Error::WorkerNameTaken));
            }
            (_, Some(database)) => database,
        };
        let subdomain = match inspection.subdomain {
            Some(s) => s,
            None => {
                let wanted = target
                    .subdomain
                    .as_deref()
                    .ok_or(Error::SubdomainRequired)
                    .map_err(at(Step::Inspect))?;
                self.api
                    .create_subdomain(&account, wanted)
                    .await
                    .map_err(at(Step::Inspect))?
            }
        };
        progress(Step::Inspect, StepStatus::Done);

        let database_id = match database {
            DatabasePlan::Create { name } => {
                progress(Step::CreateDatabase, StepStatus::Running);
                let db = self
                    .api
                    .create_database(&account, &name)
                    .await
                    .map_err(at(Step::CreateDatabase))?;
                self.created.database = Some((account.clone(), db.uuid.clone()));
                progress(Step::CreateDatabase, StepStatus::Done);
                db.uuid
            }
            DatabasePlan::Use { id, .. } | DatabasePlan::Bound { id, .. } => {
                progress(Step::CreateDatabase, StepStatus::Skipped);
                id
            }
        };

        progress(Step::Migrate, StepStatus::Running);
        let applied = self
            .migrate(&account, &database_id)
            .await
            .map_err(at(Step::Migrate))?;
        progress(
            Step::Migrate,
            if applied == 0 {
                StepStatus::Skipped
            } else {
                StepStatus::Done
            },
        );

        progress(Step::Upload, StepStatus::Running);
        if inspection.worker == WorkerPlan::Create {
            // Recorded first: a timed-out upload may still have created it.
            self.created.worker = Some((account.clone(), name.clone()));
        }
        self.api
            .upload(&account, &name, &self.bundle, &database_id)
            .await
            .map_err(at(Step::Upload))?;
        progress(Step::Upload, StepStatus::Done);

        progress(Step::SetupToken, StepStatus::Running);
        let token = new_setup_token().map_err(at(Step::SetupToken))?;
        self.api
            .put_secret(&account, &name, SETUP_TOKEN_SECRET, &token)
            .await
            .map_err(at(Step::SetupToken))?;
        self.setup_token = Some(token);
        progress(Step::SetupToken, StepStatus::Done);

        progress(Step::Route, StepStatus::Running);
        self.api
            .enable_route(&account, &name)
            .await
            .map_err(at(Step::Route))?;
        self.deployed = Some(Deployed {
            url: format!("https://{name}.{subdomain}.workers.dev"),
            account_id: account,
            worker_name: name,
        });
        progress(Step::Route, StepStatus::Done);

        progress(Step::Wait, StepStatus::Running);
        if self.check_ready().await.map_err(at(Step::Wait))? {
            progress(Step::Wait, StepStatus::Done);
            Ok(Outcome::Ready)
        } else {
            Ok(Outcome::Waiting)
        }
    }

    /// Step 4 applies the new migrations before step 5 uploads the new code, and the upload keeps
    /// the Worker's secrets. Run it again after a failure to continue the upgrade.
    pub async fn upgrade(
        &mut self,
        target: &UpgradeTarget,
        progress: &(dyn Fn(Step, StepStatus) + Send + Sync),
    ) -> std::result::Result<Outcome, StepFailure> {
        progress(Step::Inspect, StepStatus::Running);
        let url = target.validate().map_err(at(Step::Inspect))?;
        let inspection = self
            .inspect_upgrade(target)
            .await
            .map_err(at(Step::Inspect))?;
        let database_id = match inspection.worker {
            UpgradeWorker::Ready { database_id, .. } => database_id,
            UpgradeWorker::Newer => return Err(at(Step::Inspect)(Error::WorkerNewer)),
            UpgradeWorker::Missing | UpgradeWorker::Foreign | UpgradeWorker::NoVault => {
                return Err(at(Step::Inspect)(Error::WorkerNotFound));
            }
        };
        progress(Step::Inspect, StepStatus::Done);
        let account = target.account_id.clone();
        let name = target.worker_name.clone();

        progress(Step::Migrate, StepStatus::Running);
        let applied = self
            .migrate(&account, &database_id)
            .await
            .map_err(at(Step::Migrate))?;
        progress(
            Step::Migrate,
            if applied == 0 {
                StepStatus::Skipped
            } else {
                StepStatus::Done
            },
        );

        progress(Step::Upload, StepStatus::Running);
        self.api
            .upload(&account, &name, &self.bundle, &database_id)
            .await
            .map_err(at(Step::Upload))?;
        progress(Step::Upload, StepStatus::Done);

        if inspection.route {
            progress(Step::Route, StepStatus::Running);
            self.api
                .enable_route(&account, &name)
                .await
                .map_err(at(Step::Route))?;
            progress(Step::Route, StepStatus::Done);
        } else {
            progress(Step::Route, StepStatus::Skipped);
        }
        self.upgrading = true;
        self.deployed = Some(Deployed {
            account_id: account,
            worker_name: name,
            url,
        });

        progress(Step::Wait, StepStatus::Running);
        if self.check_ready().await.map_err(at(Step::Wait))? {
            progress(Step::Wait, StepStatus::Done);
            Ok(Outcome::Ready)
        } else {
            Ok(Outcome::Waiting)
        }
    }

    /// Each migration runs in one batch with its record, as `wrangler d1 migrations apply` does.
    async fn migrate(&self, account: &str, database: &str) -> Result<usize> {
        // wrangler's statement, so both tools share the table.
        self.query(
            account,
            database,
            &format!(
                "CREATE TABLE IF NOT EXISTS \"{MIGRATIONS_TABLE}\"(\n\t\tid         INTEGER PRIMARY KEY AUTOINCREMENT,\n\t\tname       TEXT UNIQUE,\n\t\tapplied_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP NOT NULL\n);"
            ),
        )
        .await?;
        let applied = self
            .column(
                account,
                database,
                &format!("SELECT name FROM \"{MIGRATIONS_TABLE}\" ORDER BY id"),
            )
            .await?;
        let mut count = 0;
        for migration in &self.bundle.migrations {
            if applied.contains(&migration.name) {
                continue;
            }
            let sql = format!(
                "{}\nINSERT INTO \"{MIGRATIONS_TABLE}\" (name)\nvalues ('{}');",
                migration.sql,
                migration.name.replace('\'', "''")
            );
            self.query(account, database, &sql).await?;
            count += 1;
        }
        Ok(count)
    }

    pub async fn check_ready(&self) -> Result<bool> {
        let deployed = self
            .deployed
            .as_ref()
            .ok_or_else(|| Error::Protocol("the Worker is not deployed yet".into()))?;
        let backend = WorkerBackend::new(self.worker_origin.as_deref().unwrap_or(&deployed.url))?;
        let deadline = tokio::time::Instant::now() + self.polling.timeout;
        loop {
            if let Ok(info) = backend.health().await
                && info.service == SERVICE_NAME
                && info.version == self.bundle.version
            {
                return match (info.initialized, self.upgrading) {
                    (true, false) => Err(Error::RemoteInitialized),
                    (false, true) => Err(Error::RemoteNotInitialized),
                    _ => Ok(true),
                };
            }
            if tokio::time::Instant::now() + self.polling.interval > deadline {
                return Ok(false);
            }
            tokio::time::sleep(self.polling.interval).await;
        }
    }

    /// Deletes the `SETUP_TOKEN` secret, so `/v1/setup` answers `503 setup_token_not_configured`
    /// from then on. The vault is initialized either way, so a failure is only worth logging.
    pub async fn finish(&mut self) -> Result<()> {
        self.setup_token = None;
        let Some(deployed) = &self.deployed else {
            return Ok(());
        };
        self.api
            .delete_secret(
                &deployed.account_id,
                &deployed.worker_name,
                SETUP_TOKEN_SECRET,
            )
            .await
    }

    /// Never deletes a Worker or database that existed before. What was already deleted stays
    /// forgotten, so calling it again continues.
    pub async fn remove_created(&mut self) -> Result<()> {
        self.deployed = None;
        self.setup_token = None;
        if let Some((account, name)) = self.created.worker.clone() {
            self.api.delete_script(&account, &name).await?;
            self.created.worker = None;
        }
        if let Some((account, id)) = self.created.database.clone() {
            self.api.delete_database(&account, &id).await?;
            self.created.database = None;
        }
        Ok(())
    }
}

fn new_setup_token() -> Result<Zeroizing<String>> {
    let bytes = Zeroizing::new(crate::crypto::random_bytes::<32>()?);
    Ok(Zeroizing::new(
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(*bytes),
    ))
}
