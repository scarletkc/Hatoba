//! Views carry only the names of environment and header values, and an input value of `null` keeps
//! the saved one. A saved value goes to the WebView only from `mcp_server_show_value`, when the
//! user asks to see it (§3.2). The values, the pasted import text and the servers' messages are never
//! logged.

use std::collections::HashSet;

use hatoba_ai::AiError;
use hatoba_ai::mcp::McpError;
use hatoba_ai::mcp::config::{ImportReport, export_json, parse_import};
use hatoba_ai::provider::validate_base_url;
use hatoba_assistant::mcp::{
    DeviceState, McpEvents, config_view, core_transport, find_server, proxy_info, set_always_allow,
    set_enabled, tool_info, transport_config, transport_view,
};
use hatoba_core::Vault;
use hatoba_core::model::{Item, McpServer, McpTransport};
use reqwest::header::{HeaderName, HeaderValue};
use tauri::{AppHandle, State};
use tauri_specta::Event;
use zeroize::Zeroizing;

use crate::dto::{
    McpImportPreview, McpImportServer, McpImportSkipped, McpPromptArgumentInput, McpProxyInfo,
    McpSecretInput, McpServerInput, McpServerStatus, McpServerView, McpStatusEvent, McpToolInfo,
    McpTransportInput,
};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::state::AppState;
use crate::sync;

const NAME_MAX: usize = 64;

/// Headers the Streamable HTTP transport or the HTTP stack sets itself (as `hatoba_ai::mcp`
/// refuses them when connecting).
const RESERVED_HEADERS: [&str; 9] = [
    "accept",
    "connection",
    "content-length",
    "content-type",
    "host",
    "last-event-id",
    "mcp-protocol-version",
    "mcp-session-id",
    "transfer-encoding",
];

pub struct AppMcpEvents(pub AppHandle);

impl McpEvents for AppMcpEvents {
    fn status(&self, status: McpServerStatus) {
        let _ = McpStatusEvent(status).emit(&self.0);
    }
}

fn sentence(text: &str) -> String {
    let mut chars = text.trim().chars();
    let mut out: String = chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default();
    if !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

pub(crate) fn server_view(id: &str, server: &McpServer, device: &DeviceState) -> McpServerView {
    let here = device.server(id);
    McpServerView {
        id: id.to_owned(),
        name: server.name.clone(),
        transport: transport_view(&server.transport),
        always_ask: server.always_ask,
        enabled: device.enabled(id, &server.transport),
        always_allow: here.always_allow,
        always_allow_tools: here.always_allow_tools,
        updated_at: server.updated_at,
    }
}

pub(crate) fn servers_list(v: &Vault) -> Vec<McpServerView> {
    let device = DeviceState::load(v);
    let mut list: Vec<McpServerView> = v
        .mcp_servers()
        .iter()
        .map(|(id, s)| server_view(id, s, &device))
        .collect();
    list.sort_by_cached_key(|s| (s.name.to_lowercase(), s.id.clone()));
    list
}

fn name_taken(v: &Vault, name: &str, except: Option<&str>) -> bool {
    let name = name.to_lowercase();
    v.mcp_servers()
        .iter()
        .any(|(id, s)| Some(id.as_str()) != except && s.name.trim().to_lowercase() == name)
}

fn checked_name(v: &Vault, name: &str, except: Option<&str>) -> AppResult<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AppError::invalid("name", "A name is required."));
    }
    if name.chars().count() > NAME_MAX {
        return Err(AppError::invalid(
            "name",
            format!("The name can have at most {NAME_MAX} characters."),
        ));
    }
    if name_taken(v, name, except) {
        return Err(AppError::invalid(
            "name",
            format!("A server named \"{name}\" already exists."),
        ));
    }
    Ok(name.to_owned())
}

