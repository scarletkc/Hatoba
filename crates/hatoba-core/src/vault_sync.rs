use zeroize::Zeroizing;

use crate::crypto::{self, Aad, Key32, VaultCipher, unwrap_key};
use crate::error::{Error, Result};
use crate::model::{Item, SETTINGS_ID};
use crate::store::{ItemRow, KeyMeta, StoreOps, StoreTx, meta};
use crate::sync::SyncConfig;
use crate::sync::backend::{RemoteItem, VaultMeta};
use crate::sync::engine::remote_row;
use crate::vault::{Vault, decode_envelope, decode_envelope_with_cipher, seal_item};
use crate::vault_items::ItemMap;
use crate::vault_keys::{init_vault_meta, seal_vault_check};
use crate::vault_local::SealedLocal;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalMeta {
    pub schema_version: u32,
    pub kdf_salt: String,
    pub kdf_params: String,
    pub protected_vault_key: String,
    pub recovery_vault_key: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RefreshSummary {
    pub skipped: u32,
    /// At least one touched item was outside [`Item::is_ai_data`] (or could not be decrypted).
    pub touched_non_ai: bool,
}

/// One item written during a sync transaction, carried back so the post-commit refresh updates the
/// in-memory item map without re-reading SQLite or re-decrypting items already decoded.
pub(crate) enum SyncTouched {
    Row {
        id: String,
        envelope: Option<String>,
    },
    Decoded {
        id: String,
        item: Box<Item>,
    },
}

fn apply_touched(
    cipher: &VaultCipher,
    scratch: &mut Zeroizing<Vec<u8>>,
    items: &mut ItemMap,
    touched: SyncTouched,
    summary: &mut RefreshSummary,
) {
    match touched {
        SyncTouched::Decoded { id, mut item } => {
            item.strip_message_data();
            let is_ai = item.is_ai_data();
            let prev = items.insert(id, *item);
            if !is_ai || prev.is_some_and(|p| !p.is_ai_data()) {
                summary.touched_non_ai = true;
            }
        }
        SyncTouched::Row {
            id,
            envelope: Some(env),
        } => match decode_envelope_with_cipher(
            cipher,
            &id,
            &env,
            scratch,
            Item::from_plaintext_stripped,
        ) {
            Ok(item) => {
                let is_ai = item.is_ai_data();
                let prev = items.insert(id, item);
                if !is_ai || prev.is_some_and(|p| !p.is_ai_data()) {
                    summary.touched_non_ai = true;
                }
            }
            Err(_) => {
                tracing::warn!(item_id = %id, "item could not be decrypted; skipping");
                items.remove(&id);
                summary.skipped += 1;
                summary.touched_non_ai = true;
            }
        },
        SyncTouched::Row { id, envelope: None } => {
            if items.remove(&id).is_some_and(|prev| !prev.is_ai_data()) {
                summary.touched_non_ai = true;
            }
        }
    }
}

pub(crate) struct SetupMaterial {
    pub(crate) meta: LocalMeta,
    pub(crate) auth_key: Key32,
    pub(crate) recovery_auth: Key32,
    pub(crate) vault_key: Key32,
    pub(crate) device_id: String,
}

fn opens_as_settings(vault_key: &[u8; 32], remote: &RemoteItem) -> bool {
    remote
        .envelope
        .as_deref()
        .filter(|_| !remote.deleted)
        .is_some_and(|env| {
            matches!(
                decode_envelope(vault_key, SETTINGS_ID, env),
                Ok(Item::Settings(_))
            )
        })
}

/// This device's settings for a cloud vault that has none yet (flow C), dated at the epoch:
/// older than the settings of any of the cloud vault's own devices, which therefore win over them
/// whenever they arrive (§6.4).
fn fallback_settings_row(vault_key: &[u8; 32], settings: &Item) -> Result<ItemRow> {
    let mut item = settings.clone();
    item.set_updated_at(0);
    Ok(ItemRow::live(
        SETTINGS_ID.to_owned(),
        seal_item(vault_key, SETTINGS_ID, &item)?.to_json(),
        0,
        0,
    ))
}

/// Drops this device's sealed recovery secret unless `recovery_vault_key`, the remote's
/// recovery wrapper about to be stored, is the one stored now: only the same recovery code keeps
/// the secret valid. A code rotated elsewhere, or another vault, whose wrapper never matches,
/// makes it stale.
fn drop_stale_recovery_auth(tx: &impl StoreOps, recovery_vault_key: &str) -> Result<()> {
    if tx.get_meta(meta::RECOVERY_VAULT_KEY)?.as_deref() != Some(recovery_vault_key) {
        tx.delete_meta(meta::RECOVERY_AUTH_SEALED)?;
    }
    Ok(())
}

fn remote_key_meta(remote: &VaultMeta) -> KeyMeta {
    KeyMeta {
        kdf_salt: remote.kdf_salt.clone(),
        kdf_params: remote.kdf_params.clone(),
        protected_vault_key: remote.protected_vault_key.clone(),
        recovery_vault_key: remote.recovery_vault_key.clone(),
    }
}

fn write_remote_key_meta(tx: &impl StoreOps, remote: &VaultMeta) -> Result<()> {
    remote_key_meta(remote).write(tx)
}

/// `remote`'s key metadata, the newer of the two schema versions, and `check`, sealed with
/// `remote`'s vault key.
fn write_remote_vault_meta(tx: &impl StoreOps, remote: &VaultMeta, check: &str) -> Result<()> {
    tx.set_meta(
        meta::SCHEMA_VERSION,
        &crate::store::SCHEMA_VERSION
            .max(remote.schema_version)
            .to_string(),
    )?;
    write_remote_key_meta(tx, remote)?;
    tx.set_meta(meta::VAULT_CHECK, check)
}

/// Records `remote` as the one that the revisions and the pull cursor belong to from now on.
fn write_remote_identity(tx: &impl StoreOps, remote: &VaultMeta) -> Result<()> {
    match remote.created_at {
        Some(at) => tx.set_meta(meta::SYNC_REMOTE_CREATED_AT, &at.to_string()),
        None => tx.delete_meta(meta::SYNC_REMOTE_CREATED_AT),
    }
}

impl Vault {
    pub fn sync_config(&self) -> Result<Option<SyncConfig>> {
        match self.store.get_meta(meta::SYNC_BACKEND)? {
            Some(json) => Ok(Some(
                serde_json::from_str(&json).map_err(|_| Error::Format("sync_backend".into()))?,
            )),
            None => Ok(None),
        }
    }

    /// Clearing also resets the pull cursor and turns automatic sync back on, and keeps the
    /// revisions and which remote they came from, for a join back into that remote. Either way the
    /// server is no longer known to be self-hosted until it answers again.
    pub fn set_sync_config(&mut self, config: Option<&SyncConfig>) -> Result<()> {
        match config {
            Some(c) => {
                let json = serde_json::to_string(c)?;
                self.store.transaction(|tx| {
                    tx.set_meta(meta::SYNC_BACKEND, &json)?;
                    tx.delete_meta(meta::SYNC_SELF_HOSTED)
                })
            }
            None => self.store.transaction(|tx| {
                tx.delete_meta(meta::SYNC_BACKEND)?;
                tx.delete_meta(meta::SYNC_CURSOR)?;
                tx.delete_meta(meta::SYNC_LAST_AT)?;
                tx.delete_meta(meta::SYNC_AUTO_OFF)?;
                tx.delete_meta(meta::SYNC_SELF_HOSTED)
            }),
        }
    }

    /// The sync server's `/v1/health` last said it is self-hosted. Kept so the app names it
    /// correctly before it answers again, such as when it starts offline.
    #[must_use]
    pub fn sync_self_hosted(&self) -> bool {
        self.store
            .get_meta(meta::SYNC_SELF_HOSTED)
            .ok()
            .flatten()
            .is_some_and(|v| v == "1")
    }

    pub fn set_sync_self_hosted(&mut self, self_hosted: bool) -> Result<()> {
        if self_hosted {
            self.store.set_meta(meta::SYNC_SELF_HOSTED, "1")
        } else {
            self.store.delete_meta(meta::SYNC_SELF_HOSTED)
        }
    }

    /// Whether this device syncs by itself, and not only when asked to.
    #[must_use]
    pub fn sync_auto(&self) -> bool {
        self.store
            .get_meta(meta::SYNC_AUTO_OFF)
            .ok()
            .flatten()
            .is_none()
    }

    pub fn set_sync_auto(&mut self, auto: bool) -> Result<()> {
        if auto {
            self.store.delete_meta(meta::SYNC_AUTO_OFF)
        } else {
            self.store.set_meta(meta::SYNC_AUTO_OFF, "1")
        }
    }

    pub fn sync_cursor(&self) -> Result<u64> {
        let n = self.store.get_meta_i64(meta::SYNC_CURSOR)?.unwrap_or(0);
        Ok(u64::try_from(n).unwrap_or(0))
    }

    #[must_use]
    pub fn sync_last_at(&self) -> Option<i64> {
        self.store.get_meta_i64(meta::SYNC_LAST_AT).ok().flatten()
    }

    pub fn try_pending_count(&self) -> Result<u64> {
        self.store.dirty_count()
    }

    #[must_use]
    pub fn pending_count(&self) -> u64 {
        self.try_pending_count().unwrap_or(0)
    }

    pub fn local_meta(&self) -> Result<LocalMeta> {
        let schema_version =
            u32::try_from(self.store.get_meta_i64(meta::SCHEMA_VERSION)?.unwrap_or(1)).unwrap_or(1);
        let keys = KeyMeta::read(&self.store)?;
        Ok(LocalMeta {
            schema_version,
            kdf_salt: keys.kdf_salt,
            kdf_params: keys.kdf_params,
            protected_vault_key: keys.protected_vault_key,
            recovery_vault_key: keys.recovery_vault_key,
        })
    }

    /// Includes the `recovery_auth` that was sealed under the vault key at creation.
    pub(crate) fn sync_setup_material(&self, password: &str) -> Result<SetupMaterial> {
        let (keys, vault_key) = self.unwrap_with_password(password)?;
        let sealed = self
            .store
            .get_meta(meta::RECOVERY_AUTH_SEALED)?
            .ok_or(Error::RecoveryMaterialMissing)?;
        let recovery_auth = unwrap_key(&vault_key, &Aad::RECOVERY_AUTH, &sealed)?;
        Ok(SetupMaterial {
            meta: self.local_meta()?,
            auth_key: keys.auth_key,
            recovery_auth,
            vault_key,
            device_id: self.device_id()?,
        })
    }

    pub(crate) fn record_sync_completed(&mut self) -> Result<()> {
        let now = self.clock.now_ms();
        self.store.set_meta(meta::SYNC_LAST_AT, &now.to_string())
    }

    #[cfg(test)]
    pub(crate) fn dirty_rows(&self) -> Result<Vec<ItemRow>> {
        self.store.dirty_rows()
    }

    pub(crate) fn dirty_ids(&self) -> Result<Vec<(String, bool)>> {
        self.store.dirty_ids()
    }

    /// The rows of `ids` that still have something to push, recorded as sent.
    pub(crate) fn take_rows_to_push(&mut self, ids: &[&str]) -> Result<Vec<ItemRow>> {
        self.store.transaction(|tx| {
            let mut rows = tx.item_rows_by_ids(ids)?;
            rows.retain(|r| r.dirty);
            tx.mark_sent(&rows)?;
            Ok(rows)
        })
    }

    /// Whether any pending local change is an AI conversation, message part, or deletion that
    /// could leave orphaned parts or snapshots behind.
    pub(crate) fn has_pending_ai_rows(&self) -> Result<bool> {
        for (id, deleted) in self.store.dirty_ids()? {
            if deleted
                || matches!(
                    self.get(&id),
                    Some(Item::AiConversation(_) | Item::AiMessage(_))
                )
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Marks every stored item dirty at revision 0 and clears `sync_cursor`, so the next sync
    /// round uploads the whole vault to a fresh remote (flow A).
    pub(crate) fn queue_all_for_upload(&mut self) -> Result<()> {
        self.store.transaction(|tx| {
            tx.mark_all_dirty_for_upload()?;
            tx.delete_meta(meta::SYNC_CURSOR)
        })
    }

    /// Whether syncing with `remote` can go on from this vault's revisions: it is the remote they
    /// came from. A remote that does not say when it was set up never is.
    fn resumes(&self, remote: &VaultMeta) -> Result<bool> {
        let known = self.store.get_meta_i64(meta::SYNC_REMOTE_CREATED_AT)?;
        Ok(remote.created_at.is_some() && remote.created_at == known)
    }

    pub(crate) fn knows_sync_remote(&self) -> Result<bool> {
        Ok(self
            .store
            .get_meta_i64(meta::SYNC_REMOTE_CREATED_AT)?
            .is_some())
    }

    /// Flow A, once `remote` is known to hold this vault. Unless the revisions and the cursor
    /// came from it, they mean nothing to it: every item is queued again and the pull starts
    /// over, which changes nothing for a vault that was just queued for a new remote.
    pub(crate) fn start_syncing_with(&mut self, remote: &VaultMeta) -> Result<()> {
        let resume = self.resumes(remote)?;
        self.store.transaction(|tx| {
            if !resume {
                tx.mark_all_dirty_for_upload()?;
                tx.delete_meta(meta::SYNC_CURSOR)?;
            }
            write_remote_identity(tx, remote)
        })
    }

    /// For a vault that signs in again to the remote it is set up with. That remote refused the
    /// session, so only the `created_at` kept from it shows that it is still the one the revisions
    /// and the cursor came from. Otherwise, as with a server that was set up again at the same
    /// address or a vault that kept none, every item is queued again and the pull starts over, as
    /// a join gives it. A remote that does not say is taken to be the same one.
    pub(crate) fn sign_in_to(&mut self, remote: &VaultMeta) -> Result<()> {
        if remote.created_at.is_none() || self.resumes(remote)? {
            return Ok(());
        }
        self.store.transaction(|tx| {
            tx.mark_all_dirty_for_upload()?;
            tx.delete_meta(meta::SYNC_CURSOR)?;
            write_remote_identity(tx, remote)
        })
    }

    /// Records `remote`, which answered over the connection this vault's rounds use, as the one
    /// its revisions came from, for a vault that kept none.
    pub(crate) fn learn_sync_remote(&mut self, remote: &VaultMeta) -> Result<()> {
        if remote.created_at.is_none() || self.knows_sync_remote()? {
            return Ok(());
        }
        self.store
            .transaction(|tx| write_remote_identity(tx, remote))
    }

    /// Runs `f` inside one store transaction with the vault key and current clock reading, then
    /// updates every touched item in the decrypted item map after commit.
    ///
    /// Tombstoned or missing rows leave the map; rows that fail to decrypt are logged (id only),
    /// removed from the map and counted in the returned `skipped` count.
    pub(crate) fn sync_transaction<T>(
        &mut self,
        f: impl FnOnce(&StoreTx<'_>, &[u8; 32], i64) -> Result<(Vec<SyncTouched>, T)>,
    ) -> Result<(RefreshSummary, T)> {
        let now = self.clock.now_ms();
        let Self {
            store, unlocked, ..
        } = self;
        let unlocked = unlocked.as_mut().ok_or(Error::Locked)?;
        let key = &unlocked.vault_key;
        let (touched, out) = store.transaction(|tx| f(tx, key, now))?;
        let mut summary = RefreshSummary::default();
        if !touched.is_empty() {
            let cipher = VaultCipher::new(key);
            let mut scratch = Zeroizing::new(Vec::new());
            for item in touched {
                apply_touched(
                    &cipher,
                    &mut scratch,
                    &mut unlocked.items,
                    item,
                    &mut summary,
                );
            }
        }
        Ok((summary, out))
    }

    #[cfg(test)]
    pub(crate) fn item_row(&self, id: &str) -> Result<Option<ItemRow>> {
        self.store.item_row(id)
    }

    #[cfg(test)]
    pub(crate) fn store_total_changes(&self) -> u64 {
        self.store.total_changes()
    }

    #[cfg(test)]
    pub(crate) fn sync_cursor_raw(&self) -> Result<Option<String>> {
        self.store.get_meta(meta::SYNC_CURSOR)
    }

    /// Installs the metadata of a remote vault into an empty local database and unlocks with
    /// the already-unwrapped vault key (flow B). A sync backend is recorded in the same
    /// transaction, so the vault never exists without the config to resume syncing, and so is
    /// `cloud_settings`, the remote's settings item as read just before, stored as the first pull
    /// would store it. An edit made before that pull then builds on the remote's settings
    /// instead of the defaults, which would replace them everywhere (§6.4).
    /// Other existing items are not touched.
    pub(crate) fn install_remote_vault(
        &mut self,
        remote: &VaultMeta,
        vault_key: Key32,
        device_id: &str,
        config: Option<&SyncConfig>,
        cloud_settings: Option<&RemoteItem>,
    ) -> Result<()> {
        if self.is_initialized()? {
            return Err(Error::VaultAlreadyInitialized);
        }
        let check = seal_vault_check(&vault_key)?;
        let config = config.map(serde_json::to_string).transpose()?;
        let key_meta = remote_key_meta(remote);
        let schema_version = crate::store::SCHEMA_VERSION.max(remote.schema_version);
        self.store.transaction(|tx| {
            init_vault_meta(tx, schema_version, &key_meta, &check)?;
            tx.set_meta(meta::DEVICE_ID, device_id)?;
            if let Some(config) = &config {
                tx.set_meta(meta::SYNC_BACKEND, config)?;
            }
            if let Some(remote) = cloud_settings {
                tx.upsert_item_row(&remote_row(remote))?;
            }
            write_remote_identity(tx, remote)?;
            tx.delete_meta(meta::SYNC_CURSOR)
        })?;
        self.finish_unlock(vault_key)
    }

    /// Whether `remote` still has the password and the recovery code this vault was last signed in
    /// with. Each change of either one makes a new wrapped key, so equal metadata means neither
    /// changed. The rest of [`VaultMeta`] says nothing about them.
    pub(crate) fn has_keys_of(&self, remote: &VaultMeta) -> Result<bool> {
        Ok(KeyMeta::read(&self.store)? == remote_key_meta(remote))
    }

    /// After verifying it wraps the same vault key (the password was changed on another device).
    pub(crate) fn adopt_remote_meta(&mut self, remote: &VaultMeta) -> Result<()> {
        self.store.transaction(|tx| {
            drop_stale_recovery_auth(tx, &remote.recovery_vault_key)?;
            write_remote_key_meta(tx, remote)
        })
    }

    /// Flow C: makes this unlocked vault part of an initialised remote vault, whose metadata and
    /// unwrapped key the caller authenticated for. The local master password becomes the
    /// remote's, `config` is recorded, and the pull starts over, all in one transaction.
    ///
    /// When the remote is this same vault and the one this device last synced with
    /// ([`Vault::resumes`]), the items keep their revisions, so the next round treats each side's
    /// changes as it would for a device that had stayed connected. When it holds this same vault
    /// but is another remote, or may be, every item is queued again so the next round reconciles
    /// both sides, and one that held no unpushed edit is queued as a copy, which a deletion in
    /// the remote removes (§6.4).
    ///
    /// Otherwise each live item is sealed under the remote vault key and queued as new, except
    /// the settings: `cloud_settings`, the remote's settings item as read just before, replaces
    /// the local one. When the remote has none that its key opens (none yet, or a damaged one),
    /// the local one is queued dated at the epoch, older than any settings of the remote's own
    /// devices, which therefore replace it whenever they arrive (an edit made here after the join
    /// is dated as usual). Tombstones, items that cannot be decrypted, and the conflict log are
    /// dropped, every [`SealedLocal`], file snapshot and command history is sealed again, and the
    /// PIN unlock is turned off.
    ///
    /// Returns whether the vault key changed, so the caller can drop what still holds the old one
    /// (biometric unlock, the PIN's copy in the OS credential store).
    ///
    /// Once the transaction has committed the join has happened: if reloading the items then
    /// fails, the vault is left locked (never on the old key) and this still returns `Ok`.
    pub(crate) fn join_remote_vault(
        &mut self,
        remote: &VaultMeta,
        vault_key: Key32,
        config: &SyncConfig,
        cloud_settings: Option<&RemoteItem>,
    ) -> Result<bool> {
        let old = self.vault_key_copy()?;
        let rekey = !self.verify_vault_key(&vault_key)?;
        let resume = !rekey && self.resumes(remote)?;
        let config = serde_json::to_string(config)?;
        let mut local = Vec::new();
        if rekey {
            for which in SealedLocal::ALL {
                let resealed = match self.store.get_meta(which.meta_key())? {
                    Some(sealed) => crypto::reseal(&old, &vault_key, &which.aad(), &sealed)?,
                    None => None,
                };
                local.push((which.meta_key(), resealed));
            }
        }
        // A cloud settings item the cloud key cannot open (a damaged one) could not win a conflict
        // either, so it counts as none.
        let settings = match cloud_settings.filter(|remote| opens_as_settings(&vault_key, remote)) {
            Some(remote) if rekey => Some(remote_row(remote)),
            None if rekey => self
                .get(SETTINGS_ID)
                .map(|item| fallback_settings_row(&vault_key, item))
                .transpose()?,
            _ => None,
        };
        let check = seal_vault_check(&vault_key)?;
        self.store.transaction(|tx| {
            if rekey {
                for row in tx.item_rows()? {
                    if row.id == SETTINGS_ID && settings.is_some() {
                        continue;
                    }
                    let resealed = match row.envelope.as_deref().filter(|_| !row.deleted) {
                        Some(env) => crypto::reseal(&old, &vault_key, &Aad::item(&row.id), env)?,
                        None => None,
                    };
                    let Some(envelope) = resealed else {
                        tx.delete_item_row(&row.id)?;
                        continue;
                    };
                    tx.upsert_item_row(&ItemRow {
                        envelope: Some(envelope),
                        revision: 0,
                        dirty: true,
                        ..row
                    })?;
                }
                if let Some(row) = &settings {
                    tx.upsert_item_row(row)?;
                }
                tx.clear_conflicts()?;
                crate::vault_snapshots::reseal_snapshots(tx, &old, &vault_key)?;
                crate::vault_history::reseal_command_history(tx, &old, &vault_key)?;
                // The PIN wraps the old key, like the biometric unlock, and is turned off with it.
                tx.delete_meta(meta::PIN)?;
                for (key, resealed) in &local {
                    match resealed {
                        Some(sealed) => tx.set_meta(key, sealed)?,
                        None => tx.delete_meta(key)?,
                    }
                }
            } else if !resume {
                tx.mark_all_dirty_for_upload()?;
            }
            drop_stale_recovery_auth(tx, &remote.recovery_vault_key)?;
            write_remote_vault_meta(tx, remote, &check)?;
            tx.delete_meta(meta::UNLOCK_FAILURES)?;
            tx.delete_meta(meta::UNLOCK_LAST_FAILURE_AT)?;
            tx.set_meta(meta::SYNC_BACKEND, &config)?;
            write_remote_identity(tx, remote)?;
            tx.delete_meta(meta::SYNC_CURSOR)?;
            tx.delete_meta(meta::SYNC_LAST_AT)
        })?;
        // The join has committed: the old key and cache must not stay in use, or new edits would
        // be sealed under a key the vault no longer opens. Unlocking again with the remote's
        // password reloads them. The PIN's copy of the old key goes even if that reload fails.
        if rekey {
            self.pin_wrapped = None;
        }
        if let Err(e) = self.finish_unlock(vault_key) {
            tracing::warn!("could not reload the vault after joining: {e}");
            self.lock();
        }
        Ok(rekey)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AiMessage;
    use crate::test_support::{host_item, unlocked_vault};
    use crate::vault::Clock;

    #[test]
    fn sync_config_round_trip() {
        let (mut vault, _clock) = unlocked_vault();
        assert_eq!(vault.sync_config().unwrap(), None);
        let cfg = SyncConfig::Worker {
            url: "https://sync.example.workers.dev".into(),
            deployment: None,
        };
        vault.set_sync_config(Some(&cfg)).unwrap();
        vault.store.set_meta(meta::SYNC_CURSOR, "42").unwrap();
        assert_eq!(vault.sync_config().unwrap(), Some(cfg));
        assert_eq!(vault.sync_cursor().unwrap(), 42);
        vault.set_sync_config(None).unwrap();
        assert_eq!(vault.sync_config().unwrap(), None);
        assert_eq!(vault.sync_cursor().unwrap(), 0);
    }

    #[test]
    fn self_hosted_is_forgotten_with_the_sync_config() {
        let (mut vault, _clock) = unlocked_vault();
        let cfg = SyncConfig::Worker {
            url: "https://sync.example.com".into(),
            deployment: None,
        };
        vault.set_sync_config(Some(&cfg)).unwrap();
        vault.set_sync_self_hosted(true).unwrap();
        assert!(vault.sync_self_hosted());
        vault.set_sync_config(Some(&cfg)).unwrap();
        assert!(!vault.sync_self_hosted());
        vault.set_sync_self_hosted(true).unwrap();
        vault.set_sync_config(None).unwrap();
        assert!(!vault.sync_self_hosted());
    }

    #[test]
    fn automatic_sync_stays_off_after_a_restart_until_sync_is_disconnected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.db");
        let cfg = SyncConfig::Worker {
            url: "https://sync.example.workers.dev".into(),
            deployment: None,
        };
        let mut vault = Vault::open(&path).unwrap();
        vault.set_sync_config(Some(&cfg)).unwrap();
        assert!(vault.sync_auto());
        vault.set_sync_auto(false).unwrap();
        drop(vault);

        let mut vault = Vault::open(&path).unwrap();
        assert!(!vault.sync_auto());
        // As when a new token replaces one that expired.
        vault.set_sync_config(Some(&cfg)).unwrap();
        assert!(!vault.sync_auto());
        vault.set_sync_auto(true).unwrap();
        assert!(vault.sync_auto());

        vault.set_sync_auto(false).unwrap();
        vault.set_sync_config(None).unwrap();
        assert!(vault.sync_auto());
    }

    #[test]
    fn queue_all_for_upload_dirty_rows_and_record_sync_completed() {
        let (mut vault, clock) = unlocked_vault();
        let host_id = vault.put(None, host_item("alpha")).unwrap();
        vault.store.set_meta(meta::SYNC_CURSOR, "17").unwrap();
        let row = vault.item_row(&host_id).unwrap().unwrap();
        vault
            .store
            .mark_pushed(&host_id, 3, row.envelope.as_deref())
            .unwrap();
        assert!(!vault.dirty_rows().unwrap().iter().any(|r| r.id == host_id));

        vault.queue_all_for_upload().unwrap();
        assert_eq!(vault.sync_cursor().unwrap(), 0);
        let queued = vault
            .dirty_rows()
            .unwrap()
            .into_iter()
            .find(|r| r.id == host_id)
            .unwrap();
        assert_eq!(queued.revision, 0);
        assert!(queued.dirty);

        clock.advance(5_000);
        let expected = clock.now_ms();
        vault.record_sync_completed().unwrap();
        assert_eq!(vault.sync_last_at(), Some(expected));
    }

    #[test]
    fn sync_transaction_enforces_lock_atomicity_and_item_refresh() {
        let (mut vault, clock) = unlocked_vault();
        let kept_id = vault.put(None, host_item("kept")).unwrap();
        let gone_id = vault.put(None, host_item("gone")).unwrap();

        let err = vault
            .sync_transaction::<()>(|tx, key, now| {
                let updated = seal_item(key, &kept_id, &host_item("rolled-back"))?.to_json();
                tx.upsert_item_row(&ItemRow::live(kept_id.clone(), updated, 2, now))?;
                Err(Error::Protocol("abort".into()))
            })
            .unwrap_err();
        assert!(matches!(err, Error::Protocol(_)));
        assert_eq!(
            vault.get(&kept_id).and_then(Item::as_host).unwrap().name,
            "kept"
        );

        let msg_id = "msg-part-1".to_owned();
        let bad_id = "bad-row-1".to_owned();
        let expected_now = clock.now_ms();
        let (summary, seen_now) = vault
            .sync_transaction(|tx, key, now| {
                let renamed = seal_item(key, &kept_id, &host_item("renamed"))?.to_json();
                tx.upsert_item_row(&ItemRow::live(kept_id.clone(), renamed.clone(), 4, now))?;
                tx.upsert_item_row(&ItemRow::tombstone(gone_id.clone(), 2, now))?;
                let msg = Item::AiMessage(AiMessage {
                    conversation_id: "c1".into(),
                    entry_id: "e1".into(),
                    part: 0,
                    part_count: 1,
                    data: "secret-body".into(),
                    updated_at: now,
                });
                let msg_env = seal_item(key, &msg_id, &msg)?.to_json();
                tx.upsert_item_row(&ItemRow::live(msg_id.clone(), msg_env.clone(), 1, now))?;
                tx.upsert_item_row(&ItemRow::live(bad_id.clone(), "not-json".into(), 1, now))?;
                Ok((
                    vec![
                        SyncTouched::Row {
                            id: kept_id.clone(),
                            envelope: Some(renamed),
                        },
                        SyncTouched::Row {
                            id: gone_id.clone(),
                            envelope: None,
                        },
                        SyncTouched::Row {
                            id: msg_id.clone(),
                            envelope: Some(msg_env),
                        },
                        SyncTouched::Row {
                            id: bad_id.clone(),
                            envelope: Some("not-json".into()),
                        },
                    ],
                    now,
                ))
            })
            .unwrap();
        assert_eq!(seen_now, expected_now);
        assert_eq!(summary.skipped, 1);
        assert!(summary.touched_non_ai);
        assert_eq!(
            vault.get(&kept_id).and_then(Item::as_host).unwrap().name,
            "renamed"
        );
        assert!(vault.get(&gone_id).is_none());
        let cached_msg = vault.get(&msg_id).and_then(Item::as_ai_message).unwrap();
        assert!(cached_msg.data.is_empty());
        assert!(vault.get(&bad_id).is_none());
        assert!(vault.item_row(&bad_id).unwrap().is_some());

        vault.lock();
        let mut ran = false;
        let locked = vault.sync_transaction(|_, _, _| {
            ran = true;
            Ok((Vec::new(), ()))
        });
        assert!(matches!(locked, Err(Error::Locked)));
        assert!(!ran);
    }
}
