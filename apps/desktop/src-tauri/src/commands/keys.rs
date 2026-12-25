use std::collections::HashSet;
use std::io::Read;
use std::path::Path;

use hatoba_core::model::{Item, KeyAlgorithm as CoreAlg, SshKey};
use hatoba_core::vault::Vault;
use hatoba_ssh::{KeyAlgorithm as SshAlg, ParsedKey};
use tauri::{AppHandle, State};
use zeroize::{Zeroize, Zeroizing};

use crate::convert::{key_view, key_views, known_host_views};
use crate::dto::{
    KeyAlgorithm, KeyGenerateInput, KeyImportInput, KeyView, KnownHostView,
    KnownHostsImportPreview, SignInOptions,
};
use crate::error::{AppError, AppResult, ErrorCode, KeyParseErrorKind};
use crate::import::known_hosts;
use crate::state::{AppState, blocking, now_ms};
use crate::{ssh, sync};

/// Private key files are small; anything larger is not a key (and must not be slurped into memory).
const MAX_KEY_FILE: usize = 256 * 1024;

/// At most [`MAX_KEY_FILE`] bytes are read, whatever size the file reports, into one buffer that
/// never grows (so no copy is left behind in freed memory) and is wiped when dropped. Call it off
/// the async runtime and without the vault lock: the file may be slow to read.
pub(crate) fn read_key_file(path: &Path) -> AppResult<Zeroizing<String>> {
    let file = std::fs::File::open(path)?;
    // One byte over the limit tells a file of exactly the limit from a larger one.
    let mut bytes = Zeroizing::new(Vec::with_capacity(MAX_KEY_FILE + 1));
    file.take(MAX_KEY_FILE as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| not_text())?;
    key_file_text(bytes)
}

/// The bytes are wiped when they are not text.
pub(crate) fn key_file_text(mut bytes: Zeroizing<Vec<u8>>) -> AppResult<Zeroizing<String>> {
    if bytes.len() > MAX_KEY_FILE {
        return Err(AppError::key(
            KeyParseErrorKind::UnsupportedFormat,
            "file is too large to be a private key",
        ));
    }
    match String::from_utf8(std::mem::take(&mut *bytes)) {
        Ok(text) => Ok(Zeroizing::new(text)),
        Err(e) => {
            e.into_bytes().zeroize();
            Err(not_text())
        }
    }
}

fn not_text() -> AppError {
    AppError::key(
        KeyParseErrorKind::UnsupportedFormat,
        "file is not a text key file",
    )
}

pub fn core_algorithm(alg: SshAlg) -> CoreAlg {
    KeyAlgorithm::from(alg).into()
}

fn default_key_name(alg: SshAlg) -> &'static str {
    match alg {
        SshAlg::Ed25519 => "ed25519-key",
        SshAlg::Ecdsa => "ecdsa-key",
        SshAlg::Rsa => "rsa-key",
        SshAlg::Mldsa44Ed25519 => "mldsa44-ed25519-key",
        SshAlg::Mldsa87P384 => "mldsa87-p384-key",
    }
}

fn check_new(v: &Vault, fingerprint: &str) -> AppResult<()> {
    match v
        .keys()
        .into_iter()
        .find(|(_, k)| k.fingerprint == fingerprint)
    {
        Some((_, saved)) => Err(AppError::new(ErrorCode::KeyExists, saved.name)),
        None => Ok(()),
    }
}

fn store_parsed(
    state: &AppState,
    name: &str,
    parsed: ParsedKey,
    passphrase: Option<String>,
) -> AppResult<KeyView> {
    state.with_unlocked(|v| {
        check_new(v, &parsed.fingerprint)?;
        let name = match name.trim() {
            "" if !parsed.comment.is_empty() => parsed.comment.clone(),
            "" => default_key_name(parsed.algorithm).to_owned(),
            n => n.to_owned(),
        };
        let passphrase = if parsed.encrypted {
            passphrase.map(Zeroizing::new)
        } else {
            None
        };
        // OpenSSH text as imported (possibly passphrase-encrypted); the vault encrypts it again.
        let key = new_key(name, &parsed, parsed.openssh_private.clone(), passphrase);
        let id = v.put(None, Item::Key(key))?;
        saved_view(v, &id)
    })
}

/// A key to save, of what `parsed` reads in it, with `private_key` as its OpenSSH text.
pub(crate) fn new_key(
    name: String,
    parsed: &ParsedKey,
    private_key: Zeroizing<String>,
    passphrase: Option<Zeroizing<String>>,
) -> SshKey {
    SshKey {
        name,
        algorithm: core_algorithm(parsed.algorithm),
        private_key,
        passphrase,
        public_key: parsed.public_openssh.clone(),
        fingerprint: parsed.fingerprint.clone(),
        comment: parsed.comment.clone(),
        created_at: now_ms(),
        updated_at: 0,
    }
}

