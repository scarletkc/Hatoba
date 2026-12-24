//! The stand-in (`FakeD1`) answers `POST …/d1/database/{id}/query` by executing the SQL against a
//! real SQLite database, so the statements `D1Backend` sends are actually run, not just matched.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rusqlite::types::{Value as SqlValue, ValueRef};
use serde_json::{Value, json};
use wiremock::matchers::{header, method, path, path_regex, query_param};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};
use zeroize::Zeroizing;

use super::d1::{
    D1Backend, MAX_PUSH_BATCH_BYTES, MAX_PUSH_BATCH_ITEMS, list_databases_at, verify_token_at,
};
use super::*;
use crate::crypto::{KdfParams, Key32, auth_hash, random_key};
use crate::error::Error;
use crate::model::{Host, Item};
use crate::platform::DeviceInfo;
use crate::test_support::{unlocked_vault_on, vault_on};
use crate::vault::ManualClock;

const WORKER_MIGRATION: &str = include_str!("../../../../workers/sync/migrations/0001_init.sql");
const ACCOUNT: &str = "0123456789abcdef0123456789abcdef";
const DATABASE: &str = "11111111-2222-3333-4444-555555555555";
const TOKEN: &str = "cf-api-token-for-tests";
const PW: &str = "d1-test-password";
const KEY_UPDATE: &str = "UPDATE meta SET kdf_salt";

struct FakeD1 {
    db: Mutex<rusqlite::Connection>,
    statements: Mutex<Vec<String>>,
    requests: AtomicUsize,
    /// When set, fails that 1-based HTTP request with HTTP 429.
    fail_request_at: AtomicUsize,
    /// Answers the next change of the password or recovery metadata with HTTP 502 without running
    /// it.
    drop_next_key_request: AtomicBool,
    /// Runs the next change of the password or recovery metadata, then answers with HTTP 502.
    lose_next_key_response: AtomicBool,
    /// With `lose_next_key_response`, also fails the request after it, which reads the result back.
    lose_read_back: AtomicBool,
    /// Holds back the answer to a change of the password or recovery metadata that already ran.
    delay_key_responses: AtomicBool,
    /// Holds back the `meta.seq` catch-up at the end of each batch, as if it had not run yet.
    hold_meta_catch_up: AtomicBool,
}

impl FakeD1 {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            db: Mutex::new(rusqlite::Connection::open_in_memory().unwrap()),
            statements: Mutex::new(Vec::new()),
            requests: AtomicUsize::new(0),
            fail_request_at: AtomicUsize::new(0),
            drop_next_key_request: AtomicBool::new(false),
            lose_next_key_response: AtomicBool::new(false),
            lose_read_back: AtomicBool::new(false),
            delay_key_responses: AtomicBool::new(false),
            hold_meta_catch_up: AtomicBool::new(false),
        })
    }

    fn scalar(&self, sql: &str) -> Option<String> {
        let db = self.db.lock().unwrap();
        db.query_row(sql, [], |r| r.get::<_, rusqlite::types::Value>(0))
            .ok()
            .map(|v| match v {
                SqlValue::Text(t) => t,
                SqlValue::Integer(i) => i.to_string(),
                other => format!("{other:?}"),
            })
    }

    fn all_text(&self) -> String {
        let db = self.db.lock().unwrap();
        let mut out = String::new();
        for table in ["meta", "items"] {
            let Ok(mut stmt) = db.prepare(&format!("SELECT * FROM {table}")) else {
                continue;
            };
            let cols = stmt.column_count();
            let mut rows = stmt.query([]).unwrap();
            while let Some(row) = rows.next().unwrap() {
                for i in 0..cols {
                    out.push_str(&format!("{:?} ", row.get_ref(i).unwrap()));
                }
                out.push('\n');
            }
        }
        out
    }

    fn execute_one(
        &self,
        db: &rusqlite::Connection,
        entry: &Value,
    ) -> std::result::Result<Value, (u16, Value)> {
        let sql = entry["sql"].as_str().unwrap().to_owned();
        let params: Vec<SqlValue> = entry["params"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(to_sql)
            .collect();
        self.statements.lock().unwrap().push(sql.clone());
        if self.hold_meta_catch_up.load(Ordering::SeqCst) && sql.starts_with("UPDATE meta SET seq")
        {
            return Ok(json!({
                "results": [], "success": true, "meta": { "changes": 0, "duration": 0.1 }
            }));
        }
        let mut stmt = db.prepare(&sql).map_err(|e| {
            (
                400,
                json!({
                    "success": false,
                    "errors": [{"code": 7500, "message": format!("{e}: SQLITE_ERROR")}],
                    "messages": [],
                    "result": null
                }),
            )
        })?;
        let names: Vec<String> = stmt
            .column_names()
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        let mut results = Vec::new();
        let outcome = if names.is_empty() {
            stmt.execute(rusqlite::params_from_iter(params)).map(|_| ())
        } else {
            (|| {
                let mut rows = stmt.query(rusqlite::params_from_iter(params))?;
                while let Some(row) = rows.next()? {
                    let mut obj = serde_json::Map::new();
                    for (i, name) in names.iter().enumerate() {
                        obj.insert(name.clone(), from_sql(row.get_ref(i)?));
                    }
                    results.push(Value::Object(obj));
                }
                Ok(())
            })()
        };
        drop(stmt);
        if let Err(e) = outcome {
            return Err((
                400,
                json!({
                    "success": false,
                    "errors": [{"code": 7500, "message": format!("{e}: SQLITE_ERROR")}],
                    "messages": [],
                    "result": null
                }),
            ));
        }
        let changes = db.changes();
        Ok(json!({
            "results": results, "success": true, "meta": { "changes": changes, "duration": 0.1 }
        }))
    }

    fn execute_query(&self, request_body: &[u8]) -> (u16, Value) {
        let n = self.requests.fetch_add(1, Ordering::SeqCst) + 1;
        let fail_at = self.fail_request_at.load(Ordering::SeqCst);
        if fail_at != 0 && n == fail_at {
            return (
                429,
                json!({
                    "success": false,
                    "errors": [{"code": 971, "message": "rate limited"}],
                    "messages": [],
                    "result": null
                }),
            );
        }
        let body: Value = serde_json::from_slice(request_body).unwrap();
        let db = self.db.lock().unwrap();
        if let Some(batch) = body.get("batch").and_then(Value::as_array) {
            db.execute_batch("BEGIN IMMEDIATE").unwrap();
            let mut results = Vec::with_capacity(batch.len());
            for entry in batch {
                match self.execute_one(&db, entry) {
                    Ok(res) => results.push(res),
                    Err(err) => {
                        let _ = db.execute_batch("ROLLBACK");
                        return err;
                    }
                }
            }
            db.execute_batch("COMMIT").unwrap();
            return (
                200,
                json!({ "success": true, "errors": [], "messages": [], "result": results }),
            );
        }
        match self.execute_one(&db, &body) {
            Ok(res) => (
                200,
                json!({ "success": true, "errors": [], "messages": [], "result": [res] }),
            ),
            Err(err) => err,
        }
    }
}

fn to_sql(v: &Value) -> SqlValue {
    match v {
        Value::Null => SqlValue::Null,
        Value::Bool(b) => SqlValue::Integer(i64::from(*b)),
        Value::Number(n) => n
            .as_i64()
            .map_or_else(|| SqlValue::Real(n.as_f64().unwrap()), SqlValue::Integer),
        Value::String(s) => SqlValue::Text(s.clone()),
        other => SqlValue::Text(other.to_string()),
    }
}

