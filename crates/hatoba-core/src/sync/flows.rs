//! Every flow follows the same discipline: lock the shared vault only for short local steps,
//! never across a network `await`, and run Argon2 inside `spawn_blocking`.
//!
//! **Design note: the recovery secret.** Uploading `recovery_auth` at setup needs the recovery
//! secret, which the vault must not keep. The vault therefore stores `recovery_auth` *sealed
//! under the vault key* in the local meta key `recovery_auth_sealed` when the vault is created
//! (or the recovery code is rotated or used). Only an unlocked vault can read it back, which is
//! exactly the moment sync is enabled.
//!
//! **Design note: device names.** `POST /v1/login` wants the device name sealed with the vault
//! key, but on a new device the vault key can only be fetched *after* logging in. The first login
//! of such a flow therefore uses a provisional name sealed with `enc_key`, and a second login
//! (which replaces the first session for the same device id) sends the properly sealed name.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::crypto::{Aad, KdfParams, Key32, MasterKeys, decode_salt, open_json, seal, unwrap_key};
use crate::error::{Error, Result};
use crate::model::{SETTINGS_ID, new_id};
use crate::platform::DeviceInfo;
use crate::recovery::RecoveryCode;
use crate::sync::backend::{
    DeviceLogin, MetaProof, RecoveryUpdate, Session, SyncBackend, VaultInit, VaultMeta,
    VaultMetaUpdate,
};
use crate::sync::engine::{SyncOptions, find_remote_item, sync_round};
use crate::sync::{SharedVault, SyncConfig, lock_vault};
use crate::vault::{PasswordChange, Vault};

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|_| Error::Poisoned)?
}

fn with_vault<T>(vault: &SharedVault, f: impl FnOnce(&mut Vault) -> Result<T>) -> Result<T> {
    let mut guard = lock_vault(vault)?;
    f(&mut guard)
}

/// See [`Vault::remote_keys`].
async fn lock_remote_keys(vault: &SharedVault) -> Result<tokio::sync::OwnedMutexGuard<()>> {
    let keys = with_vault(vault, |v| Ok(Arc::clone(&v.remote_keys)))?;
    Ok(keys.lock_owned().await)
}

fn seal_device(key: &[u8; 32], device_id: &str, info: &DeviceInfo) -> Result<String> {
    let plain = Zeroizing::new(serde_json::to_vec(info)?);
    Ok(seal(key, &Aad::device(device_id), &plain)?.to_json())
}

fn open_device(key: &[u8; 32], device_id: &str, sealed: &str) -> Option<DeviceInfo> {
    let plain = open_json(key, &Aad::device(device_id), sealed).ok()?;
    serde_json::from_slice(&plain).ok()
}

fn device_login(key: &[u8; 32], device_id: &str, info: &DeviceInfo) -> Result<DeviceLogin> {
    Ok(DeviceLogin {
        device_id: device_id.to_owned(),
        sealed_name: seal_device(key, device_id, info)?,
    })
}