fn secrets(
    field: &str,
    inputs: &[McpSecretInput],
    saved: Option<&std::collections::BTreeMap<String, Zeroizing<String>>>,
    check: impl Fn(&str, &str) -> Result<(), String>,
) -> AppResult<std::collections::BTreeMap<String, Zeroizing<String>>> {
    let mut out = std::collections::BTreeMap::new();
    let mut seen = HashSet::new();
    for input in inputs {
        let key = input.key.trim();
        if key.is_empty() {
            return Err(AppError::invalid(field, "Every entry needs a name."));
        }
        if !seen.insert(key.to_lowercase()) {
            return Err(AppError::invalid(field, format!("{key} is listed twice.")));
        }
        let value = match (&input.value, saved.and_then(|s| s.get(key))) {
            (Some(value), _) => Zeroizing::new(value.clone()),
            (None, Some(saved)) => saved.clone(),
            (None, None) => {
                return Err(AppError::invalid(
                    field,
                    format!("Enter a value for {key}."),
                ));
            }
        };
        check(key, &value).map_err(|message| AppError::invalid(field, message))?;
        out.insert(key.to_owned(), value);
    }
    Ok(out)
}

fn check_env(key: &str, value: &str) -> Result<(), String> {
    if key.contains(['=', '\0']) {
        return Err(format!("\"{key}\" is not a valid variable name."));
    }
    if value.contains('\0') {
        return Err(format!("The value of {key} is not valid."));
    }
    Ok(())
}

fn check_header(key: &str, value: &str) -> Result<(), String> {
    if HeaderName::from_bytes(key.as_bytes()).is_err() {
        return Err(format!("\"{key}\" is not a valid header name."));
    }
    if RESERVED_HEADERS.contains(&key.to_ascii_lowercase().as_str()) {
        return Err(format!("{key} is set by Hatoba and cannot be changed."));
    }
    if HeaderValue::from_str(value).is_err() {
        return Err(format!("The value of {key} is not a valid header value."));
    }
    Ok(())
}

/// A `null` value keeps the saved value of that key, only from a saved transport of the same kind.
pub(crate) fn transport_from_input(
    input: &McpTransportInput,
    saved: Option<&McpTransport>,
    url: Option<String>,
) -> AppResult<McpTransport> {
    match input {
        McpTransportInput::Stdio { command, args, env } => {
            let command = command.trim();
            if command.is_empty() {
                return Err(AppError::invalid("command", "A command is required."));
            }
            if command.contains('\0') || args.iter().any(|a| a.contains('\0')) {
                return Err(AppError::invalid(
                    "command",
                    "The command line is not valid.",
                ));
            }
            let saved = match saved {
                Some(McpTransport::Stdio { env, .. }) => Some(env),
                _ => None,
            };
            Ok(McpTransport::Stdio {
                command: command.to_owned(),
                args: args.clone(),
                env: secrets("env", env, saved, check_env)?,
            })
        }
        McpTransportInput::Http { headers, .. } => {
            let saved = match saved {
                Some(McpTransport::Http { headers, .. }) => Some(headers),
                _ => None,
            };
            Ok(McpTransport::Http {
                url: url.ok_or_else(|| AppError::invalid("url", "A URL is required."))?,
                headers: secrets("headers", headers, saved, check_header)?,
            })
        }
    }
}

fn checked_url(input: &McpTransportInput) -> AppResult<Option<String>> {
    let McpTransportInput::Http { url, .. } = input else {
        return Ok(None);
    };
    let url = url.trim();
    if url.is_empty() {
        return Err(AppError::invalid("url", "A URL is required."));
    }
    validate_base_url(url).map_err(|e| {
        let message = match &e {
            AiError::InvalidUrl(m) => m.replacen("the base URL", "the URL", 1),
            other => other.to_string(),
        };
        AppError::invalid("url", sentence(&message))
    })?;
    Ok(Some(url.to_owned()))
}

pub(crate) struct Saved {
    pub view: McpServerView,
    pub changed: bool,
    pub server: McpServer,
}

