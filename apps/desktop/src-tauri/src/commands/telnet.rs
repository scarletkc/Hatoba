use std::time::Duration;

use hatoba_core::model::{Item, TELNET_PORT, TelnetHost};
use hatoba_core::vault::Vault;
use hatoba_telnet::{AutoLogin, TelnetEvent, TelnetSession};
use tauri::ipc::Channel;
use tauri::{AppHandle, State};
use zeroize::Zeroizing;

use crate::commands::hosts::{
    MAX_NAME_CHARS, all_names, check_ai_notes, check_group, check_item_size, check_port,
    checked_name_and_address, copy_name, proxy_from_input, tags_from_input,
};
use crate::commands::proxies::{MAX_CREDENTIAL_BYTES, checked_username};
use crate::convert::{telnet_host_view, telnet_host_views};
use crate::device::{self, DeviceEvent};
use crate::dto::{LocalOpenOptions, TelnetHostInput, TelnetHostView};
use crate::error::{AppError, AppResult, SshErrorKind};
use crate::state::{AppState, blocking};
use crate::sync;
use crate::terminal::{TermFrame, clamp_size};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

fn find(vault: &Vault, id: &str) -> AppResult<TelnetHost> {
    vault
        .get(id)
        .and_then(Item::as_telnet_host)
        .cloned()
        .ok_or_else(|| AppError::not_found("host"))
}

pub fn telnet_host_from_input(
    input: &TelnetHostInput,
    existing: Option<&TelnetHost>,
    vault: &Vault,
) -> AppResult<TelnetHost> {
    let (name, address) = checked_name_and_address(&input.name, &input.address)?;
    check_port(input.port)?;
    let username = checked_username(&input.username)?;
    // No password in the input keeps the saved one; an empty one removes it.
    let password = match (&input.password, existing) {
        (Some(new), _) => Zeroizing::new(new.clone()),
        (None, Some(saved)) => saved.password.clone(),
        (None, None) => Zeroizing::new(String::new()),
    };
    if password.len() > MAX_CREDENTIAL_BYTES || password.contains(char::is_control) {
        return Err(AppError::invalid("password", "password is not valid"));
    }
    check_ai_notes(&input.ai_notes)?;
    check_group(input.group_id.as_deref(), vault)?;
    let proxy = proxy_from_input(input.proxy_mode, input.proxy_id.as_deref(), vault)?;
    Ok(TelnetHost {
        name: if name.is_empty() {
            address.chars().take(MAX_NAME_CHARS).collect()
        } else {
            name.to_owned()
        },
        address: address.to_owned(),
        port: input.port,
        username: username.to_owned(),
        password,
        group_id: input.group_id.clone(),
        tags: tags_from_input(&input.tags),
        favorite: input.favorite,
        sort: existing.map_or(0, |h| h.sort),
        proxy,
        note: input.note.clone(),
        ai_notes: input.ai_notes.clone(),
        updated_at: 0,
    })
}