fn from_sql(v: ValueRef<'_>) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => json!(i),
        ValueRef::Real(f) => json!(f),
        ValueRef::Text(t) => json!(String::from_utf8_lossy(t)),
        ValueRef::Blob(_) => Value::Null,
    }
}

fn cf_error(status: u16, code: i64, message: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(json!({
        "success": false, "errors": [{"code": code, "message": message}], "messages": [], "result": null
    }))
}

struct Responder(Arc<FakeD1>);

impl Respond for Responder {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let auth = request
            .headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        if auth != format!("Bearer {TOKEN}") {
            return cf_error(401, 10001, "Unable to authenticate request");
        }
        let changes_keys = String::from_utf8_lossy(&request.body).contains(KEY_UPDATE);
        if changes_keys && self.0.drop_next_key_request.swap(false, Ordering::SeqCst) {
            return cf_error(502, 0, "bad gateway");
        }
        let (status, json_body) = self.0.execute_query(&request.body);
        let response = ResponseTemplate::new(status).set_body_json(json_body);
        if !changes_keys {
            return response;
        }
        if self.0.lose_next_key_response.swap(false, Ordering::SeqCst) {
            if self.0.lose_read_back.swap(false, Ordering::SeqCst) {
                let next = self.0.requests.load(Ordering::SeqCst) + 1;
                self.0.fail_request_at.store(next, Ordering::SeqCst);
            }
            return cf_error(502, 0, "bad gateway");
        }
        if self.0.delay_key_responses.load(Ordering::SeqCst) {
            return response.set_delay(Duration::from_millis(300));
        }
        response
    }
}

async fn start() -> (MockServer, Arc<FakeD1>) {
    let server = MockServer::start().await;
    let fake = FakeD1::new();
    Mock::given(method("POST"))
        .and(path_regex(
            r"^/client/v4/accounts/[^/]+/d1/database/[^/]+/query$",
        ))
        .respond_with(Responder(fake.clone()))
        .mount(&server)
        .await;
    (server, fake)
}

fn backend(server: &MockServer) -> D1Backend {
    D1Backend::with_base_url(
        &format!("{}/client/v4", server.uri()),
        ACCOUNT,
        DATABASE,
        TOKEN,
    )
    .unwrap()
}

fn init(auth: &[u8; 32], recovery: &[u8; 32]) -> VaultInit {
    VaultInit {
        schema_version: 1,
        kdf_salt: "c2FsdHNhbHRzYWx0c2FsdA==".into(),
        kdf_params: KdfParams::for_tests().to_json(),
        auth_key: Zeroizing::new(*auth),
        protected_vault_key: "{\"v\":1,\"n\":\"p\",\"c\":\"p\"}".into(),
        recovery_vault_key: "{\"v\":1,\"n\":\"r\",\"c\":\"r\"}".into(),
        recovery_auth: Zeroizing::new(*recovery),
        setup_token: None,
    }
}

fn login_info() -> DeviceLogin {
    DeviceLogin {
        device_id: "dev".into(),
        sealed_name: "sealed".into(),
    }
}

fn change(id: &str, base: u64, env: Option<&str>, at: i64) -> Change {
    Change {
        id: id.into(),
        base_revision: base,
        deleted: env.is_none(),
        envelope: env.map(str::to_owned),
        updated_at: at,
    }
}

#[tokio::test]
async fn empty_database_is_reported_as_not_initialised() {
    let (server, _fake) = start().await;
    let b = backend(&server);
    let info = b.health().await.unwrap();
    assert!(
        !info.initialized,
        "no tables yet counts as uninitialised, not as an error"
    );
    assert!(matches!(
        b.prelogin().await,
        Err(Error::RemoteNotInitialized)
    ));
    assert!(matches!(
        b.login(&[1; 32], &login_info()).await,
        Err(Error::RemoteNotInitialized)
    ));
    assert!(matches!(
        b.fetch_vault().await,
        Err(Error::RemoteNotInitialized)
    ));
}

#[tokio::test]
async fn setup_creates_the_schema_and_stores_only_hashes() {
    let (server, fake) = start().await;
    let b = backend(&server);
    let (auth, recovery) = (random_key().unwrap(), random_key().unwrap());
    b.setup(init(&auth, &recovery)).await.unwrap();

    assert!(b.health().await.unwrap().initialized);
    assert_eq!(
        fake.scalar("SELECT auth_hash FROM meta").unwrap(),
        auth_hash(&auth)
    );
    assert_eq!(
        fake.scalar("SELECT recovery_auth_hash FROM meta").unwrap(),
        auth_hash(&recovery)
    );
    assert_eq!(fake.scalar("SELECT seq FROM meta").unwrap(), "0");
    assert_eq!(fake.scalar("SELECT group_concat(name) FROM (SELECT name FROM sqlite_master WHERE type='table' ORDER BY name)").unwrap(), "items,meta");
    assert!(
        fake.scalar("SELECT name FROM sqlite_master WHERE name = 'idx_items_seq'")
            .is_some()
    );
    let dump = fake.all_text();
    assert!(!dump.contains(&crate::crypto::b64_encode(&*auth)));

    assert!(matches!(
        b.setup(init(&random_key().unwrap(), &random_key().unwrap()))
            .await,
        Err(Error::RemoteInitialized)
    ));
    assert_eq!(
        fake.scalar("SELECT auth_hash FROM meta").unwrap(),
        auth_hash(&auth)
    );

    let kdf = b.prelogin().await.unwrap();
    assert_eq!(kdf.kdf_salt, "c2FsdHNhbHRzYWx0c2FsdA==");
    let meta = b.fetch_vault().await.unwrap();
    assert_eq!((meta.schema_version, meta.seq), (1, 0));
}

#[tokio::test]
async fn login_and_recover_compare_hashes() {
    let (server, _fake) = start().await;
    let b = backend(&server);
    let (auth, recovery) = (random_key().unwrap(), random_key().unwrap());
    b.setup(init(&auth, &recovery)).await.unwrap();

    assert!(matches!(
        b.login(&[9; 32], &login_info()).await,
        Err(Error::WrongPassword)
    ));
    let session = b.login(&auth, &login_info()).await.unwrap();
    assert_eq!(session.token.as_str(), "d1-direct");
    assert!(session.expires_at > 4_000_000_000_000);

    assert!(matches!(
        b.recover(&[9; 32], &login_info()).await,
        Err(Error::WrongRecoveryCode)
    ));
    assert!(matches!(
        b.recover(&auth, &login_info()).await,
        Err(Error::WrongRecoveryCode)
    ));
    let rec = b.recover(&recovery, &login_info()).await.unwrap();
    assert_eq!(rec.recovery_vault_key, "{\"v\":1,\"n\":\"r\",\"c\":\"r\"}");
    assert_eq!(rec.kdf.kdf_params, KdfParams::for_tests().to_json());
}

