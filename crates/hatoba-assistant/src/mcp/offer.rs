use std::sync::Arc;
use std::time::Duration;

use hatoba_ai::chat::ToolDef;
use hatoba_ai::mcp::deferred::ListedTool;
use hatoba_ai::mcp::{self, McpConnection, McpPrompt, McpResource, McpTool, McpTransportConfig};
use hatoba_ai::provider::Protocol;
use hatoba_core::Vault;
use serde_json::Value;

use super::device::{DeviceState, error_kind, transport_config};
use crate::dto::{
    McpPromptArgumentView, McpPromptView, McpResourceView, McpToolAnnotations, McpToolView,
};

pub(super) const FETCH_TIMEOUT: Duration = Duration::from_secs(60);
/// What a whole message may attach (`MESSAGE_MAX_BYTES` in `attachments.ts`). A larger one
/// is refused here rather than sent to the WebView to be refused there.
pub(super) const MAX_FETCH_BYTES: usize = 512 * 1024;

/// A running server's listed tools with their JSON schemas pre-cleaned once per list/relist for
/// both schema dialects (`Anthropic` vs OpenAI-family), so AI requests never rerun `clean_schema`
/// under the vault mutex.
#[derive(Clone, Debug)]
pub(super) struct ServerTools {
    tools: Arc<[McpTool]>,
    anthropic_schemas: Arc<[Value]>,
    chat_schemas: Arc<[Value]>,
}

impl Default for ServerTools {
    fn default() -> Self {
        Self {
            tools: Arc::from([]),
            anthropic_schemas: Arc::from([]),
            chat_schemas: Arc::from([]),
        }
    }
}

impl ServerTools {
    pub(super) fn new(tools: Vec<McpTool>) -> Self {
        let anthropic_schemas: Arc<[Value]> = tools
            .iter()
            .map(|t| mcp::clean_schema(&t.input_schema, Protocol::Anthropic))
            .collect();
        let chat_schemas: Arc<[Value]> = tools
            .iter()
            .map(|t| mcp::clean_schema(&t.input_schema, Protocol::ChatCompletions))
            .collect();
        Self {
            tools: Arc::from(tools),
            anthropic_schemas,
            chat_schemas,
        }
    }

