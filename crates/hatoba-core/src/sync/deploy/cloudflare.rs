//! The token goes only to the API base, and nothing here logs a request or response body.

use reqwest::{Method, StatusCode};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::Permission;
use super::bundle::WorkerBundle;
use crate::error::{Error, Result};
use crate::sync::cloudflare::{CfBody, CfClient, CfFailure};

/// Cloudflare's code for a Worker, script setting, or workers.dev subdomain that does not exist.
const NOT_FOUND: u32 = 10007;
/// Cloudflare's code for a workers.dev subdomain that another account has.
const SUBDOMAIN_TAKEN: u32 = 10031;
/// Cloudflare's code for a revoked access token of a sign-in. Only `/accounts` answers with it,
/// as a 403: the Workers endpoints answer 401 with [`AUTHENTICATION_ERROR`].
const INVALID_ACCESS_TOKEN: u32 = 9109;
/// "Authentication error". For an API token it also means a missing permission. For a sign-in it
/// comes with 401, both when the access token was revoked and when the call is outside what the
/// token may do.
const AUTHENTICATION_ERROR: u32 = 10000;

#[derive(Debug)]
pub(crate) enum Failure {
    Transport(Error),
    Api {
        status: StatusCode,
        codes: Vec<u32>,
        retry_after: Option<u64>,
        /// The request carried the access token of a sign-in, not an API token.
        signed_in: bool,
        /// `/accounts` accepted the sign-in's access token after this 401.
        token_alive: bool,
    },
}

impl Failure {
    pub(crate) fn is_not_found(&self) -> bool {
        matches!(self, Self::Api { status, codes, .. } if *status == StatusCode::NOT_FOUND || codes.contains(&NOT_FOUND))
    }

    fn has_code(&self, code: u32) -> bool {
        matches!(self, Self::Api { codes, .. } if codes.contains(&code))
    }

    pub(crate) fn into_error(self, permission: Permission) -> Error {
        match self {
            Self::Transport(e) => e,
            Self::Api {
                status,
                codes,
                retry_after,
                signed_in,
                token_alive,
            } => match status {
                StatusCode::TOO_MANY_REQUESTS => Error::RateLimited {
                    retry_after_secs: retry_after,
                },
                _ if signed_in && codes.contains(&INVALID_ACCESS_TOKEN) => {
                    Error::CloudflareSignedOut
                }
                StatusCode::UNAUTHORIZED if signed_in && !token_alive => Error::CloudflareSignedOut,
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN if signed_in => {
                    Error::CloudflareAccess(permission)
                }
                _ if signed_in && codes.contains(&AUTHENTICATION_ERROR) => {
                    Error::CloudflareAccess(permission)
                }
                StatusCode::UNAUTHORIZED => Error::CloudflareToken,
                StatusCode::FORBIDDEN => Error::CloudflarePermission(permission),
                _ if codes
                    .iter()
                    .any(|c| matches!(*c, AUTHENTICATION_ERROR | INVALID_ACCESS_TOKEN)) =>
                {
                    Error::CloudflarePermission(permission)
                }
                _ => Error::Cloudflare {
                    status: status.as_u16(),
                    code: codes.first().copied(),
                },
            },
        }
    }
}

impl Failure {
    fn new(failure: CfFailure, signed_in: bool) -> Self {
        match failure {
            CfFailure::NoToken if signed_in => Self::Transport(Error::CloudflareSignedOut),
            CfFailure::NoToken => Self::Transport(Error::CloudflareToken),
            CfFailure::Transport(e) => Self::Transport(e),
            CfFailure::Api {
                status,
                errors,
                retry_after,
                ..
            } => Self::Api {
                status,
                codes: errors
                    .into_iter()
                    .filter_map(|e| u32::try_from(e.code).ok())
                    .collect(),
                retry_after,
                signed_in,
                token_alive: false,
            },
        }
    }

    /// `/accounts` refused the access token of a sign-in.
    fn ends_sign_in(&self) -> bool {
        matches!(
            self,
            Self::Api { status, codes, .. }
                if matches!(*status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN)
                    || codes.contains(&INVALID_ACCESS_TOKEN)
        )
    }

    /// A sign-in's 401 that does not say whether the access token ended.
    fn is_unexplained_401(&self) -> bool {
        matches!(
            self,
            Self::Api { status: StatusCode::UNAUTHORIZED, codes, signed_in: true, .. }
                if !codes.contains(&INVALID_ACCESS_TOKEN)
        )
    }
}

