//! Direct mode: talks to Cloudflare D1 through its REST API with a Cloudflare API token instead of
//! a Worker.
//!
//! The tables are the Worker's minus `sessions`; there is no server logic, so the guarantees the
//! Worker provides are re-created on the client with plain SQL:
//!
//! * **Login** fetches `auth_hash` and compares it with `SHA-256(auth_key)` in constant time.
//!   The "session" is a placeholder: the API token is the real credential.
//! * **Password and recovery changes** cannot revoke a direct device, so an `UPDATE` applies only
//!   while the hash its caller proved is still stored, and each round compares the metadata instead
//!   ([`revokes_sessions`](SyncBackend::revokes_sessions)).
//! * **Push** sends batches of item writes plus a trailing `meta.seq` catch-up in one D1 `/query`
//!   batch call: `INSERT … ON CONFLICT(id) DO NOTHING RETURNING revision, seq` for new items,
//!   `UPDATE … WHERE id = ? AND revision = ? RETURNING revision, seq` otherwise; an empty
//!   returning row means somebody else got there first, and the missing ids are read back in one
//!   `SELECT … WHERE id IN (…)` lookup.
//! * **`seq`** is assigned *inside* each write statement as one more than the larger of
//!   `meta.seq` and `MAX(items.seq)`, matching the Worker so devices on both modes share one
//!   database safely. It is taken in the same statement as the write and never by a separate
//!   bump, so seqs rise in commit order whether or not D1 runs a `/query` batch as one
//!   transaction. Both backends take the larger of the two counters because each one may lag:
//!   `meta.seq` behind a write whose catch-up has not run yet, `MAX(items.seq)` behind a seq the
//!   Worker used up on a lost race.
//!
//! The Cloudflare API token usually grants edit access to *every* D1 database on the account;
//! the UI must say so. The token is held only in memory here, until
//! [`forget_credentials`](SyncBackend::forget_credentials) wipes it, and stored by the shell in
//! the OS credential store.

use std::collections::{HashMap, HashSet};
use std::sync::RwLock;

use async_trait::async_trait;
use reqwest::{Method, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::crypto::auth_hash;
use crate::error::{Error, Result};
use crate::sync::backend::{
    Change, DeviceLogin, KdfInfo, MAX_ENVELOPE_BYTES, MetaProof, PullPage, PushResult, Recovered,
    RemoteDevice, RemoteItem, ServerInfo, Session, SyncBackend, VaultInit, VaultMeta,
    VaultMetaUpdate,
};
use crate::sync::cloudflare::{CfBody, CfClient, CfError, CfFailure, is_identifier};

pub use super::cloudflare::CLOUDFLARE_API_BASE;
const FAR_FUTURE_MS: i64 = 253_402_300_799_000;
const NO_SUCH_TABLE: &str = "d1 no such table";
/// Hatoba's own bounds on one `/query` call, chosen to keep a request small.
pub(super) const MAX_PUSH_BATCH_ITEMS: usize = 50;
pub(super) const MAX_PUSH_BATCH_BYTES: usize = 512 * 1024;
// D1 allows 100 bound parameters per statement, and the conflict lookup binds one per item of a
// sub-batch.
const _: () = assert!(MAX_PUSH_BATCH_ITEMS <= 100);
const CATCH_UP_META_SEQ: &str = "UPDATE meta SET seq = (SELECT COALESCE(MAX(seq), 0) FROM items) \
    WHERE id = 1 AND seq < (SELECT COALESCE(MAX(seq), 0) FROM items)";

pub(super) const SCHEMA: [&str; 3] = [
    "CREATE TABLE IF NOT EXISTS meta (
        id                  INTEGER PRIMARY KEY CHECK (id = 1),
        schema_version      INTEGER NOT NULL,
        kdf_salt            TEXT NOT NULL,
        kdf_params          TEXT NOT NULL,
        auth_hash           TEXT NOT NULL,
        protected_vault_key TEXT NOT NULL,
        recovery_vault_key  TEXT NOT NULL,
        recovery_auth_hash  TEXT NOT NULL,
        seq                 INTEGER NOT NULL DEFAULT 0,
        created_at          INTEGER NOT NULL
     )",
    "CREATE TABLE IF NOT EXISTS items (
        id         TEXT PRIMARY KEY,
        envelope   TEXT,
        revision   INTEGER NOT NULL,
        seq        INTEGER NOT NULL,
        deleted    INTEGER NOT NULL DEFAULT 0,
        updated_at INTEGER NOT NULL
     )",
    "CREATE INDEX IF NOT EXISTS idx_items_seq ON items(seq)",
];