/// A server created here is enabled on this device; one edited here keeps what this device chose
/// for it.
pub(crate) fn save_server(
    v: &mut Vault,
    input: &McpServerInput,
    url: Option<String>,
) -> AppResult<Saved> {
    let name = checked_name(v, &input.name, input.id.as_deref())?;
    let existing = match &input.id {
        Some(id) => Some(find_server(v, id)?),
        None => None,
    };
    let transport = transport_from_input(
        &input.transport,
        existing.as_ref().map(|s| &s.transport),
        url,
    )?;
    let changed = existing
        .as_ref()
        .is_none_or(|s| s.name != name || s.transport != transport);
    let mut device = DeviceState::load(v);
    let id = v.put(
        input.id.as_deref(),
        Item::McpServer(McpServer {
            name,
            transport,
            always_ask: input.always_ask,
            updated_at: 0,
        }),
    )?;
    let server = find_server(v, &id)?;
    let before = device.clone();
    if input.id.is_none() {
        device.server_mut(&id, &server.transport).enabled = Some(true);
    } else {
        device.edited(&id, &server.transport);
    }
    if device != before {
        device.save(v)?;
    }
    Ok(Saved {
        view: server_view(&id, &server, &device),
        changed,
        server,
    })
}

pub(crate) fn delete_server(v: &mut Vault, id: &str) -> AppResult<()> {
    find_server(v, id)?;
    v.delete(id)?;
    let mut device = DeviceState::load(v);
    device.remove(id);
    device.save(v)
}

fn parse(json: &str) -> AppResult<ImportReport> {
    parse_import(json).map_err(|e| match e {
        McpError::InvalidConfig(message) => AppError::invalid("json", sentence(&message)),
        other => AppError::invalid("json", sentence(&other.to_string())),
    })
}

pub(crate) fn import_preview(v: &Vault, report: &ImportReport) -> McpImportPreview {
    McpImportPreview {
        servers: report
            .servers
            .iter()
            .map(|s| McpImportServer {
                name: s.name.clone(),
                transport: config_view(&s.transport),
                exists: name_taken(v, s.name.trim(), None),
            })
            .collect(),
        skipped: report
            .skipped
            .iter()
            .map(|(name, reason)| McpImportSkipped {
                name: name.clone(),
                reason: sentence(reason),
            })
            .collect(),
    }
}

fn free_name(v: &Vault, name: &str) -> String {
    let base: String = name.trim().chars().take(NAME_MAX).collect();
    let base = if base.is_empty() {
        "server".to_owned()
    } else {
        base
    };
    if !name_taken(v, &base, None) {
        return base;
    }
    (2..)
        .map(|n| {
            let suffix = format!("-{n}");
            let keep = NAME_MAX - suffix.chars().count();
            format!("{}{suffix}", base.chars().take(keep).collect::<String>())
        })
        .find(|candidate| !name_taken(v, candidate, None))
        .expect("the suffixes are unbounded")
}

/// A taken name gets a numeric suffix, so an import never replaces a server.
pub(crate) fn import_servers(v: &mut Vault, report: ImportReport) -> AppResult<Vec<McpServerView>> {
    let mut device = DeviceState::load(v);
    let mut ids = Vec::with_capacity(report.servers.len());
    for server in report.servers {
        let name = free_name(v, &server.name);
        let transport = core_transport(server.transport);
        let id = v.put(
            None,
            Item::McpServer(McpServer {
                name,
                transport: transport.clone(),
                always_ask: false,
                updated_at: 0,
            }),
        )?;
        device.server_mut(&id, &transport).enabled = Some(true);
        ids.push(id);
    }
    device.save(v)?;
    ids.iter()
        .map(|id| Ok(server_view(id, &find_server(v, id)?, &device)))
        .collect()
}