#[tokio::test]
async fn push_uses_optimistic_concurrency_and_monotonic_seq() {
    let (server, fake) = start().await;
    let b = backend(&server);
    b.setup(init(&random_key().unwrap(), &random_key().unwrap()))
        .await
        .unwrap();

    let results = b
        .push(vec![
            change("a", 0, Some("env-a1"), 10),
            change("b", 0, Some("env-b1"), 11),
        ])
        .await
        .unwrap();
    let PushResult::Ok {
        id: id_a,
        revision: rev_a,
        seq: seq_a,
    } = &results[0]
    else {
        panic!("expected ok for a, got {:?}", results[0]);
    };
    let PushResult::Ok {
        id: id_b,
        revision: rev_b,
        seq: seq_b,
    } = &results[1]
    else {
        panic!("expected ok for b, got {:?}", results[1]);
    };
    assert_eq!((id_a.as_str(), *rev_a), ("a", 1));
    assert_eq!((id_b.as_str(), *rev_b), ("b", 1));
    let mut seqs = [*seq_a, *seq_b];
    seqs.sort_unstable();
    assert_eq!(seqs, [1, 2]);
    assert_eq!(
        fake.scalar("SELECT seq FROM meta").unwrap(),
        "2",
        "meta.seq follows the items"
    );

    let r = b
        .push(vec![change("a", 1, Some("env-a2"), 12)])
        .await
        .unwrap();
    assert_eq!(
        r[0],
        PushResult::Ok {
            id: "a".into(),
            revision: 2,
            seq: 3
        }
    );

    let r = b
        .push(vec![change("a", 1, Some("env-a-stale"), 13)])
        .await
        .unwrap();
    let PushResult::Conflict { id, server } = &r[0] else {
        panic!("expected conflict, got {r:?}")
    };
    assert_eq!(id, "a");
    assert_eq!(
        (
            server.revision,
            server.seq,
            server.deleted,
            server.updated_at
        ),
        (2, 3, false, 12)
    );
    assert_eq!(server.envelope.as_deref(), Some("env-a2"));
    assert_eq!(
        fake.scalar("SELECT envelope FROM items WHERE id='a'")
            .unwrap(),
        "env-a2",
        "a lost race changes nothing"
    );

    let r = b
        .push(vec![change("b", 0, Some("env-b-dup"), 14)])
        .await
        .unwrap();
    assert!(matches!(&r[0], PushResult::Conflict { server, .. } if server.revision == 1));

    let r = b
        .push(vec![change("ghost", 3, Some("x"), 15)])
        .await
        .unwrap();
    assert_eq!(
        r[0],
        PushResult::Error {
            id: "ghost".into(),
            error: "not_found".into()
        }
    );

    let big = "x".repeat(70 * 1024);
    let r = b
        .push(vec![
            change("big", 0, Some(&big), 16),
            change("c", 0, Some("env-c"), 17),
        ])
        .await
        .unwrap();
    assert_eq!(
        r[0],
        PushResult::Error {
            id: "big".into(),
            error: "too_large".into()
        }
    );
    assert!(matches!(r[1], PushResult::Ok { .. }));

    let r = b.push(vec![change("a", 2, None, 18)]).await.unwrap();
    assert!(matches!(r[0], PushResult::Ok { revision: 3, .. }));
    assert_eq!(
        fake.scalar("SELECT deleted FROM items WHERE id='a'")
            .unwrap(),
        "1"
    );
    assert_eq!(
        fake.scalar("SELECT envelope IS NULL FROM items WHERE id='a'")
            .unwrap(),
        "1"
    );

    assert_eq!(
        fake.scalar("SELECT COUNT(*) = COUNT(DISTINCT seq) FROM items")
            .unwrap(),
        "1"
    );
}

/// One change written the way the sync Worker writes it (`applyChange` in
/// `workers/sync/src/routes/items.ts`): bump `meta.seq`, then insert at it, in one transaction.
fn worker_insert(fake: &FakeD1, id: &str) -> u64 {
    let mut db = fake.db.lock().unwrap();
    let tx = db.transaction().unwrap();
    tx.execute(
        "UPDATE meta SET seq = MAX(seq, (SELECT COALESCE(MAX(seq), 0) FROM items)) + 1 WHERE id = 1",
        [],
    )
    .unwrap();
    let seq: i64 = tx
        .query_row(
            "INSERT INTO items (id, envelope, revision, seq, deleted, updated_at) \
             VALUES (?1, 'env', 1, (SELECT seq FROM meta WHERE id = 1), 0, 0) \
             ON CONFLICT(id) DO NOTHING RETURNING seq",
            [id],
            |r| r.get(0),
        )
        .unwrap();
    tx.commit().unwrap();
    u64::try_from(seq).unwrap()
}

#[tokio::test]
async fn direct_mode_and_worker_writes_never_share_a_seq() {
    let (server, fake) = start().await;
    let b = backend(&server);
    b.setup(init(&random_key().unwrap(), &random_key().unwrap()))
        .await
        .unwrap();

    fake.hold_meta_catch_up.store(true, Ordering::SeqCst);
    b.push(vec![change("a", 0, Some("env-a"), 1)])
        .await
        .unwrap();
    fake.hold_meta_catch_up.store(false, Ordering::SeqCst);
    assert_eq!(fake.scalar("SELECT seq FROM meta").unwrap(), "0");

    let page = b.pull(0, 100).await.unwrap();
    assert_eq!(page.items.len(), 1);
    let cursor = page.next_since;

    let seq = worker_insert(&fake, "b");
    assert!(seq > cursor, "worker seq {seq} reused cursor {cursor}");
    let page = b.pull(cursor, 100).await.unwrap();
    assert_eq!(
        page.items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
        ["b"]
    );
    let cursor = page.next_since;

    // The Worker used up a seq on a lost race, so `meta.seq` is ahead of every item.
    fake.db
        .lock()
        .unwrap()
        .execute("UPDATE meta SET seq = seq + 1 WHERE id = 1", [])
        .unwrap();
    let r = b
        .push(vec![change("c", 0, Some("env-c"), 2)])
        .await
        .unwrap();
    let PushResult::Ok { seq, .. } = r[0] else {
        panic!("expected ok, got {r:?}")
    };
    assert_eq!(
        seq,
        cursor + 2,
        "a direct-mode write skips the seq the Worker used up"
    );
    assert_eq!(
        fake.scalar("SELECT COUNT(*) = COUNT(DISTINCT seq) FROM items")
            .unwrap(),
        "1"
    );
}

#[tokio::test]
async fn pull_orders_by_seq_and_paginates() {
    let (server, _fake) = start().await;
    let b = backend(&server);
    b.setup(init(&random_key().unwrap(), &random_key().unwrap()))
        .await
        .unwrap();
    for i in 0..5 {
        b.push(vec![change(&format!("i{i}"), 0, Some(&format!("e{i}")), i)])
            .await
            .unwrap();
    }
    b.push(vec![change("i1", 1, Some("e1b"), 99)])
        .await
        .unwrap();

    let page = b.pull(0, 4).await.unwrap();
    assert_eq!(
        page.items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
        ["i0", "i2", "i3", "i4"]
    );
    assert!(page.has_more);
    assert_eq!(page.next_since, page.items.last().unwrap().seq);
    let page2 = b.pull(page.next_since, 4).await.unwrap();
    assert_eq!(
        page2
            .items
            .iter()
            .map(|i| (i.id.as_str(), i.revision))
            .collect::<Vec<_>>(),
        [("i1", 2)]
    );
    assert!(!page2.has_more);
    let empty = b.pull(page2.next_since, 4).await.unwrap();
    assert!(empty.items.is_empty() && !empty.has_more);
    assert_eq!(empty.next_since, page2.next_since);

    b.push(vec![change("i0", 1, None, 100)]).await.unwrap();
    let page = b.pull(page2.next_since, 10).await.unwrap();
    assert!(page.items[0].deleted && page.items[0].envelope.is_none());
}

