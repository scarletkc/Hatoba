use std::collections::BTreeMap;
use std::sync::{Arc, MutexGuard};

use zeroize::Zeroizing;

use super::fake::{FakeBackend, FakeServer, SETUP_TOKEN};
use super::*;
use crate::crypto::{Aad, KdfParams, random_key, seal};
use crate::error::Error;
use crate::model::{
    AiConversation, AiEffort, AiMemory, AiMessage, AiProvider, Group, Host, HostAuth, Item,
    McpServer, PortForward, RightClick, SETTINGS_ID, new_id,
};
use crate::platform::DeviceInfo;
use crate::recovery::RecoveryCode;
use crate::sync::engine::{SyncOptions, sync_round, sync_round_into};
use crate::test_support::{T0, host_item as host, key_item as key, unlocked_vault_on, vault_on};
use crate::vault::{ManualClock, Vault};

mod sequences;

const PW: &str = "sync-test-password";

struct Dev {
    vault: SharedVault,
    backend: FakeBackend,
    clock: Arc<ManualClock>,
    name: &'static str,
}

impl Dev {
    fn v(&self) -> MutexGuard<'_, Vault> {
        self.vault.lock().unwrap()
    }

    fn info(&self) -> DeviceInfo {
        DeviceInfo {
            name: self.name.to_owned(),
            platform: "test-os".to_owned(),
        }
    }

    async fn sync(&self) -> SyncReport {
        sync_round(&self.vault, &self.backend, &SyncOptions::default())
            .await
            .unwrap()
    }

    async fn try_sync(&self) -> Result<SyncReport> {
        sync_round(&self.vault, &self.backend, &SyncOptions::default()).await
    }

    fn put(&self, item: Item) -> String {
        self.v().put(None, item).unwrap()
    }

    fn edit(&self, id: &str, f: impl FnOnce(&mut Item)) {
        let mut v = self.v();
        let mut item = v.get(id).expect("item exists").clone();
        f(&mut item);
        v.put(Some(id), item).unwrap();
    }

    fn rename(&self, id: &str, name: &str) {
        self.edit(id, |item| match item {
            Item::Host(h) => h.name = name.into(),
            Item::Key(k) => k.name = name.into(),
            other => panic!("cannot rename {}", other.kind_str()),
        });
    }

    fn name_of(&self, id: &str) -> Option<String> {
        self.v().get(id).map(Item::display_name)
    }

    fn names(&self) -> Vec<String> {
        let v = self.v();
        let mut names: Vec<String> = v
            .items()
            .filter(|(id, _)| *id != SETTINGS_ID)
            .map(|(_, i)| i.display_name())
            .collect();
        names.sort();
        names
    }

    fn snapshot(&self) -> BTreeMap<String, Item> {
        self.v()
            .items()
            .map(|(id, item)| (id.to_owned(), item.clone()))
            .collect()
    }

    fn pending(&self) -> u64 {
        self.v().pending_count()
    }

    fn find(&self, name: &str) -> Option<String> {
        self.v()
            .items()
            .find(|(_, i)| i.display_name() == name)
            .map(|(id, _)| id.to_owned())
    }
}

fn device(
    server: &Arc<FakeServer>,
    clock: &Arc<ManualClock>,
    name: &'static str,
    created: bool,
) -> Dev {
    let vault = if created {
        unlocked_vault_on(clock, PW).0
    } else {
        vault_on(clock)
    };
    Dev {
        vault: share(vault),
        backend: FakeBackend::new(server),
        clock: clock.clone(),
        name,
    }
}

fn world() -> (Arc<FakeServer>, Arc<ManualClock>, Dev, Dev) {
    let server = FakeServer::new();
    let clock = Arc::new(ManualClock::new(T0));
    let a = device(&server, &clock, "device-a", true);
    let b = device(&server, &clock, "device-b", false);
    (server, clock, a, b)
}

async fn enable(dev: &Dev) -> Session {
    enable_sync(&dev.vault, &dev.backend, PW, Some(SETUP_TOKEN), dev.info())
        .await
        .unwrap()
}

fn config() -> SyncConfig {
    SyncConfig::Worker {
        url: "https://sync.example.workers.dev".into(),
        deployment: None,
    }
}

async fn restore(dev: &Dev) -> Session {
    let session = restore_from_cloud(&dev.vault, &dev.backend, PW, dev.info(), &config())
        .await
        .unwrap();
    dev.sync().await;
    session
}

async fn two_devices() -> (Arc<FakeServer>, Arc<ManualClock>, Dev, Dev) {
    let (server, clock, a, b) = world();
    a.put(host("seed-host"));
    enable(&a).await;
    restore(&b).await;
    assert_eq!(a.snapshot(), b.snapshot());
    (server, clock, a, b)
}

async fn converge(a: &Dev, b: &Dev) {
    a.sync().await;
    b.sync().await;
    a.sync().await;
    b.sync().await;
    assert_eq!(a.snapshot(), b.snapshot(), "devices must converge");
    assert_eq!(a.pending() + b.pending(), 0);
}

#[tokio::test]
async fn enable_on_a_then_restore_on_b() {
    let (server, _clock, a, b) = world();
    let host_id = a.put(Item::Host(Host {
        name: "prod-api".into(),
        auth: HostAuth::password("s3cret"),
        ..Host::default()
    }));
    let key_id = a.put(key("deploy", "PRIVATE-KEY-BODY"));
    assert_eq!(a.pending(), 3, "settings + host + key");

    let session = enable(&a).await;
    assert!(!session.token.is_empty());
    assert_eq!(a.pending(), 0);
    assert_eq!(server.item_count(), 3);
    assert_eq!(
        a.v().sync_cursor().unwrap(),
        0,
        "own pushes never advance the pull cursor"
    );

    let dump = server.dump();
    for secret in [
        "prod-api",
        "s3cret",
        "PRIVATE-KEY-BODY",
        "deploy",
        "\"type\"",
        PW,
    ] {
        assert!(!dump.contains(secret), "server state leaked {secret:?}");
    }

    let b_session = restore(&b).await;
    assert!(!b_session.token.is_empty());
    assert!(b.v().is_unlocked());
    assert_ne!(a.v().device_id().unwrap(), b.v().device_id().unwrap());
    assert_eq!(b.name_of(&host_id).as_deref(), Some("prod-api"));
    let Item::Host(h) = b.v().get(&host_id).unwrap().clone() else {
        panic!()
    };
    assert_eq!(h.auth, HostAuth::password("s3cret"));
    assert!(b.v().get(&key_id).is_some());
    assert_eq!(b.pending(), 0);
    assert_eq!(a.snapshot(), b.snapshot());
    assert_eq!(b.v().sync_cursor().unwrap(), server.current_seq());

    b.v().lock();
    b.v().unlock(PW).unwrap();
    assert_eq!(a.snapshot(), b.snapshot());
}

#[tokio::test]
async fn enable_sync_requires_unlocked_vault_and_an_empty_remote() {
    let (server, clock, a, _b) = world();
    a.v().lock();
    let err = enable_sync(&a.vault, &a.backend, PW, Some(SETUP_TOKEN), a.info())
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Locked));
    assert_eq!(
        server.session_count(),
        0,
        "nothing may reach the server while locked"
    );
    a.v().unlock(PW).unwrap();

    let err = enable_sync(&a.vault, &a.backend, "nope", Some(SETUP_TOKEN), a.info())
        .await
        .unwrap_err();
    assert!(matches!(err, Error::WrongPassword));
    assert!(!a.backend.health().await.unwrap().initialized);

    let err = enable_sync(&a.vault, &a.backend, PW, Some("wrong-token"), a.info())
        .await
        .unwrap_err();
    assert!(matches!(err, Error::InvalidSetupToken));
    let err = enable_sync(&a.vault, &a.backend, PW, None, a.info())
        .await
        .unwrap_err();
    assert!(matches!(err, Error::InvalidSetupToken));

    enable(&a).await;

    let other = device(&server, &clock, "other", true);
    let err = enable_sync(
        &other.vault,
        &other.backend,
        PW,
        Some(SETUP_TOKEN),
        other.info(),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, Error::RemoteInitialized));
}

async fn enable_after_interruption(interrupt: impl FnOnce(&Arc<FakeServer>, &Dev)) {
    let (server, _clock, a, b) = world();
    a.put(host("web-1"));
    a.put(key("deploy", "PRIVATE-KEY-BODY"));
    interrupt(&server, &a);
    let err = enable_sync(&a.vault, &a.backend, PW, Some(SETUP_TOKEN), a.info())
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Offline), "got {err:?}");
    server.set_offline(false);
    assert!(a.backend.health().await.unwrap().initialized);

    enable(&a).await;
    assert_eq!(a.pending(), 0);
    assert_eq!(server.item_count(), 3, "settings + host + key");
    restore(&b).await;
    assert_eq!(a.snapshot(), b.snapshot());
}

#[tokio::test]
async fn enable_sync_resumes_after_a_lost_setup_response() {
    enable_after_interruption(|server, _| server.fail_next("setup")).await;
}

#[tokio::test]
async fn enable_sync_resumes_after_a_failed_login() {
    enable_after_interruption(|server, _| server.fail_next("login")).await;
}

#[tokio::test]
async fn enable_sync_resumes_after_a_failed_first_pull() {
    enable_after_interruption(|server, _| server.fail_next("pull")).await;
}

#[tokio::test]
async fn enable_sync_resumes_after_a_failed_push() {
    enable_after_interruption(|server, a| {
        let offline = Arc::clone(server);
        a.backend.on_next_pull(move || offline.set_offline(true));
    })
    .await;
}

#[tokio::test]
async fn enable_sync_resumes_after_a_lost_push_response() {
    let (server, _clock, a, b) = world();
    a.put(host("web-1"));
    server.lose_next_push_response();
    let err = enable_sync(&a.vault, &a.backend, PW, Some(SETUP_TOKEN), a.info())
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Offline), "got {err:?}");
    assert_eq!(server.item_count(), 2, "the server applied the push");

    enable(&a).await;
    assert_eq!(a.pending(), 0);
    assert_eq!(server.item_count(), 2);
    assert!(
        a.v().conflicts(false).unwrap().is_empty(),
        "identical content converges silently"
    );
    restore(&b).await;
    assert_eq!(a.snapshot(), b.snapshot());
}

#[tokio::test]
async fn enable_sync_still_rejects_another_vault_with_the_same_password() {
    let (server, clock, a, _b) = world();
    enable(&a).await;
    let other = device(&server, &clock, "other", true);
    other.put(host("other-host"));
    let err = enable_sync(
        &other.vault,
        &other.backend,
        PW,
        Some(SETUP_TOKEN),
        other.info(),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, Error::RemoteInitialized));
    assert_eq!(server.session_count(), 1, "the other vault never logged in");
    assert_eq!(server.item_count(), 1, "only A's settings item");
}

#[tokio::test]
async fn restore_errors() {
    let (server, clock, a, b) = world();
    let err = restore_from_cloud(&b.vault, &b.backend, PW, b.info(), &config())
        .await
        .unwrap_err();
    assert!(matches!(err, Error::RemoteNotInitialized));
    enable(&a).await;

    let err = restore_from_cloud(&b.vault, &b.backend, "wrong password", b.info(), &config())
        .await
        .unwrap_err();
    assert!(matches!(err, Error::WrongPassword));
    assert!(
        !b.v().status().initialized,
        "a failed restore must leave no local vault"
    );
    server.fail_next("pull");
    let err = restore_from_cloud(&b.vault, &b.backend, PW, b.info(), &config())
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Offline));
    assert!(!b.v().status().initialized);
    assert_eq!(server.session_count(), 2, "A's and the failed attempt's");

    restore(&b).await;
    assert_eq!(
        server.session_count(),
        2,
        "the retry signs in as the same device, replacing the session the failed attempt left"
    );
    let err = restore_from_cloud(&b.vault, &b.backend, PW, b.info(), &config())
        .await
        .unwrap_err();
    assert!(matches!(err, Error::VaultAlreadyInitialized));
    let _ = (server, clock);
}

const LOCAL_PW: &str = "this device's own password";

fn own_vault_device(server: &Arc<FakeServer>, clock: &Arc<ManualClock>) -> Dev {
    let (vault, _) = unlocked_vault_on(clock, LOCAL_PW);
    Dev {
        vault: share(vault),
        backend: FakeBackend::new(server),
        clock: clock.clone(),
        name: "device-c",
    }
}

async fn join(dev: &Dev) -> Joined {
    let joined = join_remote_vault(&dev.vault, &dev.backend, PW, dev.info(), &config(), |_| {
        Ok(())
    })
    .await
    .unwrap();
    dev.sync().await;
    joined
}