/// For an empty remote, every local item is re-queued as new (revision 0) before `setup` runs. A
/// remote that already holds *this* vault (an earlier attempt set it up, then failed or lost the
/// response) is adopted instead, and any other vault yields [`Error::RemoteInitialized`] (flow C,
/// [`join_remote_vault`], joins one).
///
/// A call that fails at any point after `setup` can therefore be retried with the same arguments.
/// `setup_token` is the Worker's `SETUP_TOKEN` (`None` for D1 mode).
pub async fn enable_sync(
    vault: &SharedVault,
    backend: &dyn SyncBackend,
    password: &str,
    setup_token: Option<&str>,
    device: DeviceInfo,
) -> Result<Session> {
    with_vault(vault, |v| {
        if v.is_unlocked() {
            Ok(())
        } else {
            Err(Error::Locked)
        }
    })?;

    let pw = Zeroizing::new(password.to_owned());
    let shared = Arc::clone(vault);
    let material = blocking(move || lock_vault(&shared)?.sync_setup_material(&pw)).await?;

    if backend.health().await?.initialized {
        // An earlier attempt published this vault, then failed (or lost the response) before
        // sync was configured locally. Its items stay queued, so a normal round finishes it.
        ensure_own_kdf(backend, &material.meta).await?;
    } else {
        // The remote is brand new: everything local is "never synced". Queue it before `setup`
        // so that an attempt interrupted after `setup` leaves the vault ready to upload.
        with_vault(vault, Vault::queue_all_for_upload)?;
        let setup = backend
            .setup(VaultInit {
                schema_version: material.meta.schema_version,
                kdf_salt: material.meta.kdf_salt.clone(),
                kdf_params: material.meta.kdf_params.clone(),
                auth_key: material.auth_key.clone(),
                protected_vault_key: material.meta.protected_vault_key.clone(),
                recovery_vault_key: material.meta.recovery_vault_key.clone(),
                recovery_auth: material.recovery_auth.clone(),
                setup_token: setup_token.map(|t| Zeroizing::new(t.to_owned())),
            })
            .await;
        match setup {
            // Initialised since `health`: by a retried request of ours, or by someone else.
            Err(Error::RemoteInitialized) => ensure_own_kdf(backend, &material.meta).await?,
            other => other?,
        }
    }

    let login = device_login(&material.vault_key, &material.device_id, &device)?;
    let session = backend.login(&material.auth_key, &login).await?;
    // The vault key identity can only be read after login; check it before uploading anything.
    let remote = backend.fetch_vault().await?;
    if remote.protected_vault_key != material.meta.protected_vault_key
        || remote.recovery_vault_key != material.meta.recovery_vault_key
    {
        return Err(Error::RemoteInitialized);
    }
    with_vault(vault, |v| v.start_syncing_with(&remote))?;

    sync_round(vault, backend, &SyncOptions::default()).await?;
    Ok(session)
}

/// Checks, without authenticating, that an initialised remote can hold this vault: the same
/// salt and KDF parameters. Another vault yields [`Error::RemoteInitialized`] before the password
/// is ever tried against it.
async fn ensure_own_kdf(backend: &dyn SyncBackend, local: &crate::vault::LocalMeta) -> Result<()> {
    let kdf = backend.prelogin().await?;
    if kdf.kdf_salt == local.kdf_salt && kdf.kdf_params == local.kdf_params {
        Ok(())
    } else {
        Err(Error::RemoteInitialized)
    }
}

struct Authenticated {
    session: Session,
    meta: VaultMeta,
    vault_key: Key32,
}

/// KDF parameters from the server are validated (never weaker than the spec defaults) *before* any
/// key is derived from the password.
async fn authenticate(
    backend: &dyn SyncBackend,
    password: &str,
    device_id: &str,
    device: &DeviceInfo,
) -> Result<Authenticated> {
    let kdf = backend.prelogin().await?;
    let params = KdfParams::from_json(&kdf.kdf_params)?;
    let salt = decode_salt(&kdf.kdf_salt)?;

    let pw = Zeroizing::new(password.to_owned());
    let keys = blocking(move || Ok(MasterKeys::from_password(&pw, &salt, &params))).await?;

    // First login: the vault key is not known yet, so the device name is sealed with enc_key.
    let provisional = device_login(&keys.enc_key, device_id, device)?;
    backend.login(&keys.auth_key, &provisional).await?;

    let meta = backend.fetch_vault().await?;
    if meta.kdf_salt != kdf.kdf_salt || meta.kdf_params != kdf.kdf_params {
        // The password was changed between our two requests; the keys we derived are stale.
        return Err(Error::Server(
            "vault changed during sign-in; try again".into(),
        ));
    }
    if meta.schema_version > crate::store::SCHEMA_VERSION {
        return Err(Error::UnsupportedVersion(format!(
            "remote schema {}",
            meta.schema_version
        )));
    }
    let vault_key = unwrap_key(&keys.enc_key, &Aad::VAULT_KEY, &meta.protected_vault_key)?;

    let proper = device_login(&vault_key, device_id, device)?;
    let session = backend.login(&keys.auth_key, &proper).await?;
    Ok(Authenticated {
        session,
        meta,
        vault_key,
    })
}