#[tokio::test]
async fn password_change_replaces_hashes_and_optionally_recovery() {
    let (server, fake) = start().await;
    let b = backend(&server);
    let (auth, recovery) = (random_key().unwrap(), random_key().unwrap());
    b.setup(init(&auth, &recovery)).await.unwrap();

    let new_auth = random_key().unwrap();
    let password = |auth_key: &Key32, recovery_vault_key: &str| MetaProof::Password {
        auth_key: auth_key.clone(),
        recovery_vault_key: recovery_vault_key.into(),
    };
    let first_recovery = init(&auth, &recovery).recovery_vault_key;
    let update = |proof: MetaProof, recovery: Option<RecoveryUpdate>| VaultMetaUpdate {
        proof,
        kdf_salt: "bmV3c2FsdG5ld3NhbHQ=".into(),
        kdf_params: KdfParams::for_tests().to_json(),
        auth_key: new_auth.clone(),
        protected_vault_key: "new-protected".into(),
        recovery,
    };
    b.update_vault_meta(update(password(&auth, &first_recovery), None))
        .await
        .unwrap();
    assert!(matches!(
        b.login(&auth, &login_info()).await,
        Err(Error::WrongPassword)
    ));
    b.login(&new_auth, &login_info()).await.unwrap();
    assert_eq!(
        fake.scalar("SELECT protected_vault_key FROM meta").unwrap(),
        "new-protected"
    );
    assert_eq!(
        fake.scalar("SELECT recovery_auth_hash FROM meta").unwrap(),
        auth_hash(&recovery),
        "recovery untouched"
    );

    let new_recovery = random_key().unwrap();
    b.update_vault_meta(update(
        password(&new_auth, &first_recovery),
        Some(RecoveryUpdate {
            recovery_vault_key: "new-recovery".into(),
            recovery_auth: new_recovery.clone(),
        }),
    ))
    .await
    .unwrap();
    assert!(matches!(
        b.recover(&recovery, &login_info()).await,
        Err(Error::WrongRecoveryCode)
    ));
    assert_eq!(
        b.recover(&new_recovery, &login_info())
            .await
            .unwrap()
            .recovery_vault_key,
        "new-recovery"
    );

    let before = fake.all_text();
    assert!(matches!(
        b.update_vault_meta(update(password(&auth, "new-recovery"), None))
            .await,
        Err(Error::Unauthorized)
    ));
    assert!(matches!(
        b.update_vault_meta(update(password(&new_auth, &first_recovery), None))
            .await,
        Err(Error::Unauthorized)
    ));
    assert!(matches!(
        b.update_vault_meta(update(MetaProof::Recovery(recovery), None))
            .await,
        Err(Error::WrongRecoveryCode)
    ));
    assert_eq!(fake.all_text(), before);
    fake.db
        .lock()
        .unwrap()
        .execute("DELETE FROM meta", [])
        .unwrap();
    assert!(matches!(
        b.update_vault_meta(update(password(&new_auth, "new-recovery"), None))
            .await,
        Err(Error::RemoteNotInitialized)
    ));
    let (empty, _fake) = start().await;
    assert!(matches!(
        backend(&empty)
            .update_vault_meta(update(password(&new_auth, "new-recovery"), None))
            .await,
        Err(Error::RemoteNotInitialized)
    ));
}

#[tokio::test]
async fn device_management_is_unsupported_in_direct_mode() {
    let (server, _fake) = start().await;
    let b = backend(&server);
    assert!(b.devices().await.unwrap().is_empty());
    assert!(matches!(
        b.revoke_device("x").await,
        Err(Error::Unsupported)
    ));
}

#[tokio::test]
async fn forgotten_credentials_stop_every_query_before_it_is_sent() {
    let (server, fake) = start().await;
    let b = backend(&server);
    b.setup(init(&[1; 32], &[2; 32])).await.unwrap();
    b.login(&[1; 32], &login_info()).await.unwrap();
    let sent = server.received_requests().await.unwrap().len();

    b.forget_credentials();
    assert!(matches!(b.pull(0, 10).await, Err(Error::Unauthorized)));
    assert!(matches!(
        b.push(vec![change("h1", 0, Some("{}"), 1)]).await,
        Err(Error::Unauthorized)
    ));
    assert!(matches!(
        b.login(&[1; 32], &login_info()).await,
        Err(Error::Unauthorized)
    ));
    assert_eq!(server.received_requests().await.unwrap().len(), sent);
    assert_eq!(
        fake.scalar("SELECT COUNT(*) FROM items").as_deref(),
        Some("0")
    );
}

#[tokio::test]
async fn token_and_permission_errors_are_mapped() {
    let (server, _fake) = start().await;
    // Wrong token → Cloudflare answers 401.
    let b = D1Backend::with_base_url(
        &format!("{}/client/v4", server.uri()),
        ACCOUNT,
        DATABASE,
        "wrong-token",
    )
    .unwrap();
    assert!(matches!(b.health().await, Err(Error::CloudflareToken)));

    // A valid token without D1 permission → 403 / code 10000.
    let denied = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(cf_error(403, 10000, "Authentication error"))
        .mount(&denied)
        .await;
    let b = D1Backend::with_base_url(
        &format!("{}/client/v4", denied.uri()),
        ACCOUNT,
        DATABASE,
        TOKEN,
    )
    .unwrap();
    assert!(matches!(b.health().await, Err(Error::D1Permission)));
    assert!(matches!(
        b.push(vec![change("a", 0, Some("e"), 1)]).await,
        Err(Error::D1Permission)
    ));

    // 10000 with a 400 status is still a permission problem.
    let odd = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(cf_error(400, 10000, "Authentication error"))
        .mount(&odd)
        .await;
    let b = D1Backend::with_base_url(
        &format!("{}/client/v4", odd.uri()),
        ACCOUNT,
        DATABASE,
        TOKEN,
    )
    .unwrap();
    assert!(matches!(b.health().await, Err(Error::D1Permission)));

    let limited = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(cf_error(429, 971, "rate limited").insert_header("retry-after", "30"))
        .mount(&limited)
        .await;
    let b = D1Backend::with_base_url(
        &format!("{}/client/v4", limited.uri()),
        ACCOUNT,
        DATABASE,
        TOKEN,
    )
    .unwrap();
    assert!(matches!(
        b.health().await,
        Err(Error::RateLimited {
            retry_after_secs: Some(30)
        })
    ));
    let broken = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(502).set_body_string("<html>bad gateway</html>"))
        .mount(&broken)
        .await;
    let b = D1Backend::with_base_url(
        &format!("{}/client/v4", broken.uri()),
        ACCOUNT,
        DATABASE,
        TOKEN,
    )
    .unwrap();
    assert!(matches!(b.health().await, Err(Error::Server(m)) if m == "http 502"));
}

/// A backend whose every `/query` call gets a 200 with `result`.
async fn answering(result: Value) -> (MockServer, D1Backend) {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "success": true, "errors": [], "messages": [], "result": result
        })))
        .mount(&server)
        .await;
    let b = backend(&server);
    (server, b)
}

#[tokio::test]
async fn push_fails_when_a_batch_answer_is_missing_statements() {
    // One write plus the catch-up are sent; only one result comes back.
    let (_server, b) = answering(json!([
        {"results": [], "success": true, "meta": {"changes": 0}}
    ]))
    .await;
    assert!(matches!(
        b.push(vec![change("a", 0, Some("e"), 1)]).await,
        Err(Error::Protocol(_))
    ));
}

#[tokio::test]
async fn push_fails_when_a_batch_statement_failed() {
    let (_server, b) = answering(json!([
        {"results": [], "success": false, "meta": {"changes": 0}},
        {"results": [], "success": true, "meta": {"changes": 0}}
    ]))
    .await;
    assert!(matches!(
        b.push(vec![change("a", 0, Some("e"), 1)]).await,
        Err(Error::Server(_))
    ));
}

#[tokio::test]
async fn offline_is_reported() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let b = D1Backend::with_base_url(
        &format!("http://127.0.0.1:{port}/client/v4"),
        ACCOUNT,
        DATABASE,
        TOKEN,
    )
    .unwrap();
    assert!(matches!(b.health().await, Err(Error::Offline)));
}