#[tokio::test]
async fn join_merges_another_vault_into_the_cloud() {
    let (server, clock, a, _b) = world();
    a.put(host("cloud-host"));
    a.edit(SETTINGS_ID, |item| {
        if let Item::Settings(s) = item {
            s.terminal.font_size = 42;
        }
    });
    enable(&a).await;

    let c = own_vault_device(&server, &clock);
    let local_host = c.put(host("local-host"));
    let local_key = c.put(key("local-key", "LOCAL-KEY-BODY"));
    let gone = c.put(host("deleted-host"));
    c.v().delete(&gone).unwrap();
    c.v().set_recent_targets("[\"root@local\"]").unwrap();
    c.v().set_ai_allowances("[\"allowed\"]").unwrap();
    c.v().set_pin("2468", true).unwrap();
    let chat = c.put(conversation("local-chat"));
    let response = c
        .v()
        .ai_append_entry(&chat, r#"{"role":"assistant"}"#)
        .unwrap();
    let snapshot = crate::vault_snapshots::SnapshotKey {
        conversation_id: &chat,
        response_id: &response,
        tool_call_id: "call-1",
    };
    c.v()
        .ai_put_file_snapshot(&snapshot, "SNAPSHOT-META", "SNAPSHOT-CONTENT")
        .unwrap();
    c.edit(SETTINGS_ID, |item| {
        if let Item::Settings(s) = item {
            s.terminal.font_size = 7;
        }
    });
    let device_id = c.v().device_id().unwrap();

    let joined = join_remote_vault(&c.vault, &c.backend, PW, c.info(), &config(), |_| Ok(()))
        .await
        .unwrap();
    assert_eq!(c.v().settings().terminal.font_size, 42);
    assert_eq!(c.pending(), 4, "local host, key, chat and message");
    c.sync().await;
    assert!(joined.rekeyed);
    // The PIN wrapped the old vault key, so the join turned it off.
    assert_eq!(c.v().pin_status(), crate::PinStatus::default());
    assert!(!joined.session.token.is_empty());
    assert_eq!(
        c.v().device_id().unwrap(),
        device_id,
        "the device keeps its id"
    );
    assert_eq!(c.v().sync_config().unwrap(), Some(config()));
    assert_eq!(c.pending(), 0);
    assert_eq!(
        c.names(),
        [
            "cloud-host",
            "local-chat",
            "local-host",
            "local-key",
            "message"
        ]
    );
    assert_eq!(
        c.v().settings().terminal.font_size,
        42,
        "the cloud's settings win"
    );
    let stored = c.v().ai_file_snapshot(&snapshot).unwrap().unwrap();
    assert_eq!(stored.meta.as_str(), "SNAPSHOT-META");
    assert_eq!(
        stored.content.as_deref().map(String::as_str),
        Some("SNAPSHOT-CONTENT")
    );
    assert_eq!(
        c.v().recent_targets().unwrap().as_deref(),
        Some("[\"root@local\"]")
    );
    assert_eq!(
        c.v().ai_allowances().unwrap().as_deref(),
        Some("[\"allowed\"]")
    );
    assert!(c.v().conflicts(false).unwrap().is_empty());
    assert!(
        c.v().item_row(&gone).unwrap().is_none(),
        "tombstone dropped"
    );
    assert_eq!(
        server.item_count(),
        6,
        "settings, cloud host, local host, key, chat and message"
    );

    a.sync().await;
    assert_eq!(
        a.v().settings().terminal.font_size,
        42,
        "the cloud kept its settings"
    );
    assert_eq!(a.snapshot(), c.snapshot());
    assert_eq!(a.name_of(&local_host).as_deref(), Some("local-host"));
    assert_eq!(a.name_of(&local_key).as_deref(), Some("local-key"));

    c.v().lock();
    assert!(matches!(c.v().unlock(LOCAL_PW), Err(Error::WrongPassword)));
    c.v().unlock(PW).unwrap();
    assert_eq!(
        c.names(),
        [
            "cloud-host",
            "local-chat",
            "local-host",
            "local-key",
            "message"
        ]
    );
}

#[tokio::test]
async fn settings_edited_after_joining_sync_as_usual() {
    let (server, clock, a, _b) = world();
    a.put(host("cloud-host-1"));
    a.put(host("cloud-host-2"));
    enable(&a).await;
    a.edit(SETTINGS_ID, |item| {
        if let Item::Settings(s) = item {
            s.terminal.font_size = 42;
        }
    });
    a.sync().await;
    server.set_pull_page_cap(1);
    let cloud_scrollback = a.v().settings().terminal.scrollback;

    let c = own_vault_device(&server, &clock);
    c.edit(SETTINGS_ID, |item| {
        if let Item::Settings(s) = item {
            s.terminal.scrollback = cloud_scrollback + 1;
        }
    });
    join_remote_vault(&c.vault, &c.backend, PW, c.info(), &config(), |_| Ok(()))
        .await
        .unwrap();
    assert_eq!(c.v().settings().terminal.font_size, 42);
    server.set_offline(true);
    assert!(matches!(c.try_sync().await, Err(Error::Offline)));
    server.set_offline(false);
    c.clock.advance(60_000);
    c.edit(SETTINGS_ID, |item| {
        if let Item::Settings(s) = item {
            s.terminal.font_size = 9;
        }
    });
    c.sync().await;
    a.sync().await;
    let settings = a.v().settings();
    assert_eq!(settings.terminal.font_size, 9);
    assert_eq!(settings.terminal.scrollback, cloud_scrollback);
    assert_eq!(a.snapshot(), c.snapshot());
}

#[tokio::test]
async fn join_uploads_the_local_settings_when_the_cloud_has_none() {
    let (server, clock, a, b) = world();
    server.fail_next("login");
    assert!(
        enable_sync(&a.vault, &a.backend, PW, Some(SETUP_TOKEN), a.info())
            .await
            .is_err()
    );
    server.set_offline(false);
    assert_eq!(server.item_count(), 0);

    let c = own_vault_device(&server, &clock);
    c.edit(SETTINGS_ID, |item| {
        if let Item::Settings(s) = item {
            s.terminal.font_size = 7;
        }
    });
    let joined = join(&c).await;
    assert!(joined.rekeyed);
    assert_eq!(c.pending(), 0);
    assert!(server.item(SETTINGS_ID).is_some(), "the settings went up");

    restore(&b).await;
    assert_eq!(b.v().settings().terminal.font_size, 7);
}

#[tokio::test]
async fn join_replaces_a_damaged_cloud_settings_item_with_the_local_one() {
    let (server, clock, a, _b) = world();
    enable(&a).await;
    let damaged = seal(
        &random_key().unwrap(),
        &Aad::item(SETTINGS_ID),
        br#"{"type":"settings"}"#,
    )
    .unwrap()
    .to_json();
    server.inject_item(SETTINGS_ID, Some(&damaged), false, T0);

    let c = own_vault_device(&server, &clock);
    c.edit(SETTINGS_ID, |item| {
        if let Item::Settings(s) = item {
            s.terminal.font_size = 7;
        }
    });
    join(&c).await;
    assert_eq!(c.v().settings().terminal.font_size, 7);
    assert_eq!(c.pending(), 0);
    a.sync().await;
    assert_eq!(
        a.v().settings().terminal.font_size,
        7,
        "the cloud copy is readable again"
    );
}

#[tokio::test]
async fn the_cloud_vaults_own_settings_win_over_a_joined_device_whenever_they_arrive() {
    for arrives_first in [true, false] {
        let (server, clock, a, _b) = world();
        a.edit(SETTINGS_ID, |item| {
            if let Item::Settings(s) = item {
                s.terminal.font_size = 42;
            }
        });
        server.fail_next("login");
        assert!(
            enable_sync(&a.vault, &a.backend, PW, Some(SETUP_TOKEN), a.info())
                .await
                .is_err()
        );
        let cloud = a.v().settings();

        let c = own_vault_device(&server, &clock);
        clock.advance(60_000);
        c.edit(SETTINGS_ID, |item| {
            if let Item::Settings(s) = item {
                s.terminal.font_size = 7;
                s.terminal.scrollback = cloud.terminal.scrollback + 1;
            }
        });
        join_remote_vault(&c.vault, &c.backend, PW, c.info(), &config(), |_| Ok(()))
            .await
            .unwrap();
        if arrives_first {
            enable(&a).await;
            c.sync().await;
        } else {
            c.sync().await;
            enable(&a).await;
            c.sync().await;
        }
        a.sync().await;
        for dev in [&a, &c] {
            let settings = dev.v().settings();
            assert_eq!(
                settings.terminal.font_size, 42,
                "{}, {arrives_first}",
                dev.name
            );
            assert_eq!(settings.terminal.scrollback, cloud.terminal.scrollback);
        }
    }
}

/// Two devices that sync, and B then stops, as **Disconnect** does. A join back in is `resumed`,
/// or finds a remote that does not say when it was set up (a Worker older than 0.1.7), for which
/// every item is queued again.
async fn b_went_away(resumed: bool) -> (Arc<FakeServer>, Arc<ManualClock>, Dev, Dev) {
    let (server, clock, a, b) = two_devices().await;
    server.omit_created_at(!resumed);
    b.v().set_sync_config(None).unwrap();
    (server, clock, a, b)
}

#[tokio::test]
async fn join_reconnects_a_device_that_synced_before() {
    for resumed in [true, false] {
        let (_server, _clock, a, b) = b_went_away(resumed).await;
        let shared = a.find("seed-host").unwrap();
        a.rename(&shared, "renamed-on-a");
        a.sync().await;
        b.put(host("added-while-disconnected"));
        b.v().set_pin("2468", false).unwrap();

        let joined = join(&b).await;
        assert!(!joined.rekeyed);
        b.v().lock();
        b.v().unlock_with_pin("2468", None).unwrap();
        converge(&a, &b).await;
        assert_eq!(b.names(), ["added-while-disconnected", "renamed-on-a"]);
        // Only a copy that was queued again meets A's rename as an edit of B's own.
        let conflicts = b.v().conflicts(false).unwrap();
        assert_eq!(conflicts.len(), usize::from(!resumed), "{resumed}");
    }
}

/// A deletes the host both devices hold while B is away.
async fn deleted_on_a_while_b_was_away(resumed: bool) -> (Arc<FakeServer>, Dev, Dev, String) {
    let (server, _clock, a, b) = b_went_away(resumed).await;
    let shared = a.find("seed-host").unwrap();
    a.v().delete(&shared).unwrap();
    a.sync().await;
    (server, a, b, shared)
}

#[tokio::test]
async fn rejoining_keeps_what_was_deleted_while_the_device_was_away() {
    for resumed in [true, false] {
        let (_server, a, b, _shared) = deleted_on_a_while_b_was_away(resumed).await;
        join(&b).await;
        converge(&a, &b).await;
        assert!(b.names().is_empty(), "{resumed}: {:?}", b.names());
        assert!(b.v().conflicts(false).unwrap().is_empty(), "{resumed}");
    }
}

#[tokio::test]
async fn rejoining_twice_before_a_round_keeps_the_deletion() {
    for resumed in [true, false] {
        let (_server, a, b, _shared) = deleted_on_a_while_b_was_away(resumed).await;
        join_remote_vault(&b.vault, &b.backend, PW, b.info(), &config(), |_| Ok(()))
            .await
            .unwrap();
        b.v().set_sync_config(None).unwrap();
        join(&b).await;
        converge(&a, &b).await;
        assert!(b.names().is_empty(), "{resumed}: {:?}", b.names());
    }
}

#[tokio::test]
async fn an_item_edited_while_away_or_after_rejoining_beats_its_deletion() {
    for (resumed, edited_before_joining) in
        [(true, true), (true, false), (false, true), (false, false)]
    {
        let case = format!("resumed {resumed}, edited before joining {edited_before_joining}");
        let (_server, a, b, shared) = deleted_on_a_while_b_was_away(resumed).await;
        if edited_before_joining {
            b.rename(&shared, "edited-on-b");
        }
        join_remote_vault(&b.vault, &b.backend, PW, b.info(), &config(), |_| Ok(()))
            .await
            .unwrap();
        if !edited_before_joining {
            b.rename(&shared, "edited-on-b");
        }
        converge(&a, &b).await;
        assert_eq!(a.names(), ["edited-on-b"], "{case}");
        let conflicts = b.v().conflicts(false).unwrap();
        assert_eq!(conflicts.len(), 1, "{case}");
        assert_eq!(conflicts[0].resolution, Resolution::LocalWins, "{case}");
    }
}

#[tokio::test]
async fn rejoining_deletes_from_the_cloud_what_was_deleted_here_while_away() {
    let (server, _clock, a, b) = b_went_away(true).await;
    let shared = b.find("seed-host").unwrap();
    b.v().delete(&shared).unwrap();

    join(&b).await;
    converge(&a, &b).await;
    assert!(a.names().is_empty(), "{:?}", a.names());
    assert!(server.item(&shared).unwrap().deleted);
    assert!(a.v().conflicts(false).unwrap().is_empty());
    assert!(b.v().conflicts(false).unwrap().is_empty());
}

#[tokio::test]
async fn an_item_deleted_here_while_away_comes_back_when_the_remote_cannot_be_resumed() {
    let (_server, _clock, a, b) = b_went_away(false).await;
    let shared = b.find("seed-host").unwrap();
    b.v().delete(&shared).unwrap();

    join(&b).await;
    converge(&a, &b).await;
    assert_eq!(b.names(), ["seed-host"]);
    assert_eq!(b.v().conflicts(false).unwrap().len(), 1);
}

#[tokio::test]
async fn an_item_edited_in_the_cloud_beats_its_deletion_here_while_away() {
    let (_server, clock, a, b) = b_went_away(true).await;
    let shared = b.find("seed-host").unwrap();
    b.v().delete(&shared).unwrap();
    clock.advance(1000);
    a.rename(&shared, "edited-on-a");
    a.sync().await;

    join(&b).await;
    converge(&a, &b).await;
    assert_eq!(b.names(), ["edited-on-a"]);
    let conflicts = b.v().conflicts(false).unwrap();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].resolution, Resolution::RemoteWins);
}

#[tokio::test]
async fn a_device_that_learns_which_remote_it_syncs_with_resumes_it_later() {
    let (server, _clock, a, b) = world();
    server.omit_created_at(true);
    a.put(host("seed-host"));
    enable(&a).await;
    restore(&b).await;
    identify_remote(&b.vault, &b.backend).await.unwrap();
    assert!(!b.v().knows_sync_remote().unwrap());

    // The Worker is updated, and B asks it on its next connection.
    server.omit_created_at(false);
    identify_remote(&b.vault, &b.backend).await.unwrap();
    assert!(b.v().knows_sync_remote().unwrap());
    server.set_offline(true);
    identify_remote(&b.vault, &b.backend)
        .await
        .expect("a vault that knows asks nothing");
    server.set_offline(false);

    b.v().set_sync_config(None).unwrap();
    let shared = b.find("seed-host").unwrap();
    b.v().delete(&shared).unwrap();
    join(&b).await;
    converge(&a, &b).await;
    assert!(a.names().is_empty(), "{:?}", a.names());
    assert!(b.v().conflicts(false).unwrap().is_empty());
}

/// Both devices with sync off and a server that holds nothing yet, as after the old one was lost.
fn on_a_new_server(a: Dev, b: Dev) -> (Dev, Dev) {
    let server = FakeServer::new();
    let moved = |dev: Dev| {
        dev.v().set_sync_config(None).unwrap();
        Dev {
            backend: FakeBackend::new(&server),
            ..dev
        }
    };
    (moved(a), moved(b))
}