pub(crate) fn export(v: &Vault) -> String {
    let mut servers = v.mcp_servers();
    servers.sort_by_cached_key(|(id, s)| (s.name.to_lowercase(), id.clone()));
    let list: Vec<(String, hatoba_ai::mcp::McpTransportConfig)> = servers
        .iter()
        .map(|(_, s)| (s.name.clone(), transport_config(&s.transport)))
        .collect();
    export_json(&list)
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_servers_list(state: State<'_, AppState>) -> AppResult<Vec<McpServerView>> {
    state.with_unlocked_blocking(|v| Ok(servers_list(v))).await
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_server_save(
    app: AppHandle,
    state: State<'_, AppState>,
    input: McpServerInput,
) -> AppResult<McpServerView> {
    let url = checked_url(&input.transport)?;
    let saved = state
        .with_unlocked_blocking(move |v| save_server(v, &input, url))
        .await?;
    let id = saved.view.id.clone();
    tracing::info!(server_id = %id, transport = saved.server.transport.kind_str(), "MCP server saved");
    sync::local_change(&app);
    if saved.changed {
        state
            .mcp
            .restart_if_active(
                &state.vault,
                &id,
                &saved.server.name,
                transport_config(&saved.server.transport),
                saved.view.enabled,
            )
            .await;
    }
    Ok(saved.view)
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_server_delete(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> AppResult<()> {
    let delete_id = id.clone();
    state
        .with_unlocked_blocking(move |v| delete_server(v, &delete_id))
        .await?;
    tracing::info!(server_id = %id, "MCP server deleted");
    sync::local_change(&app);
    state.mcp.forget(&state.vault, &id).await;
    Ok(())
}

/// The saved value of the environment variable or header named `key`.
#[tauri::command]
#[specta::specta]
pub async fn mcp_server_show_value(
    state: State<'_, AppState>,
    id: String,
    key: String,
) -> AppResult<String> {
    state
        .with_unlocked_blocking(move |v| saved_value(v, &id, &key))
        .await
}

fn saved_value(v: &Vault, id: &str, key: &str) -> AppResult<String> {
    let values = match find_server(v, id)?.transport {
        McpTransport::Stdio { env, .. } => env,
        McpTransport::Http { headers, .. } => headers,
    };
    values
        .get(key)
        .map(|value| value.to_string())
        .ok_or_else(|| AppError::not_found("value"))
}

/// On this device only.
#[tauri::command]
#[specta::specta]
pub async fn mcp_server_set_enabled(
    state: State<'_, AppState>,
    id: String,
    enabled: bool,
) -> AppResult<()> {
    let target_id = id.clone();
    state
        .with_unlocked_blocking(move |v| set_enabled(v, &target_id, enabled))
        .await?;
    if !enabled {
        state.mcp.stop(&state.vault, &id).await;
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_server_status(
    state: State<'_, AppState>,
    id: String,
) -> AppResult<McpServerStatus> {
    let target_id = id.clone();
    let device = state
        .with_unlocked_blocking(move |v| {
            find_server(v, &target_id)?;
            Ok(DeviceState::load(v))
        })
        .await?;
    Ok(state.mcp.status(&device, &id))
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_server_start(
    state: State<'_, AppState>,
    id: String,
) -> AppResult<McpServerStatus> {
    let target_id = id.clone();
    let (name, config) = state
        .with_unlocked_blocking(move |v| {
            let server = find_server(v, &target_id)?;
            Ok((server.name, transport_config(&server.transport)))
        })
        .await?;
    Ok(state.mcp.start_now(&state.vault, &id, &name, config).await)
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_server_stop(state: State<'_, AppState>, id: String) -> AppResult<()> {
    let target_id = id.clone();
    state
        .with_unlocked_blocking(move |v| find_server(v, &target_id).map(drop))
        .await?;
    state.mcp.stop(&state.vault, &id).await;
    Ok(())
}

/// One tool (the server's own name), or every tool with `tool` null.
#[tauri::command]
#[specta::specta]
pub async fn mcp_set_always_allow(
    state: State<'_, AppState>,
    server_id: String,
    tool: Option<String>,
    allow: bool,
) -> AppResult<()> {
    let target_id = server_id.clone();
    state
        .with_unlocked_blocking(move |v| set_always_allow(v, &target_id, tool.as_deref(), allow))
        .await?;
    let (mcp, vault) = (state.mcp.clone(), state.vault.clone());
    crate::state::blocking(move || {
        mcp.emit(&vault, &server_id);
        Ok(())
    })
    .await
}

/// From the offer of the conversation's latest request, as `ai_tool_run` resolves it, else from the
/// running servers. Null when neither has it, or its server was deleted; the panel then asks in
/// either mode.
#[tauri::command]
#[specta::specta]
pub async fn mcp_tool_info(
    state: State<'_, AppState>,
    conversation_id: String,
    name: String,
) -> AppResult<Option<McpToolInfo>> {
    let mcp = state.mcp.clone();
    state
        .with_unlocked_blocking(move |v| Ok(tool_info(v, &mcp, &conversation_id, &name)))
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_proxy_info(
    state: State<'_, AppState>,
    conversation_id: String,
    // Not `arguments`, which the generated TypeScript binding could not name a parameter.
    call_arguments: String,
) -> AppResult<McpProxyInfo> {
    let mcp = state.mcp.clone();
    state
        .with_unlocked_blocking(move |v| Ok(proxy_info(v, &mcp, &conversation_id, &call_arguments)))
        .await
}

/// Starts the servers a conversation with `disabled_mcp_servers` switched off uses, as its next
/// message would, and lists their prompts and resources again after a `list_changed`;
/// `ai://mcp-status` brings them. Returns at once.
#[tauri::command]
#[specta::specta]
pub async fn mcp_warm(
    state: State<'_, AppState>,
    disabled_mcp_servers: Vec<String>,
) -> AppResult<()> {
    if !state.is_unlocked() {
        return Err(AppError::locked());
    }
    state.mcp.warm(&state.vault, disabled_mcp_servers);
    Ok(())
}

/// Fails with `ai` and the reason.
#[tauri::command]
#[specta::specta]
pub async fn mcp_prompt_get(
    state: State<'_, AppState>,
    server_id: String,
    name: String,
    // Not `arguments`, which the generated TypeScript binding could not name a parameter.
    prompt_arguments: Vec<McpPromptArgumentInput>,
) -> AppResult<String> {
    let arguments = prompt_arguments
        .into_iter()
        .map(|a| (a.name, serde_json::Value::String(a.value)))
        .collect();
    state
        .mcp
        .get_prompt(&state.vault, &server_id, &name, arguments)
        .await
        .map_err(|message| AppError::new(ErrorCode::Ai, message))
}

/// Fails with `ai` and the reason, such as a resource with only binary content.
#[tauri::command]
#[specta::specta]
pub async fn mcp_resource_read(
    state: State<'_, AppState>,
    server_id: String,
    uri: String,
) -> AppResult<String> {
    state
        .mcp
        .read_resource(&state.vault, &server_id, &uri)
        .await
        .map_err(|message| AppError::new(ErrorCode::Ai, message))
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_import_preview(
    state: State<'_, AppState>,
    json: String,
) -> AppResult<McpImportPreview> {
    let json = Zeroizing::new(json);
    let report = parse(&json)?;
    state
        .with_unlocked_blocking(move |v| Ok(import_preview(v, &report)))
        .await
}

/// Adds every importable server; env and header values move into the vault.
#[tauri::command]
#[specta::specta]
pub async fn mcp_import(
    app: AppHandle,
    state: State<'_, AppState>,
    json: String,
) -> AppResult<Vec<McpServerView>> {
    let json = Zeroizing::new(json);
    let report = parse(&json)?;
    let views = state
        .with_unlocked_blocking(move |v| import_servers(v, report))
        .await?;
    tracing::info!(count = views.len(), "MCP servers imported");
    sync::local_change(&app);
    Ok(views)
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_export(state: State<'_, AppState>) -> AppResult<String> {
    state.with_unlocked_blocking(|v| Ok(export(v))).await
}

#[cfg(test)]
mod tests;