type Call<T> = std::result::Result<T, Failure>;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Account {
    pub id: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Deserialize)]
struct TokenStatus {
    status: String,
}

#[derive(Deserialize)]
struct Subdomain {
    subdomain: String,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Database {
    pub uuid: String,
    pub name: String,
}

#[derive(Deserialize)]
pub(crate) struct ScriptSettings {
    #[serde(default)]
    pub bindings: Vec<Value>,
}

#[derive(Deserialize)]
pub(crate) struct Statement {
    #[serde(default)]
    pub results: Vec<serde_json::Map<String, Value>>,
}

pub(crate) struct Client {
    api: CfClient,
    /// The token is the access token of a sign-in, which fails in other ways than an API token.
    signed_in: bool,
}

impl Client {
    pub(crate) fn new(base: &str, token: &str, signed_in: bool) -> Result<Self> {
        match CfClient::new(base, token) {
            Ok(api) => Ok(Self { api, signed_in }),
            Err(CfFailure::NoToken) => Err(Error::CloudflareToken),
            Err(CfFailure::Transport(e)) => Err(e),
            Err(CfFailure::Api { .. }) => unreachable!(),
        }
    }

    pub(crate) fn set_token(&self, token: &str) {
        self.api.set_token(token);
    }

    pub(crate) fn forget(&self) {
        self.api.forget();
    }

    /// Asks `/accounts` about a sign-in's 401. The 401 alone does not tell an ended access token,
    /// which a new sign-in replaces, from a call the token may not make, which a new sign-in
    /// only repeats. When `/accounts` answers neither, its own failure is the one to report: the
    /// user can try again with the same sign-in.
    async fn failure(&self, failure: CfFailure) -> Failure {
        let mut failure = Failure::new(failure, self.signed_in);
        if !failure.is_unexplained_401() {
            return failure;
        }
        match self.api.send(Method::GET, "/accounts", CfBody::Empty).await {
            Ok(_) => {
                if let Failure::Api { token_alive, .. } = &mut failure {
                    *token_alive = true;
                }
                failure
            }
            Err(check) => {
                let check = Failure::new(check, true);
                if check.ends_sign_in() { failure } else { check }
            }
        }
    }

    async fn send(&self, method: Method, path: &str, body: CfBody) -> Call<Value> {
        match self.api.send(method, path, body).await {
            Ok(value) => Ok(value),
            Err(failure) => Err(self.failure(failure).await),
        }
    }

    async fn call<T: DeserializeOwned>(&self, method: Method, path: &str, body: CfBody) -> Call<T> {
        match self.api.call(method, path, body).await {
            Ok(value) => Ok(value),
            Err(failure) => Err(self.failure(failure).await),
        }
    }

    async fn list<T: DeserializeOwned>(&self, path: &str) -> Call<Vec<T>> {
        match self.api.list(path, 50).await {
            Ok(list) => Ok(list),
            Err(failure) => Err(self.failure(failure).await),
        }
    }

    pub(crate) async fn verify_token(&self, account_id: Option<&str>) -> Result<bool> {
        let user: Call<TokenStatus> = self
            .call(Method::GET, "/user/tokens/verify", CfBody::Empty)
            .await;
        let (status, account_owned) = match user {
            Ok(status) => (status, false),
            Err(Failure::Transport(e)) => return Err(e),
            Err(_) => {
                let Some(account_id) = account_id else {
                    return Err(Error::CloudflareToken);
                };
                let status: TokenStatus = self
                    .call(
                        Method::GET,
                        &format!("/accounts/{account_id}/tokens/verify"),
                        CfBody::Empty,
                    )
                    .await
                    .map_err(|f| match f {
                        Failure::Transport(e) => e,
                        Failure::Api { .. } => Error::CloudflareToken,
                    })?;
                (status, true)
            }
        };
        if status.status != "active" {
            return Err(Error::CloudflareToken);
        }
        Ok(account_owned)
    }