/// Settings are one item that conflicts resolve as a whole (§6.4). Without the remote's, a
/// settings edit made before the first pull would start from the defaults and, being newer,
/// replace the remote's settings on every device. Reading them pages through the remote once.
///
/// A failed attempt can leave a session on the server once it has signed in. The device id is
/// kept from the first attempt, so a retry replaces that session instead of adding a device.
///
/// Other items are not pulled here: the caller stores the returned session and then runs an
/// ordinary sync round. Once this returns, the device is a configured sync device, so an
/// interrupted first pull resumes from the saved cursor on the next round, also after a restart.
pub async fn restore_from_cloud(
    vault: &SharedVault,
    backend: &dyn SyncBackend,
    password: &str,
    device: DeviceInfo,
    config: &SyncConfig,
) -> Result<Session> {
    let device_id = with_vault(vault, |v| {
        if v.is_initialized()? {
            Err(Error::VaultAlreadyInitialized)
        } else {
            v.restore_device_id()
        }
    })?;
    let auth = authenticate(backend, password, &device_id, &device).await?;
    let settings = find_remote_item(backend, SETTINGS_ID).await?;
    with_vault(vault, |v| {
        v.install_remote_vault(
            &auth.meta,
            auth.vault_key,
            &device_id,
            Some(config),
            settings.as_ref(),
        )
    })?;
    Ok(auth.session)
}

#[derive(Debug)]
pub struct Joined {
    pub session: Session,
    /// The remote was another vault, so the local data now uses its vault key. Whatever still
    /// holds the old key (biometric unlock) no longer works.
    pub rekeyed: bool,
}

/// A remote that holds this same vault is reconciled item by item, and any other vault receives
/// every local item as a new one and replaces the local settings with its own. The vault must be
/// unlocked and have no sync configured, which is checked again in the commit: a setup that
/// finished meanwhile makes the join fail rather than move a syncing vault to another key.
///
/// `keep_credentials` stores the session (and whatever else the backend needs, such as a D1 API
/// token) after sign-in, under the vault lock and only while the vault is still unlocked, right
/// before anything local changes. An error there, such as [`Error::Cancelled`] when the caller's
/// operation ended while signing in (a lock, say), leaves the vault as it was. Nothing is pushed
/// here: the caller then runs an ordinary sync round, which pulls the remote's items and uploads
/// the local ones. An interrupted round resumes like any other.
pub async fn join_remote_vault(
    vault: &SharedVault,
    backend: &dyn SyncBackend,
    password: &str,
    device: DeviceInfo,
    config: &SyncConfig,
    keep_credentials: impl FnOnce(&Session) -> Result<()> + Send,
) -> Result<Joined> {
    let device_id = with_vault(vault, |v| {
        joinable(v)?;
        v.device_id()
    })?;
    if !backend.health().await?.initialized {
        return Err(Error::RemoteNotInitialized);
    }
    let auth = authenticate(backend, password, &device_id, &device).await?;
    // Settings are one item, so another vault's cannot be merged with this device's: the join
    // takes the remote's as they stand now, in the same commit.
    let settings = find_remote_item(backend, SETTINGS_ID).await?;
    let rekeyed = with_vault(vault, |v| {
        joinable(v)?;
        keep_credentials(&auth.session)?;
        v.join_remote_vault(&auth.meta, auth.vault_key, config, settings.as_ref())
    })?;
    Ok(Joined {
        session: auth.session,
        rekeyed,
    })
}

fn joinable(v: &Vault) -> Result<()> {
    if !v.is_unlocked() {
        Err(Error::Locked)
    } else if v.sync_config()?.is_some() {
        Err(Error::SyncAlreadyConfigured)
    } else {
        Ok(())
    }
}