    pub(super) fn len(&self) -> usize {
        self.tools.len()
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    fn schema(&self, protocol: Protocol, index: usize) -> &Value {
        match protocol {
            Protocol::Anthropic => &self.anthropic_schemas[index],
            Protocol::ChatCompletions | Protocol::Responses | Protocol::SystemOne => {
                &self.chat_schemas[index]
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct OfferedTool {
    pub name: String,
    pub server_id: String,
    pub server_name: String,
    pub tool: McpTool,
}

#[derive(Clone, Debug)]
pub(super) struct OfferedEntry {
    pub(super) name: String,
    pub(super) server_id: String,
    pub(super) server_name: String,
    source: ServerTools,
    index: usize,
}

impl OfferedEntry {
    pub(super) fn tool(&self) -> &McpTool {
        &self.source.tools[self.index]
    }

    pub(super) fn to_offered_tool(&self) -> OfferedTool {
        OfferedTool {
            name: self.name.clone(),
            server_id: self.server_id.clone(),
            server_name: self.server_name.clone(),
            tool: self.tool().clone(),
        }
    }

    pub(super) fn view(&self, device: &DeviceState) -> McpToolView {
        tool_view_parts(device, &self.name, &self.server_id, self.tool())
    }
}

#[derive(Clone, Debug, Default)]
pub struct Offer {
    pub(super) tools: Vec<OfferedEntry>,
}

impl Offer {
    /// The servers are `(id, name, tools)` sorted by name, then id.
    pub(super) fn new(servers: &[(String, String, ServerTools)]) -> Self {
        let input: Vec<(&str, Vec<&str>)> = servers
            .iter()
            .map(|(_, name, tools)| {
                (
                    name.as_str(),
                    tools.tools.iter().map(|t| t.name.as_str()).collect(),
                )
            })
            .collect();
        let names = mcp::tool_names(&input);
        let tools = servers
            .iter()
            .zip(names)
            .flat_map(|((id, server_name, tools), names)| {
                names
                    .into_iter()
                    .enumerate()
                    .map(|(index, name)| OfferedEntry {
                        name,
                        server_id: id.clone(),
                        server_name: server_name.clone(),
                        source: tools.clone(),
                        index,
                    })
            })
            .collect();
        Self { tools }
    }

    /// Descriptions as the server wrote them, schemas pre-cleaned for the protocol.
    pub fn tool_defs(&self, protocol: Protocol) -> Vec<ToolDef> {
        self.tools
            .iter()
            .map(|t| ToolDef {
                name: t.name.clone(),
                description: t.tool().description.clone(),
                input_schema: t.source.schema(protocol, t.index).clone(),
            })
            .collect()
    }

    pub fn listed(&self) -> Vec<ListedTool<'_>> {
        self.tools
            .iter()
            .map(|t| ListedTool {
                name: &t.name,
                server_id: &t.server_id,
                server: &t.server_name,
                tool: t.tool(),
            })
            .collect()
    }

    /// As a response records them and the `mcp_change` note names them.
    pub fn server_names(&self) -> Vec<String> {
        mcp::change::server_names(self.tools.iter().map(|t| t.server_name.as_str()))
    }

    pub(super) fn find(&self, name: &str) -> Option<OfferedTool> {
        self.tools
            .iter()
            .find(|t| t.name == name)
            .map(OfferedEntry::to_offered_tool)
    }
}

pub(super) struct Wanted {
    /// `(id, name, config)` of every server enabled on this device and not switched off for the
    /// conversation, with or without a terminal tab, sorted by name, then id.
    pub(super) wanted: Vec<(String, String, McpTransportConfig)>,
    pub(super) live: Vec<String>,
    pub(super) off: Vec<String>,
}

impl Wanted {
    pub(super) fn read(v: &Vault, disabled: &[String]) -> Self {
        let device = DeviceState::load(v);
        let servers = v.mcp_servers();
        let live: Vec<String> = servers.iter().map(|(id, _)| id.clone()).collect();
        let mut wanted: Vec<(String, String, McpTransportConfig)> = Vec::new();
        let mut off = Vec::new();
        for (id, s) in servers {
            if !device.enabled(&id, &s.transport) {
                off.push(id);
            } else if !disabled.contains(&id) {
                let config = transport_config(&s.transport);
                wanted.push((id, s.name, config));
            }
        }
        wanted.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        Self { wanted, live, off }
    }
}

pub fn tool_view(device: &DeviceState, tool: &OfferedTool) -> McpToolView {
    tool_view_parts(device, &tool.name, &tool.server_id, &tool.tool)
}

fn tool_view_parts(
    device: &DeviceState,
    name: &str,
    server_id: &str,
    tool: &McpTool,
) -> McpToolView {
    let a = &tool.annotations;
    McpToolView {
        name: name.to_owned(),
        tool: tool.name.clone(),
        description: tool.description.clone(),
        annotations: McpToolAnnotations {
            title: a.title.clone(),
            read_only_hint: a.read_only_hint,
            destructive_hint: a.destructive_hint,
            idempotent_hint: a.idempotent_hint,
            open_world_hint: a.open_world_hint,
        },
        always_allow: device.allows(server_id, &tool.name),
    }
}

pub(super) fn prompt_view(prompt: &McpPrompt) -> McpPromptView {
    McpPromptView {
        name: prompt.name.clone(),
        title: prompt.title.clone(),
        description: prompt.description.clone(),
        arguments: prompt
            .arguments
            .iter()
            .map(|a| McpPromptArgumentView {
                name: a.name.clone(),
                description: a.description.clone(),
                required: a.required,
            })
            .collect(),
    }
}

pub(super) fn resource_view(resource: &McpResource) -> McpResourceView {
    McpResourceView {
        uri: resource.uri.clone(),
        name: resource.name.clone(),
        title: resource.title.clone(),
        description: resource.description.clone(),
        mime_type: resource.mime_type.clone(),
    }
}

/// `None` for a list not asked for, or one whose listing failed: a server whose prompts or
/// resources cannot be listed still serves its tools, so the failure is only logged, and
/// the next menu opening lists them again.
pub(super) async fn list_extras(
    id: &str,
    conn: &McpConnection,
    prompts: bool,
    resources: bool,
) -> (Option<Vec<McpPrompt>>, Option<Vec<McpResource>>) {
    let prompts = async {
        if !prompts {
            return None;
        }
        conn.list_prompts()
            .await
            .inspect_err(|e| {
                tracing::warn!(
                    server_id = id,
                    kind = error_kind(e),
                    "MCP prompt listing failed"
                );
            })
            .ok()
    };
    let resources = async {
        if !resources {
            return None;
        }
        conn.list_resources()
            .await
            .inspect_err(|e| {
                tracing::warn!(
                    server_id = id,
                    kind = error_kind(e),
                    "MCP resource listing failed"
                );
            })
            .ok()
    };
    futures::join!(prompts, resources)
}

pub(super) fn fits_message(text: String, server: &str, what: &str) -> Result<String, String> {
    if text.len() > MAX_FETCH_BYTES {
        return Err(format!(
            "the {what} of the MCP server \"{server}\" is over {} KB, more than a message can attach",
            MAX_FETCH_BYTES / 1024
        ));
    }
    Ok(text)
}