/// The next `seq`, shared with the Worker (`workers/sync/src/routes/items.ts`): one more than
/// both `meta.seq` and every item's `seq`.
const NEXT_SEQ: &str = "(SELECT MAX(COALESCE((SELECT seq FROM meta WHERE id = 1), 0), \
                        COALESCE((SELECT MAX(seq) FROM items), 0)) + 1)";

#[derive(Deserialize)]
struct StatementWire {
    #[serde(default)]
    results: Vec<serde_json::Map<String, Value>>,
    #[serde(default = "default_true")]
    success: bool,
    #[serde(default)]
    meta: MetaWire,
}

fn default_true() -> bool {
    true
}

#[derive(Deserialize, Default)]
struct MetaWire {
    #[serde(default)]
    changes: u64,
}

struct Rows {
    rows: Vec<serde_json::Map<String, Value>>,
    changes: u64,
}

impl Rows {
    fn first(&self) -> Option<&serde_json::Map<String, Value>> {
        self.rows.first()
    }
}

fn str_of(row: &serde_json::Map<String, Value>, key: &str) -> Result<String> {
    row.get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| Error::Protocol(format!("missing column {key}")))
}

fn opt_str_of(row: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    row.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn u64_of(row: &serde_json::Map<String, Value>, key: &str) -> Result<u64> {
    row.get(key)
        .and_then(|v| {
            v.as_u64()
                .or_else(|| v.as_f64().filter(|f| *f >= 0.0).map(|f| f as u64))
        })
        .ok_or_else(|| Error::Protocol(format!("missing column {key}")))
}

fn i64_of(row: &serde_json::Map<String, Value>, key: &str) -> i64 {
    row.get(key)
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
        .unwrap_or(0)
}

fn item_from_row(row: &serde_json::Map<String, Value>) -> Result<RemoteItem> {
    let deleted = i64_of(row, "deleted") != 0;
    Ok(RemoteItem {
        id: str_of(row, "id")?,
        envelope: opt_str_of(row, "envelope").filter(|_| !deleted),
        revision: u64_of(row, "revision")?,
        seq: u64_of(row, "seq")?,
        deleted,
        updated_at: i64_of(row, "updated_at"),
    })
}

fn map_cf_errors(
    status: StatusCode,
    errors: &[CfError],
    fallback_code: Option<String>,
    retry: Option<u64>,
) -> Error {
    if errors.iter().any(|e| e.message.contains("no such table")) {
        return Error::Server(NO_SUCH_TABLE.to_owned());
    }
    // 10000 = "Authentication error" (token lacks the permission or is for another account).
    if status == StatusCode::FORBIDDEN
        || errors.iter().any(|e| matches!(e.code, 10000 | 9109 | 9106))
    {
        return Error::D1Permission;
    }
    match status {
        // Not `Unauthorized`, which asks for the master password.
        StatusCode::UNAUTHORIZED => Error::CloudflareToken,
        StatusCode::TOO_MANY_REQUESTS => Error::RateLimited {
            retry_after_secs: retry,
        },
        StatusCode::NOT_FOUND => Error::Server("d1 database not found".into()),
        other => {
            let code = errors.first().map(|e| e.code.to_string()).or(fallback_code);
            Error::Server(format!(
                "http {}{}",
                other.as_u16(),
                code.map(|c| format!(" code {c}")).unwrap_or_default()
            ))
        }
    }
}

fn map_cf_failure(failure: CfFailure) -> Error {
    match failure {
        CfFailure::NoToken => Error::Unauthorized,
        CfFailure::Transport(e) => e,
        CfFailure::Api {
            status,
            errors,
            error_code,
            retry_after,
        } => map_cf_errors(status, &errors, error_code, retry_after),
    }
}

pub struct D1Backend {
    api: CfClient,
    account_id: String,
    database_id: String,
    session: RwLock<Option<Session>>,
}

impl D1Backend {
    pub fn new(account_id: &str, database_id: &str, api_token: &str) -> Result<Self> {
        Self::with_base_url(CLOUDFLARE_API_BASE, account_id, database_id, api_token)
    }

    pub fn with_base_url(
        base: &str,
        account_id: &str,
        database_id: &str,
        api_token: &str,
    ) -> Result<Self> {
        if !is_identifier(account_id) || !is_identifier(database_id) {
            return Err(Error::InvalidUrl("invalid account or database id".into()));
        }
        Ok(Self {
            api: CfClient::new(base, api_token).map_err(map_cf_failure)?,
            account_id: account_id.to_owned(),
            database_id: database_id.to_owned(),
            session: RwLock::new(None),
        })
    }

    async fn query(&self, sql: &str, params: Vec<Value>) -> Result<Rows> {
        let path = format!(
            "/accounts/{}/d1/database/{}/query",
            self.account_id, self.database_id
        );
        let statements: Vec<StatementWire> = self
            .api
            .call(
                Method::POST,
                &path,
                CfBody::Json(json!({ "sql": sql, "params": params })),
            )
            .await
            .map_err(map_cf_failure)?;
        let stmt = statements
            .into_iter()
            .next()
            .ok_or_else(|| Error::Protocol("empty query result".into()))?;
        if !stmt.success {
            return Err(Error::Server("d1 statement failed".into()));
        }
        Ok(Rows {
            rows: stmt.results,
            changes: stmt.meta.changes,
        })
    }

    async fn query_batch(&self, batch: Vec<Value>) -> Result<Vec<Rows>> {
        let path = format!(
            "/accounts/{}/d1/database/{}/query",
            self.account_id, self.database_id
        );
        let expected = batch.len();
        let statements: Vec<StatementWire> = self
            .api
            .call(Method::POST, &path, CfBody::Json(json!({ "batch": batch })))
            .await
            .map_err(map_cf_failure)?;
        if statements.len() != expected {
            return Err(Error::Protocol(format!(
                "expected {expected} batch results, got {}",
                statements.len()
            )));
        }
        statements
            .into_iter()
            .map(|stmt| {
                if !stmt.success {
                    return Err(Error::Server("d1 statement failed".into()));
                }
                Ok(Rows {
                    rows: stmt.results,
                    changes: stmt.meta.changes,
                })
            })
            .collect()
    }

    async fn query_or_empty(&self, sql: &str, params: Vec<Value>) -> Result<Rows> {
        match self.query(sql, params).await {
            Err(Error::Server(m)) if m == NO_SUCH_TABLE => Ok(Rows {
                rows: Vec::new(),
                changes: 0,
            }),
            other => other,
        }
    }

    /// The user picks the database, so another app may keep its own `sessions` in it.
    async fn has_worker_sessions(&self) -> Result<bool> {
        let sql = "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'sessions' \
                   AND sql LIKE '%token_hash%' AND sql LIKE '%device_id%' \
                   AND sql LIKE '%device_name%'";
        Ok(self.query(sql, vec![]).await?.first().is_some())
    }

    fn dummy_session(&self) -> Session {
        let session = Session {
            token: Zeroizing::new("d1-direct".to_owned()),
            expires_at: FAR_FUTURE_MS,
        };
        if let Ok(mut guard) = self.session.write() {
            *guard = Some(session.clone());
        }
        session
    }

    async fn stored_hash(
        &self,
        column: &str,
        presented: &[u8; 32],
    ) -> Result<serde_json::Map<String, Value>> {
        debug_assert!(matches!(column, "auth_hash" | "recovery_auth_hash"));
        let rows = self
            .query_or_empty(
                &format!("SELECT {column}, recovery_vault_key, kdf_salt, kdf_params FROM meta WHERE id = 1"),
                vec![],
            )
            .await?;
        let row = rows.first().ok_or(Error::RemoteNotInitialized)?.clone();
        let stored = str_of(&row, column)?;
        let presented = auth_hash(presented);
        if !bool::from(stored.as_bytes().ct_eq(presented.as_bytes())) {
            return Err(if column == "auth_hash" {
                Error::WrongPassword
            } else {
                Error::WrongRecoveryCode
            });
        }
        Ok(row)
    }

    /// `batch` never repeats an id: `push` starts a new sub-batch on a repeated one.
    async fn push_batch(
        &self,
        batch: &[(usize, &Change)],
        slots: &mut [Option<PushResult>],
    ) -> Result<()> {
        let mut statements = Vec::with_capacity(batch.len() + 1);
        for &(_, c) in batch {
            let deleted = i64::from(c.deleted);
            let stmt = if c.base_revision == 0 {
                json!({
                    "sql": format!(
                        "INSERT INTO items (id, envelope, revision, seq, deleted, updated_at) \
                         VALUES (?, ?, 1, {NEXT_SEQ}, ?, ?) \
                         ON CONFLICT(id) DO NOTHING RETURNING revision, seq"
                    ),
                    "params": [c.id, c.envelope, deleted, c.updated_at],
                })
            } else {
                json!({
                    "sql": format!(
                        "UPDATE items SET envelope = ?, deleted = ?, revision = revision + 1, \
                         seq = {NEXT_SEQ}, updated_at = ? WHERE id = ? AND revision = ? \
                         RETURNING revision, seq"
                    ),
                    "params": [c.envelope, deleted, c.updated_at, c.id, c.base_revision],
                })
            };
            statements.push(stmt);
        }
        // Keep `meta.seq` (what a Worker would use) at least as high as any item in the same call.
        statements.push(json!({ "sql": CATCH_UP_META_SEQ, "params": [] }));

        let results = self.query_batch(statements).await?;
        let mut misses: Vec<(usize, &Change)> = Vec::new();
        for (&(orig_idx, c), rows) in batch.iter().zip(results.iter()) {
            if let Some(row) = rows.first() {
                slots[orig_idx] = Some(PushResult::Ok {
                    id: c.id.clone(),
                    revision: u64_of(row, "revision")?,
                    seq: u64_of(row, "seq")?,
                });
            } else {
                misses.push((orig_idx, c));
            }
        }
        if misses.is_empty() {
            return Ok(());
        }

        let placeholders = vec!["?"; misses.len()].join(", ");
        let found = self
            .query(
                &format!(
                    "SELECT id, envelope, revision, seq, deleted, updated_at \
                     FROM items WHERE id IN ({placeholders})"
                ),
                misses.iter().map(|(_, c)| json!(c.id)).collect(),
            )
            .await?;
        let mut by_id: HashMap<String, RemoteItem> = HashMap::with_capacity(found.rows.len());
        for row in &found.rows {
            let item = item_from_row(row)?;
            by_id.insert(item.id.clone(), item);
        }
        for (orig_idx, c) in misses {
            slots[orig_idx] = Some(match by_id.remove(&c.id) {
                Some(server) => PushResult::Conflict {
                    id: c.id.clone(),
                    server,
                },
                None => PushResult::Error {
                    id: c.id.clone(),
                    error: "not_found".into(),
                },
            });
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenStatus {
    pub id: String,
    /// `active`, `disabled` or `expired`.
    pub status: String,
    pub expires_on: Option<String>,
}

impl TokenStatus {
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.status == "active"
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct D1Database {
    pub id: String,
    pub name: String,
    pub region: Option<String>,
}

#[derive(Deserialize)]
struct TokenWire {
    id: String,
    status: String,
    expires_on: Option<String>,
}

#[derive(Deserialize)]
struct DatabaseWire {
    uuid: String,
    name: String,
    primary_location_hint: Option<String>,
}

/// Falls back to the account-scoped endpoint for account-owned tokens.
pub async fn verify_token(account_id: &str, token: &str) -> Result<TokenStatus> {
    verify_token_at(CLOUDFLARE_API_BASE, account_id, token).await
}

pub async fn verify_token_at(base: &str, account_id: &str, token: &str) -> Result<TokenStatus> {
    if !is_identifier(account_id) {
        return Err(Error::InvalidUrl("invalid account id".into()));
    }
    let api = CfClient::new(base, token).map_err(map_cf_failure)?;
    let wire: TokenWire = match api
        .call(Method::GET, "/user/tokens/verify", CfBody::Empty)
        .await
        .map_err(map_cf_failure)
    {
        Ok(w) => w,
        // Account-owned tokens are not valid on the user endpoint.
        Err(Error::CloudflareToken | Error::D1Permission) => api
            .call(
                Method::GET,
                &format!("/accounts/{account_id}/tokens/verify"),
                CfBody::Empty,
            )
            .await
            .map_err(map_cf_failure)?,
        Err(e) => return Err(e),
    };
    Ok(TokenStatus {
        id: wire.id,
        status: wire.status,
        expires_on: wire.expires_on,
    })
}

pub async fn list_databases(account_id: &str, token: &str) -> Result<Vec<D1Database>> {
    list_databases_at(CLOUDFLARE_API_BASE, account_id, token).await
}

pub async fn list_databases_at(
    base: &str,
    account_id: &str,
    token: &str,
) -> Result<Vec<D1Database>> {
    if !is_identifier(account_id) {
        return Err(Error::InvalidUrl("invalid account id".into()));
    }
    let api = CfClient::new(base, token).map_err(map_cf_failure)?;
    let wires: Vec<DatabaseWire> = api
        .list(&format!("/accounts/{account_id}/d1/database"), 100)
        .await
        .map_err(map_cf_failure)?;
    Ok(wires
        .into_iter()
        .map(|w| D1Database {
            id: w.uuid,
            name: w.name,
            region: w.primary_location_hint,
        })
        .collect())
}

#[async_trait]
impl SyncBackend for D1Backend {
    async fn health(&self) -> Result<ServerInfo> {
        let rows = self
            .query_or_empty("SELECT 1 AS present FROM meta WHERE id = 1", vec![])
            .await?;
        Ok(ServerInfo {
            service: "hatoba-d1-direct".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            api: 1,
            initialized: !rows.rows.is_empty(),
            self_hosted: false,
        })
    }

    async fn prelogin(&self) -> Result<KdfInfo> {
        let rows = self
            .query_or_empty("SELECT kdf_salt, kdf_params FROM meta WHERE id = 1", vec![])
            .await?;
        let row = rows.first().ok_or(Error::RemoteNotInitialized)?;
        Ok(KdfInfo {
            kdf_salt: str_of(row, "kdf_salt")?,
            kdf_params: str_of(row, "kdf_params")?,
        })
    }

    async fn setup(&self, init: VaultInit) -> Result<()> {
        for statement in SCHEMA {
            self.query(statement, vec![]).await?;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
        let inserted = self
            .query(
                "INSERT INTO meta (id, schema_version, kdf_salt, kdf_params, auth_hash, protected_vault_key, \
                 recovery_vault_key, recovery_auth_hash, seq, created_at) VALUES (1, ?, ?, ?, ?, ?, ?, ?, 0, ?) \
                 ON CONFLICT(id) DO NOTHING",
                vec![
                    json!(init.schema_version),
                    json!(init.kdf_salt),
                    json!(init.kdf_params),
                    json!(auth_hash(&init.auth_key)),
                    json!(init.protected_vault_key),
                    json!(init.recovery_vault_key),
                    json!(auth_hash(&init.recovery_auth)),
                    json!(now),
                ],
            )
            .await?;
        if inserted.changes == 0 {
            return Err(Error::RemoteInitialized);
        }
        Ok(())
    }

    async fn login(&self, auth_key: &[u8; 32], _device: &DeviceLogin) -> Result<Session> {
        self.stored_hash("auth_hash", auth_key).await?;
        Ok(self.dummy_session())
    }

    async fn recover(&self, recovery_auth: &[u8; 32], _device: &DeviceLogin) -> Result<Recovered> {
        let row = self
            .stored_hash("recovery_auth_hash", recovery_auth)
            .await?;
        Ok(Recovered {
            recovery_vault_key: str_of(&row, "recovery_vault_key")?,
            kdf: KdfInfo {
                kdf_salt: str_of(&row, "kdf_salt")?,
                kdf_params: str_of(&row, "kdf_params")?,
            },
            session: self.dummy_session(),
        })
    }

    async fn fetch_vault(&self) -> Result<VaultMeta> {
        let rows = self
            .query_or_empty(
                "SELECT schema_version, kdf_salt, kdf_params, protected_vault_key, recovery_vault_key, seq, created_at FROM meta WHERE id = 1",
                vec![],
            )
            .await?;
        let row = rows.first().ok_or(Error::RemoteNotInitialized)?;
        Ok(VaultMeta {
            schema_version: u32::try_from(u64_of(row, "schema_version")?).unwrap_or(1),
            kdf_salt: str_of(row, "kdf_salt")?,
            kdf_params: str_of(row, "kdf_params")?,
            protected_vault_key: str_of(row, "protected_vault_key")?,
            recovery_vault_key: str_of(row, "recovery_vault_key")?,
            seq: u64_of(row, "seq")?,
            created_at: Some(i64_of(row, "created_at")),
        })
    }

    async fn pull(&self, since_seq: u64, limit: u32) -> Result<PullPage> {
        let limit = limit.clamp(1, 1000);
        let rows = self
            .query(
                "SELECT id, envelope, revision, seq, deleted, updated_at FROM items WHERE seq > ? ORDER BY seq LIMIT ?",
                vec![json!(since_seq), json!(limit + 1)],
            )
            .await?;
        let has_more = rows.rows.len() > limit as usize;
        let items = rows
            .rows
            .iter()
            .take(limit as usize)
            .map(item_from_row)
            .collect::<Result<Vec<_>>>()?;
        let next_since = items.last().map_or(since_seq, |i| i.seq);
        Ok(PullPage {
            items,
            next_since,
            has_more,
        })
    }

    async fn push(&self, changes: Vec<Change>) -> Result<Vec<PushResult>> {
        if changes.is_empty() {
            return Ok(Vec::new());
        }
        let expected_len = changes.len();
        let mut slots: Vec<Option<PushResult>> = vec![None; expected_len];
        let mut sendable: Vec<(usize, &Change)> = Vec::with_capacity(expected_len);
        for (idx, c) in changes.iter().enumerate() {
            if c.envelope
                .as_ref()
                .is_some_and(|e| e.len() > MAX_ENVELOPE_BYTES)
            {
                slots[idx] = Some(PushResult::Error {
                    id: c.id.clone(),
                    error: "too_large".into(),
                });
            } else {
                sendable.push((idx, c));
            }
        }
        let mut start = 0;
        while start < sendable.len() {
            let mut end = start;
            let mut bytes = 0usize;
            let mut seen = HashSet::new();
            while end < sendable.len() && end - start < MAX_PUSH_BATCH_ITEMS {
                if !seen.insert(sendable[end].1.id.as_str()) {
                    break;
                }
                let len = sendable[end].1.envelope.as_ref().map_or(0, String::len);
                if end > start && bytes.saturating_add(len) > MAX_PUSH_BATCH_BYTES {
                    break;
                }
                bytes = bytes.saturating_add(len);
                end += 1;
            }
            self.push_batch(&sendable[start..end], &mut slots).await?;
            start = end;
        }
        let out: Vec<PushResult> = slots.into_iter().flatten().collect();
        debug_assert_eq!(out.len(), expected_len);
        Ok(out)
    }

    fn max_push_chunk(&self) -> (usize, usize) {
        (MAX_PUSH_BATCH_ITEMS, MAX_PUSH_BATCH_BYTES)
    }

    async fn update_vault_meta(&self, update: VaultMetaUpdate) -> Result<()> {
        let mut sql = String::from(
            "UPDATE meta SET kdf_salt = ?, kdf_params = ?, auth_hash = ?, protected_vault_key = ?",
        );
        let mut params = vec![
            json!(update.kdf_salt),
            json!(update.kdf_params),
            json!(auth_hash(&update.auth_key)),
            json!(update.protected_vault_key),
        ];
        if let Some(recovery) = &update.recovery {
            sql.push_str(", recovery_vault_key = ?, recovery_auth_hash = ?");
            params.push(json!(recovery.recovery_vault_key));
            params.push(json!(auth_hash(&recovery.recovery_auth)));
        }
        let outdated = match &update.proof {
            MetaProof::Password {
                auth_key,
                recovery_vault_key,
            } => {
                sql.push_str(" WHERE id = 1 AND auth_hash = ? AND recovery_vault_key = ?");
                params.push(json!(auth_hash(auth_key)));
                params.push(json!(recovery_vault_key));
                Error::Unauthorized
            }
            MetaProof::Recovery(recovery_auth) => {
                sql.push_str(" WHERE id = 1 AND recovery_auth_hash = ?");
                params.push(json!(auth_hash(recovery_auth)));
                Error::WrongRecoveryCode
            }
        };
        sql.push_str(" RETURNING id");
        let mut batch = vec![
            json!({ "sql": "SELECT id FROM meta WHERE id = 1", "params": [] }),
            json!({ "sql": sql, "params": params }),
        ];
        // A Worker can serve the same database, and goes by its sessions: one that outlived the
        // change would let its device replace the password again with the old one. The key in the
        // condition is there only if the update applied: a new recovery code leaves the password's
        // key as it was.
        if self.has_worker_sessions().await? {
            let (column, new_key) = match update.recovery {
                Some(recovery) => ("recovery_vault_key", recovery.recovery_vault_key),
                None => ("protected_vault_key", update.protected_vault_key),
            };
            batch.push(json!({
                "sql": format!("DELETE FROM sessions WHERE EXISTS \
                                (SELECT 1 FROM meta WHERE id = 1 AND {column} = ?)"),
                "params": [new_key],
            }));
        }
        let results = match self.query_batch(batch).await {
            Err(Error::Server(m)) if m == NO_SUCH_TABLE => return Err(Error::RemoteNotInitialized),
            other => other?,
        };
        match results.as_slice() {
            [_, written, ..] if written.first().is_some() => Ok(()),
            [present, ..] if present.first().is_some() => Err(outdated),
            _ => Err(Error::RemoteNotInitialized),
        }
    }

    fn revokes_sessions(&self) -> bool {
        false
    }

    async fn devices(&self) -> Result<Vec<RemoteDevice>> {
        // No sessions table in direct mode, hence no device list.
        Ok(Vec::new())
    }

    async fn revoke_device(&self, _device_id: &str) -> Result<()> {
        Err(Error::Unsupported)
    }

    fn set_session(&self, session: Option<Session>) {
        if let Ok(mut guard) = self.session.write() {
            *guard = session;
        }
    }

    fn forget_credentials(&self) {
        self.api.forget();
        self.set_session(None);
    }
}