/// Works whether the vault is locked or not. The remote must hold *this* vault. If the master
/// password was changed on another device, the new password's metadata is adopted locally, so the
/// local password changes too.
pub async fn sign_in(
    vault: &SharedVault,
    backend: &dyn SyncBackend,
    password: &str,
    device: DeviceInfo,
) -> Result<Session> {
    let _keys = lock_remote_keys(vault).await?;
    let (device_id, config) = with_vault(vault, |v| {
        if v.is_initialized()? {
            Ok((v.device_id()?, v.sync_config()?))
        } else {
            Err(Error::VaultNotInitialized)
        }
    })?;
    let auth = authenticate(backend, password, &device_id, &device).await?;
    with_vault(vault, |v| {
        if !v.verify_vault_key(&auth.vault_key)? {
            return Err(Error::VaultMismatch);
        }
        if v.local_meta()? != local_view(&auth.meta) {
            v.adopt_remote_meta(&auth.meta)?;
        }
        // Sync that was turned off or pointed elsewhere meanwhile is not the remote that answered.
        if v.sync_config()? == config {
            v.sign_in_to(&auth.meta)?;
        }
        Ok(())
    })?;
    Ok(auth.session)
}

/// Asks the remote that this vault syncs with which one it is, for a vault that does not know:
/// one that set up sync before Hatoba kept that, or through a Worker that did not send it. A
/// vault that knows makes no request.
pub async fn identify_remote(vault: &SharedVault, backend: &dyn SyncBackend) -> Result<()> {
    let asking = with_vault(vault, |v| {
        Ok(if v.knows_sync_remote()? {
            None
        } else {
            v.sync_config()?
        })
    })?;
    let Some(config) = asking else {
        return Ok(());
    };
    let remote = backend.fetch_vault().await?;
    with_vault(vault, |v| {
        // Sync that was turned off or pointed elsewhere meanwhile is not the remote that answered.
        if v.sync_config()?.as_ref() == Some(&config) {
            v.learn_sync_remote(&remote)
        } else {
            Ok(())
        }
    })
}

fn local_view(remote: &VaultMeta) -> crate::vault::LocalMeta {
    crate::vault::LocalMeta {
        schema_version: remote.schema_version,
        kdf_salt: remote.kdf_salt.clone(),
        kdf_params: remote.kdf_params.clone(),
        protected_vault_key: remote.protected_vault_key.clone(),
        recovery_vault_key: remote.recovery_vault_key.clone(),
    }
}

fn meta_update(change: &PasswordChange, proof: MetaProof) -> VaultMetaUpdate {
    VaultMetaUpdate {
        proof,
        kdf_salt: change.kdf_salt_b64.clone(),
        kdf_params: change.kdf_params_json.clone(),
        auth_key: change.auth_key.clone(),
        protected_vault_key: change.protected_vault_key_json.clone(),
        recovery: None,
    }
}

/// The remote is updated first, so a failure leaves both sides on the old password. Other devices
/// must sign in again with the new password.
pub async fn change_password_remote(
    vault: &SharedVault,
    backend: &dyn SyncBackend,
    current: &str,
    new: &str,
) -> Result<()> {
    let (cur, new) = (
        Zeroizing::new(current.to_owned()),
        Zeroizing::new(new.to_owned()),
    );
    let _keys = lock_remote_keys(vault).await?;
    let (shared, next) = (Arc::clone(vault), new.clone());
    let (change, proof) = blocking(move || {
        let guard = lock_vault(&shared)?;
        let (change, auth_key) = guard.stage_password_change(&cur, &next)?;
        let recovery_vault_key = guard.local_meta()?.recovery_vault_key;
        let proof = MetaProof::Password {
            auth_key,
            recovery_vault_key,
        };
        Ok((change, proof))
    })
    .await?;
    let update = meta_update(&change, proof);
    match replace_remote_keys(backend, update).await {
        Err(Error::Unauthorized) if !backend.revokes_sessions() => {
            adopt_if_changed_to(vault, backend, new).await
        }
        Err(e) => Err(e),
        Ok(()) => with_vault(vault, |v| v.commit_password_change(&change)),
    }
}

