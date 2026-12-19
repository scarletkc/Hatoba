use hatoba_core::model::{Item, SerialHost};
use hatoba_core::vault::Vault;
use hatoba_serial::{PortSettings, SerialError, SerialEvent, SerialSession};
use tauri::ipc::Channel;
use tauri::{AppHandle, State};

use crate::commands::hosts::{
    MAX_NAME_CHARS, all_names, check_ai_notes, check_group, check_item_size, copy_name,
    tags_from_input,
};
use crate::convert::{serial_host_view, serial_host_views};
use crate::device::{self, DeviceEvent};
use crate::dto::{
    SerialFlowControl, SerialHostInput, SerialHostView, SerialParity, SerialPortView,
};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::state::{AppState, blocking};
use crate::sync;
use crate::terminal::TermFrame;

const MAX_PORT_CHARS: usize = 255;

fn find(vault: &Vault, id: &str) -> AppResult<SerialHost> {
    vault
        .get(id)
        .and_then(Item::as_serial_host)
        .cloned()
        .ok_or_else(|| AppError::not_found("host"))
}

/// The port's path, trimmed, or `None` when it is empty.
fn checked_serial_port(port: Option<&str>) -> AppResult<Option<&str>> {
    let port = port.map(str::trim).filter(|p| !p.is_empty());
    if port.is_some_and(|p| p.chars().count() > MAX_PORT_CHARS || p.contains(char::is_control)) {
        return Err(AppError::invalid("serial_port", "port is not valid"));
    }
    Ok(port)
}

pub fn serial_host_from_input(
    input: &SerialHostInput,
    existing: Option<&SerialHost>,
    vault: &Vault,
) -> AppResult<SerialHost> {
    let name = match input.name.trim() {
        "" => checked_serial_port(input.serial_port.as_deref())?
            .ok_or_else(|| AppError::invalid("name", "name is required"))?
            .chars()
            .take(MAX_NAME_CHARS)
            .collect(),
        name if name.chars().count() > MAX_NAME_CHARS => {
            return Err(AppError::invalid("name", "name is too long"));
        }
        name => name.to_owned(),
    };
    if input.baud_rate == 0 {
        return Err(AppError::invalid("baud_rate", "baud rate is required"));
    }
    if !(5..=8).contains(&input.data_bits) {
        return Err(AppError::invalid(
            "data_bits",
            "data bits must be between 5 and 8",
        ));
    }
    if !(1..=2).contains(&input.stop_bits) {
        return Err(AppError::invalid("stop_bits", "stop bits must be 1 or 2"));
    }
    check_ai_notes(&input.ai_notes)?;
    check_group(input.group_id.as_deref(), vault)?;
    Ok(SerialHost {
        name,
        baud_rate: input.baud_rate,
        data_bits: input.data_bits,
        parity: input.parity.into(),
        stop_bits: input.stop_bits,
        flow_control: input.flow_control.into(),
        group_id: input.group_id.clone(),
        tags: tags_from_input(&input.tags),
        favorite: input.favorite,
        sort: existing.map_or(0, |h| h.sort),
        note: input.note.clone(),
        ai_notes: input.ai_notes.clone(),
        updated_at: 0,
    })
}

/// The ports this computer has now.
#[tauri::command]
#[specta::specta]
pub async fn serial_ports() -> Vec<SerialPortView> {
    hatoba_serial::list()
        .await
        .into_iter()
        .map(|p| SerialPortView {
            path: p.path,
            name: p.name,
        })
        .collect()
}