/// The old server is gone before A pulled the host that B added, and A sets up a new one, on
/// which it deletes the host both devices hold. Returns the id of B's host. An old server that
/// was `recorded` said when it was set up, so the devices know that the new one is another.
async fn a_set_up_a_new_server_and_deleted_there(recorded: bool) -> (Dev, Dev, String) {
    let (old_server, clock, a, b) = world();
    old_server.omit_created_at(!recorded);
    a.put(host("seed-host"));
    enable(&a).await;
    restore(&b).await;
    let only_on_b = b.put(host("only-on-b"));
    b.sync().await;

    let (a, b) = on_a_new_server(a, b);
    enable(&a).await;
    clock.advance(1000);
    let shared = a.find("seed-host").unwrap();
    a.v().delete(&shared).unwrap();
    a.sync().await;
    (a, b, only_on_b)
}

#[tokio::test]
async fn rejoining_a_server_set_up_again_keeps_deletions_and_uploads_what_only_this_device_has() {
    for recorded in [true, false] {
        let (a, b, only_on_b) = a_set_up_a_new_server_and_deleted_there(recorded).await;
        join(&b).await;
        converge(&a, &b).await;
        assert_eq!(a.names(), ["only-on-b"], "{recorded}");
        assert_eq!(a.name_of(&only_on_b).as_deref(), Some("only-on-b"));
    }
}

#[tokio::test]
async fn setting_up_sync_on_a_remote_left_for_another_uploads_what_was_added_since() {
    let (first, _clock, a, b) = two_devices().await;
    a.v().set_sync_config(None).unwrap();
    let a = Dev {
        backend: FakeBackend::new(&FakeServer::new()),
        ..a
    };
    enable(&a).await;
    a.put(host("added-on-the-second-server"));
    a.sync().await;

    // Setup finds this vault on the first server and adopts it, with revisions from the second.
    a.v().set_sync_config(None).unwrap();
    let a = Dev {
        backend: FakeBackend::new(&first),
        ..a
    };
    enable(&a).await;
    converge(&a, &b).await;
    assert!(b.find("added-on-the-second-server").is_some());
}

#[tokio::test]
async fn rejoining_a_remote_after_syncing_with_another_uploads_what_was_added_there() {
    let (first, _clock, a, b) = two_devices().await;
    let second = FakeServer::new();
    a.v().set_sync_config(None).unwrap();
    enable(&Dev {
        backend: FakeBackend::new(&second),
        ..a
    })
    .await;

    b.v().set_sync_config(None).unwrap();
    let b = Dev {
        backend: FakeBackend::new(&second),
        ..b
    };
    join(&b).await;
    let added = b.put(host("added-on-the-second-server"));
    b.sync().await;

    b.v().set_sync_config(None).unwrap();
    let b = Dev {
        backend: FakeBackend::new(&first),
        ..b
    };
    join(&b).await;
    assert!(first.item(&added).is_some());
}

#[tokio::test]
async fn signing_in_to_a_server_set_up_again_does_the_same() {
    for recorded in [true, false] {
        let (a, b, _only_on_b) = a_set_up_a_new_server_and_deleted_there(recorded).await;
        // B never disconnected: the new server answers at the old one's address and refuses B's
        // session.
        b.v().set_sync_config(Some(&config())).unwrap();
        sign_in(&b.vault, &b.backend, PW, b.info()).await.unwrap();
        converge(&a, &b).await;
        assert_eq!(a.names(), ["only-on-b"], "{recorded}");
    }
}

#[tokio::test]
async fn a_sign_in_that_outlasts_its_connection_leaves_the_sync_state_alone() {
    let (_a, b, _only_on_b) = a_set_up_a_new_server_and_deleted_there(true).await;
    b.v().set_sync_config(Some(&config())).unwrap();
    let before = sync_state(&b);
    let vault = Arc::clone(&b.vault);
    b.backend.on_next_login(move || {
        vault.lock().unwrap().set_sync_config(None).unwrap();
    });

    sign_in(&b.vault, &b.backend, PW, b.info()).await.unwrap();
    assert_eq!(sync_state(&b), before);
}

#[tokio::test]
async fn a_deletion_uploaded_with_a_new_server_loses_to_the_copy_of_a_rejoining_device() {
    let (_old_server, _clock, a, b) = two_devices().await;
    // A deletes the host without syncing, so the new server never held what was deleted, and
    // nothing shows that B's copy is not a later version.
    a.v().set_sync_config(None).unwrap();
    let shared = a.find("seed-host").unwrap();
    a.v().delete(&shared).unwrap();
    let (a, b) = on_a_new_server(a, b);
    enable(&a).await;

    join(&b).await;
    converge(&a, &b).await;
    assert_eq!(a.names(), ["seed-host"]);
    let conflicts = b.v().conflicts(false).unwrap();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].resolution, Resolution::LocalWins);
}

#[tokio::test]
async fn the_recovery_secret_stays_as_long_as_the_recovery_code_does() {
    let (_server, clock, a, b) = two_devices().await;
    // A password change elsewhere keeps the recovery code, so A, which created the vault, keeps
    // its recovery secret when it signs in again.
    change_password_remote(&b.vault, &b.backend, PW, "pw2")
        .await
        .unwrap();
    clock.advance(1000);
    sign_in(&a.vault, &a.backend, "pw2", a.info())
        .await
        .unwrap();
    assert!(a.v().recovery_auth().is_ok());

    a.v().set_sync_config(None).unwrap();
    join_remote_vault(&a.vault, &a.backend, "pw2", a.info(), &config(), |_| Ok(()))
        .await
        .unwrap();
    assert!(a.v().recovery_auth().is_ok());
    a.v().set_sync_config(None).unwrap();
    let other = FakeServer::new();
    enable_sync(
        &a.vault,
        &FakeBackend::new(&other),
        "pw2",
        Some(SETUP_TOKEN),
        a.info(),
    )
    .await
    .unwrap();

    rotate_recovery_remote(&b.vault, &b.backend, "pw2")
        .await
        .unwrap();
    a.v().set_sync_config(None).unwrap();
    join_remote_vault(&a.vault, &a.backend, "pw2", a.info(), &config(), |_| Ok(()))
        .await
        .unwrap();
    assert!(matches!(
        a.v().recovery_auth(),
        Err(Error::RecoveryMaterialMissing)
    ));
}

/// A vault restored from a backup of another one, whose file `edit` changes first, with the
/// recovery code of the vault that was backed up.
fn restored_from_backup(
    server: &Arc<FakeServer>,
    edit: impl FnOnce(&mut serde_json::Map<String, serde_json::Value>),
) -> (Dev, RecoveryCode) {
    let clock = Arc::new(ManualClock::new(T0));
    let (mut original, code) = unlocked_vault_on(&clock, PW);
    original.put(None, host("backed-up-host")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.hatoba");
    original.export_backup(&path).unwrap();

    let mut file = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    edit(&mut file);
    std::fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
    let restored = device(server, &clock, "restored", false);
    restored
        .v()
        .import_backup_into_new_vault(&path, PW)
        .unwrap();
    (restored, code)
}

#[tokio::test]
async fn a_vault_restored_from_a_backup_can_turn_sync_on() {
    let server = FakeServer::new();
    let (restored, code) = restored_from_backup(&server, |_| ());
    enable(&restored).await;
    restored.sync().await;

    let other = device(&server, &restored.clock, "other", false);
    restore(&other).await;
    assert_eq!(other.names(), ["backed-up-host"]);
    let code = code.to_string();
    recover_remote(&other.vault, &other.backend, &code, "pw2", other.info())
        .await
        .unwrap();
}

#[tokio::test]
async fn a_restored_vault_without_its_recovery_secret_syncs_after_a_new_recovery_code() {
    // As the versions before the field wrote it, and with a secret that this vault's key does not
    // open.
    let (key, secret) = (random_key().unwrap(), random_key().unwrap());
    let foreign = crate::crypto::wrap_key(&key, &Aad::RECOVERY_AUTH, &secret).unwrap();
    for field in [None, Some(foreign)] {
        let server = FakeServer::new();
        let (restored, _) = restored_from_backup(&server, |file| {
            assert!(file.remove("recovery_auth_sealed").is_some());
            file.extend(field.map(|v| ("recovery_auth_sealed".to_owned(), v.into())));
        });
        assert_eq!(restored.names(), ["backed-up-host"]);
        let info = restored.info();
        let err = enable_sync(
            &restored.vault,
            &restored.backend,
            PW,
            Some(SETUP_TOKEN),
            info,
        )
        .await
        .unwrap_err();
        assert!(matches!(err, Error::RecoveryMaterialMissing), "got {err:?}");

        restored.v().rotate_recovery(PW).unwrap();
        enable(&restored).await;
        restored.sync().await;
        assert_eq!(restored.pending(), 0);
    }
}

#[tokio::test]
async fn join_requires_sync_to_be_off() {
    let (server, clock, a, _b) = world();
    enable(&a).await;
    let c = own_vault_device(&server, &clock);
    c.put(host("local-host"));

    let vault = Arc::clone(&c.vault);
    c.backend.on_next_pull(move || {
        vault
            .lock()
            .unwrap()
            .set_sync_config(Some(&config()))
            .unwrap();
    });
    let err = join_remote_vault(&c.vault, &c.backend, PW, c.info(), &config(), |_| Ok(()))
        .await
        .unwrap_err();
    assert!(matches!(err, Error::SyncAlreadyConfigured), "got {err:?}");
    c.v().lock();
    c.v().unlock(LOCAL_PW).unwrap();
    assert_eq!(c.names(), ["local-host"], "still this device's own vault");

    let pulls = server.pull_calls();
    let err = join_remote_vault(&c.vault, &c.backend, PW, c.info(), &config(), |_| Ok(()))
        .await
        .unwrap_err();
    assert!(matches!(err, Error::SyncAlreadyConfigured));
    assert_eq!(server.pull_calls(), pulls);
}

#[tokio::test]
async fn join_errors_leave_the_local_vault_alone() {
    let (server, clock, a, _b) = world();
    let c = own_vault_device(&server, &clock);
    c.put(host("local-host"));

    let err = join_remote_vault(&c.vault, &c.backend, PW, c.info(), &config(), |_| Ok(()))
        .await
        .unwrap_err();
    assert!(matches!(err, Error::RemoteNotInitialized));

    enable(&a).await;
    server.fail_next("pull");
    let err = join_remote_vault(&c.vault, &c.backend, PW, c.info(), &config(), |_| Ok(()))
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Offline));
    let err = join_remote_vault(&c.vault, &c.backend, PW, c.info(), &config(), |_| {
        Err(Error::Cancelled)
    })
    .await
    .unwrap_err();
    assert!(matches!(err, Error::Cancelled));
    assert_eq!(c.v().sync_config().unwrap(), None);
    assert_eq!(
        c.pending(),
        2,
        "settings + local host, still under the local key"
    );

    let err = join_remote_vault(&c.vault, &c.backend, LOCAL_PW, c.info(), &config(), |_| {
        Ok(())
    })
    .await
    .unwrap_err();
    assert!(matches!(err, Error::WrongPassword));
    assert_eq!(c.v().sync_config().unwrap(), None);

    c.v().lock();
    let err = join_remote_vault(&c.vault, &c.backend, PW, c.info(), &config(), |_| Ok(()))
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Locked));
    c.v().unlock(LOCAL_PW).unwrap();
    assert_eq!(c.names(), ["local-host"]);
    assert_eq!(server.item_count(), 1, "only A's settings item");
}

#[tokio::test]
async fn restore_sets_up_sync_before_the_first_pull() {
    let (server, _clock, a, b) = world();
    for i in 0..5 {
        a.put(host(&format!("bulk-{i}")));
    }
    enable(&a).await;
    restore_from_cloud(&b.vault, &b.backend, PW, b.info(), &config())
        .await
        .unwrap();
    assert!(b.v().status().unlocked);
    assert_eq!(b.v().sync_config().unwrap(), Some(config()));
    assert!(b.names().is_empty());

    server.set_offline(true);
    assert!(matches!(b.try_sync().await, Err(Error::Offline)));
    server.set_offline(false);
    b.sync().await;
    assert_eq!(a.snapshot(), b.snapshot());
}

#[tokio::test]
async fn settings_edited_before_the_first_pull_build_on_the_clouds() {
    let (server, clock, a, b) = world();
    a.edit(SETTINGS_ID, |item| {
        if let Item::Settings(s) = item {
            s.terminal.scrollback = 123;
        }
    });
    enable(&a).await;
    restore_from_cloud(&b.vault, &b.backend, PW, b.info(), &config())
        .await
        .unwrap();
    assert_eq!(b.v().settings().terminal.scrollback, 123);

    server.set_offline(true);
    assert!(matches!(b.try_sync().await, Err(Error::Offline)));
    server.set_offline(false);
    clock.advance(60_000);
    {
        let mut v = b.v();
        let mut settings = v.settings();
        settings.terminal.font_size = 9;
        v.put(Some(SETTINGS_ID), Item::Settings(settings)).unwrap();
    }
    b.sync().await;
    a.sync().await;
    let settings = a.v().settings();
    assert_eq!(settings.terminal.font_size, 9);
    assert_eq!(
        settings.terminal.scrollback, 123,
        "the cloud's other values stay"
    );
    assert_eq!(a.snapshot(), b.snapshot());
}

#[tokio::test]
async fn interrupted_first_pull_resumes_after_a_restart() {
    let (server, clock, a, _b) = world();
    for i in 0..7 {
        a.put(host(&format!("bulk-{i}")));
    }
    enable(&a).await;
    server.set_pull_page_cap(3);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.db");
    let b = Dev {
        vault: share(Vault::open(&path).unwrap().with_clock(clock.clone())),
        backend: FakeBackend::new(&server),
        clock: clock.clone(),
        name: "device-b",
    };
    restore_from_cloud(&b.vault, &b.backend, PW, b.info(), &config())
        .await
        .unwrap();
    let offline = Arc::clone(&server);
    b.backend.on_next_pull(move || offline.set_offline(true));
    assert!(matches!(b.try_sync().await, Err(Error::Offline)));
    let cursor = b.v().sync_cursor().unwrap();
    assert!(
        cursor > 0 && cursor < server.current_seq(),
        "cursor {cursor}"
    );
    let first_page = b.names().len();
    assert_eq!(first_page, 3);

    let Dev { vault, backend, .. } = b;
    drop(vault);
    server.set_offline(false);
    let mut reopened = Vault::open(&path).unwrap().with_clock(clock.clone());
    assert!(reopened.status().initialized);
    assert_eq!(reopened.sync_config().unwrap(), Some(config()));
    reopened.unlock(PW).unwrap();
    let b = Dev {
        vault: share(reopened),
        backend,
        clock: clock.clone(),
        name: "device-b",
    };
    let report = b.sync().await;
    assert_eq!(
        report.pulled,
        u32::try_from(server.item_count() - first_page - 1).unwrap(),
        "only the hosts after the saved cursor"
    );
    assert_eq!(a.snapshot(), b.snapshot());
    assert_eq!(b.v().sync_cursor().unwrap(), server.current_seq());
}