/// The answer can get lost after the change went through. Reported as failed, a password change
/// would sign this device out of its own vault, and nobody would ever see a new recovery code that
/// already replaced the old one. So when no clear answer comes, the remote says which it was: each
/// change wraps a key anew, so it holds these wrappers only if this one went through.
async fn replace_remote_keys(backend: &dyn SyncBackend, update: VaultMetaUpdate) -> Result<()> {
    let password_key = update.protected_vault_key.clone();
    let recovery_key = update
        .recovery
        .as_ref()
        .map(|r| r.recovery_vault_key.clone());
    let error = match backend.update_vault_meta(update).await {
        Err(e @ (Error::Offline | Error::Server(_) | Error::Protocol(_))) => e,
        answered => return answered,
    };
    match backend.fetch_vault().await {
        Ok(remote)
            if remote.protected_vault_key == password_key
                && recovery_key.is_none_or(|key| remote.recovery_vault_key == key) =>
        {
            Ok(())
        }
        _ => Err(error),
    }
}

/// The remote no longer has the password this device proved. If it already has `new`, an earlier
/// attempt went through without this device learning of it, or the user made the same change on
/// another device: the change is done, and this device takes it over.
async fn adopt_if_changed_to(
    vault: &SharedVault,
    backend: &dyn SyncBackend,
    new: Zeroizing<String>,
) -> Result<()> {
    let remote = backend.fetch_vault().await?;
    let params = KdfParams::from_json(&remote.kdf_params)?;
    let salt = decode_salt(&remote.kdf_salt)?;
    let shared = Arc::clone(vault);
    blocking(move || {
        let keys = MasterKeys::from_password(&new, &salt, &params);
        let key = match unwrap_key(&keys.enc_key, &Aad::VAULT_KEY, &remote.protected_vault_key) {
            Err(Error::Decrypt) => return Err(Error::Unauthorized),
            other => other?,
        };
        let mut v = lock_vault(&shared)?;
        if !v.verify_vault_key(&key)? {
            return Err(Error::VaultMismatch);
        }
        v.adopt_remote_meta(&remote)
    })
    .await
}

pub async fn rotate_recovery_remote(
    vault: &SharedVault,
    backend: &dyn SyncBackend,
    password: &str,
) -> Result<RecoveryCode> {
    let pw = Zeroizing::new(password.to_owned());
    let _keys = lock_remote_keys(vault).await?;
    let shared = Arc::clone(vault);
    let (staged, meta) = blocking(move || {
        let guard = lock_vault(&shared)?;
        let staged = guard.stage_recovery_rotation(&pw)?;
        Ok((staged, guard.local_meta()?))
    })
    .await?;
    let update = VaultMetaUpdate {
        proof: MetaProof::Password {
            auth_key: staged.auth_key.clone(),
            recovery_vault_key: meta.recovery_vault_key,
        },
        kdf_salt: meta.kdf_salt,
        kdf_params: meta.kdf_params,
        auth_key: staged.auth_key.clone(),
        protected_vault_key: meta.protected_vault_key,
        recovery: Some(RecoveryUpdate {
            recovery_vault_key: staged.change.recovery_vault_key_json.clone(),
            recovery_auth: staged.change.recovery_auth.clone(),
        }),
    };
    replace_remote_keys(backend, update).await?;
    with_vault(vault, |v| v.commit_recovery_rotation(&staged))?;
    Ok(staged.code)
}