#[tauri::command]
#[specta::specta]
pub async fn serial_hosts_list(state: State<'_, AppState>) -> AppResult<Vec<SerialHostView>> {
    state
        .with_unlocked_blocking(|v| {
            let mut hosts = serial_host_views(v);
            hosts.sort_by_cached_key(|h| h.name.to_lowercase());
            Ok(hosts)
        })
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn serial_host_save(app: AppHandle, input: SerialHostInput) -> AppResult<SerialHostView> {
    blocking(move || {
        let view = crate::state::state(&app).with_unlocked(|v| {
            let existing = match &input.id {
                Some(id) => Some(find(v, id)?),
                None => None,
            };
            let port = checked_serial_port(input.serial_port.as_deref())?;
            let mut host = serial_host_from_input(&input, existing.as_ref(), v)?;
            if existing.is_none() {
                host.sort = v.place_new_host(None)?;
            }
            let item = Item::SerialHost(host);
            check_item_size(v, &item)?;
            let id = v.put(input.id.as_deref(), item)?;
            v.set_serial_port(&id, port)?;
            Ok(serial_host_view(&id, &find(v, &id)?, v))
        })?;
        sync::local_change(&app);
        Ok(view)
    })
    .await
}

/// Changes only what this device keeps of the host, so nothing syncs.
#[tauri::command]
#[specta::specta]
pub async fn serial_host_set_port(
    state: State<'_, AppState>,
    id: String,
    serial_port: Option<String>,
) -> AppResult<SerialHostView> {
    state
        .with_unlocked_blocking(move |v| {
            let host = find(v, &id)?;
            v.set_serial_port(&id, checked_serial_port(serial_port.as_deref())?)?;
            Ok(serial_host_view(&id, &host, v))
        })
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn serial_host_delete(app: AppHandle, id: String) -> AppResult<()> {
    blocking(move || {
        crate::state::state(&app).with_unlocked(|v| Ok(v.delete_serial_host(&id)?))?;
        sync::local_change(&app);
        Ok(())
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn serial_host_duplicate(app: AppHandle, id: String) -> AppResult<SerialHostView> {
    blocking(move || {
        let view = crate::state::state(&app).with_unlocked(|v| {
            let mut host = find(v, &id)?;
            host.name = copy_name(&host.name, &all_names(v));
            host.favorite = false;
            host.sort = v.place_new_host(Some(&id))?;
            let port = v.local_state(&id).serial_port;
            let new_id = v.put(None, Item::SerialHost(host))?;
            v.set_serial_port(&new_id, port.as_deref())?;
            Ok(serial_host_view(&new_id, &find(v, &new_id)?, v))
        })?;
        sync::local_change(&app);
        Ok(view)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn serial_open(
    app: AppHandle,
    state: State<'_, AppState>,
    host_id: String,
    channel: Channel<TermFrame>,
) -> AppResult<String> {
    let epoch = state.page_epoch();
    let (host, path) = state.with_unlocked(|v| {
        let path = v
            .local_state(&host_id)
            .serial_port
            .ok_or_else(|| AppError::invalid("serial_port", "no port is chosen on this device"))?;
        Ok((find(v, &host_id)?, path))
    })?;
    let settings = PortSettings {
        baud_rate: host.baud_rate,
        data_bits: host.data_bits,
        parity: SerialParity::from(host.parity).into(),
        stop_bits: host.stop_bits,
        flow_control: SerialFlowControl::from(host.flow_control).into(),
    };
    let port = hatoba_serial::open(&path, settings)
        .await
        .map_err(serial_error)?;
    let session_id = device::run(&app, &state, epoch, Some(host_id), channel, || {
        SerialSession::start(port)
    })?;
    tracing::info!("serial port opened");
    Ok(session_id)
}

fn serial_error(e: SerialError) -> AppError {
    let code = match &e {
        SerialError::NotFound => ErrorCode::SerialNotFound,
        SerialError::Busy => ErrorCode::SerialBusy,
        SerialError::Denied => ErrorCode::SerialDenied,
        SerialError::Gone => ErrorCode::SerialGone,
        SerialError::Closed => return AppError::not_found("session"),
        SerialError::Unusable(_) => ErrorCode::Serial,
    };
    AppError::new(code, e.to_string())
}

impl From<SerialEvent> for DeviceEvent {
    fn from(event: SerialEvent) -> Self {
        match event {
            SerialEvent::Data(bytes) => Self::Data(bytes),
            SerialEvent::Closed { error } => Self::Closed {
                error: error.map(serial_error),
                shown: None,
            },
        }
    }
}

// jscpd:ignore-start
// IPC commands like telnet_write's: the bindings take their names and parameters from here.
#[tauri::command]
#[specta::specta]
pub async fn serial_write(
    state: State<'_, AppState>,
    session_id: String,
    data: String,
) -> AppResult<()> {
    write(&state, &session_id, data.into_bytes())
}

/// Writes bytes as they are, for xterm's binary mouse reports (see `ssh_write_bytes`).
#[tauri::command]
#[specta::specta]
pub async fn serial_write_bytes(
    state: State<'_, AppState>,
    session_id: String,
    data: Vec<u8>,
) -> AppResult<()> {
    write(&state, &session_id, data)
}
// jscpd:ignore-end

fn write(state: &AppState, session_id: &str, data: Vec<u8>) -> AppResult<()> {
    // Like SSH sessions, serial tabs take no input behind the lock screen.
    state.check_unlocked()?;
    let live = state.serial.get(session_id)?;
    live.session.write(data).map_err(serial_error)
}

#[tauri::command]
#[specta::specta]
pub async fn serial_send_break(state: State<'_, AppState>, session_id: String) -> AppResult<()> {
    state.check_unlocked()?;
    let live = state.serial.get(&session_id)?;
    live.session.send_break().await.map_err(serial_error)
}

#[tauri::command]
#[specta::specta]
pub async fn serial_close(state: State<'_, AppState>, session_id: String) -> AppResult<()> {
    state.serial.close(&session_id);
    Ok(())
}

#[cfg(test)]
mod tests {
    use hatoba_core::KdfParams;

    use super::*;

    fn vault() -> Vault {
        let mut v = Vault::open_in_memory().unwrap();
        v.create_with_params(&hatoba_core::new_id(), KdfParams::for_tests())
            .unwrap();
        v
    }

    fn input() -> SerialHostInput {
        SerialHostInput {
            id: None,
            name: " rack switch ".into(),
            baud_rate: 115_200,
            data_bits: 8,
            parity: SerialParity::Even,
            stop_bits: 1,
            flow_control: SerialFlowControl::None,
            serial_port: Some(" COM3 ".into()),
            group_id: None,
            tags: vec!["lab".into(), " lab ".into(), String::new()],
            favorite: false,
            note: String::new(),
            ai_notes: String::new(),
        }
    }

    #[test]
    fn a_serial_host_without_a_name_takes_its_port_as_one() {
        let v = vault();
        let named = |name: &str, port: Option<&str>| {
            let input = SerialHostInput {
                name: name.into(),
                serial_port: port.map(str::to_owned),
                ..input()
            };
            serial_host_from_input(&input, None, &v)
        };
        assert_eq!(
            named(" rack switch ", Some("COM3")).unwrap().name,
            "rack switch"
        );
        assert_eq!(named(" ", Some(" COM3 ")).unwrap().name, "COM3");
        for port in [None, Some(" ")] {
            let err = named("", port).unwrap_err();
            assert_eq!(err.field.as_deref(), Some("name"));
        }
    }

    #[test]
    fn a_serial_host_form_is_checked() {
        let v = vault();
        let host = serial_host_from_input(&input(), None, &v).unwrap();
        assert_eq!(host.parity, hatoba_core::model::SerialParity::Even);
        assert_eq!(host.tags, ["lab"]);
        let bad = |edit: fn(&mut SerialHostInput)| {
            let mut i = input();
            edit(&mut i);
            serial_host_from_input(&i, None, &v).unwrap_err().field
        };
        assert_eq!(bad(|i| i.baud_rate = 0).as_deref(), Some("baud_rate"));
        assert_eq!(bad(|i| i.data_bits = 9).as_deref(), Some("data_bits"));
        assert_eq!(bad(|i| i.stop_bits = 0).as_deref(), Some("stop_bits"));
        assert_eq!(
            bad(|i| i.group_id = Some("nope".into())).as_deref(),
            Some("group_id")
        );
        assert_eq!(checked_serial_port(Some(" COM3 ")).unwrap(), Some("COM3"));
        assert_eq!(checked_serial_port(Some(" ")).unwrap(), None);
        assert!(checked_serial_port(Some("COM3\0")).is_err());
    }
}