#[tokio::test]
async fn restore_rejects_weakened_kdf_parameters_before_deriving_anything() {
    let (_server, _clock, a, b) = world();
    enable(&a).await;
    let hostile = FakeServer::new();
    let evil = FakeBackend::new(&hostile);
    let mut weak = a.v().local_meta().unwrap();
    weak.kdf_params = r#"{"alg":"argon2id","version":19,"m_kib":4,"t":1,"p":1}"#.into();
    evil.setup(VaultInit {
        schema_version: 1,
        kdf_salt: weak.kdf_salt.clone(),
        kdf_params: weak.kdf_params.clone(),
        auth_key: random_key().unwrap(),
        protected_vault_key: weak.protected_vault_key.clone(),
        recovery_vault_key: weak.recovery_vault_key.clone(),
        recovery_auth: random_key().unwrap(),
        setup_token: Some(Zeroizing::new(SETUP_TOKEN.into())),
    })
    .await
    .unwrap();
    let err = restore_from_cloud(&b.vault, &evil, PW, b.info(), &config())
        .await
        .unwrap_err();
    assert!(matches!(err, Error::WeakKdfParams(_)), "got {err:?}");
    assert_eq!(
        hostile.session_count(),
        0,
        "must not log in (and so must not reveal auth_key) with bad parameters"
    );

    let hostile2 = FakeServer::new();
    let evil2 = FakeBackend::new(&hostile2);
    evil2
        .setup(VaultInit {
            schema_version: 1,
            kdf_salt: weak.kdf_salt.clone(),
            kdf_params: r#"{"alg":"pbkdf2","version":19,"m_kib":65536,"t":3,"p":4}"#.into(),
            auth_key: random_key().unwrap(),
            protected_vault_key: weak.protected_vault_key,
            recovery_vault_key: weak.recovery_vault_key,
            recovery_auth: random_key().unwrap(),
            setup_token: Some(Zeroizing::new(SETUP_TOKEN.into())),
        })
        .await
        .unwrap();
    let err = restore_from_cloud(&b.vault, &evil2, PW, b.info(), &config())
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Format(_)));
    assert_eq!(hostile2.session_count(), 0);
}

#[tokio::test]
async fn bidirectional_edits_propagate() {
    let (_server, clock, a, b) = two_devices().await;

    clock.advance(1000);
    let from_a = a.put(host("added-on-a"));
    clock.advance(1000);
    let from_b = b.put(host("added-on-b"));
    let seed = a.find("seed-host").unwrap();
    clock.advance(1000);
    a.rename(&seed, "seed-renamed-on-a");

    let ra = a.sync().await;
    assert_eq!((ra.pushed, ra.pulled, ra.conflicts_resolved), (2, 0, 0));
    let rb = b.sync().await;
    assert_eq!((rb.pulled, rb.pushed, rb.conflicts_resolved), (2, 1, 0));
    let ra2 = a.sync().await;
    assert_eq!((ra2.pulled, ra2.pushed), (1, 0));

    assert_eq!(a.snapshot(), b.snapshot());
    assert_eq!(a.name_of(&from_b).as_deref(), Some("added-on-b"));
    assert_eq!(b.name_of(&from_a).as_deref(), Some("added-on-a"));
    assert_eq!(b.name_of(&seed).as_deref(), Some("seed-renamed-on-a"));
    assert_eq!(
        a.v().unreviewed_conflict_count() + b.v().unreviewed_conflict_count(),
        0
    );
}

#[tokio::test]
async fn offline_edits_merge_when_back_online() {
    let (server, clock, a, b) = two_devices().await;
    server.set_offline(true);

    clock.advance(1000);
    a.put(host("a-offline-1"));
    a.put(host("a-offline-2"));
    clock.advance(1000);
    b.put(host("b-offline-1"));
    assert!(matches!(a.try_sync().await, Err(Error::Offline)));
    assert!(matches!(b.try_sync().await, Err(Error::Offline)));
    assert_eq!(a.pending(), 2);
    assert_eq!(b.pending(), 1);
    assert_eq!(a.names().len(), 3);

    server.set_offline(false);
    converge(&a, &b).await;
    assert_eq!(
        a.names(),
        ["a-offline-1", "a-offline-2", "b-offline-1", "seed-host"]
    );
}

#[tokio::test]
async fn deletions_propagate_as_tombstones() {
    let (server, clock, a, b) = two_devices().await;
    let seed = a.find("seed-host").unwrap();
    clock.advance(1000);
    a.v().delete(&seed).unwrap();
    a.sync().await;
    let tomb = server.item(&seed).unwrap();
    assert!(
        tomb.deleted && tomb.envelope.is_none(),
        "tombstones keep envelope = NULL"
    );
    b.sync().await;
    assert!(b.v().get(&seed).is_none());
    let row = b.v().item_row(&seed).unwrap().unwrap();
    assert!(row.deleted && row.envelope.is_none() && !row.dirty);
}

#[tokio::test]
async fn delete_vs_delete_leaves_one_tombstone_and_no_conflict() {
    let (_server, clock, a, b) = two_devices().await;
    let seed = a.find("seed-host").unwrap();
    clock.advance(1000);
    a.v().delete(&seed).unwrap();
    clock.advance(1000);
    b.v().delete(&seed).unwrap();
    converge(&a, &b).await;
    assert!(a.v().get(&seed).is_none() && b.v().get(&seed).is_none());
    assert_eq!(
        a.v().unreviewed_conflict_count() + b.v().unreviewed_conflict_count(),
        0
    );
}

#[tokio::test]
async fn host_group_and_key_deletions_sync_their_repairs() {
    let (server, clock, a, b) = two_devices().await;
    let group = a.put(Item::Group(Group {
        name: "prod".into(),
        ..Group::default()
    }));
    let key_id = a.put(key("deploy", "PRIVATE-KEY-BODY"));
    let bastion = a.put(host("bastion"));
    let forward = a.put(Item::Forward(PortForward {
        host_id: bastion.clone(),
        bind_port: 8080,
        ..PortForward::default()
    }));
    let inner = a.put(Item::Host(Host {
        name: "inner".into(),
        group_id: Some(group.clone()),
        jump_host_id: Some(bastion.clone()),
        auth: HostAuth::Key {
            key_id: key_id.clone(),
        },
        ..Host::default()
    }));
    converge(&a, &b).await;

    clock.advance(1000);
    a.v().delete_host(&bastion).unwrap();
    a.v().delete_group(&group).unwrap();
    a.v().delete_key(&key_id).unwrap();
    converge(&a, &b).await;

    for id in [&group, &key_id, &bastion, &forward] {
        assert!(b.v().get(id).is_none());
        assert!(server.item(id).unwrap().deleted);
    }
    let Item::Host(h) = b.v().get(&inner).unwrap().clone() else {
        panic!()
    };
    assert_eq!(h.group_id, None);
    assert_eq!(h.jump_host_id, None);
    assert_eq!(h.auth, HostAuth::Ask);
}

#[tokio::test]
async fn same_host_edited_on_both_devices_last_writer_wins_and_is_logged() {
    let (_server, clock, a, b) = two_devices().await;
    let seed = a.find("seed-host").unwrap();

    clock.advance(1000);
    a.rename(&seed, "edited-by-a");
    clock.advance(1000);
    b.rename(&seed, "edited-by-b");

    let ra = a.sync().await;
    assert_eq!(ra.conflicts_resolved, 0);
    let rb = b.sync().await;
    assert_eq!(rb.conflicts_resolved, 1);
    a.sync().await;

    assert_eq!(a.name_of(&seed).as_deref(), Some("edited-by-b"));
    assert_eq!(b.name_of(&seed).as_deref(), Some("edited-by-b"));
    assert_eq!(a.snapshot(), b.snapshot());

    let log = b.v().conflicts(false).unwrap();
    assert_eq!(log.len(), 1);
    let entry = &log[0];
    assert_eq!(entry.item_id, seed);
    assert_eq!(entry.resolution, Resolution::LocalWins);
    assert_eq!(entry.local.as_ref().unwrap().display_name(), "edited-by-b");
    assert_eq!(entry.remote.as_ref().unwrap().display_name(), "edited-by-a");
    assert!(!entry.reviewed);
    assert_eq!(b.v().unreviewed_conflict_count(), 1);
    assert_eq!(a.v().unreviewed_conflict_count(), 0);
    assert_eq!(
        b.names(),
        ["edited-by-b"],
        "no stray copies for non-key items"
    );
}

#[tokio::test]
async fn older_local_edit_loses_to_newer_remote() {
    let (_server, clock, a, b) = two_devices().await;
    let seed = a.find("seed-host").unwrap();
    clock.advance(1000);
    b.rename(&seed, "older-local");
    clock.advance(1000);
    a.rename(&seed, "newer-remote");
    a.sync().await;
    let rb = b.sync().await;
    assert_eq!(
        (rb.conflicts_resolved, rb.pushed),
        (1, 0),
        "the loser has nothing left to push"
    );
    assert_eq!(b.name_of(&seed).as_deref(), Some("newer-remote"));
    assert_eq!(b.pending(), 0);
    let log = b.v().conflicts(false).unwrap();
    assert_eq!(log[0].resolution, Resolution::RemoteWins);
    assert_eq!(log[0].local.as_ref().unwrap().display_name(), "older-local");
    converge(&a, &b).await;
}

#[tokio::test]
async fn timestamp_tie_goes_to_the_remote_on_both_sides() {
    let (_server, _clock, a, b) = two_devices().await;
    let seed = a.find("seed-host").unwrap();
    // Same updated_at on both edits: put() stamps "now", and the clock is shared and still.
    a.rename(&seed, "tie-a");
    b.rename(&seed, "tie-b");
    assert_eq!(
        a.v().get(&seed).unwrap().updated_at(),
        b.v().get(&seed).unwrap().updated_at()
    );
    a.sync().await;
    b.sync().await;
    a.sync().await;
    assert_eq!(a.name_of(&seed).as_deref(), Some("tie-a"));
    assert_eq!(b.name_of(&seed).as_deref(), Some("tie-a"));
    assert_eq!(a.snapshot(), b.snapshot());
}

#[tokio::test]
async fn same_key_edited_on_both_devices_keeps_a_conflict_copy_on_both() {
    let (_server, clock, a, b) = world();
    let key_id = a.put(key("deploy-key", "BODY-0"));
    enable(&a).await;
    restore(&b).await;

    clock.advance(1000);
    a.edit(&key_id, |i| {
        if let Item::Key(k) = i {
            k.comment = "edited on A".into();
        }
    });
    clock.advance(1000);
    b.edit(&key_id, |i| {
        if let Item::Key(k) = i {
            k.comment = "edited on B".into();
        }
    });

    converge(&a, &b).await;

    for dev in [&a, &b] {
        assert_eq!(dev.names(), ["deploy-key", "deploy-key (conflict copy)"]);
        let Item::Key(winner) = dev.v().get(&key_id).unwrap().clone() else {
            panic!()
        };
        assert_eq!(winner.comment, "edited on B");
        let copy_id = dev.find("deploy-key (conflict copy)").unwrap();
        assert_ne!(copy_id, key_id);
        let Item::Key(copy) = dev.v().get(&copy_id).unwrap().clone() else {
            panic!()
        };
        assert_eq!(copy.comment, "edited on A");
        assert_eq!(
            copy.private_key.as_str(),
            "BODY-0",
            "the key material itself is preserved"
        );
    }
    let log = b.v().conflicts(false).unwrap();
    assert_eq!(log[0].resolution, Resolution::LocalWinsRemoteCopied);
}

#[tokio::test]
async fn key_conflict_where_the_local_edit_loses_still_preserves_it() {
    let (_server, clock, a, b) = world();
    let key_id = a.put(key("ci-key", "BODY"));
    enable(&a).await;
    restore(&b).await;
    clock.advance(1000);
    b.edit(&key_id, |i| {
        if let Item::Key(k) = i {
            k.comment = "local-loser".into();
        }
    });
    clock.advance(1000);
    a.edit(&key_id, |i| {
        if let Item::Key(k) = i {
            k.comment = "remote-winner".into();
        }
    });
    a.sync().await;
    b.sync().await;
    let copy_id = b
        .find("ci-key (conflict copy)")
        .expect("loser saved as a copy");
    let Item::Key(copy) = b.v().get(&copy_id).unwrap().clone() else {
        panic!()
    };
    assert_eq!(copy.comment, "local-loser");
    assert_eq!(
        b.pending(),
        0,
        "the copy was created during the pull and uploaded in the same round"
    );
    converge(&a, &b).await;
    assert!(a.find("ci-key (conflict copy)").is_some());
    assert_eq!(
        b.v().conflicts(false).unwrap()[0].resolution,
        Resolution::RemoteWinsLocalCopied
    );
}

#[tokio::test]
async fn localized_conflict_suffix_is_used() {
    let (_server, clock, a, b) = world();
    let key_id = a.put(key("k", "BODY"));
    enable(&a).await;
    restore(&b).await;
    clock.advance(1000);
    a.rename(&key_id, "k-a");
    clock.advance(1000);
    b.rename(&key_id, "k-b");
    a.sync().await;
    let opts = SyncOptions {
        conflict_suffix: "（冲突副本）".into(),
        ..SyncOptions::default()
    };
    sync_round(&b.vault, &b.backend, &opts).await.unwrap();
    assert!(
        b.names().contains(&"k-a（冲突副本）".to_owned()),
        "{:?}",
        b.names()
    );
}