#[tauri::command]
#[specta::specta]
pub async fn telnet_hosts_list(state: State<'_, AppState>) -> AppResult<Vec<TelnetHostView>> {
    state
        .with_unlocked_blocking(|v| {
            let mut hosts = telnet_host_views(v);
            hosts.sort_by_cached_key(|h| h.name.to_lowercase());
            Ok(hosts)
        })
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn telnet_host_save(app: AppHandle, input: TelnetHostInput) -> AppResult<TelnetHostView> {
    blocking(move || {
        let view = crate::state::state(&app).with_unlocked(|v| {
            let existing = match &input.id {
                Some(id) => Some(find(v, id)?),
                None => None,
            };
            let mut host = telnet_host_from_input(&input, existing.as_ref(), v)?;
            if existing.is_none() {
                host.sort = v.place_new_host(None)?;
            }
            let item = Item::TelnetHost(host);
            check_item_size(v, &item)?;
            let id = v.put(input.id.as_deref(), item)?;
            Ok(telnet_host_view(&id, &find(v, &id)?, v))
        })?;
        sync::local_change(&app);
        Ok(view)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn telnet_host_delete(app: AppHandle, id: String) -> AppResult<()> {
    blocking(move || {
        crate::state::state(&app).with_unlocked(|v| Ok(v.delete_telnet_host(&id)?))?;
        sync::local_change(&app);
        // Its open tabs stay connected, as an SSH host's do.
        Ok(())
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn telnet_host_duplicate(app: AppHandle, id: String) -> AppResult<TelnetHostView> {
    blocking(move || {
        let view = crate::state::state(&app).with_unlocked(|v| {
            let mut host = find(v, &id)?;
            host.name = copy_name(&host.name, &all_names(v));
            host.favorite = false;
            host.sort = v.place_new_host(Some(&id))?;
            let new_id = v.put(None, Item::TelnetHost(host))?;
            Ok(telnet_host_view(&new_id, &find(v, &new_id)?, v))
        })?;
        sync::local_change(&app);
        Ok(view)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn telnet_host_copy_password(app: AppHandle, id: String) -> AppResult<()> {
    blocking(move || {
        let state = crate::state::state(&app);
        let password = state.with_unlocked(|v| {
            let password = find(v, &id)?.password;
            if password.is_empty() {
                return Err(AppError::invalid(
                    "password",
                    "this host has no saved password",
                ));
            }
            Ok(password)
        })?;
        crate::commands::hosts::copy_secret(&app, &state, password)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn telnet_open(
    app: AppHandle,
    state: State<'_, AppState>,
    host_id: String,
    options: LocalOpenOptions,
    channel: Channel<TermFrame>,
) -> AppResult<String> {
    let epoch = state.page_epoch();
    let (host, proxy) = state.with_unlocked(|v| {
        let host = find(v, &host_id)?;
        let proxy = crate::ssh::resolve_proxy(v, &host.proxy)?;
        Ok((host, proxy))
    })?;
    let login = AutoLogin::new(
        Some(host.username.clone()),
        Some(host.password.as_str().to_owned()),
    );
    let target = Target {
        host_id: Some(host_id),
        address: &host.address,
        port: host.port,
        proxy,
    };
    open(&app, &state, epoch, target, login, &options, channel).await
}

/// Through this device's default proxy. The user logs in by hand.
#[tauri::command]
#[specta::specta]
pub async fn telnet_open_target(
    app: AppHandle,
    state: State<'_, AppState>,
    address: String,
    port: u16,
    options: LocalOpenOptions,
    channel: Channel<TermFrame>,
) -> AppResult<String> {
    let epoch = state.page_epoch();
    let address = address.trim();
    if address.is_empty() || port == 0 {
        return Err(AppError::invalid("address", "address is required"));
    }
    let proxy = state.with_unlocked(|v| {
        crate::ssh::resolve_proxy(v, &hatoba_core::model::HostProxy::DeviceDefault)
    })?;
    let target = Target {
        host_id: None,
        address,
        port,
        proxy,
    };
    open(
        &app,
        &state,
        epoch,
        target,
        AutoLogin::new(None, None),
        &options,
        channel,
    )
    .await
}

struct Target<'a> {
    host_id: Option<String>,
    address: &'a str,
    port: u16,
    proxy: Option<hatoba_ssh::ProxyConfig>,
}

async fn open(
    app: &AppHandle,
    state: &AppState,
    epoch: u64,
    target: Target<'_>,
    login: AutoLogin,
    options: &LocalOpenOptions,
    channel: Channel<TermFrame>,
) -> AppResult<String> {
    let stream = hatoba_ssh::dial(
        target.proxy.as_ref(),
        target.address,
        target.port,
        CONNECT_TIMEOUT,
    )
    .await
    .map_err(AppError::from)?;
    let (cols, rows) = clamp_size(options.cols, options.rows);
    // As the `telnet` command does, only the Telnet port opens the option negotiation.
    let negotiate = target.port == TELNET_PORT;
    let session_id = device::run(app, state, epoch, target.host_id, channel, || {
        TelnetSession::start(stream, cols, rows, negotiate, login)
    })?;
    tracing::info!("telnet connected");
    Ok(session_id)
}

impl From<TelnetEvent> for DeviceEvent {
    fn from(event: TelnetEvent) -> Self {
        match event {
            TelnetEvent::Data(bytes) => Self::Data(bytes),
            // Why it ended shows in the terminal, as for SSH tabs.
            TelnetEvent::Closed { error } => Self::Closed {
                error: error
                    .clone()
                    .map(|m| AppError::ssh(SshErrorKind::Disconnected, m)),
                shown: error,
            },
        }
    }
}

// jscpd:ignore-start
// IPC commands like local_write's: the bindings take their names and parameters from here.
#[tauri::command]
#[specta::specta]
pub async fn telnet_write(
    state: State<'_, AppState>,
    session_id: String,
    data: String,
) -> AppResult<()> {
    write(&state, &session_id, data.into_bytes())
}

/// Writes bytes as they are, for xterm's binary mouse reports (see `ssh_write_bytes`).
#[tauri::command]
#[specta::specta]
pub async fn telnet_write_bytes(
    state: State<'_, AppState>,
    session_id: String,
    data: Vec<u8>,
) -> AppResult<()> {
    write(&state, &session_id, data)
}
// jscpd:ignore-end

fn write(state: &AppState, session_id: &str, data: Vec<u8>) -> AppResult<()> {
    // Like SSH sessions, Telnet tabs take no input behind the lock screen.
    state.check_unlocked()?;
    state
        .telnet
        .get(session_id)?
        .session
        .write(data)
        .map_err(|_| AppError::not_found("session"))
}

#[tauri::command]
#[specta::specta]
pub async fn telnet_resize(
    state: State<'_, AppState>,
    session_id: String,
    cols: u32,
    rows: u32,
) -> AppResult<()> {
    let live = state.telnet.get(&session_id)?;
    let (cols, rows) = clamp_size(cols, rows);
    live.session.resize(cols, rows);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn telnet_close(state: State<'_, AppState>, session_id: String) -> AppResult<()> {
    state.telnet.close(&session_id);
    Ok(())
}

#[cfg(test)]
mod tests {
    use hatoba_core::KdfParams;

    use super::*;
    use crate::dto::ProxyMode;

    fn vault() -> Vault {
        let mut v = Vault::open_in_memory().unwrap();
        v.create_with_params(&hatoba_core::new_id(), KdfParams::for_tests())
            .unwrap();
        v
    }

    fn input() -> TelnetHostInput {
        TelnetHostInput {
            id: None,
            name: String::new(),
            address: " 10.0.0.2 ".into(),
            port: 23,
            username: "admin".into(),
            password: Some("pw".into()),
            group_id: None,
            tags: vec!["lab".into(), " lab ".into(), String::new()],
            favorite: false,
            proxy_mode: ProxyMode::DeviceDefault,
            proxy_id: None,
            note: String::new(),
            ai_notes: String::new(),
        }
    }

    #[test]
    fn a_telnet_host_is_named_after_its_address_and_keeps_its_password() {
        let v = vault();
        let host = telnet_host_from_input(&input(), None, &v).unwrap();
        assert_eq!(host.name, "10.0.0.2");
        assert_eq!(host.tags, ["lab"]);
        let kept = telnet_host_from_input(
            &TelnetHostInput {
                password: None,
                ..input()
            },
            Some(&host),
            &v,
        )
        .unwrap();
        assert_eq!(kept.password.as_str(), "pw");
        let removed = telnet_host_from_input(
            &TelnetHostInput {
                password: Some(String::new()),
                ..input()
            },
            Some(&host),
            &v,
        )
        .unwrap();
        assert!(removed.password.is_empty());
    }

    #[test]
    fn a_telnet_host_form_is_checked() {
        let v = vault();
        let bad = |edit: fn(&mut TelnetHostInput)| {
            let mut i = input();
            edit(&mut i);
            telnet_host_from_input(&i, None, &v).unwrap_err().field
        };
        assert_eq!(bad(|i| i.address = " ".into()).as_deref(), Some("address"));
        assert_eq!(bad(|i| i.port = 0).as_deref(), Some("port"));
        assert_eq!(
            bad(|i| i.password = Some("a\rb".into())).as_deref(),
            Some("password")
        );
        assert_eq!(
            bad(|i| i.group_id = Some("nope".into())).as_deref(),
            Some("group_id")
        );
        assert_eq!(
            bad(|i| i.proxy_mode = ProxyMode::Proxy).as_deref(),
            Some("proxy_id")
        );
    }
}
