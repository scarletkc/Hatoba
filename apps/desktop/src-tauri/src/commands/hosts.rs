use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use hatoba_core::model::{
    EnvVar, Group, Host, HostAuth, HostProxy, Item, MAX_HOST_AI_NOTES_BYTES,
    MAX_ITEM_PLAINTEXT_BYTES, check_host_env,
};
use hatoba_core::vault::Vault;
use tauri::{AppHandle, State};
use zeroize::Zeroizing;

use crate::convert::{group_view, group_views, host_view, host_views, live_group, tag_list};
use crate::dto::{
    AuthKind, GroupInput, GroupView, HostInput, HostView, ProbeResult, ProxyMode, TagCount,
    WorkspaceSnapshot,
};
use crate::error::{AppError, AppResult};
use crate::state::{AppState, blocking};
use crate::sync;

fn find_host(vault: &Vault, id: &str) -> AppResult<Host> {
    vault
        .get(id)
        .and_then(Item::as_host)
        .cloned()
        .ok_or_else(|| AppError::not_found("host"))
}

pub(crate) const MAX_NAME_CHARS: usize = 128;

pub(crate) fn proxy_from_input(
    mode: ProxyMode,
    proxy_id: Option<&str>,
    vault: &Vault,
) -> AppResult<HostProxy> {
    Ok(match mode {
        ProxyMode::DeviceDefault => HostProxy::DeviceDefault,
        ProxyMode::Direct => HostProxy::Direct,
        ProxyMode::Proxy => {
            let proxy_id = proxy_id
                .ok_or_else(|| AppError::invalid("proxy_id", "choose a proxy"))?
                .to_owned();
            if vault.get(&proxy_id).and_then(Item::as_proxy).is_none() {
                return Err(AppError::invalid("proxy_id", "proxy not found"));
            }
            HostProxy::Proxy { proxy_id }
        }
    })
}

pub(crate) fn tags_from_input(input: &[String]) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    for tag in input {
        let tag = tag.trim();
        if !tag.is_empty() && !tags.iter().any(|t| t == tag) {
            tags.push(tag.to_owned());
        }
    }
    tags
}

/// A host's name and address, trimmed, once they pass the checks a host's form shows.
pub(crate) fn checked_name_and_address<'a>(
    name: &'a str,
    address: &'a str,
) -> AppResult<(&'a str, &'a str)> {
    let name = name.trim();
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(AppError::invalid("name", "name is too long"));
    }
    Ok((name, checked_address("address", address)?))
}

/// The address of `field`, trimmed.
pub(crate) fn checked_address<'a>(field: &str, address: &'a str) -> AppResult<&'a str> {
    let address = address.trim();
    if address.is_empty() {
        return Err(AppError::invalid(field, "address is required"));
    }
    if address.chars().any(char::is_whitespace) || address.len() > 255 {
        return Err(AppError::invalid(
            field,
            "address is not a valid host name or IP",
        ));
    }
    Ok(address)
}

pub(crate) fn check_port(port: u16) -> AppResult<()> {
    if port == 0 {
        return Err(AppError::invalid(
            "port",
            "port must be between 1 and 65535",
        ));
    }
    Ok(())
}

pub(crate) fn check_ai_notes(notes: &str) -> AppResult<()> {
    if notes.len() > MAX_HOST_AI_NOTES_BYTES {
        return Err(AppError::invalid(
            "ai_notes",
            "AI notes are limited to 16 KB",
        ));
    }
    Ok(())
}

pub(crate) fn all_names(vault: &Vault) -> HashSet<String> {
    vault.host_names().into_iter().map(|(_, n)| n).collect()
}

/// `name-copy`, or else the first of `name-copy-2`, `name-copy-3` and on that `names` lacks.
pub(crate) fn copy_name(name: &str, names: &HashSet<String>) -> String {
    let base = format!("{name}-copy");
    (1..)
        .map(|n| {
            if n == 1 {
                base.clone()
            } else {
                format!("{base}-{n}")
            }
        })
        .find(|n| !names.contains(n))
        .unwrap_or(base)
}