#[tokio::test]
async fn delete_vs_modify_the_modified_side_wins() {
    let (_server, clock, a, b) = two_devices().await;
    let seed = a.find("seed-host").unwrap();
    clock.advance(1000);
    a.v().delete(&seed).unwrap();
    clock.advance(1000);
    b.rename(&seed, "modified-after-delete");
    a.sync().await;
    let rb = b.sync().await;
    assert_eq!(rb.conflicts_resolved, 1);
    a.sync().await;
    assert_eq!(
        a.name_of(&seed).as_deref(),
        Some("modified-after-delete"),
        "item resurrected on the deleter"
    );
    assert_eq!(b.name_of(&seed).as_deref(), Some("modified-after-delete"));
    assert_eq!(
        b.v().conflicts(false).unwrap()[0].resolution,
        Resolution::LocalWins
    );
    converge(&a, &b).await;

    let (_server, clock, a, b) = two_devices().await;
    let seed = a.find("seed-host").unwrap();
    clock.advance(1000);
    a.rename(&seed, "modified-remotely");
    clock.advance(1000);
    b.v().delete(&seed).unwrap();
    a.sync().await;
    b.sync().await;
    assert_eq!(b.name_of(&seed).as_deref(), Some("modified-remotely"));
    assert_eq!(b.pending(), 0);
    assert_eq!(
        b.v().conflicts(false).unwrap()[0].resolution,
        Resolution::RemoteWins
    );
    converge(&a, &b).await;
}

#[tokio::test]
async fn deleted_key_vs_modified_key_never_loses_the_key() {
    let (_server, clock, a, b) = world();
    let key_id = a.put(key("precious", "PRIVATE"));
    enable(&a).await;
    restore(&b).await;
    clock.advance(1000);
    a.v().delete(&key_id).unwrap();
    clock.advance(1000);
    b.rename(&key_id, "precious-edited");
    converge(&a, &b).await;
    for dev in [&a, &b] {
        let Item::Key(k) = dev.v().get(&key_id).unwrap().clone() else {
            panic!()
        };
        assert_eq!(k.private_key.as_str(), "PRIVATE");
    }
}

#[tokio::test]
async fn conflict_found_while_pushing_is_resolved_and_a_winning_local_edit_is_retried_once() {
    let (server, clock, a, b) = two_devices().await;
    let seed = a.find("seed-host").unwrap();

    clock.advance(1000);
    a.rename(&seed, "a-edit-older");
    clock.advance(1000);
    b.rename(&seed, "b-edit-newer");
    let (b_envelope, b_updated) = {
        let row = b.v().item_row(&seed).unwrap().unwrap();
        (row.envelope.unwrap(), row.updated_at)
    };

    let srv = server.clone();
    let id = seed.clone();
    a.backend
        .on_next_pull(move || srv.inject_item(&id, Some(&b_envelope), false, b_updated));
    let report = a.sync().await;

    assert_eq!(report.conflicts_resolved, 1);
    assert_eq!(report.pushed, 0);
    assert_eq!(report.pending_after, 0);
    assert_eq!(a.name_of(&seed).as_deref(), Some("b-edit-newer"));
    assert_eq!(
        a.v().conflicts(false).unwrap()[0].resolution,
        Resolution::RemoteWins
    );

    clock.advance(1000);
    b.sync().await;
    clock.advance(1000);
    b.rename(&seed, "b-second-older");
    clock.advance(1000);
    a.rename(&seed, "a-second-newer");
    let (b_envelope, b_updated) = {
        let row = b.v().item_row(&seed).unwrap().unwrap();
        (row.envelope.unwrap(), row.updated_at)
    };
    let srv = server.clone();
    let id = seed.clone();
    a.backend
        .on_next_pull(move || srv.inject_item(&id, Some(&b_envelope), false, b_updated));
    let pushes_before = server.push_calls();
    let report = a.sync().await;
    assert_eq!(
        report.pushed, 1,
        "the retry on top of the server revision succeeded"
    );
    assert_eq!(report.conflicts_resolved, 1);
    assert_eq!(report.pending_after, 0);
    assert_eq!(server.push_calls() - pushes_before, 2, "exactly one retry");
    assert_eq!(
        a.v().conflicts(false).unwrap()[0].resolution,
        Resolution::LocalWins
    );
    converge(&a, &b).await;
    assert_eq!(a.name_of(&seed).as_deref(), Some("a-second-newer"));
}

#[tokio::test]
async fn lost_push_response_converges_without_a_phantom_conflict() {
    let (server, clock, a, b) = two_devices().await;
    let seed = a.find("seed-host").unwrap();
    clock.advance(1000);
    a.rename(&seed, "applied-but-unacknowledged");
    server.lose_next_push_response();
    assert!(matches!(a.try_sync().await, Err(Error::Offline)));
    assert_eq!(
        a.pending(),
        1,
        "the client does not know the push succeeded"
    );

    let report = a.sync().await;
    assert_eq!(
        report.conflicts_resolved, 0,
        "identical content is not a conflict"
    );
    assert_eq!(report.pending_after, 0);
    assert_eq!(a.v().unreviewed_conflict_count(), 0);
    converge(&a, &b).await;
    assert_eq!(
        b.name_of(&seed).as_deref(),
        Some("applied-but-unacknowledged")
    );
}

#[tokio::test]
async fn what_changed_after_a_lost_push_response_replaces_it_without_a_conflict() {
    let (server, clock, a, b) = two_devices().await;
    let deleted = a.find("seed-host").unwrap();
    let edited = a.put(key("deploy", "PRIVATE-KEY-BODY"));
    a.sync().await;
    clock.advance(1000);
    a.rename(&deleted, "sent");
    a.rename(&edited, "sent-key");
    let added = a.put(host("sent-as-new"));
    server.lose_next_push_response();
    assert!(matches!(a.try_sync().await, Err(Error::Offline)));

    clock.advance(1000);
    a.v().delete(&deleted).unwrap();
    a.v().delete(&added).unwrap();
    a.rename(&edited, "renamed-since");
    converge(&a, &b).await;
    assert_eq!(b.names(), ["renamed-since"]);
    assert!(a.v().conflicts(false).unwrap().is_empty());
    assert!(b.v().conflicts(false).unwrap().is_empty());
}

#[tokio::test]
async fn a_push_that_reaches_the_server_after_the_next_pull_does_not_undo_a_deletion() {
    let (server, clock, a, b) = two_devices().await;
    let seed = a.find("seed-host").unwrap();
    clock.advance(1000);
    a.rename(&seed, "arrives-late");
    let offline = server.clone();
    a.backend.on_next_pull(move || offline.set_offline(true));
    assert!(matches!(a.try_sync().await, Err(Error::Offline)));
    server.set_offline(false);

    let late = a.v().item_row(&seed).unwrap().unwrap();
    clock.advance(1000);
    a.v().delete(&seed).unwrap();
    let (srv, id) = (server.clone(), seed.clone());
    a.backend.on_next_pull(move || {
        srv.inject_item(&id, late.envelope.as_deref(), false, late.updated_at);
    });
    converge(&a, &b).await;
    assert!(b.names().is_empty(), "{:?}", b.names());
    assert!(a.v().conflicts(false).unwrap().is_empty());
}

#[tokio::test]
async fn the_same_version_uploaded_again_later_is_not_the_lost_answer() {
    let (server, clock, a, b) = two_devices().await;
    let seed = a.find("seed-host").unwrap();
    clock.advance(1000);
    a.rename(&seed, "sent");
    server.lose_next_push_response();
    assert!(matches!(a.try_sync().await, Err(Error::Offline)));
    let sent = a.v().item_row(&seed).unwrap().unwrap();
    clock.advance(1000);
    a.v().delete(&seed).unwrap();

    // Deleted elsewhere, then brought back by a device restored from a backup.
    server.inject_item(&seed, None, true, sent.updated_at);
    server.inject_item(&seed, sent.envelope.as_deref(), false, sent.updated_at);
    converge(&a, &b).await;
    assert_eq!(a.names(), ["sent"]);
    assert_eq!(a.v().conflicts(false).unwrap().len(), 1);
}

#[tokio::test]
async fn cursor_advances_only_from_pulled_sequence_numbers() {
    let (server, clock, a, b) = two_devices().await;
    let cursor_b = b.v().sync_cursor().unwrap();
    assert_eq!(cursor_b, server.current_seq());

    clock.advance(1000);
    a.put(host("n1"));
    a.put(host("n2"));
    a.sync().await;
    assert_eq!(b.v().sync_cursor().unwrap(), cursor_b);
    assert_eq!(
        a.v().sync_cursor().unwrap(),
        cursor_b,
        "A ignores the seq numbers of its own pushes"
    );

    let pulls = server.pull_calls();
    let rb = b.sync().await;
    assert_eq!(rb.pulled, 2);
    assert_eq!(b.v().sync_cursor().unwrap(), server.current_seq());
    assert!(b.v().sync_last_at().is_some());

    let cursor = b.v().sync_cursor().unwrap();
    let rb = b.sync().await;
    assert_eq!((rb.pulled, rb.pushed), (0, 0));
    assert_eq!(b.v().sync_cursor().unwrap(), cursor);
    assert!(server.pull_calls() > pulls);

    let ra = a.sync().await;
    assert_eq!(ra.pulled, 0);
    assert_eq!(a.v().sync_cursor().unwrap(), server.current_seq());
}

#[tokio::test]
async fn pagination_walks_every_page() {
    let (server, _clock, a, b) = world();
    for i in 0..7 {
        a.put(host(&format!("bulk-{i}")));
    }
    enable(&a).await;
    server.set_pull_page_cap(3);
    let pulls_before = server.pull_calls();
    restore(&b).await;
    assert_eq!(b.names().len(), 7);
    assert_eq!(a.snapshot(), b.snapshot());
    assert!(server.pull_calls() - pulls_before >= 3);
    assert_eq!(b.v().sync_cursor().unwrap(), server.current_seq());
}

#[tokio::test]
async fn pushes_are_chunked_to_100_changes() {
    let (server, _clock, a, _b) = world();
    for i in 0..250 {
        a.put(host(&format!("many-{i}")));
    }
    let report = {
        enable(&a).await;
        a.sync().await
    };
    assert_eq!(report.pending_after, 0);
    assert_eq!(server.item_count(), 251);
    assert_eq!(server.pushed_change_count(), 251);
    assert_eq!(
        server.push_calls(),
        3,
        "251 changes need exactly three requests of ≤ 100"
    );
}

#[tokio::test]
async fn edit_during_an_in_flight_push_stays_dirty() {
    let (server, clock, a, b) = two_devices().await;
    let seed = a.find("seed-host").unwrap();
    clock.advance(1000);
    a.rename(&seed, "v1-being-pushed");
    let base_revision = server.item(&seed).unwrap().revision;

    let vault = a.vault.clone();
    let id = seed.clone();
    let clock2 = a.clock.clone();
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    a.backend.on_push(move || {
        let n = calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 2;
        clock2.advance(1000);
        let mut v = vault.lock().unwrap();
        let mut item = v.get(&id).unwrap().clone();
        if let Item::Host(h) = &mut item {
            h.name = format!("v{n}-typed-during-push");
        }
        v.put(Some(&id), item).unwrap();
    });
    let report = a.sync().await;
    a.backend.clear_push_hook();

    assert_eq!(report.pushed, 2);
    assert_eq!(
        report.pending_after, 1,
        "the newest local edit must not be marked as pushed"
    );
    assert_eq!(report.conflicts_resolved, 0);
    let row = a.v().item_row(&seed).unwrap().unwrap();
    assert!(row.dirty);
    assert_eq!(
        row.revision,
        base_revision + 2,
        "revision tracks the server so the next push is a clean update"
    );
    assert_eq!(a.name_of(&seed).as_deref(), Some("v3-typed-during-push"));
    let on_server = {
        let key = a.v().vault_key_copy().unwrap();
        let env = server.item(&seed).unwrap().envelope.unwrap();
        crate::vault::decode_envelope(&key, &seed, &env)
            .unwrap()
            .display_name()
    };
    assert_eq!(on_server, "v2-typed-during-push");

    let report = a.sync().await;
    assert_eq!(
        (
            report.pushed,
            report.conflicts_resolved,
            report.pending_after
        ),
        (1, 0, 0)
    );
    converge(&a, &b).await;
    assert_eq!(b.name_of(&seed).as_deref(), Some("v3-typed-during-push"));
}

#[tokio::test]
async fn undecryptable_remote_items_are_skipped_not_fatal() {
    let (server, _clock, a, b) = two_devices().await;

    let alien = seal(
        &random_key().unwrap(),
        &Aad::item("alien"),
        br#"{"type":"host"}"#,
    )
    .unwrap()
    .to_json();
    server.inject_item("alien", Some(&alien), false, T0);
    let vault_key = b.v().vault_key_copy().unwrap();
    let future = seal(
        &vault_key,
        &Aad::item("future"),
        br#"{"type":"teleporter","x":1}"#,
    )
    .unwrap()
    .to_json();
    server.inject_item("future", Some(&future), false, T0);
    server.inject_item("junk", Some("not an envelope"), false, T0);
    let healthy = a.put(host("healthy"));
    a.sync().await;

    let report = b.sync().await;
    assert_eq!(report.skipped, 3);
    assert_eq!(b.name_of(&healthy).as_deref(), Some("healthy"));
    for id in ["alien", "future", "junk"] {
        assert!(b.v().get(id).is_none());
    }
    assert!(b.v().item_row("future").unwrap().is_some());
    assert_eq!(b.v().sync_cursor().unwrap(), server.current_seq());
    let report = b.sync().await;
    assert_eq!((report.pulled, report.skipped), (0, 0));
}

#[tokio::test]
async fn local_edit_overwrites_an_unreadable_remote_version() {
    let (server, clock, a, _b) = two_devices().await;
    let seed = a.find("seed-host").unwrap();
    clock.advance(1000);
    a.rename(&seed, "healthy-local");
    server.inject_item(
        &seed,
        Some("{\"v\":1,\"n\":\"AAAAAAAAAAAAAAAA\",\"c\":\"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\"}"),
        false,
        T0,
    );
    let report = a.sync().await;
    assert_eq!((report.pushed, report.pending_after), (1, 0));
    assert_eq!(a.name_of(&seed).as_deref(), Some("healthy-local"));
    let stored = server.item(&seed).unwrap();
    assert!(stored.envelope.unwrap().len() > 60);
}