fn saved_view(v: &Vault, id: &str) -> AppResult<KeyView> {
    let saved = v
        .get(id)
        .and_then(Item::as_key)
        .ok_or_else(|| AppError::not_found("key"))?;
    Ok(key_view(id, saved, v))
}

#[tauri::command]
#[specta::specta]
pub async fn keys_list(state: State<'_, AppState>) -> AppResult<Vec<KeyView>> {
    state
        .with_unlocked_blocking(|v| {
            let mut keys = key_views(v);
            keys.sort_by_cached_key(|k| k.name.to_lowercase());
            Ok(keys)
        })
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn key_import(
    app: AppHandle,
    state: State<'_, AppState>,
    input: KeyImportInput,
) -> AppResult<KeyView> {
    let KeyImportInput {
        name,
        private_key,
        path,
        passphrase,
    } = input;
    // Pasted text is wiped like file contents, without another copy.
    let pasted = private_key.map(Zeroizing::new);
    let passphrase = passphrase.filter(|p| !p.is_empty());
    let pw = passphrase.clone().map(Zeroizing::new);
    let parsed = blocking(move || {
        let text = match (path, pasted) {
            (Some(path), _) => read_key_file(Path::new(&path))?,
            (None, Some(text)) => text,
            (None, None) => {
                return Err(AppError::invalid(
                    "private_key",
                    "paste a key or choose a file",
                ));
            }
        };
        Ok(hatoba_ssh::parse_private_key(
            &text,
            pw.as_deref().map(String::as_str),
        )?)
    })
    .await?;
    let view = store_parsed(&state, &name, parsed, passphrase)?;
    sync::local_change(&app);
    Ok(view)
}

#[tauri::command]
#[specta::specta]
pub async fn key_generate(
    app: AppHandle,
    state: State<'_, AppState>,
    input: KeyGenerateInput,
) -> AppResult<KeyView> {
    if input.name.trim().is_empty() {
        return Err(AppError::invalid("name", "name is required"));
    }
    let kind = input.algorithm.into();
    let comment = input.comment.trim().to_owned();
    let passphrase = input.passphrase.filter(|p| !p.is_empty());
    let pw = passphrase.clone().map(Zeroizing::new);
    let parsed = blocking(move || {
        Ok(hatoba_ssh::generate_key(
            kind,
            &comment,
            pw.as_deref().map(String::as_str),
        )?)
    })
    .await?;
    let view = store_parsed(&state, &input.name, parsed, passphrase)?;
    sync::local_change(&app);
    Ok(view)
}

#[tauri::command]
#[specta::specta]
pub async fn key_rename(app: AppHandle, id: String, name: String) -> AppResult<KeyView> {
    blocking(move || {
        let view = crate::state::state(&app).with_unlocked(|v| {
            let name = name.trim();
            if name.is_empty() {
                return Err(AppError::invalid("name", "name is required"));
            }
            let mut key = v
                .get(&id)
                .and_then(Item::as_key)
                .cloned()
                .ok_or_else(|| AppError::not_found("key"))?;
            key.name = name.to_owned();
            v.put(Some(&id), Item::Key(key))?;
            saved_view(v, &id)
        })?;
        sync::local_change(&app);
        Ok(view)
    })
    .await
}

// jscpd:ignore-start
// Only the frame every vault command has, which group_delete ends with too, matches here.
/// The UI lists the hosts using the key before calling this; they fall back to "ask".
#[tauri::command]
#[specta::specta]
pub async fn key_delete(app: AppHandle, id: String) -> AppResult<()> {
    blocking(move || {
        crate::state::state(&app).with_unlocked(|v| {
            v.get(&id)
                .and_then(Item::as_key)
                .ok_or_else(|| AppError::not_found("key"))?;
            // Hosts that signed in with it ask on every connection.
            v.delete_key(&id)?;
            Ok(())
        })?;
        sync::local_change(&app);
        Ok(())
    })
    .await
}
// jscpd:ignore-end

#[tauri::command]
#[specta::specta]
pub async fn known_hosts_list(state: State<'_, AppState>) -> AppResult<Vec<KnownHostView>> {
    state
        .with_unlocked_blocking(|v| Ok(known_host_views(v)))
        .await
}

/// Forgets every key saved for the address and port, as `ssh-keygen -R` does.
#[tauri::command]
#[specta::specta]
pub async fn known_host_delete(app: AppHandle, host: String, port: u16) -> AppResult<()> {
    blocking(move || {
        crate::state::state(&app).with_unlocked(|v| {
            let ids: Vec<String> = v
                .items()
                .filter(|(_, item)| {
                    item.as_known_host()
                        .is_some_and(|k| k.port == port && k.host.eq_ignore_ascii_case(&host))
                })
                .map(|(id, _)| id.to_owned())
                .collect();
            if ids.is_empty() {
                return Err(AppError::not_found("known host"));
            }
            for id in &ids {
                v.delete(id)?;
            }
            Ok(())
        })?;
        sync::local_change(&app);
        Ok(())
    })
    .await
}

/// Reads `path`, or `~/.ssh/known_hosts` when it is `None`.
#[tauri::command]
#[specta::specta]
pub async fn known_hosts_import_preview(
    state: State<'_, AppState>,
    path: Option<String>,
) -> AppResult<KnownHostsImportPreview> {
    let (location, text) =
        blocking(move || known_hosts::read(path.as_deref().map(Path::new))).await?;
    state
        .with_unlocked_blocking(move |v| Ok(known_hosts::preview(v, location, &text)))
        .await
}

/// Reads the file again, and imports the keys among `ids` that its preview offered. Returns how
/// many it imported.
#[tauri::command]
#[specta::specta]
pub async fn known_hosts_import(
    app: AppHandle,
    path: Option<String>,
    ids: Vec<String>,
) -> AppResult<u32> {
    let ids: HashSet<String> = ids.into_iter().collect();
    let (_, text) = blocking(move || known_hosts::read(path.as_deref().map(Path::new))).await?;
    blocking(move || {
        let imported =
            crate::state::state(&app).with_unlocked(|v| known_hosts::import(v, &text, &ids))?;
        if imported > 0 {
            sync::local_change(&app);
        }
        Ok(imported)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn key_public(state: State<'_, AppState>, id: String) -> AppResult<String> {
    state
        .with_unlocked_blocking(move |v| {
            v.get(&id)
                .and_then(Item::as_key)
                .map(|k| k.public_key.clone())
                .ok_or_else(|| AppError::not_found("key"))
        })
        .await
}

/// The key travels on stdin, so nothing from it is interpreted by the remote shell.
#[tauri::command]
#[specta::specta]
pub async fn key_deploy(
    app: AppHandle,
    state: State<'_, AppState>,
    key_id: String,
    host_id: String,
    options: SignInOptions,
) -> AppResult<()> {
    let overrides = ssh::Overrides::entered(options.password, options.passphrase);
    let public = key_public(state.clone(), key_id).await?;
    let line = public.lines().next().unwrap_or_default().trim().to_owned();
    let session = ssh::connect_for_task(&app, &state, &host_id, &overrides).await?;
    const SCRIPT: &str = "umask 077; mkdir -p ~/.ssh && touch ~/.ssh/authorized_keys && read -r key && \
        (grep -qxF \"$key\" ~/.ssh/authorized_keys || printf '%s\\n' \"$key\" >> ~/.ssh/authorized_keys)";
    let result = session
        .exec(
            &format!("sh -c '{}'", SCRIPT.replace('\'', "'\\''")),
            Some(format!("{line}\n").into_bytes()),
        )
        .await;
    session.disconnect().await;
    match result? {
        (0, _) => Ok(()),
        (status, _) => Err(AppError::ssh(
            crate::error::SshErrorKind::Other,
            format!("remote command exited with status {status}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_files_are_read_up_to_the_limit() {
        let dir = std::env::temp_dir().join(format!(
            "hatoba-key-file-{}-{}",
            std::process::id(),
            uuid::Uuid::now_v7()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, bytes: &[u8]| {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };

        let at_limit = write("at-limit", &vec![b'k'; MAX_KEY_FILE]);
        assert_eq!(read_key_file(&at_limit).unwrap().len(), MAX_KEY_FILE);
        let over = read_key_file(&write("over", &vec![b'k'; MAX_KEY_FILE + 1])).unwrap_err();
        assert_eq!(over.detail, "file is too large to be a private key");
        let binary = read_key_file(&write("binary", &[0xff, 0xfe, 0x00])).unwrap_err();
        assert_eq!(binary.detail, "file is not a text key file");
        assert!(read_key_file(&dir.join("missing")).is_err());

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_key_already_in_the_vault_is_refused_by_the_name_it_has_there() {
        let mut v = Vault::open_in_memory().unwrap();
        v.create_with_params(&hatoba_core::new_id(), hatoba_core::KdfParams::for_tests())
            .unwrap();
        assert!(check_new(&v, "SHA256:a").is_ok());
        let key = SshKey {
            name: "deploy".into(),
            fingerprint: "SHA256:a".into(),
            ..SshKey::default()
        };
        v.put(None, Item::Key(key)).unwrap();
        let err = check_new(&v, "SHA256:a").unwrap_err();
        assert_eq!(
            (err.code, err.detail.as_str()),
            (ErrorCode::KeyExists, "deploy")
        );
        assert!(check_new(&v, "SHA256:b").is_ok());
    }

    #[test]
    fn unnamed_keys_without_a_comment_are_named_after_their_algorithm() {
        let names: Vec<_> = [
            SshAlg::Ed25519,
            SshAlg::Ecdsa,
            SshAlg::Rsa,
            SshAlg::Mldsa44Ed25519,
            SshAlg::Mldsa87P384,
        ]
        .into_iter()
        .map(default_key_name)
        .collect();
        assert_eq!(
            names,
            [
                "ed25519-key",
                "ecdsa-key",
                "rsa-key",
                "mldsa44-ed25519-key",
                "mldsa87-p384-key",
            ]
        );
    }
}