#[test]
fn constructor_validation() {
    assert!(D1Backend::new("../x", DATABASE, TOKEN).is_err());
    assert!(D1Backend::new(ACCOUNT, "a/b", TOKEN).is_err());
    assert!(D1Backend::new(ACCOUNT, DATABASE, "  ").is_err());
    assert!(D1Backend::with_base_url("http://example.com", ACCOUNT, DATABASE, TOKEN).is_err());
    assert!(D1Backend::new(ACCOUNT, DATABASE, TOKEN).is_ok());
}

#[tokio::test]
async fn verify_token_tries_user_then_account_endpoint() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/client/v4/user/tokens/verify"))
        .and(header("authorization", "Bearer user-token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "success": true, "errors": [], "messages": [],
            "result": { "id": "tok1", "status": "active", "expires_on": "2030-01-01T00:00:00Z" }
        })))
        .mount(&server)
        .await;
    // Account-owned token: the user endpoint rejects it, the account endpoint accepts it.
    Mock::given(method("GET"))
        .and(path("/client/v4/user/tokens/verify"))
        .and(header("authorization", "Bearer account-token"))
        .respond_with(cf_error(401, 1000, "Invalid API Token"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/client/v4/accounts/{ACCOUNT}/tokens/verify")))
        .and(header("authorization", "Bearer account-token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "success": true, "errors": [], "messages": [],
            "result": { "id": "tok2", "status": "disabled" }
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/client/v4/user/tokens/verify"))
        .respond_with(cf_error(401, 1000, "Invalid API Token"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/client/v4/accounts/{ACCOUNT}/tokens/verify")))
        .respond_with(cf_error(401, 1000, "Invalid API Token"))
        .mount(&server)
        .await;

    let base = format!("{}/client/v4", server.uri());
    let ok = verify_token_at(&base, ACCOUNT, "user-token").await.unwrap();
    assert_eq!((ok.id.as_str(), ok.is_active()), ("tok1", true));
    assert_eq!(ok.expires_on.as_deref(), Some("2030-01-01T00:00:00Z"));
    let acct = verify_token_at(&base, ACCOUNT, "account-token")
        .await
        .unwrap();
    assert_eq!((acct.id.as_str(), acct.is_active()), ("tok2", false));
    assert!(matches!(
        verify_token_at(&base, ACCOUNT, "garbage").await,
        Err(Error::CloudflareToken)
    ));
}

#[tokio::test]
async fn list_databases_parses_pages_and_reports_missing_permission() {
    let server = MockServer::start().await;
    let page = |range: std::ops::Range<usize>| {
        let dbs: Vec<Value> = range
            .map(|i| json!({"uuid": format!("uuid-{i}"), "name": format!("db-{i}"), "version": "production", "primary_location_hint": if i == 0 { json!("weur") } else { Value::Null }}))
            .collect();
        ResponseTemplate::new(200)
            .set_body_json(json!({"success": true, "errors": [], "messages": [], "result": dbs}))
    };
    let p = format!("/client/v4/accounts/{ACCOUNT}/d1/database");
    Mock::given(method("GET"))
        .and(path(p.clone()))
        .and(query_param("page", "1"))
        .respond_with(page(0..100))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(p.clone()))
        .and(query_param("page", "2"))
        .respond_with(page(100..103))
        .mount(&server)
        .await;
    let base = format!("{}/client/v4", server.uri());
    let dbs = list_databases_at(&base, ACCOUNT, TOKEN).await.unwrap();
    assert_eq!(dbs.len(), 103);
    assert_eq!(
        (
            dbs[0].id.as_str(),
            dbs[0].name.as_str(),
            dbs[0].region.as_deref()
        ),
        ("uuid-0", "db-0", Some("weur"))
    );
    assert_eq!(dbs[102].region, None);

    let denied = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(cf_error(403, 10000, "Authentication error"))
        .mount(&denied)
        .await;
    let err = list_databases_at(&format!("{}/client/v4", denied.uri()), ACCOUNT, TOKEN)
        .await
        .unwrap_err();
    assert!(matches!(err, Error::D1Permission), "{err:?}");
}

fn device(
    server: &MockServer,
    clock: &Arc<ManualClock>,
    created: bool,
) -> (SharedVault, D1Backend) {
    let vault = if created {
        unlocked_vault_on(clock, PW).0
    } else {
        vault_on(clock)
    };
    (share(vault), backend(server))
}

fn config() -> SyncConfig {
    SyncConfig::D1 {
        account_id: "acc".into(),
        database_id: "db".into(),
    }
}

fn info(name: &str) -> DeviceInfo {
    DeviceInfo {
        name: name.into(),
        platform: "test".into(),
    }
}

fn names(v: &SharedVault) -> Vec<String> {
    let g = v.lock().unwrap();
    let mut n: Vec<String> = g.hosts().into_iter().map(|(_, h)| h.name).collect();
    n.sort();
    n
}

#[tokio::test]
async fn two_devices_sync_through_d1_direct_mode() {
    let (server, fake) = start().await;
    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let (a, a_backend) = device(&server, &clock, true);
    let (b, b_backend) = device(&server, &clock, false);

    let host_id = a
        .lock()
        .unwrap()
        .put(
            None,
            Item::Host(Host {
                name: "d1-host".into(),
                ..Host::default()
            }),
        )
        .unwrap();
    enable_sync(&a, &a_backend, PW, None, info("a"))
        .await
        .unwrap();
    restore_from_cloud(&b, &b_backend, PW, info("b"), &config())
        .await
        .unwrap();
    engine::sync_round(&b, &b_backend, &SyncOptions::default())
        .await
        .unwrap();
    assert_eq!(names(&b), ["d1-host"]);

    let dump = fake.all_text();
    assert!(!dump.contains("d1-host") && !dump.contains(PW));

    clock.advance(1000);
    {
        let mut g = a.lock().unwrap();
        let mut item = g.get(&host_id).unwrap().clone();
        if let Item::Host(h) = &mut item {
            h.name = "edited-on-a".into();
        }
        g.put(Some(&host_id), item).unwrap();
    }
    clock.advance(1000);
    {
        let mut g = b.lock().unwrap();
        let mut item = g.get(&host_id).unwrap().clone();
        if let Item::Host(h) = &mut item {
            h.name = "edited-on-b".into();
        }
        g.put(Some(&host_id), item).unwrap();
    }
    for (vault, backend) in [(&a, &a_backend), (&b, &b_backend), (&a, &a_backend)] {
        engine::sync_round(vault, backend, &SyncOptions::default())
            .await
            .unwrap();
    }
    assert_eq!(names(&a), ["edited-on-b"]);
    assert_eq!(names(&b), ["edited-on-b"]);
    assert_eq!(b.lock().unwrap().unreviewed_conflict_count(), 1);

    change_password_remote(&a, &a_backend, PW, "new-d1-password")
        .await
        .unwrap();
    let (c, c_backend) = device(&server, &clock, false);
    assert!(matches!(
        restore_from_cloud(&c, &c_backend, PW, info("c"), &config()).await,
        Err(Error::WrongPassword)
    ));
    restore_from_cloud(&c, &c_backend, "new-d1-password", info("c"), &config())
        .await
        .unwrap();
    engine::sync_round(&c, &c_backend, &SyncOptions::default())
        .await
        .unwrap();
    assert_eq!(names(&c), ["edited-on-b"]);

    assert_eq!(
        fake.scalar("SELECT seq FROM meta"),
        fake.scalar("SELECT MAX(seq) FROM items")
    );
}

/// Two devices that sync one vault through the same database, and the vault's recovery code.
async fn two_devices(
    server: &MockServer,
) -> ((SharedVault, D1Backend), (SharedVault, D1Backend), String) {
    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let (vault, code) = unlocked_vault_on(&clock, PW);
    let (a, a_backend) = (share(vault), backend(server));
    let (b, b_backend) = device(server, &clock, false);
    enable_sync(&a, &a_backend, PW, None, info("a"))
        .await
        .unwrap();
    a.lock().unwrap().set_sync_config(Some(&config())).unwrap();
    restore_from_cloud(&b, &b_backend, PW, info("b"), &config())
        .await
        .unwrap();
    round(&b, &b_backend).await.unwrap();
    ((a, a_backend), (b, b_backend), code.to_string())
}

async fn round(vault: &SharedVault, backend: &D1Backend) -> Result<SyncReport> {
    engine::sync_round(vault, backend, &SyncOptions::default()).await
}

fn add_host(vault: &SharedVault, name: &str) {
    let host = Host {
        name: name.into(),
        ..Host::default()
    };
    vault.lock().unwrap().put(None, Item::Host(host)).unwrap();
}

fn opens_with(vault: &SharedVault, password: &str) -> bool {
    vault.lock().unwrap().verify_password(password).unwrap()
}

#[tokio::test]
async fn a_password_changed_elsewhere_signs_this_device_out_and_it_cannot_undo_the_change() {
    let (server, fake) = start().await;
    let ((a, a_backend), (b, b_backend), _) = two_devices(&server).await;
    change_password_remote(&a, &a_backend, PW, "new-password")
        .await
        .unwrap();
    round(&a, &a_backend).await.unwrap();

    add_host(&b, "added-meanwhile");
    let remote = fake.all_text();
    let local = b.lock().unwrap().local_meta().unwrap();
    assert!(matches!(
        round(&b, &b_backend).await,
        Err(Error::Unauthorized)
    ));
    assert!(matches!(
        change_password_remote(&b, &b_backend, PW, "stale-password").await,
        Err(Error::Unauthorized)
    ));
    assert!(matches!(
        rotate_recovery_remote(&b, &b_backend, PW).await,
        Err(Error::Unauthorized)
    ));
    assert_eq!(fake.all_text(), remote);
    assert_eq!(b.lock().unwrap().local_meta().unwrap(), local);
    assert!(opens_with(&b, PW));

    assert!(matches!(
        sign_in(&b, &b_backend, PW, info("b")).await,
        Err(Error::WrongPassword)
    ));
    sign_in(&b, &b_backend, "new-password", info("b"))
        .await
        .unwrap();
    assert!(opens_with(&b, "new-password"));
    round(&b, &b_backend).await.unwrap();
    round(&a, &a_backend).await.unwrap();
    assert_eq!(names(&a), ["added-meanwhile"]);
}

#[tokio::test]
async fn a_recovery_code_replaced_elsewhere_reaches_this_device_which_cannot_replace_it_first() {
    let (server, fake) = start().await;
    let ((a, a_backend), (b, b_backend), old_code) = two_devices(&server).await;
    let code = rotate_recovery_remote(&a, &a_backend, PW)
        .await
        .unwrap()
        .to_string();
    round(&a, &a_backend).await.unwrap();

    assert!(matches!(
        round(&b, &b_backend).await,
        Err(Error::Unauthorized)
    ));
    let remote = fake.all_text();
    assert!(matches!(
        rotate_recovery_remote(&b, &b_backend, PW).await,
        Err(Error::Unauthorized)
    ));
    assert!(matches!(
        change_password_remote(&b, &b_backend, PW, "new-password").await,
        Err(Error::Unauthorized)
    ));
    assert_eq!(fake.all_text(), remote);
    assert!(opens_with(&b, PW));

    sign_in(&b, &b_backend, PW, info("b")).await.unwrap();
    round(&b, &b_backend).await.unwrap();
    let mut b = b.lock().unwrap();
    assert!(matches!(
        b.recover(&old_code, "x"),
        Err(Error::WrongRecoveryCode)
    ));
    b.recover(&code, "x").unwrap();
}

#[tokio::test]
async fn recovering_signs_the_other_devices_out() {
    let (server, _fake) = start().await;
    let ((a, a_backend), (b, b_backend), _) = two_devices(&server).await;
    let code = rotate_recovery_remote(&a, &a_backend, PW)
        .await
        .unwrap()
        .to_string();
    b.lock().unwrap().lock();
    // B never saw the new code, and its own first round after it must not sign it out.
    recover_remote(&b, &b_backend, &code, "recovered", info("b"))
        .await
        .unwrap();
    round(&b, &b_backend).await.unwrap();

    assert!(matches!(
        round(&a, &a_backend).await,
        Err(Error::Unauthorized)
    ));
    sign_in(&a, &a_backend, "recovered", info("a"))
        .await
        .unwrap();
    round(&a, &a_backend).await.unwrap();
}

#[tokio::test]
async fn a_change_whose_response_was_lost_still_takes_effect_here() {
    let (server, fake) = start().await;
    let ((a, a_backend), _, _) = two_devices(&server).await;

    fake.lose_next_key_response.store(true, Ordering::SeqCst);
    let code = rotate_recovery_remote(&a, &a_backend, PW).await.unwrap();
    round(&a, &a_backend).await.unwrap();

    fake.lose_next_key_response.store(true, Ordering::SeqCst);
    change_password_remote(&a, &a_backend, PW, "second")
        .await
        .unwrap();
    assert!(opens_with(&a, "second"));
    round(&a, &a_backend).await.unwrap();

    fake.lose_next_key_response.store(true, Ordering::SeqCst);
    recover_remote(&a, &a_backend, &code.to_string(), "third", info("a"))
        .await
        .unwrap();
    assert!(opens_with(&a, "third"));
    round(&a, &a_backend).await.unwrap();
}

#[tokio::test]
async fn a_change_that_never_reached_the_remote_changes_nothing_here() {
    let (server, fake) = start().await;
    let ((a, a_backend), _, old_code) = two_devices(&server).await;
    fake.drop_next_key_request.store(true, Ordering::SeqCst);
    let changed = change_password_remote(&a, &a_backend, PW, "new-password").await;
    assert!(matches!(changed, Err(Error::Server(_))));
    fake.drop_next_key_request.store(true, Ordering::SeqCst);
    let rotated = rotate_recovery_remote(&a, &a_backend, PW).await;
    assert!(matches!(rotated, Err(Error::Server(_))));
    assert!(opens_with(&a, PW));
    round(&a, &a_backend).await.unwrap();
    a.lock().unwrap().recover(&old_code, "x").unwrap();
}

#[tokio::test]
async fn a_change_that_nobody_could_confirm_can_be_repeated() {
    let (server, fake) = start().await;
    let ((a, a_backend), _, _) = two_devices(&server).await;
    let lose_both = || {
        fake.lose_next_key_response.store(true, Ordering::SeqCst);
        fake.lose_read_back.store(true, Ordering::SeqCst);
    };

    lose_both();
    rotate_recovery_remote(&a, &a_backend, PW)
        .await
        .unwrap_err();
    // Nothing tells it from a code that another device made, so this one signs in first.
    assert!(matches!(
        rotate_recovery_remote(&a, &a_backend, PW).await,
        Err(Error::Unauthorized)
    ));
    sign_in(&a, &a_backend, PW, info("a")).await.unwrap();
    let code = rotate_recovery_remote(&a, &a_backend, PW).await.unwrap();
    round(&a, &a_backend).await.unwrap();

    lose_both();
    change_password_remote(&a, &a_backend, PW, "second")
        .await
        .unwrap_err();
    assert!(opens_with(&a, PW));
    assert!(matches!(
        change_password_remote(&a, &a_backend, PW, "third").await,
        Err(Error::Unauthorized)
    ));
    change_password_remote(&a, &a_backend, PW, "second")
        .await
        .unwrap();
    assert!(opens_with(&a, "second"));
    round(&a, &a_backend).await.unwrap();
    assert!(
        a.lock().unwrap().recovery_auth().is_ok(),
        "the recovery code did not change"
    );

    // Not repeated, as when the app quit before the answer came.
    lose_both();
    change_password_remote(&a, &a_backend, "second", "fourth")
        .await
        .unwrap_err();
    assert!(matches!(
        round(&a, &a_backend).await,
        Err(Error::Unauthorized)
    ));
    sign_in(&a, &a_backend, "fourth", info("a")).await.unwrap();
    round(&a, &a_backend).await.unwrap();
    a.lock().unwrap().recover(&code.to_string(), "x").unwrap();
}

#[tokio::test]
async fn a_change_ends_the_sessions_of_a_worker_on_the_same_database() {
    let (server, fake) = start().await;
    let ((a, a_backend), (b, b_backend), _) = two_devices(&server).await;
    let run = |sql: &str| fake.db.lock().unwrap().execute_batch(sql).unwrap();
    let signed_in_through_the_worker = || {
        run(
            "INSERT INTO sessions (token_hash, device_id, device_name, created_at, last_seen, \
             expires_at) VALUES ('hash', 'device', 'name', 1, 1, 1)",
        );
    };
    let sessions = || fake.scalar("SELECT COUNT(*) FROM sessions").unwrap();

    let (_, table) = WORKER_MIGRATION
        .split_once("CREATE TABLE sessions")
        .unwrap();
    let (columns, _) = table.split_once(");").unwrap();
    run(&format!("CREATE TABLE sessions{columns});"));
    signed_in_through_the_worker();
    change_password_remote(&a, &a_backend, PW, "new-password")
        .await
        .unwrap();
    assert_eq!(sessions(), "0");

    signed_in_through_the_worker();
    change_password_remote(&b, &b_backend, PW, "stale-password")
        .await
        .unwrap_err();
    assert_eq!(sessions(), "1", "a refused change signs nobody out");

    sign_in(&b, &b_backend, "new-password", info("b"))
        .await
        .unwrap();
    rotate_recovery_remote(&a, &a_backend, "new-password")
        .await
        .unwrap();
    assert_eq!(sessions(), "0");

    signed_in_through_the_worker();
    rotate_recovery_remote(&b, &b_backend, "new-password")
        .await
        .unwrap_err();
    assert_eq!(sessions(), "1", "nor does a refused recovery code");
}

#[tokio::test]
async fn a_change_leaves_the_sessions_of_another_app_alone() {
    let (server, fake) = start().await;
    let ((a, a_backend), _, _) = two_devices(&server).await;
    fake.db
        .lock()
        .unwrap()
        .execute_batch(
            "CREATE TABLE sessions (id TEXT, sessionToken TEXT, userId TEXT, expires DATETIME);
             INSERT INTO sessions (id) VALUES ('someone');",
        )
        .unwrap();

    change_password_remote(&a, &a_backend, PW, "new-password")
        .await
        .unwrap();

    let left = fake.scalar("SELECT COUNT(*) FROM sessions").unwrap();
    assert_eq!(left, "1");
}

#[tokio::test]
async fn a_round_during_this_devices_own_change_does_not_sign_it_out() {
    let (server, fake) = start().await;
    let ((a, a_backend), _, _) = two_devices(&server).await;
    fake.delay_key_responses.store(true, Ordering::SeqCst);
    let key_updates = || {
        let statements = fake.statements.lock().unwrap();
        statements
            .iter()
            .filter(|sql| sql.starts_with(KEY_UPDATE))
            .count()
    };
    let during = async |updates: usize| {
        while key_updates() < updates {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        round(&a, &a_backend).await
    };

    let (changed, synced) = tokio::join!(
        change_password_remote(&a, &a_backend, PW, "new-password"),
        during(1)
    );
    changed.unwrap();
    synced.unwrap();
    let (rotated, synced) = tokio::join!(
        rotate_recovery_remote(&a, &a_backend, "new-password"),
        during(2)
    );
    let code = rotated.unwrap().to_string();
    synced.unwrap();
    let (recovered, synced) = tokio::join!(
        recover_remote(&a, &a_backend, &code, "recovered", info("a")),
        during(3)
    );
    recovered.unwrap();
    synced.unwrap();
}

#[tokio::test]
async fn a_quiet_round_reads_the_metadata_and_pulls_once() {
    let (server, fake) = start().await;
    let ((a, a_backend), _, _) = two_devices(&server).await;
    round(&a, &a_backend).await.unwrap();
    fake.requests.store(0, Ordering::SeqCst);
    round(&a, &a_backend).await.unwrap();
    assert_eq!(fake.requests.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn direct_mode_push_conflict_triggers_the_engine_retry_path() {
    let (server, _fake) = start().await;
    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let (a, a_backend) = device(&server, &clock, true);
    let (b, b_backend) = device(&server, &clock, false);
    let id = a
        .lock()
        .unwrap()
        .put(
            None,
            Item::Host(Host {
                name: "shared".into(),
                ..Host::default()
            }),
        )
        .unwrap();
    enable_sync(&a, &a_backend, PW, None, info("a"))
        .await
        .unwrap();
    restore_from_cloud(&b, &b_backend, PW, info("b"), &config())
        .await
        .unwrap();
    engine::sync_round(&b, &b_backend, &SyncOptions::default())
        .await
        .unwrap();

    clock.advance(1000);
    let edit = |vault: &SharedVault, name: &str| {
        let mut g = vault.lock().unwrap();
        let mut item = g.get(&id).unwrap().clone();
        if let Item::Host(h) = &mut item {
            h.name = name.into();
        }
        g.put(Some(&id), item).unwrap();
    };
    edit(&b, "b-first");
    engine::sync_round(&b, &b_backend, &SyncOptions::default())
        .await
        .unwrap();
    clock.advance(1000);
    edit(&a, "a-later");
    let report = engine::sync_round(&a, &a_backend, &SyncOptions::default())
        .await
        .unwrap();
    assert_eq!(
        (
            report.conflicts_resolved,
            report.pushed,
            report.pending_after
        ),
        (1, 1, 0)
    );
    engine::sync_round(&b, &b_backend, &SyncOptions::default())
        .await
        .unwrap();
    assert_eq!(names(&a), ["a-later"]);
    assert_eq!(names(&b), ["a-later"]);
}

#[test]
fn schema_matches_worker_migration_meta_and_items() {
    fn normalize_ddl(sql: &str) -> String {
        let no_comments: String = sql
            .lines()
            .map(|line| line.split("--").next().unwrap_or(""))
            .collect::<Vec<_>>()
            .join(" ");
        let collapsed = no_comments.split_whitespace().collect::<Vec<_>>().join(" ");
        collapsed
            .replace("CREATE TABLE IF NOT EXISTS ", "CREATE TABLE ")
            .replace("CREATE INDEX IF NOT EXISTS ", "CREATE INDEX ")
            .replace(" )", ")")
            .replace("( ", "(")
    }

    fn schema_objects(conn: &rusqlite::Connection) -> Vec<(String, String, String)> {
        let mut stmt = conn
            .prepare(
                "SELECT type, name, sql FROM sqlite_master
                 WHERE name IN ('meta', 'items', 'idx_items_seq')
                 ORDER BY name",
            )
            .unwrap();
        stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                normalize_ddl(&row.get::<_, String>(2)?),
            ))
        })
        .unwrap()
        .map(std::result::Result::unwrap)
        .collect()
    }

    let worker_db = rusqlite::Connection::open_in_memory().unwrap();
    worker_db.execute_batch(WORKER_MIGRATION).unwrap();

    let d1_db = rusqlite::Connection::open_in_memory().unwrap();
    for stmt in super::d1::SCHEMA {
        d1_db.execute_batch(stmt).unwrap();
    }

    let d1_objects = schema_objects(&d1_db);
    assert_eq!(d1_objects.len(), 3);
    assert_eq!(d1_objects, schema_objects(&worker_db));
}

#[tokio::test]
async fn push_batches_writes_conflicts_and_duplicates_within_chunk_limits() {
    let (server, fake) = start().await;
    let b = backend(&server);
    b.setup(init(&random_key().unwrap(), &random_key().unwrap()))
        .await
        .unwrap();
    b.push(vec![
        change("existing-ok", 0, Some("v1"), 1),
        change("existing-conflict", 0, Some("v1"), 2),
    ])
    .await
    .unwrap();

    fake.requests.store(0, Ordering::SeqCst);
    let big = "x".repeat(70 * 1024);
    let mut batch = Vec::with_capacity(MAX_PUSH_BATCH_ITEMS + 20);
    batch.push(change("existing-conflict", 0, Some("stale"), 10));
    batch.push(change("too-big", 0, Some(&big), 11));
    batch.push(change("missing", 5, Some("v1"), 12));
    batch.push(change("existing-ok", 1, Some("v2"), 13));
    for i in 0..60 {
        batch.push(change(
            &format!("new-{i:02}"),
            0,
            Some(&format!("env-{i}")),
            20 + i as i64,
        ));
    }
    let expected_ids: Vec<String> = batch.iter().map(|c| c.id.clone()).collect();

    let results = b.push(batch).await.unwrap();
    // 63 sendable items -> 2 write batches (50 + 13) + 1 conflict lookup = 3 requests.
    assert_eq!(fake.requests.load(Ordering::SeqCst), 3);

    let got_ids: Vec<&str> = results.iter().map(PushResult::id).collect();
    assert_eq!(got_ids, expected_ids);
    assert!(matches!(
        &results[0],
        PushResult::Conflict { id, server } if id == "existing-conflict" && server.revision == 1
    ));
    assert_eq!(
        results[1],
        PushResult::Error {
            id: "too-big".into(),
            error: "too_large".into(),
        }
    );
    assert_eq!(
        results[2],
        PushResult::Error {
            id: "missing".into(),
            error: "not_found".into(),
        }
    );
    assert!(matches!(
        &results[3],
        PushResult::Ok { id, revision: 2, .. } if id == "existing-ok"
    ));
    for (i, res) in results[4..].iter().enumerate() {
        assert!(matches!(
            res,
            PushResult::Ok { id, revision: 1, .. } if id == &format!("new-{i:02}")
        ));
    }
    assert_eq!(
        fake.scalar("SELECT COUNT(*) = COUNT(DISTINCT seq) FROM items")
            .unwrap(),
        "1"
    );
    assert_eq!(
        fake.scalar("SELECT seq FROM meta"),
        fake.scalar("SELECT MAX(seq) FROM items")
    );

    // Repeated ids split into separate sub-batches so a miss on an earlier change is resolved
    // before a later change to the same id runs.
    fake.requests.store(0, Ordering::SeqCst);
    let dup_results = b
        .push(vec![
            change("dup", 0, Some("v1"), 100),
            change("dup", 1, Some("v2"), 101),
        ])
        .await
        .unwrap();
    assert_eq!(fake.requests.load(Ordering::SeqCst), 2);
    assert!(matches!(
        &dup_results[0],
        PushResult::Ok { id, revision: 1, .. } if id == "dup"
    ));
    assert!(matches!(
        &dup_results[1],
        PushResult::Ok { id, revision: 2, .. } if id == "dup"
    ));
    assert_eq!(
        fake.scalar("SELECT envelope FROM items WHERE id='dup'")
            .as_deref(),
        Some("v2")
    );

    // Large envelopes split by byte budget (`MAX_PUSH_BATCH_BYTES`) even under the item limit.
    fake.requests.store(0, Ordering::SeqCst);
    let med = "m".repeat(50 * 1024);
    let expected_batches = (15 * med.len()).div_ceil(MAX_PUSH_BATCH_BYTES);
    let large_batch: Vec<Change> = (0..15)
        .map(|i| change(&format!("med-{i:02}"), 0, Some(&med), 200 + i as i64))
        .collect();
    let res = b.push(large_batch).await.unwrap();
    assert_eq!(res.len(), 15);
    assert!(res.iter().all(|r| matches!(r, PushResult::Ok { .. })));
    assert_eq!(fake.requests.load(Ordering::SeqCst), expected_batches);
}

#[tokio::test]
async fn d1_round_keeps_committed_chunks_when_a_later_chunk_is_rate_limited() {
    let (server, fake) = start().await;
    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let (a, a_backend) = device(&server, &clock, true);
    enable_sync(&a, &a_backend, PW, None, info("a"))
        .await
        .unwrap();

    // Add more than one D1 batch of hosts so `push_all` sends two chunks.
    {
        let mut g = a.lock().unwrap();
        for i in 0..(MAX_PUSH_BATCH_ITEMS + 5) {
            g.put(
                None,
                Item::Host(Host {
                    name: format!("h-{i:03}"),
                    ..Host::default()
                }),
            )
            .unwrap();
        }
    }
    // Request 1 reads the metadata, 2 pulls, 3 pushes the first chunk and 4 the second.
    fake.requests.store(0, Ordering::SeqCst);
    fake.fail_request_at.store(4, Ordering::SeqCst);

    let mut report = SyncReport::default();
    let err = SyncEngine::new(a.clone(), Arc::new(backend(&server)))
        .sync_into(&mut report)
        .await
        .unwrap_err();
    assert!(matches!(err, Error::RateLimited { .. }), "got {err:?}");
    assert_eq!(report.pushed, MAX_PUSH_BATCH_ITEMS as u32);
    assert_eq!(a.lock().unwrap().pending_count(), 5);
    assert_eq!(
        fake.scalar("SELECT seq FROM meta"),
        fake.scalar("SELECT MAX(seq) FROM items")
    );

    // Retry finishes the remaining 5 items cleanly with zero conflicts.
    fake.fail_request_at.store(0, Ordering::SeqCst);
    let report2 = engine::sync_round(&a, &a_backend, &SyncOptions::default())
        .await
        .unwrap();
    assert_eq!(
        (
            report2.pushed,
            report2.conflicts_resolved,
            report2.pending_after
        ),
        (5, 0, 0)
    );
}

#[tokio::test]
async fn push_resolves_miss_before_later_change_to_same_id() {
    let (server, _fake) = start().await;
    let b = backend(&server);
    b.setup(init(&random_key().unwrap(), &random_key().unwrap()))
        .await
        .unwrap();

    // `missing` does not exist yet: the first update at revision 1 must report `not_found`
    // rather than conflicting with the insert at revision 0 that follows in the same push.
    let res = b
        .push(vec![
            change("missing", 1, Some("env-update"), 10),
            change("missing", 0, Some("env-insert"), 11),
        ])
        .await
        .unwrap();
    assert_eq!(
        res,
        vec![
            PushResult::Error {
                id: "missing".into(),
                error: "not_found".into(),
            },
            PushResult::Ok {
                id: "missing".into(),
                revision: 1,
                seq: 1,
            },
        ]
    );
}