    /// The accounts a user token or a sign-in reaches. For an API token, empty when Cloudflare
    /// does not list them. A sign-in always lists them, and Cloudflare has no other check of its
    /// access token: `tokens/verify` answers 401 for one.
    pub(crate) async fn accounts(&self) -> Result<Vec<Account>> {
        // Not through `list`: this call is itself the check of a sign-in's access token.
        let accounts = self.api.list("/accounts?direction=asc", 50).await;
        match accounts.map_err(|f| Failure::new(f, self.signed_in)) {
            Ok(accounts) => Ok(accounts),
            Err(Failure::Transport(e)) => Err(e),
            Err(failure) if self.signed_in && failure.ends_sign_in() => {
                Err(Error::CloudflareSignedOut)
            }
            Err(Failure::Api {
                status: StatusCode::TOO_MANY_REQUESTS,
                retry_after,
                ..
            }) if self.signed_in => Err(Error::RateLimited {
                retry_after_secs: retry_after,
            }),
            Err(Failure::Api { status, codes, .. }) if self.signed_in => Err(Error::Cloudflare {
                status: status.as_u16(),
                code: codes.first().copied(),
            }),
            Err(_) => Ok(Vec::new()),
        }
    }

    pub(crate) async fn subdomain(&self, account_id: &str) -> Result<Option<String>> {
        match self
            .call::<Subdomain>(
                Method::GET,
                &format!("/accounts/{account_id}/workers/subdomain"),
                CfBody::Empty,
            )
            .await
        {
            Ok(s) if !s.subdomain.is_empty() => Ok(Some(s.subdomain)),
            Ok(_) => Ok(None),
            Err(f) if f.is_not_found() => Ok(None),
            Err(f) => Err(f.into_error(Permission::WorkersScripts)),
        }
    }

    pub(crate) async fn create_subdomain(&self, account_id: &str, name: &str) -> Result<String> {
        self.call::<Subdomain>(
            Method::PUT,
            &format!("/accounts/{account_id}/workers/subdomain"),
            CfBody::Json(json!({ "subdomain": name })),
        )
        .await
        .map(|s| s.subdomain)
        .map_err(|f| {
            if f.has_code(SUBDOMAIN_TAKEN)
                || matches!(
                    f,
                    Failure::Api {
                        status: StatusCode::CONFLICT,
                        ..
                    }
                )
            {
                Error::SubdomainUnavailable
            } else {
                f.into_error(Permission::WorkersScripts)
            }
        })
    }

    pub(crate) async fn enable_route(&self, account_id: &str, name: &str) -> Result<()> {
        self.send(
            Method::POST,
            &format!("/accounts/{account_id}/workers/scripts/{name}/subdomain"),
            CfBody::Json(json!({ "enabled": true, "previews_enabled": false })),
        )
        .await
        .map(drop)
        .map_err(|f| f.into_error(Permission::WorkersScripts))
    }

    /// Whether the Worker answers on its workers.dev URL. A missing Worker counts as off.
    pub(crate) async fn route_enabled(&self, account_id: &str, name: &str) -> Result<bool> {
        match self
            .call::<Value>(
                Method::GET,
                &format!("/accounts/{account_id}/workers/scripts/{name}/subdomain"),
                CfBody::Empty,
            )
            .await
        {
            Ok(route) => Ok(route.get("enabled").and_then(Value::as_bool) == Some(true)),
            Err(f) if f.is_not_found() => Ok(false),
            Err(f) => Err(f.into_error(Permission::WorkersScripts)),
        }
    }

    pub(crate) async fn script_settings(
        &self,
        account_id: &str,
        name: &str,
    ) -> Result<Option<ScriptSettings>> {
        match self
            .call(
                Method::GET,
                &format!("/accounts/{account_id}/workers/scripts/{name}/settings"),
                CfBody::Empty,
            )
            .await
        {
            Ok(settings) => Ok(Some(settings)),
            Err(f) if f.is_not_found() => Ok(None),
            Err(f) => Err(f.into_error(Permission::WorkersScripts)),
        }
    }