/// Works on a device that already has the vault and on a fresh install (where it also restores
/// the vault, like flow B). `PUT /v1/vault/password` installs the new password's keys, revoking all
/// sessions.
pub async fn recover_remote(
    vault: &SharedVault,
    backend: &dyn SyncBackend,
    code: &str,
    new_password: &str,
    device: DeviceInfo,
) -> Result<Session> {
    let code = RecoveryCode::parse(code)?;
    let recovery_key = code.recovery_key();
    let recovery_auth = code.recovery_auth();
    let (device_id, existing) = with_vault(vault, |v| {
        Ok(if v.is_initialized()? {
            (v.device_id()?, true)
        } else {
            (new_id(), false)
        })
    })?;

    // The vault key is unknown until the recovery blob is unwrapped, so seal the name
    // provisionally.
    let provisional = device_login(&recovery_key, &device_id, &device)?;
    let keys = lock_remote_keys(vault).await?;
    let recovered = backend.recover(&recovery_auth, &provisional).await?;

    let params = KdfParams::from_json(&recovered.kdf.kdf_params)?;
    let vault_key = match unwrap_key(
        &recovery_key,
        &Aad::RECOVERY_VAULT_KEY,
        &recovered.recovery_vault_key,
    ) {
        Ok(k) => k,
        Err(Error::Decrypt) => return Err(Error::WrongRecoveryCode),
        Err(e) => return Err(e),
    };
    if existing && !with_vault(vault, |v| v.verify_vault_key(&vault_key))? {
        return Err(Error::VaultMismatch);
    }

    let (vk, pw) = (vault_key.clone(), Zeroizing::new(new_password.to_owned()));
    let change = blocking(move || Vault::derive_password_change(&vk, &pw, &params)).await?;
    let update = meta_update(&change, MetaProof::Recovery(recovery_auth.clone()));
    replace_remote_keys(backend, update).await?;

    with_vault(vault, |v| {
        if existing {
            v.apply_recovered_password(
                &change,
                vault_key.clone(),
                &recovered.recovery_vault_key,
                &recovery_auth,
            )
        } else {
            let meta = VaultMeta {
                schema_version: crate::store::SCHEMA_VERSION,
                kdf_salt: change.kdf_salt_b64.clone(),
                kdf_params: change.kdf_params_json.clone(),
                protected_vault_key: change.protected_vault_key_json.clone(),
                recovery_vault_key: recovered.recovery_vault_key.clone(),
                seq: 0,
                // `/v1/recover` does not say which remote this is; the first round asks.
                created_at: None,
            };
            v.install_remote_vault(&meta, vault_key.clone(), &device_id, None, None)
        }
    })?;
    drop(keys);

    // The server revoked every session, including the restricted one: log in with the new password.
    let login = device_login(&vault_key, &device_id, &device)?;
    let session = backend.login(&change.auth_key, &login).await?;
    sync_round(vault, backend, &SyncOptions::default()).await?;
    Ok(session)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceEntry {
    pub device_id: String,
    /// Decrypted device name, if it could be read (a device that has not finished signing in
    /// shows `None`).
    pub name: Option<String>,
    pub platform: Option<String>,
    pub created_at: i64,
    pub last_seen: i64,
    pub expires_at: i64,
    pub current: bool,
}

pub async fn devices(vault: &SharedVault, backend: &dyn SyncBackend) -> Result<Vec<DeviceEntry>> {
    let key = with_vault(vault, |v| v.vault_key_copy())?;
    let remote = backend.devices().await?;
    Ok(remote
        .into_iter()
        .map(|d| {
            let info = open_device(&key, &d.device_id, &d.device_name);
            DeviceEntry {
                name: info.as_ref().map(|i| i.name.clone()),
                platform: info.map(|i| i.platform),
                device_id: d.device_id,
                created_at: d.created_at,
                last_seen: d.last_seen,
                expires_at: d.expires_at,
                current: d.current,
            }
        })
        .collect())
}

pub async fn revoke_device(backend: &dyn SyncBackend, device_id: &str) -> Result<()> {
    backend.revoke_device(device_id).await
}