pub fn host_from_input(
    input: &HostInput,
    existing: Option<&Host>,
    vault: &Vault,
) -> AppResult<Host> {
    let (name, address) = checked_name_and_address(&input.name, &input.address)?;
    check_port(input.port)?;
    check_ai_notes(&input.ai_notes)?;
    let env: Vec<EnvVar> = input
        .env
        .iter()
        .map(|v| EnvVar::new(v.name.trim(), v.value.as_str()))
        .collect();
    check_host_env(&env).map_err(|e| AppError::invalid("env", e.to_string()))?;
    if let Some(jump) = &input.jump_host_id {
        if input.id.as_deref() == Some(jump.as_str()) {
            return Err(AppError::invalid(
                "jump_host_id",
                "a host can't be its own jump host",
            ));
        }
        if vault.get(jump).and_then(Item::as_host).is_none() {
            return Err(AppError::invalid("jump_host_id", "jump host not found"));
        }
    }
    let proxy = proxy_from_input(input.proxy_mode, input.proxy_id.as_deref(), vault)?;
    let auth = match input.auth_kind {
        AuthKind::Password => match (&input.password, existing.map(|h| &h.auth)) {
            (Some(pw), _) => HostAuth::Password {
                password: Zeroizing::new(pw.clone()),
            },
            // Keep the saved password; it is never sent to the WebView.
            (None, Some(HostAuth::Password { password })) => HostAuth::Password {
                password: password.clone(),
            },
            (None, _) => HostAuth::Password {
                password: Zeroizing::new(String::new()),
            },
        },
        AuthKind::Key => {
            let key_id = input
                .key_id
                .clone()
                .ok_or_else(|| AppError::invalid("key_id", "choose a key"))?;
            if vault.get(&key_id).and_then(Item::as_key).is_none() {
                return Err(AppError::invalid("key_id", "key not found"));
            }
            HostAuth::Key { key_id }
        }
        AuthKind::Agent => HostAuth::Agent,
        AuthKind::Ask => HostAuth::Ask,
    };
    let tags = tags_from_input(&input.tags);
    Ok(Host {
        // A host without a name is named after its address, cut to the name's limit so the host
        // saves again as it is.
        name: if name.is_empty() {
            address.chars().take(MAX_NAME_CHARS).collect()
        } else {
            name.to_owned()
        },
        address: address.to_owned(),
        port: input.port,
        username: input.username.trim().to_owned(),
        auth,
        group_id: live_group(input.group_id.as_deref(), vault),
        tags,
        favorite: input.favorite,
        sort: existing.map_or(0, |h| h.sort),
        jump_host_id: input.jump_host_id.clone(),
        proxy,
        note: input.note.clone(),
        ai_notes: input.ai_notes.clone(),
        updated_at: 0,
        env,
    })
}