    pub(crate) async fn upload(
        &self,
        account_id: &str,
        name: &str,
        bundle: &WorkerBundle,
        database_id: &str,
    ) -> Result<()> {
        let metadata = json!({
            "main_module": bundle.module.name,
            "compatibility_date": bundle.compatibility_date,
            "compatibility_flags": bundle.compatibility_flags,
            "bindings": [
                { "type": "d1", "name": bundle.d1.binding, "database_id": database_id },
                {
                    "type": "ratelimit",
                    "name": bundle.ratelimit.name,
                    "namespace_id": bundle.ratelimit.namespace_id,
                    "simple": { "limit": bundle.ratelimit.limit, "period": bundle.ratelimit.period },
                },
            ],
            // Keeps SETUP_TOKEN, or any secret a wrangler deployment set.
            "keep_bindings": ["secret_text"],
        });
        let boundary = format!("hatoba-{}", hex(&crate::crypto::random_bytes::<12>()?));
        let mut bytes = Vec::with_capacity(bundle.module.content.len() + 1024);
        let mut part = |headers: String, content: &[u8]| {
            bytes.extend_from_slice(format!("--{boundary}\r\n{headers}\r\n\r\n").as_bytes());
            bytes.extend_from_slice(content);
            bytes.extend_from_slice(b"\r\n");
        };
        part(
            "Content-Disposition: form-data; name=\"metadata\"\r\nContent-Type: application/json"
                .into(),
            metadata.to_string().as_bytes(),
        );
        let module = &bundle.module.name;
        part(
            format!(
                "Content-Disposition: form-data; name=\"{module}\"; filename=\"{module}\"\r\nContent-Type: application/javascript+module"
            ),
            bundle.module.content.as_bytes(),
        );
        bytes.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
        self.send(
            Method::PUT,
            &format!("/accounts/{account_id}/workers/scripts/{name}"),
            CfBody::Multipart { boundary, bytes },
        )
        .await
        .map(drop)
        .map_err(|f| f.into_error(Permission::WorkersScripts))
    }

    pub(crate) async fn put_secret(
        &self,
        account_id: &str,
        script: &str,
        name: &str,
        value: &str,
    ) -> Result<()> {
        self.send(
            Method::PUT,
            &format!("/accounts/{account_id}/workers/scripts/{script}/secrets"),
            CfBody::Json(json!({ "name": name, "text": value, "type": "secret_text" })),
        )
        .await
        .map(drop)
        .map_err(|f| f.into_error(Permission::WorkersScripts))
    }

    pub(crate) async fn delete_secret(
        &self,
        account_id: &str,
        script: &str,
        name: &str,
    ) -> Result<()> {
        match self
            .send(
                Method::DELETE,
                &format!("/accounts/{account_id}/workers/scripts/{script}/secrets/{name}"),
                CfBody::Empty,
            )
            .await
        {
            Ok(_) => Ok(()),
            Err(f) if f.is_not_found() => Ok(()),
            Err(f) => Err(f.into_error(Permission::WorkersScripts)),
        }
    }

    pub(crate) async fn delete_script(&self, account_id: &str, name: &str) -> Result<()> {
        match self
            .send(
                Method::DELETE,
                &format!("/accounts/{account_id}/workers/scripts/{name}"),
                CfBody::Empty,
            )
            .await
        {
            Ok(_) => Ok(()),
            Err(f) if f.is_not_found() => Ok(()),
            Err(f) => Err(f.into_error(Permission::WorkersScripts)),
        }
    }

    /// Databases whose names contain `name` (the filter is a search).
    pub(crate) async fn databases(&self, account_id: &str, name: &str) -> Result<Vec<Database>> {
        self.list(&format!("/accounts/{account_id}/d1/database?name={name}"))
            .await
            .map_err(|f| f.into_error(Permission::D1))
    }

    pub(crate) async fn database(&self, account_id: &str, id: &str) -> Result<Option<Database>> {
        match self
            .call(
                Method::GET,
                &format!("/accounts/{account_id}/d1/database/{id}"),
                CfBody::Empty,
            )
            .await
        {
            Ok(db) => Ok(Some(db)),
            Err(f) if f.is_not_found() => Ok(None),
            Err(f) => Err(f.into_error(Permission::D1)),
        }
    }

    pub(crate) async fn create_database(&self, account_id: &str, name: &str) -> Result<Database> {
        self.call(
            Method::POST,
            &format!("/accounts/{account_id}/d1/database"),
            CfBody::Json(json!({ "name": name })),
        )
        .await
        .map_err(|f| f.into_error(Permission::D1))
    }

    pub(crate) async fn delete_database(&self, account_id: &str, id: &str) -> Result<()> {
        match self
            .send(
                Method::DELETE,
                &format!("/accounts/{account_id}/d1/database/{id}"),
                CfBody::Empty,
            )
            .await
        {
            Ok(_) => Ok(()),
            Err(f) if f.is_not_found() => Ok(()),
            Err(f) => Err(f.into_error(Permission::D1)),
        }
    }

    /// Runs `sql` (one or more statements, run as a batch) and returns each statement's result.
    pub(crate) async fn query(
        &self,
        account_id: &str,
        database_id: &str,
        sql: &str,
    ) -> Call<Vec<Statement>> {
        self.call(
            Method::POST,
            &format!("/accounts/{account_id}/d1/database/{database_id}/query"),
            CfBody::Json(json!({ "sql": sql })),
        )
        .await
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