#[tokio::test]
async fn server_without_a_row_for_a_known_item_is_recovered_with_base_revision_zero() {
    let (server, clock, a, b) = two_devices().await;
    let seed = a.find("seed-host").unwrap();
    server.reset_items_for_test();
    clock.advance(1000);
    a.rename(&seed, "after-server-reset");
    let report = a.sync().await;
    assert_eq!(
        (report.pushed, report.pending_after, report.failed),
        (1, 0, 0)
    );
    assert_eq!(server.item(&seed).unwrap().revision, 1);
    let _ = b;
}

#[tokio::test]
async fn an_item_too_large_to_sync_is_reported_every_round_until_it_shrinks() {
    let (server, clock, a, _b) = two_devices().await;
    let big = a.put(Item::Host(Host {
        name: "big".into(),
        address: "big.example.org".into(),
        note: "x".repeat(64 * 1024),
        ..Host::default()
    }));
    let small = a.put(host("small"));

    // It is never sent: a few such items would pass the Worker's request body limit and fail
    // the whole push.
    let sent = server.pushed_change_count();
    let report = a.sync().await;
    assert_eq!(report.too_large, vec![big.clone()]);
    assert_eq!(
        (report.pushed, report.failed, report.pending_after),
        (1, 1, 1)
    );
    assert_eq!(server.pushed_change_count() - sent, 1);
    assert!(server.item(&big).is_none());
    assert!(server.item(&small).is_some());

    let report = a.sync().await;
    assert_eq!(report.too_large, vec![big.clone()]);
    assert_eq!(report.pending_after, 1);

    clock.advance(1000);
    a.edit(&big, |item| match item {
        Item::Host(h) => h.note = "shortened".into(),
        other => panic!("not a host: {}", other.kind_str()),
    });
    let report = a.sync().await;
    assert!(report.too_large.is_empty());
    assert_eq!(
        (report.pushed, report.failed, report.pending_after),
        (1, 0, 0)
    );
    assert!(server.item(&big).is_some());
}

#[tokio::test]
async fn locked_vault_cannot_sync_and_unauthorized_is_reported() {
    let (server, _clock, a, _b) = two_devices().await;
    a.v().lock();
    assert!(matches!(a.try_sync().await, Err(Error::Locked)));
    a.v().unlock(PW).unwrap();

    server.revoke_all_sessions();
    assert!(matches!(a.try_sync().await, Err(Error::Unauthorized)));
    a.put(host("while-signed-out"));
    assert_eq!(a.pending(), 1);
    sign_in(&a.vault, &a.backend, PW, a.info()).await.unwrap();
    let report = a.sync().await;
    assert_eq!((report.pushed, report.pending_after), (1, 0));
}

#[tokio::test]
async fn settings_item_syncs_like_any_other() {
    let (_server, clock, a, b) = two_devices().await;
    clock.advance(1000);
    let mut s = a.v().settings();
    s.terminal.scrollback = 42_000;
    a.v().put(None, Item::Settings(s)).unwrap();
    converge(&a, &b).await;
    assert_eq!(b.v().settings().terminal.scrollback, 42_000);
}

#[tokio::test]
async fn device_terminal_prefs_move_in_after_the_pull_without_outdating_newer_edits() {
    let (_server, clock, a, b) = two_devices().await;
    clock.advance(1000);
    let mut s = a.v().settings();
    s.terminal.font_size = 16;
    s.terminal.right_click = Some(RightClick::CopyPaste);
    a.v().put(None, Item::Settings(s)).unwrap();
    a.sync().await;

    clock.advance(1000);
    b.sync().await;
    assert!(
        b.v()
            .adopt_device_terminal_prefs(Some(RightClick::Menu), Some(false))
            .unwrap()
    );
    converge(&a, &b).await;

    let s = a.v().settings();
    assert_eq!(s.terminal.right_click, Some(RightClick::CopyPaste));
    assert_eq!(s.terminal.confirm_multiline_paste, Some(false));
    assert_eq!(s.terminal.font_size, 16);
    assert!(b.v().conflicts(false).unwrap().is_empty());
}

fn sync_state(dev: &Dev) -> (u64, Option<i64>, u64) {
    let v = dev.v();
    (
        v.sync_cursor().unwrap(),
        v.sync_last_at(),
        v.pending_count(),
    )
}

#[tokio::test]
async fn a_cancelled_round_sends_nothing_and_leaves_the_vault_alone() {
    let (server, clock, a, b) = two_devices().await;
    clock.advance(1000);
    b.put(host("from-b"));
    b.sync().await;
    a.put(host("from-a"));
    let before = sync_state(&a);
    let (pulls, pushes) = (server.pull_calls(), server.push_calls());

    let options = SyncOptions::default();
    options.cancel.cancel();
    let result = sync_round(&a.vault, &a.backend, &options).await;

    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    assert_eq!((server.pull_calls(), server.push_calls()), (pulls, pushes));
    assert_eq!(sync_state(&a), before);
    assert_eq!(a.find("from-b"), None);
}

#[tokio::test]
async fn cancelling_drops_the_pull_in_flight() {
    let (_server, clock, a, b) = two_devices().await;
    clock.advance(1000);
    b.put(host("from-b"));
    b.sync().await;
    let before = sync_state(&a);

    let options = SyncOptions::default();
    let waiting = a.backend.stall_next_pull();
    let (result, ()) = tokio::join!(sync_round(&a.vault, &a.backend, &options), async {
        waiting.notified().await;
        options.cancel.cancel();
    });

    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    assert_eq!(sync_state(&a), before);
    assert_eq!(a.find("from-b"), None);
    a.sync().await;
    assert!(a.find("from-b").is_some());
}

#[tokio::test]
async fn a_round_cancelled_before_its_pull_returns_never_writes_the_next_connections_state() {
    let (_server, clock, a, b) = two_devices().await;
    clock.advance(1000);
    b.put(host("from-b"));
    b.sync().await;
    a.put(host("from-a"));

    let options = SyncOptions::default();
    let (cancel, vault) = (options.cancel.clone(), Arc::clone(&a.vault));
    a.backend.on_next_pull(move || {
        cancel.cancel();
        let mut v = vault.lock().unwrap();
        v.set_sync_config(None).unwrap();
        v.set_sync_config(Some(&config())).unwrap();
    });
    let result = sync_round(&a.vault, &a.backend, &options).await;

    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    assert_eq!(
        sync_state(&a),
        (0, None, 1),
        "the cursor and timestamp stay as the new connection left them"
    );
    assert_eq!(
        a.find("from-b"),
        None,
        "the old round's page is not applied"
    );
    let report = a.sync().await;
    assert_eq!(report.pending_after, 0);
    converge(&a, &b).await;
    assert!(b.find("from-a").is_some());
}

#[tokio::test]
async fn cancelling_during_a_push_drops_its_results_and_the_remaining_chunks() {
    let (server, _clock, a, _b) = two_devices().await;
    for i in 0..150 {
        a.put(host(&format!("many-{i}")));
    }
    let (items, pushes) = (server.item_count(), server.push_calls());
    let last_at = a.v().sync_last_at();

    let options = SyncOptions::default();
    let cancel = options.cancel.clone();
    a.backend.on_push(move || cancel.cancel());
    let result = sync_round(&a.vault, &a.backend, &options).await;
    a.backend.clear_push_hook();

    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    assert_eq!(
        server.push_calls() - pushes,
        1,
        "the second chunk is never sent"
    );
    assert_eq!(server.item_count(), items + 100);
    assert_eq!(
        a.pending(),
        150,
        "results that arrive after cancelling are dropped"
    );
    assert_eq!(a.v().sync_last_at(), last_at);

    let report = a.sync().await;
    assert_eq!((report.conflicts_resolved, report.pending_after), (0, 0));
    assert_eq!(a.v().unreviewed_conflict_count(), 0);
    assert_eq!(server.item_count(), items + 150);
}

#[tokio::test]
async fn password_change_revokes_other_devices_and_they_adopt_the_new_password() {
    let (server, clock, a, b) = two_devices().await;
    change_password_remote(&a.vault, &a.backend, PW, "the new password")
        .await
        .unwrap();

    a.put(host("after-change"));
    a.sync().await;
    assert!(matches!(b.try_sync().await, Err(Error::Unauthorized)));
    assert!(matches!(
        sign_in(&b.vault, &b.backend, PW, b.info()).await,
        Err(Error::WrongPassword)
    ));

    clock.advance(1000);
    sign_in(&b.vault, &b.backend, "the new password", b.info())
        .await
        .unwrap();
    b.sync().await;
    assert!(b.find("after-change").is_some());
    b.v().lock();
    assert!(matches!(b.v().unlock(PW), Err(Error::WrongPassword)));
    b.v().unlock("the new password").unwrap();
    let c = device(&server, &clock, "device-c", false);
    assert!(matches!(
        restore_from_cloud(&c.vault, &c.backend, PW, c.info(), &config()).await,
        Err(Error::WrongPassword)
    ));
    restore_from_cloud(
        &c.vault,
        &c.backend,
        "the new password",
        c.info(),
        &config(),
    )
    .await
    .unwrap();
    c.sync().await;
    assert!(c.find("after-change").is_some());
}

#[tokio::test]
async fn failed_remote_password_change_leaves_both_sides_on_the_old_password() {
    let (server, _clock, a, _b) = two_devices().await;
    server.set_offline(true);
    let err = change_password_remote(&a.vault, &a.backend, PW, "new-pw")
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Offline));
    server.set_offline(false);
    a.v().lock();
    a.v().unlock(PW).unwrap();
    assert!(matches!(a.v().unlock("new-pw"), Err(Error::WrongPassword)));
    assert!(matches!(
        change_password_remote(&a.vault, &a.backend, "wrong", "x").await,
        Err(Error::WrongPassword)
    ));
}

#[tokio::test]
async fn recovery_code_resets_the_password_on_an_existing_device() {
    let server = FakeServer::new();
    let clock = Arc::new(ManualClock::new(T0));
    let (vault, code) = unlocked_vault_on(&clock, PW);
    let a = Dev {
        vault: share(vault),
        backend: FakeBackend::new(&server),
        clock: clock.clone(),
        name: "device-a",
    };
    a.put(host("kept"));
    enable(&a).await;
    let b = device(&server, &clock, "device-b", false);
    restore(&b).await;

    a.v().lock();
    let wrong = RecoveryCode::generate().unwrap().to_string();
    assert!(matches!(
        recover_remote(&a.vault, &a.backend, &wrong, "fresh-pw", a.info()).await,
        Err(Error::WrongRecoveryCode)
    ));
    assert!(matches!(
        recover_remote(&a.vault, &a.backend, "garbage", "fresh-pw", a.info()).await,
        Err(Error::WrongRecoveryCode)
    ));
    a.backend.set_session(None);

    let session = recover_remote(
        &a.vault,
        &a.backend,
        &code.to_string(),
        "fresh-pw",
        a.info(),
    )
    .await
    .unwrap();
    assert!(!session.token.is_empty());
    assert!(a.v().is_unlocked());
    assert!(a.find("kept").is_some());

    a.v().lock();
    assert!(matches!(a.v().unlock(PW), Err(Error::WrongPassword)));
    a.v().unlock("fresh-pw").unwrap();
    assert!(
        matches!(b.try_sync().await, Err(Error::Unauthorized)),
        "other devices were signed out"
    );
    sign_in(&b.vault, &b.backend, "fresh-pw", b.info())
        .await
        .unwrap();
    b.sync().await;
}

#[tokio::test]
async fn recovery_code_restores_a_vault_on_a_fresh_device() {
    let server = FakeServer::new();
    let clock = Arc::new(ManualClock::new(T0));
    let (vault, code) = unlocked_vault_on(&clock, PW);
    let a = Dev {
        vault: share(vault),
        backend: FakeBackend::new(&server),
        clock: clock.clone(),
        name: "device-a",
    };
    a.put(host("from-the-old-laptop"));
    enable(&a).await;

    let fresh = device(&server, &clock, "new-laptop", false);
    recover_remote(
        &fresh.vault,
        &fresh.backend,
        &code.to_string(),
        "chosen-after-loss",
        fresh.info(),
    )
    .await
    .unwrap();
    assert!(fresh.v().is_unlocked());
    assert!(fresh.find("from-the-old-laptop").is_some());
    fresh.v().lock();
    fresh.v().unlock("chosen-after-loss").unwrap();
}

#[tokio::test]
async fn recovery_code_for_a_different_vault_is_refused() {
    let (server, clock, a, _b) = two_devices().await;
    let (other, other_code) = unlocked_vault_on(&clock, "other-pw");
    let dev = Dev {
        vault: share(other),
        backend: FakeBackend::new(&server),
        clock: clock.clone(),
        name: "other",
    };
    assert!(matches!(
        recover_remote(
            &dev.vault,
            &dev.backend,
            &other_code.to_string(),
            "x",
            dev.info()
        )
        .await,
        Err(Error::WrongRecoveryCode)
    ));
    let _ = a;
}

#[tokio::test]
async fn rotating_the_recovery_code_invalidates_the_old_one_remotely() {
    let server = FakeServer::new();
    let clock = Arc::new(ManualClock::new(T0));
    let (vault, old_code) = unlocked_vault_on(&clock, PW);
    let a = Dev {
        vault: share(vault),
        backend: FakeBackend::new(&server),
        clock: clock.clone(),
        name: "device-a",
    };
    enable(&a).await;

    let new_code = rotate_recovery_remote(&a.vault, &a.backend, PW)
        .await
        .unwrap();
    assert_ne!(new_code, old_code);

    let fresh = device(&server, &clock, "fresh", false);
    assert!(matches!(
        recover_remote(
            &fresh.vault,
            &fresh.backend,
            &old_code.to_string(),
            "x",
            fresh.info()
        )
        .await,
        Err(Error::WrongRecoveryCode)
    ));
    recover_remote(
        &fresh.vault,
        &fresh.backend,
        &new_code.to_string(),
        "via-new-code",
        fresh.info(),
    )
    .await
    .unwrap();
    assert!(fresh.v().is_unlocked());
}