#[tauri::command]
#[specta::specta]
pub async fn workspace_snapshot(state: State<'_, AppState>) -> AppResult<WorkspaceSnapshot> {
    state
        .with_unlocked_blocking(|v| Ok(crate::convert::workspace_snapshot(v)))
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn hosts_list(state: State<'_, AppState>) -> AppResult<Vec<HostView>> {
    state
        .with_unlocked_blocking(|v| {
            let mut hosts = host_views(v);
            hosts.sort_by_cached_key(|h| h.name.to_lowercase());
            Ok(hosts)
        })
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn host_get(state: State<'_, AppState>, id: String) -> AppResult<HostView> {
    state
        .with_unlocked_blocking(move |v| Ok(host_view(&id, &find_host(v, &id)?, v)))
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn host_save(app: AppHandle, input: HostInput) -> AppResult<HostView> {
    blocking(move || {
        let view = crate::state::state(&app).with_unlocked(|v| {
            let existing = match &input.id {
                Some(id) => Some(find_host(v, id)?),
                None => None,
            };
            let mut host = host_from_input(&input, existing.as_ref(), v)?;
            if existing.is_none() {
                host.sort = v.place_new_host(None)?;
            }
            let item = Item::Host(host);
            check_item_size(v, &item)?;
            let id = v.put(input.id.as_deref(), item)?;
            Ok(host_view(&id, &find_host(v, &id)?, v))
        })?;
        sync::local_change(&app);
        Ok(view)
    })
    .await
}

/// Writes only the hosts whose places change; ids that name no host are skipped.
#[tauri::command]
#[specta::specta]
pub async fn hosts_arrange(app: AppHandle, order: Vec<String>) -> AppResult<()> {
    blocking(move || {
        crate::state::state(&app).with_unlocked(|v| Ok(v.arrange_hosts(&order)?))?;
        sync::local_change(&app);
        Ok(())
    })
    .await
}

/// Runs a change to the vault off the main thread, then has it synced.
pub(crate) async fn change_vault<R: Send + 'static>(
    app: AppHandle,
    change: impl FnOnce(&mut Vault) -> AppResult<R> + Send + 'static,
) -> AppResult<R> {
    blocking(move || {
        let done = crate::state::state(&app).with_unlocked(change)?;
        sync::local_change(&app);
        Ok(done)
    })
    .await
}

/// With sync on, refuses a host too large to sync: the Worker and D1 would reject its envelope on
/// every sync (§6.2). Long notes or environment variables are what make a host this large.
pub(crate) fn check_item_size(vault: &Vault, item: &Item) -> AppResult<()> {
    if too_large_to_sync(vault, item)? {
        return Err(AppError::invalid(
            "host",
            "this host is too large to sync: shorten its notes or environment variables",
        ));
    }
    Ok(())
}

pub(crate) fn too_large_to_sync(vault: &Vault, item: &Item) -> AppResult<bool> {
    Ok(vault.sync_config()?.is_some() && item.plaintext_len()? > MAX_ITEM_PLAINTEXT_BYTES)
}

#[tauri::command]
#[specta::specta]
pub async fn host_delete(app: AppHandle, id: String) -> AppResult<()> {
    blocking(move || {
        crate::state::state(&app).with_unlocked(|v| {
            find_host(v, &id)?;
            // Hosts that jumped through this one now connect directly; its forwards go with it.
            v.delete_host(&id)?;
            Ok(())
        })?;
        sync::local_change(&app);
        // And stop where they run.
        crate::connection::forget_hosts(&app, std::slice::from_ref(&id));
        Ok(())
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn host_duplicate(app: AppHandle, id: String) -> AppResult<HostView> {
    blocking(move || {
        let view = crate::state::state(&app).with_unlocked(|v| {
            let mut host = find_host(v, &id)?;
            let names: HashSet<String> = v.hosts().into_iter().map(|(_, h)| h.name).collect();
            host.name = copy_name(&host.name, &names);
            host.favorite = false;
            host.sort = v.place_new_host(Some(&id))?;
            let new_id = v.put(None, Item::Host(host))?;
            Ok(host_view(&new_id, &find_host(v, &new_id)?, v))
        })?;
        sync::local_change(&app);
        Ok(view)
    })
    .await
}

/// What a write to several hosts did. Each host is written on its own, so the hosts written before
/// a failure stay written, and the first failure is reported once every host was tried.
#[derive(Default)]
struct Batch {
    changed: bool,
    failed: Option<AppError>,
}

impl Batch {
    /// One change notification for the whole batch, so the UI reads the vault once.
    fn finish(self, app: &AppHandle) -> AppResult<()> {
        if self.changed {
            sync::local_change(app);
        }
        self.failed.map_or(Ok(()), Err)
    }
}

/// Runs `write` on each host, of any kind, which returns whether it changed the vault.
fn each_host(
    v: &mut Vault,
    ids: &[String],
    mut write: impl FnMut(&mut Vault, &str, Item) -> AppResult<bool>,
) -> Batch {
    let mut batch = Batch::default();
    for id in ids {
        let result = match v.get(id).cloned() {
            Some(item) if item.is_any_host() => write(v, id, item),
            _ => Err(AppError::not_found("host")),
        };
        match result {
            Ok(changed) => batch.changed |= changed,
            Err(e) => {
                batch.failed.get_or_insert(e);
            }
        }
    }
    batch
}

fn set_favorites(v: &mut Vault, ids: &[String], favorite: bool) -> Batch {
    each_host(v, ids, |v, id, item| {
        let item = match item {
            Item::Host(mut host) if host.favorite != favorite => {
                host.favorite = favorite;
                Item::Host(host)
            }
            Item::TelnetHost(mut host) if host.favorite != favorite => {
                host.favorite = favorite;
                Item::TelnetHost(host)
            }
            Item::SerialHost(mut host) if host.favorite != favorite => {
                host.favorite = favorite;
                Item::SerialHost(host)
            }
            _ => return Ok(false),
        };
        v.put(Some(id), item)?;
        Ok(true)
    })
}

/// Also returns the SSH hosts it deleted.
fn delete_hosts(v: &mut Vault, ids: &[String]) -> (Batch, Vec<String>) {
    let mut ssh = Vec::new();
    let batch = each_host(v, ids, |v, id, item| {
        match item {
            Item::Host(_) => {
                // Hosts that jumped through this one now connect directly; its forwards go with
                // it.
                v.delete_host(id)?;
                ssh.push(id.to_owned());
            }
            Item::TelnetHost(_) => v.delete_telnet_host(id)?,
            Item::SerialHost(_) => v.delete_serial_host(id)?,
            _ => return Ok(false),
        }
        Ok(true)
    });
    (batch, ssh)
}

/// Favorites or unfavorites hosts of any kind.
#[tauri::command]
#[specta::specta]
pub async fn hosts_set_favorite(app: AppHandle, ids: Vec<String>, favorite: bool) -> AppResult<()> {
    blocking(move || {
        crate::state::state(&app)
            .with_unlocked(|v| Ok(set_favorites(v, &ids, favorite)))?
            .finish(&app)
    })
    .await
}

/// Deletes hosts of any kind, and stops the forwards of the SSH hosts it deleted.
#[tauri::command]
#[specta::specta]
pub async fn hosts_delete(app: AppHandle, ids: Vec<String>) -> AppResult<()> {
    blocking(move || {
        let (batch, ssh) =
            crate::state::state(&app).with_unlocked(|v| Ok(delete_hosts(v, &ids)))?;
        let result = batch.finish(&app);
        if !ssh.is_empty() {
            crate::connection::forget_hosts(&app, &ssh);
        }
        result
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn host_set_show_stats(
    state: State<'_, AppState>,
    id: String,
    on: bool,
) -> AppResult<()> {
    state
        .with_unlocked_blocking(move |v| {
            find_host(v, &id)?;
            Ok(v.set_host_show_stats(&id, on)?)
        })
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn dashboard_set_shown(
    state: State<'_, AppState>,
    id: String,
    shown: bool,
) -> AppResult<()> {
    state
        .with_unlocked_blocking(move |v| {
            match v.get(&id) {
                Some(Item::Host(_) | Item::Group(_)) => {}
                _ => return Err(AppError::not_found("host or group")),
            }
            Ok(v.set_dashboard_shown(&id, shown)?)
        })
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn groups_list(state: State<'_, AppState>) -> AppResult<Vec<GroupView>> {
    state
        .with_unlocked_blocking(|v| {
            let mut groups = group_views(v);
            groups.sort_by(|a, b| a.sort.cmp(&b.sort).then_with(|| a.name.cmp(&b.name)));
            Ok(groups)
        })
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn group_save(app: AppHandle, input: GroupInput) -> AppResult<GroupView> {
    blocking(move || {
        let view = crate::state::state(&app).with_unlocked(|v| {
            let name = input.name.trim();
            if name.is_empty() {
                return Err(AppError::invalid("name", "name is required"));
            }
            // MVP: one level of nesting.
            if let Some(parent) = &input.parent_id {
                let parent_group = v
                    .get(parent)
                    .and_then(Item::as_group)
                    .ok_or_else(|| AppError::invalid("parent_id", "group not found"))?;
                if parent_group.parent_id.is_some() || input.id.as_deref() == Some(parent.as_str())
                {
                    return Err(AppError::invalid(
                        "parent_id",
                        "groups can only be nested one level",
                    ));
                }
            }
            let group = Group {
                name: name.to_owned(),
                parent_id: input.parent_id.clone(),
                sort: input.sort.into(),
                updated_at: 0,
            };
            let id = v.put(input.id.as_deref(), Item::Group(group))?;
            let saved = v
                .get(&id)
                .and_then(Item::as_group)
                .cloned()
                .ok_or_else(|| AppError::not_found("group"))?;
            Ok(group_view(&id, &saved, v))
        })?;
        sync::local_change(&app);
        Ok(view)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn group_delete(app: AppHandle, id: String) -> AppResult<()> {
    blocking(move || {
        crate::state::state(&app).with_unlocked(|v| {
            v.get(&id)
                .and_then(Item::as_group)
                .ok_or_else(|| AppError::not_found("group"))?;
            // Its hosts and child groups move to the top level.
            v.delete_group(&id)?;
            Ok(())
        })?;
        sync::local_change(&app);
        Ok(())
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn tags_list(state: State<'_, AppState>) -> AppResult<Vec<TagCount>> {
    state
        .with_unlocked_blocking(|v| {
            let mut counts: BTreeMap<&str, u32> = BTreeMap::new();
            for (_, item) in v.items() {
                let tags = match item {
                    Item::Host(h) => h.tags.as_slice(),
                    Item::TelnetHost(h) => h.tags.as_slice(),
                    Item::SerialHost(h) => h.tags.as_slice(),
                    _ => continue,
                };
                for tag in tags {
                    *counts.entry(tag.as_str()).or_default() += 1;
                }
            }
            Ok(tag_list(counts))
        })
        .await
}

type ProbeTarget = (String, u16, Option<hatoba_ssh::ProxyConfig>);

/// The probe goes through the proxy the connection would use, never around it, so a host whose
/// proxy was deleted gets `None` and is reported offline (the list keeps the last result of a host
/// it is not told about).
fn probe_targets(v: &Vault, ids: &[String]) -> Vec<(String, Option<ProbeTarget>)> {
    ids.iter()
        .take(500)
        .filter_map(|id| {
            let target = match v.get(id)? {
                Item::Host(h) => crate::ssh::connection_proxy(v, h)
                    .ok()
                    .map(|proxy| (h.address.clone(), h.port, proxy)),
                Item::TelnetHost(h) => crate::ssh::resolve_proxy(v, &h.proxy)
                    .ok()
                    .map(|proxy| (h.address.clone(), h.port, proxy)),
                _ => return None,
            };
            Some((id.clone(), target))
        })
        .collect()
}

/// TCP connect only (no authentication), 3 s timeout, probed concurrently.
#[tauri::command]
#[specta::specta]
pub async fn hosts_probe(
    state: State<'_, AppState>,
    ids: Vec<String>,
) -> AppResult<Vec<ProbeResult>> {
    let targets = state.with_unlocked(|v| Ok(probe_targets(v, &ids)))?;
    let probes = targets.into_iter().map(|(id, target)| async move {
        // Hosts behind a jump host are usually unreachable directly; report them as
        // unknown/offline.
        let latency = match target {
            Some((host, port, proxy)) => {
                hatoba_ssh::tcp_probe_via(proxy.as_ref(), &host, port, Duration::from_secs(3)).await
            }
            None => None,
        };
        ProbeResult {
            id,
            online: latency.is_some(),
            latency_ms: latency,
        }
    });
    Ok(futures::future::join_all(probes).await)
}

/// Copies from Rust, so the password never reaches the WebView, and clears it after the device's
/// delay (90 s by default; 0 never clears it) if the clipboard still holds it.
#[tauri::command]
#[specta::specta]
pub async fn host_copy_password(app: AppHandle, id: String) -> AppResult<()> {
    copy_saved_password(app, id).await
}

/// The only command that sends a saved password to the WebView (§3.2), of an SSH or a Telnet host:
/// call it only when the user asks to see the password.
#[tauri::command]
#[specta::specta]
pub async fn host_show_password(state: State<'_, AppState>, id: String) -> AppResult<String> {
    state
        .with_unlocked_blocking(move |v| Ok(saved_password(v, &id)?.to_string()))
        .await
}

/// Of an SSH or a Telnet host.
fn saved_password(vault: &Vault, id: &str) -> AppResult<Zeroizing<String>> {
    let password = match vault.get(id) {
        Some(Item::Host(host)) => match &host.auth {
            HostAuth::Password { password } => Some(password),
            _ => None,
        },
        Some(Item::TelnetHost(host)) => Some(&host.password),
        _ => return Err(AppError::not_found("host")),
    };
    password
        .filter(|p| !p.is_empty())
        .cloned()
        .ok_or_else(|| AppError::invalid("password", "this host has no saved password"))
}

pub(crate) async fn copy_saved_password(app: AppHandle, id: String) -> AppResult<()> {
    blocking(move || {
        let state = crate::state::state(&app);
        let password = state.with_unlocked(|v| saved_password(v, &id))?;
        copy_secret(&app, &state, password)
    })
    .await
}

fn copy_secret(app: &AppHandle, state: &AppState, password: Zeroizing<String>) -> AppResult<()> {
    use tauri_plugin_clipboard_manager::ClipboardExt;
    let clear_secs = state
        .with_unlocked(|v| crate::prefs::read(v))?
        .clipboard_clear_secs;
    let app = app.clone();
    app.clipboard()
        .write_text(password.as_str())
        .map_err(|e| AppError::internal(e.to_string()))?;
    if clear_secs == 0 {
        return Ok(());
    }
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(clear_secs.into())).await;
        let clipboard = app.clipboard();
        if clipboard
            .read_text()
            .is_ok_and(|current| Zeroizing::new(current).as_str() == password.as_str())
        {
            let _ = clipboard.write_text(String::new());
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use hatoba_core::KdfParams;

    use super::*;
    use crate::dto::HostEnvVar;

    fn vault() -> Vault {
        let mut v = Vault::open_in_memory().unwrap();
        v.create_with_params(&hatoba_core::new_id(), KdfParams::for_tests())
            .unwrap();
        v
    }

    fn input(ai_notes: String) -> HostInput {
        HostInput {
            id: None,
            name: "prod-db".into(),
            address: "10.0.0.5".into(),
            port: 22,
            username: "ops".into(),
            auth_kind: AuthKind::Agent,
            password: None,
            key_id: None,
            group_id: None,
            tags: Vec::new(),
            favorite: false,
            jump_host_id: None,
            proxy_mode: ProxyMode::DeviceDefault,
            proxy_id: None,
            note: String::new(),
            ai_notes,
            env: Vec::new(),
        }
    }

    fn env_input(vars: &[(&str, &str)]) -> HostInput {
        HostInput {
            env: vars
                .iter()
                .map(|(name, value)| HostEnvVar {
                    name: (*name).into(),
                    value: (*value).into(),
                })
                .collect(),
            ..input(String::new())
        }
    }

    #[test]
    fn a_host_saves_without_a_group_that_no_longer_exists() {
        let mut v = vault();
        let group = Item::Group(Group {
            name: "prod".into(),
            ..Group::default()
        });
        let group = v.put(None, group).unwrap();
        let saved = |group_id: &str| {
            let input = HostInput {
                group_id: Some(group_id.into()),
                ..input(String::new())
            };
            host_from_input(&input, None, &v).unwrap().group_id
        };
        assert_eq!(saved(&group), Some(group.clone()));
        assert_eq!(saved("deleted-elsewhere"), None);
    }

    #[test]
    fn an_address_is_one_word_of_up_to_255_bytes() {
        let field = |address: &str| checked_address("dest_host", address).unwrap_err().field;
        for bad in ["", "10.0.0.5 2222", "ssh root@1.2.3.4", &"a".repeat(256)] {
            assert_eq!(field(bad).as_deref(), Some("dest_host"), "{bad:?}");
        }
        assert_eq!(checked_address("address", " fd00::5 ").unwrap(), "fd00::5");
        assert!(checked_address("address", &"a".repeat(255)).is_ok());
    }

    #[test]
    fn hosts_whose_proxy_was_deleted_are_still_reported() {
        let mut v = vault();
        let host = host_from_input(&input(String::new()), None, &v).unwrap();
        let id = v.put(None, Item::Host(host)).unwrap();
        v.set_local_prefs(r#"{"default_proxy_id":"gone"}"#).unwrap();
        let ids = vec![id.clone(), "no-such-host".to_owned()];
        let targets = probe_targets(&v, &ids);
        assert_eq!(targets.len(), 1, "unknown ids are skipped");
        assert_eq!(targets[0].0, id);
        assert!(targets[0].1.is_none(), "no probe around a deleted proxy");

        v.set_local_prefs(r#"{"default_proxy_id":null}"#).unwrap();
        let targets = probe_targets(&v, &ids);
        let (address, port, proxy) = targets[0].1.clone().unwrap();
        assert_eq!(
            (address.as_str(), port, proxy.is_none()),
            ("10.0.0.5", 22, true)
        );
    }

    #[test]
    fn env_is_saved_with_the_host_and_checked() {
        let mut v = vault();
        let host = host_from_input(
            &env_input(&[(" TZ ", "Asia/Tokyo"), ("GREETING", " hi ")]),
            None,
            &v,
        )
        .unwrap();
        assert_eq!(
            host.env,
            [
                EnvVar::new("TZ", "Asia/Tokyo"),
                EnvVar::new("GREETING", " hi ")
            ]
        );
        let id = v.put(None, Item::Host(host)).unwrap();
        let view = host_view(&id, &find_host(&v, &id).unwrap(), &v);
        assert_eq!(view.env.len(), 2);
        assert_eq!(view.env[1].value, " hi ");

        for bad in [
            env_input(&[("1BAD", "x")]),
            env_input(&[("", "x")]),
            env_input(&[("A", "1"), (" A", "2")]),
            env_input(&[("A", "line\nbreak")]),
        ] {
            let err = host_from_input(&bad, None, &v).unwrap_err();
            assert_eq!(err.field.as_deref(), Some("env"), "{}", err.detail);
        }
    }

    #[test]
    fn a_host_too_large_to_sync_is_refused_while_sync_is_on() {
        let mut v = vault();
        let host = |v: &Vault, note: String| {
            Item::Host(
                host_from_input(
                    &HostInput {
                        note,
                        ..input(String::new())
                    },
                    None,
                    v,
                )
                .unwrap(),
            )
        };
        let small = host(&v, "n".repeat(30_000));
        let large = host(&v, "n".repeat(MAX_ITEM_PLAINTEXT_BYTES));
        assert!(check_item_size(&v, &large).is_ok());

        let config = hatoba_core::sync::SyncConfig::Worker {
            url: "https://sync.example.workers.dev".into(),
            deployment: None,
        };
        v.set_sync_config(Some(&config)).unwrap();
        assert!(check_item_size(&v, &small).is_ok());
        let err = check_item_size(&v, &large).unwrap_err();
        assert_eq!(err.field.as_deref(), Some("host"));
    }

    #[test]
    fn a_host_without_a_name_is_named_after_its_address() {
        let v = vault();
        let unnamed = HostInput {
            name: "  ".into(),
            ..input(String::new())
        };
        assert_eq!(
            host_from_input(&unnamed, None, &v).unwrap().name,
            "10.0.0.5"
        );
        let named = host_from_input(&input(String::new()), None, &v).unwrap();
        assert_eq!(named.name, "prod-db");

        let long = format!("{}.example.com", "a".repeat(200));
        let unnamed = HostInput {
            name: String::new(),
            address: long.clone(),
            ..input(String::new())
        };
        let host = host_from_input(&unnamed, None, &v).unwrap();
        assert_eq!(host.name, long[..MAX_NAME_CHARS]);
        let again = HostInput {
            name: host.name.clone(),
            ..unnamed
        };
        assert_eq!(host_from_input(&again, None, &v).unwrap().name, host.name);
    }

    #[test]
    fn ai_notes_are_saved_with_the_host_up_to_their_limit() {
        let mut v = vault();
        let notes = "PostgreSQL 16 primary.\nRestart with `systemctl restart <unit>`.";
        let host = host_from_input(&input(notes.into()), None, &v).unwrap();
        assert_eq!(host.ai_notes, notes);
        let id = v.put(None, Item::Host(host)).unwrap();
        assert_eq!(
            host_view(&id, &find_host(&v, &id).unwrap(), &v).ai_notes,
            notes
        );

        assert!(host_from_input(&input("x".repeat(MAX_HOST_AI_NOTES_BYTES)), None, &v).is_ok());
        let err =
            host_from_input(&input("x".repeat(MAX_HOST_AI_NOTES_BYTES + 1)), None, &v).unwrap_err();
        assert_eq!(err.field.as_deref(), Some("ai_notes"));
    }

    fn ssh(v: &mut Vault, favorite: bool) -> String {
        let host = Host {
            name: "web".into(),
            address: "10.0.0.1".into(),
            favorite,
            ..Host::default()
        };
        v.put(None, Item::Host(host)).unwrap()
    }

    fn telnet(v: &mut Vault, favorite: bool) -> String {
        let host = hatoba_core::model::TelnetHost {
            name: "switch".into(),
            address: "10.0.0.2".into(),
            favorite,
            ..Default::default()
        };
        v.put(None, Item::TelnetHost(host)).unwrap()
    }

    fn serial(v: &mut Vault) -> String {
        let host = hatoba_core::model::SerialHost {
            name: "console".into(),
            ..Default::default()
        };
        v.put(None, Item::SerialHost(host)).unwrap()
    }

    fn favorite(v: &Vault, id: &str) -> bool {
        match v.get(id).unwrap() {
            Item::Host(h) => h.favorite,
            Item::TelnetHost(h) => h.favorite,
            Item::SerialHost(h) => h.favorite,
            _ => unreachable!(),
        }
    }

    #[test]
    fn a_batch_favorite_writes_every_kind_and_keeps_what_it_wrote_past_a_failure() {
        let mut v = vault();
        let (a, b, t) = (ssh(&mut v, false), ssh(&mut v, true), telnet(&mut v, false));
        let group = v.put(None, Item::Group(Group::default())).unwrap();
        let s = serial(&mut v);
        let ids = [
            a.clone(),
            group,
            "gone".into(),
            b.clone(),
            t.clone(),
            s.clone(),
        ];

        let batch = set_favorites(&mut v, &ids, true);
        assert!(batch.changed);
        assert_eq!(
            batch.failed.unwrap().code,
            crate::error::ErrorCode::NotFound
        );
        assert!([&a, &b, &t, &s].iter().all(|id| favorite(&v, id)));

        // Nothing to change: no notification.
        let again = set_favorites(&mut v, &[a, b, t, s], true);
        assert!(!again.changed && again.failed.is_none());
    }

    #[test]
    fn a_batch_delete_removes_every_kind_and_keeps_what_it_removed_past_a_failure() {
        let mut v = vault();
        let (a, t, kept) = (
            ssh(&mut v, false),
            telnet(&mut v, false),
            ssh(&mut v, false),
        );
        let s = serial(&mut v);
        let ids = [a.clone(), "gone".into(), t.clone(), s.clone()];

        let (batch, ssh_deleted) = delete_hosts(&mut v, &ids);
        assert!(batch.changed);
        assert_eq!(
            batch.failed.unwrap().code,
            crate::error::ErrorCode::NotFound
        );
        assert_eq!(ssh_deleted, std::slice::from_ref(&a));
        assert!([&a, &t, &s].iter().all(|id| v.get(id).is_none()));
        assert!(v.get(&kept).is_some());

        let (none, ssh_deleted) = delete_hosts(&mut v, &["gone".into()]);
        assert!(!none.changed && none.failed.is_some() && ssh_deleted.is_empty());
    }
}