#[tokio::test]
async fn device_list_shows_decrypted_names_and_revocation_signs_a_device_out() {
    let (_server, _clock, a, b) = two_devices().await;
    let listed = devices(&a.vault, &a.backend).await.unwrap();
    assert_eq!(listed.len(), 2);
    let mine = listed.iter().find(|d| d.current).unwrap();
    assert_eq!(mine.name.as_deref(), Some("device-a"));
    assert_eq!(mine.platform.as_deref(), Some("test-os"));
    assert_eq!(mine.device_id, a.v().device_id().unwrap());
    let other = listed.iter().find(|d| !d.current).unwrap();
    assert_eq!(
        other.name.as_deref(),
        Some("device-b"),
        "B's name is sealed with the vault key, not the provisional enc_key"
    );

    revoke_device(&a.backend, &other.device_id).await.unwrap();
    assert_eq!(devices(&a.vault, &a.backend).await.unwrap().len(), 1);
    assert!(matches!(b.try_sync().await, Err(Error::Unauthorized)));

    a.v().lock();
    assert!(matches!(
        devices(&a.vault, &a.backend).await,
        Err(Error::Locked)
    ));
}

#[tokio::test]
async fn engine_wrapper_and_persistence_across_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let server = FakeServer::new();
    let clock = Arc::new(ManualClock::new(T0));
    {
        let mut v = Vault::open(&path).unwrap().with_clock(clock.clone());
        v.create_with_params(PW, KdfParams::for_tests()).unwrap();
        v.put(None, host("persisted")).unwrap();
        let vault = share(v);
        let backend = Arc::new(FakeBackend::new(&server));
        enable_sync(
            &vault,
            backend.as_ref(),
            PW,
            Some(SETUP_TOKEN),
            DeviceInfo {
                name: "a".into(),
                platform: "t".into(),
            },
        )
        .await
        .unwrap();
        vault
            .lock()
            .unwrap()
            .set_sync_config(Some(&SyncConfig::Worker {
                url: "https://x.example".into(),
                deployment: None,
            }))
            .unwrap();
        vault
            .lock()
            .unwrap()
            .put(None, host("pending-at-exit"))
            .unwrap();
    }
    let mut v = Vault::open(&path).unwrap().with_clock(clock.clone());
    v.unlock(PW).unwrap();
    assert_eq!(v.pending_count(), 1);
    assert_eq!(
        v.sync_config().unwrap(),
        Some(SyncConfig::Worker {
            url: "https://x.example".into(),
            deployment: None,
        })
    );
    let engine = SyncEngine::new(share(v), Arc::new(FakeBackend::new(&server)));
    sign_in(
        engine.vault(),
        engine.backend().as_ref(),
        PW,
        DeviceInfo {
            name: "a".into(),
            platform: "t".into(),
        },
    )
    .await
    .unwrap();
    let report = engine
        .with_conflict_suffix("（冲突副本）")
        .sync()
        .await
        .unwrap();
    assert_eq!((report.pushed, report.pending_after), (1, 0));
    assert_eq!(server.item_count(), 3);
    let _ = new_id;
}

fn assert_send<T: Send>(_: &T) {}

#[tokio::test]
async fn flows_are_send_so_no_mutex_guard_can_live_across_an_await() {
    // `std::sync::MutexGuard` is `!Send`: if any of these futures held the vault lock while
    // suspended, this would not compile.
    let (_server, _clock, a, _b) = world();
    let vault = &a.vault;
    let backend: &dyn SyncBackend = &a.backend;
    let opts = SyncOptions::default();
    assert_send(&sync_round(vault, backend, &opts));
    assert_send(&enable_sync(vault, backend, PW, None, a.info()));
    assert_send(&restore_from_cloud(vault, backend, PW, a.info(), &config()));
    assert_send(&sign_in(vault, backend, PW, a.info()));
    assert_send(&change_password_remote(vault, backend, PW, "x"));
    assert_send(&rotate_recovery_remote(vault, backend, PW));
    assert_send(&recover_remote(vault, backend, "code", "x", a.info()));
    assert_send(&devices(vault, backend));
    assert_send(&revoke_device(backend, "d"));
    let engine = SyncEngine::new(
        share(Vault::open_in_memory().unwrap()),
        Arc::new(FakeBackend::new(&FakeServer::new())),
    );
    assert_send(&engine.sync());
}

#[tokio::test]
async fn the_vault_is_not_locked_while_waiting_for_the_network() {
    let (_server, clock, a, _b) = two_devices().await;
    clock.advance(1000);
    a.put(host("trigger-a-push"));

    let (during_pull, during_push) = (
        Arc::new(std::sync::atomic::AtomicU8::new(0)),
        Arc::new(std::sync::atomic::AtomicU8::new(0)),
    );
    let (v1, flag1) = (a.vault.clone(), during_pull.clone());
    a.backend.on_next_pull(move || {
        flag1.store(
            if v1.try_lock().is_ok() { 1 } else { 2 },
            std::sync::atomic::Ordering::SeqCst,
        );
    });
    let (v2, flag2) = (a.vault.clone(), during_push.clone());
    a.backend.on_push(move || {
        flag2.store(
            if v2.try_lock().is_ok() { 1 } else { 2 },
            std::sync::atomic::Ordering::SeqCst,
        );
    });
    a.sync().await;
    assert_eq!(
        during_pull.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "vault was locked during pull"
    );
    assert_eq!(
        during_push.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "vault was locked during push"
    );
}

#[tokio::test]
async fn conflict_log_review_and_restoring_the_loser() {
    let (_server, clock, a, b) = two_devices().await;
    let seed = a.find("seed-host").unwrap();
    clock.advance(1000);
    a.rename(&seed, "loser-from-a");
    clock.advance(1000);
    b.rename(&seed, "winner-from-b");
    a.sync().await;
    b.sync().await;
    a.sync().await;
    assert_eq!(a.name_of(&seed).as_deref(), Some("winner-from-b"));

    let id = {
        let log = b.v().conflicts(true).unwrap();
        assert_eq!(log.len(), 1);
        log[0].id
    };
    assert!(matches!(
        b.v().restore_conflict_loser(9999),
        Err(Error::ItemNotFound(_))
    ));

    clock.advance(1000);
    let restored = b.v().restore_conflict_loser(id).unwrap();
    assert_eq!(restored, seed);
    assert_eq!(b.name_of(&seed).as_deref(), Some("loser-from-a"));
    assert_eq!(b.pending(), 1);
    assert_eq!(
        b.v().unreviewed_conflict_count(),
        0,
        "restoring marks the entry reviewed"
    );
    assert!(b.v().conflicts(true).unwrap().is_empty());
    assert_eq!(
        b.v().conflicts(false).unwrap().len(),
        1,
        "the log keeps reviewed entries"
    );
    converge(&a, &b).await;
    assert_eq!(a.name_of(&seed).as_deref(), Some("loser-from-a"));

    clock.advance(1000);
    a.rename(&seed, "second-a");
    clock.advance(1000);
    b.rename(&seed, "second-b");
    a.sync().await;
    b.sync().await;
    let id = b.v().conflicts(true).unwrap()[0].id;
    b.v().mark_conflict_reviewed(id).unwrap();
    assert_eq!(b.v().unreviewed_conflict_count(), 0);
    assert_eq!(
        b.name_of(&seed).as_deref(),
        Some("second-b"),
        "reviewing changes no data"
    );
}

#[tokio::test]
async fn restoring_a_losing_deletion_deletes_the_item_again() {
    let (_server, clock, a, b) = two_devices().await;
    let seed = a.find("seed-host").unwrap();
    clock.advance(1000);
    b.v().delete(&seed).unwrap();
    clock.advance(1000);
    a.rename(&seed, "edited-instead-of-deleted");
    a.sync().await;
    b.sync().await;
    assert_eq!(
        b.name_of(&seed).as_deref(),
        Some("edited-instead-of-deleted")
    );
    let entry = b.v().conflicts(false).unwrap().remove(0);
    assert!(entry.local_deleted && !entry.remote_deleted);
    assert_eq!(entry.resolution, Resolution::RemoteWins);
    assert!(entry.local.is_none(), "a deletion has no content to show");
    assert_eq!(
        entry.remote.as_ref().unwrap().display_name(),
        "edited-instead-of-deleted"
    );

    clock.advance(1000);
    b.v().restore_conflict_loser(entry.id).unwrap();
    assert!(b.v().get(&seed).is_none());
    converge(&a, &b).await;
    assert!(a.v().get(&seed).is_none());
}

fn conversation(title: &str) -> Item {
    Item::AiConversation(AiConversation {
        title: title.into(),
        ..AiConversation::default()
    })
}

fn user_entry(n: usize, text: &str) -> String {
    serde_json::to_string(&serde_json::json!({"created_at": n, "role": "user", "text": text}))
        .unwrap()
}

fn entries(dev: &Dev, conversation_id: &str) -> Vec<(String, String)> {
    dev.v()
        .ai_entries(conversation_id)
        .unwrap()
        .into_iter()
        .map(|e| (e.entry_id, e.json.as_str().to_owned()))
        .collect()
}

fn parts_of(dev: &Dev, conversation_id: &str) -> Vec<(String, String)> {
    dev.v()
        .items()
        .filter_map(|(id, item)| {
            item.as_ai_message()
                .filter(|m| m.conversation_id == conversation_id)
                .map(|m| (id.to_owned(), m.data.clone()))
        })
        .collect()
}

#[tokio::test]
async fn entries_that_two_devices_append_merge_in_entry_id_order() {
    let (_server, clock, a, b) = two_devices().await;
    let conv = a.put(conversation("shared"));
    converge(&a, &b).await;
    assert!(b.v().get(&conv).is_some());

    let big = user_entry(4, &"a \"quoted\" 日本語 😀\n".repeat(9_000));
    assert!(big.len() > 200 * 1024);
    let script = [
        (&a, user_entry(1, "a1")),
        (&b, user_entry(2, "b1")),
        (&a, user_entry(3, "a2")),
        (&b, big),
        (&a, user_entry(5, "a3")),
        (&b, user_entry(6, "b2")),
    ];
    let mut expected = Vec::new();
    for (dev, json) in script {
        clock.advance(10);
        let id = dev.v().ai_append_entry(&conv, &json).unwrap();
        expected.push((id, json));
    }
    assert!(expected.windows(2).all(|w| w[0].0 < w[1].0));
    assert_eq!(entries(&a, &conv).len(), 3, "a sees only its own entries");
    assert_eq!(entries(&b, &conv).len(), 3, "b sees only its own entries");

    converge(&a, &b).await;
    assert_eq!(entries(&a, &conv), expected);
    assert_eq!(entries(&b, &conv), expected);
    assert!(parts_of(&a, &conv).len() >= 3 + 5);
    for dev in [&a, &b] {
        assert!(parts_of(dev, &conv).iter().all(|(_, data)| data.is_empty()));
        assert_eq!(dev.pending(), 0);
    }

    clock.advance(10);
    let next = b.v().ai_append_entry(&conv, &user_entry(7, "b3")).unwrap();
    assert!(next > expected.last().unwrap().0);
    converge(&a, &b).await;
    assert_eq!(entries(&a, &conv).last().unwrap().0, next);
    assert_eq!(entries(&a, &conv), entries(&b, &conv));
}

#[tokio::test]
async fn a_conversations_thinking_level_syncs_with_it() {
    let (_server, clock, a, b) = two_devices().await;
    let conv = a.put(conversation("levels"));
    converge(&a, &b).await;
    let effort = |dev: &Dev| {
        dev.v()
            .get(&conv)
            .unwrap()
            .as_ai_conversation()
            .unwrap()
            .effort
    };
    assert_eq!(effort(&b), None);

    clock.advance(1_000);
    a.edit(&conv, |item| {
        if let Item::AiConversation(c) = item {
            c.effort = Some(AiEffort::Max);
        }
    });
    converge(&a, &b).await;
    assert_eq!(effort(&b), Some(AiEffort::Max));

    clock.advance(1_000);
    b.edit(&conv, |item| {
        if let Item::AiConversation(c) = item {
            c.effort = None;
        }
    });
    converge(&a, &b).await;
    assert_eq!(effort(&a), None);
    assert_eq!(effort(&b), None);
}

#[tokio::test]
async fn a_restored_device_keeps_headers_in_memory_and_reads_entries_from_its_store() {
    let (server, clock, a, b) = world();
    let conv = a.put(conversation("history"));
    let mut expected = Vec::new();
    for (n, text) in [
        (1, "first".to_owned()),
        (2, "x\"y 日".repeat(20_000)),
        (3, "last".to_owned()),
    ] {
        clock.advance(10);
        let json = user_entry(n, &text);
        let id = a.v().ai_append_entry(&conv, &json).unwrap();
        expected.push((id, json));
    }
    enable(&a).await;
    assert!(!server.dump().contains("first"));

    restore(&b).await;
    assert_eq!(entries(&b, &conv), expected);
    let parts = parts_of(&b, &conv);
    assert!(parts.len() > 3, "{} parts", parts.len());
    assert!(
        parts.iter().all(|(_, data)| data.is_empty()),
        "after a sync pull"
    );
    assert_eq!(a.snapshot(), b.snapshot());

    b.v().lock();
    b.v().unlock(PW).unwrap();
    assert!(parts_of(&b, &conv).iter().all(|(_, data)| data.is_empty()));
    assert_eq!(entries(&b, &conv), expected);
}

#[tokio::test]
async fn deleting_a_conversation_syncs_a_tombstone_for_every_part() {
    let (server, clock, a, b) = two_devices().await;
    let conv = a.put(conversation("doomed"));
    let keep = a.put(conversation("kept"));
    for (n, text) in [
        (1, "one".to_owned()),
        (2, "z\"".repeat(30_000)),
        (3, "three".to_owned()),
    ] {
        clock.advance(10);
        a.v().ai_append_entry(&conv, &user_entry(n, &text)).unwrap();
    }
    a.v()
        .ai_append_entry(&keep, &user_entry(4, "stays"))
        .unwrap();
    converge(&a, &b).await;
    let mut ids: Vec<String> = parts_of(&b, &conv).into_iter().map(|(id, _)| id).collect();
    assert!(ids.len() >= 4, "{} parts", ids.len());
    ids.push(conv.clone());

    clock.advance(1_000);
    a.v().ai_delete_conversation(&conv).unwrap();
    converge(&a, &b).await;
    for id in &ids {
        let on_server = server.item(id).unwrap();
        assert!(on_server.deleted && on_server.envelope.is_none(), "{id}");
        assert!(b.v().get(id).is_none(), "{id}");
    }
    assert!(entries(&b, &conv).is_empty());
    assert_eq!(entries(&b, &keep).len(), 1);
    assert_eq!(entries(&a, &keep), entries(&b, &keep));
}

#[tokio::test]
async fn parts_added_to_a_conversation_deleted_elsewhere_are_deleted_after_the_pull() {
    let (server, clock, a, b) = two_devices().await;
    let conv = a.put(conversation("raced"));
    a.v().ai_append_entry(&conv, &user_entry(1, "old")).unwrap();
    converge(&a, &b).await;

    clock.advance(1_000);
    a.v().ai_delete_conversation(&conv).unwrap();
    a.sync().await;
    clock.advance(1_000);
    b.v()
        .ai_append_entry(&conv, &user_entry(2, "late"))
        .unwrap();
    let late: Vec<String> = parts_of(&b, &conv)
        .into_iter()
        .map(|(id, _)| id)
        .filter(|id| server.item(id).is_none())
        .collect();
    assert_eq!(late.len(), 1);

    b.sync().await;
    assert!(parts_of(&b, &conv).is_empty());
    let on_server = server.item(&late[0]).unwrap();
    assert!(on_server.deleted && on_server.envelope.is_none());
    converge(&a, &b).await;
    for dev in [&a, &b] {
        assert!(dev.v().get(&conv).is_none());
        assert!(parts_of(dev, &conv).is_empty());
        assert!(entries(dev, &conv).is_empty());
    }
}

#[tokio::test]
async fn parts_whose_conversation_has_not_arrived_yet_are_kept() {
    let (server, clock, a, b) = two_devices().await;
    let conv = a.put(conversation("paged"));
    a.v()
        .ai_append_entry(&conv, &user_entry(1, "first"))
        .unwrap();
    a.sync().await;
    clock.advance(1_000);
    a.edit(&conv, |item| {
        if let Item::AiConversation(c) = item {
            c.title = "paged, renamed".into();
        }
    });
    a.sync().await;

    server.set_pull_page_cap(1);
    let cloud = server.clone();
    b.backend.on_next_pull(move || cloud.set_offline(true));
    assert!(b.try_sync().await.is_err());
    assert!(b.v().get(&conv).is_none());
    assert_eq!(parts_of(&b, &conv).len(), 1);
    assert_eq!(b.v().ai_sweep_orphaned_parts().unwrap(), 0);
    assert_eq!(parts_of(&b, &conv).len(), 1);
    assert_eq!(b.pending(), 0);

    server.set_offline(false);
    converge(&a, &b).await;
    assert_eq!(entries(&b, &conv).len(), 1);
    assert_eq!(entries(&b, &conv), entries(&a, &conv));
}

#[tokio::test]
async fn a_message_part_in_the_conflict_log_has_no_data_and_restoring_it_keeps_its_data() {
    let (_server, clock, a, b) = two_devices().await;
    let conv = a.put(conversation("c"));
    converge(&a, &b).await;

    let id = new_id();
    let part = |data: &str| {
        Item::AiMessage(AiMessage {
            conversation_id: conv.clone(),
            entry_id: "0192f0aa-1111-7000-8000-000000000001".into(),
            part: 0,
            part_count: 1,
            data: data.into(),
            ..AiMessage::default()
        })
    };
    clock.advance(1_000);
    a.v().put(Some(&id), part("from-a")).unwrap();
    clock.advance(1_000);
    b.v().put(Some(&id), part("from-b")).unwrap();
    a.sync().await;
    let report = b.sync().await;
    assert_eq!(report.conflicts_resolved, 1);

    let entry = b.v().conflicts(false).unwrap().remove(0);
    assert_eq!(entry.resolution, Resolution::LocalWins);
    for side in [&entry.local, &entry.remote] {
        let message = side.as_ref().unwrap().as_ai_message().unwrap();
        assert_eq!(message.entry_id, "0192f0aa-1111-7000-8000-000000000001");
        assert_eq!(message.data, "", "the conflict view carries no data");
    }
    assert_eq!(entries(&b, &conv)[0].1, "from-b");

    clock.advance(1_000);
    b.v().restore_conflict_loser(entry.id).unwrap();
    assert_eq!(
        entries(&b, &conv)[0].1,
        "from-a",
        "restoring writes the data back"
    );
    assert!(parts_of(&b, &conv).iter().all(|(_, data)| data.is_empty()));
    converge(&a, &b).await;
    assert_eq!(entries(&a, &conv)[0].1, "from-a");
}

#[tokio::test]
async fn a_failed_round_still_reports_what_it_pulled() {
    let (server, _clock, a, b) = two_devices().await;
    a.put(host("from-a"));
    a.sync().await;
    b.put(host("from-b"));
    server.lose_next_push_response();

    let mut report = SyncReport::default();
    let result = sync_round_into(&b.vault, &b.backend, &SyncOptions::default(), &mut report).await;

    assert!(matches!(result, Err(Error::Offline)));
    assert_eq!(report.pulled, 1);
    assert!(report.changed_items());
    assert!(b.names().contains(&"from-a".to_owned()));
}

#[tokio::test]
async fn a_round_with_nothing_new_changes_no_items() {
    let (_server, _clock, a, b) = two_devices().await;
    a.put(host("from-a"));
    let pushed = a.sync().await;
    assert!(
        !pushed.changed_items(),
        "pushing alone changes nothing here"
    );
    assert!(b.sync().await.changed_items());
    assert!(!b.sync().await.changed_items());
}

#[tokio::test]
async fn empty_pull_page_writes_only_sync_last_at_while_echoes_still_advance_cursor() {
    let (server, clock, a, b) = two_devices().await;
    converge(&a, &b).await;

    // Empty pull page on an up-to-date device: skip meta.sync_cursor and write only sync_last_at.
    clock.advance(5_000);
    let cursor_before = a.v().sync_cursor().unwrap();
    let last_at_before = a.v().sync_last_at();
    let changes_before = a.v().store_total_changes();
    let empty = a.sync().await;
    assert_eq!(
        (empty.pulled, empty.pushed, empty.conflicts_resolved),
        (0, 0, 0)
    );
    assert_eq!(a.v().sync_cursor().unwrap(), cursor_before);
    assert!(a.v().sync_last_at() > last_at_before);
    assert_eq!(
        a.v().store_total_changes() - changes_before,
        1,
        "an empty round should only write sync_last_at"
    );

    // Push a local item so the next pull returns only this device's own echo (pulled == 0).
    clock.advance(1_000);
    a.put(host("echo-test"));
    let pushed = a.sync().await;
    assert_eq!((pushed.pulled, pushed.pushed), (0, 1));
    assert!(a.v().sync_cursor().unwrap() < server.current_seq());

    clock.advance(5_000);
    let changes_before = a.v().store_total_changes();
    let echo = a.sync().await;
    assert_eq!((echo.pulled, echo.pushed), (0, 0));
    assert_eq!(
        a.v().sync_cursor().unwrap(),
        server.current_seq(),
        "own echoes must still advance sync_cursor"
    );
    assert_eq!(
        a.v().store_total_changes() - changes_before,
        2,
        "echo round writes sync_cursor and sync_last_at"
    );

    // The next round sees an empty page again and writes only sync_last_at.
    clock.advance(5_000);
    let changes_before = a.v().store_total_changes();
    a.sync().await;
    assert_eq!(a.v().store_total_changes() - changes_before, 1);

    // A fresh device's initial pull against an empty server leaves sync_cursor unset while still
    // recording sync_last_at; the next round pulls its own settings echo and advances the cursor.
    let (_empty_server, _empty_clock, fresh, _) = world();
    enable(&fresh).await;
    assert_eq!(fresh.v().sync_cursor_raw().unwrap(), None);
    assert!(fresh.v().sync_last_at().is_some());
    let fresh_report = fresh.sync().await;
    assert_eq!((fresh_report.pulled, fresh_report.pushed), (0, 0));
    assert_eq!(fresh.v().sync_cursor_raw().unwrap().as_deref(), Some("1"));
    let fresh_changes = fresh.v().store_total_changes();
    fresh.sync().await;
    assert_eq!(fresh.v().store_total_changes() - fresh_changes, 1);
}

#[tokio::test]
async fn orphan_sweep_runs_only_after_pull_or_with_pending_ai_rows() {
    use crate::vault_snapshots::SnapshotKey;

    let (_server, clock, a, b) = two_devices().await;
    let conv = a.put(conversation("sweep-gate"));
    a.v()
        .ai_append_entry(&conv, &user_entry(1, "hello"))
        .unwrap();
    converge(&a, &b).await;

    let add_orphan_snapshot = |dev: &Dev, id: &str| {
        dev.v()
            .ai_put_file_snapshot(
                &SnapshotKey {
                    conversation_id: &conv,
                    response_id: "missing-response",
                    tool_call_id: id,
                },
                "meta",
                "content",
            )
            .unwrap();
    };
    add_orphan_snapshot(&b, "orphan-1");
    assert_eq!(b.v().ai_file_snapshots(&conv).unwrap().len(), 1);

    // Empty round: orphan sweep is skipped.
    b.sync().await;
    assert_eq!(b.v().ai_file_snapshots(&conv).unwrap().len(), 1);

    // Pending non-AI row: orphan sweep is still skipped.
    clock.advance(1_000);
    b.put(host("non-ai"));
    b.sync().await;
    assert_eq!(b.v().ai_file_snapshots(&conv).unwrap().len(), 1);

    // Echo-only pull of that non-AI row: orphan sweep is still skipped.
    b.sync().await;
    assert_eq!(b.v().ai_file_snapshots(&conv).unwrap().len(), 1);

    // Pending AI row on an empty pull: orphan sweep runs.
    clock.advance(1_000);
    b.v()
        .ai_append_entry(&conv, &user_entry(2, "trigger"))
        .unwrap();
    b.sync().await;
    assert!(b.v().ai_file_snapshots(&conv).unwrap().is_empty());

    // Pulling remote changes: orphan sweep runs even with no pending local rows.
    converge(&a, &b).await;
    add_orphan_snapshot(&b, "orphan-2");
    assert_eq!(b.v().ai_file_snapshots(&conv).unwrap().len(), 1);
    clock.advance(1_000);
    a.put(host("from-a"));
    a.sync().await;
    b.sync().await;
    assert!(b.v().ai_file_snapshots(&conv).unwrap().is_empty());
}

#[tokio::test]
async fn late_local_ai_part_for_already_tombstoned_conversation_is_swept_on_empty_pull() {
    let (server, clock, a, b) = two_devices().await;
    let conv = a.put(conversation("gone"));
    a.v()
        .ai_append_entry(&conv, &user_entry(1, "first"))
        .unwrap();
    converge(&a, &b).await;

    clock.advance(1_000);
    a.v().ai_delete_conversation(&conv).unwrap();
    converge(&a, &b).await;

    // A late message part written after the conversation tombstone arrived is pending on an empty
    // pull, so the sweep must still run and tombstone it before pushing.
    clock.advance(1_000);
    let late = b.put(Item::AiMessage(AiMessage {
        conversation_id: conv.clone(),
        entry_id: "0192f0aa-1111-7000-8000-000000000099".into(),
        part: 0,
        part_count: 1,
        data: "late-orphan".into(),
        ..AiMessage::default()
    }));

    let report = b.sync().await;
    assert_eq!(report.pulled, 0);
    assert!(parts_of(&b, &conv).is_empty());
    let on_server = server.item(&late).unwrap();
    assert!(on_server.deleted && on_server.envelope.is_none());
}

#[tokio::test]
async fn locking_during_empty_pull_returns_locked_without_writing_sync_last_at() {
    let (_server, clock, a, b) = two_devices().await;
    converge(&a, &b).await;
    let last_at = a.v().sync_last_at();

    clock.advance(5_000);
    let vault = Arc::clone(&a.vault);
    a.backend.on_next_pull(move || vault.lock().unwrap().lock());

    assert!(matches!(a.try_sync().await, Err(Error::Locked)));
    assert_eq!(a.v().sync_last_at(), last_at);
}

#[tokio::test]
async fn ai_only_pulls_report_ai_scope_while_non_ai_and_mixed_pulls_report_all() {
    let (_server, clock, a, b) = two_devices().await;
    converge(&a, &b).await;

    // Conversation + message part + memory: strictly AI scope.
    let conv = a.put(conversation("chat"));
    a.v()
        .ai_append_entry(&conv, &user_entry(1, "hello"))
        .unwrap();
    a.put(Item::AiMemory(AiMemory {
        name: "note".into(),
        content: "remember this".into(),
        ..AiMemory::default()
    }));
    a.sync().await;
    let ai_pull = b.sync().await;
    assert!(ai_pull.changed_items());
    assert!(ai_pull.changed_ai_only());

    // Deleting an AI conversation stays within AI scope.
    clock.advance(1_000);
    a.v().ai_delete_conversation(&conv).unwrap();
    a.sync().await;
    let ai_delete = b.sync().await;
    assert!(ai_delete.changed_items());
    assert!(ai_delete.changed_ai_only());

    // Mixed pull (AI conversation + host) widens to full scope.
    clock.advance(1_000);
    let conv2 = a.put(conversation("chat-2"));
    let host_id = a.put(host("web"));
    a.sync().await;
    let mixed = b.sync().await;
    assert!(mixed.changed_items());
    assert!(!mixed.changed_ai_only());
    assert!(b.v().get(&conv2).is_some());

    // Deleting a non-AI item (host) widens to full scope.
    clock.advance(1_000);
    a.v().delete(&host_id).unwrap();
    a.sync().await;
    let host_delete = b.sync().await;
    assert!(host_delete.changed_items());
    assert!(!host_delete.changed_ai_only());

    // AI providers and MCP servers live outside AI-only scope so catalogs and MCP reload.
    clock.advance(1_000);
    a.put(Item::AiProvider(AiProvider {
        name: "openai".into(),
        ..AiProvider::default()
    }));
    a.sync().await;
    let provider_pull = b.sync().await;
    assert!(provider_pull.changed_items());
    assert!(!provider_pull.changed_ai_only());

    clock.advance(1_000);
    a.put(Item::McpServer(McpServer {
        name: "docs".into(),
        ..McpServer::default()
    }));
    a.sync().await;
    let mcp_pull = b.sync().await;
    assert!(mcp_pull.changed_items());
    assert!(!mcp_pull.changed_ai_only());
}
