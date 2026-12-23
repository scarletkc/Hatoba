use std::collections::HashMap;
use std::sync::Arc;

use hatoba_ai::chat::ToolDef;
use hatoba_ai::entry::{AiEntry, EntryBody};
use hatoba_ai::error::AiError;
use hatoba_ai::models::known_model;
use hatoba_ai::provider::{AuthHeader, Effort, ModelSpec, Protocol, ProviderConfig};
use hatoba_ai::skills::{BUILTIN_NAME, builtin_description};
use hatoba_ai::tools::{
    self, LocalPrompt, PromptContext, PromptModel, PromptTools, ToolPlace, ToolSet,
};
use hatoba_core::Vault;
use hatoba_core::model::{
    AiEffort as CoreEffort, AiModel as CoreModel, AiProtocol as CoreProtocol, AiProvider, Item,
    MAX_CUSTOM_INSTRUCTIONS_BYTES, MAX_HOST_AI_NOTES_BYTES,
};
use hatoba_core::sync::SharedVault;
use zeroize::Zeroizing;

use super::entries::{cancel_open_calls, find_conversation};
use super::job::web_search_for;
use super::notes::mcp_deferred;
use super::places::{local_name, quick_label, saved_host};
use super::skills::enabled_skills;
use super::{AiEnv, AiManager, Halt, Request, Turn, chatgpt, lock, memory};
use crate::dto::{
    AiAuthHeader, AiEffort, AiLocalTab, AiProtocol, AiTurnContext, AiTurnEvent, LocalShellKind,
};
use crate::error::{AppError, AppResult};
use crate::mcp::Offer;

impl AiManager {
    /// Where a request goes, by the settings as they are now: a wait for a connection ends with
    /// what the user corrects meanwhile. Fails once the provider or the model is gone, so nothing
    /// more goes to an address the user removed, and once the provider speaks another protocol
    /// than the one the request was built for.
    pub(super) fn route(
        &self,
        vault: &SharedVault,
        request: &Request,
    ) -> Result<(reqwest::Client, ProviderConfig), AiError> {
        let (provider, _) = resolve_model(&lock(vault), &request.provider_id, &request.model.id)
            .map_err(AiError::Outdated)?;
        if provider.protocol != request.provider.protocol {
            return Err(AiError::Outdated(
                "The provider's protocol was changed before the request went through. Try again."
                    .into(),
            ));
        }
        Ok((self.http(), provider))
    }

    pub(super) fn prepare(
        &self,
        vault: &SharedVault,
        env: &dyn AiEnv,
        conversation_id: &str,
        turn: &Turn,
        offer: &Offer,
    ) -> Result<Request, Halt> {
        let mut stored = false;
        let result =
            self.prepare_locked(&mut lock(vault), conversation_id, turn, offer, &mut stored);
        if stored {
            env.changed();
        }
        result
    }

    fn prepare_locked(
        &self,
        v: &mut Vault,
        conversation_id: &str,
        turn: &Turn,
        offer: &Offer,
        stored: &mut bool,
    ) -> Result<Request, Halt> {
        if turn.cancel.is_cancelled() || !v.is_unlocked() {
            return Err(Halt::Stopped);
        }
        let conversation = find_conversation(v, conversation_id)
            .map_err(|_| Halt::Failed("The conversation no longer exists.".into()))?;
        let mut cached = turn.synced_entries(v, conversation_id)?;
        let cancelled = cancel_open_calls(v, conversation_id, &mut cached.entries, HashMap::new())?;
        if !cancelled.is_empty() {
            *stored = true;
            cached.stamp = v.ai_entries_stamp();
        }
        let from = cached
            .entries
            .context_from(conversation.context_start.as_deref());
        let deferred = mcp_deferred(&cached.entries.list);
        let raw_from = self.raw_from(conversation_id, &cached.entries.ids[from..]);
        let last_entry_id = cached.entries.ids.last().cloned();
        // `Arc<AiEntry>` handles: the request shares the entries rather than copying them.
        let context = cached.entries.list[from..].to_vec();
        turn.seed_entries(cached);
        for entry in cancelled {
            turn.emit(AiTurnEvent::Entry { entry });
        }
        if nothing_to_send(&context) {
            return Err(Halt::Idle);
        }
        let request = next_request(
            v,
            &turn.context,
            turn.server_id.as_deref(),
            offer,
            context,
            deferred,
            raw_from,
            last_entry_id,
        )
        .map_err(Halt::Failed)?;
        self.note_answered_by(v, conversation_id, &turn.context.provider_id);
        Ok(request)
    }

    /// The conversation's next request without its message, for a request that adds its own
    /// last one. `defers`: that message defers the MCP tools, which the stored entries do not
    /// say yet. `turn`: the turn whose entries to read, if any.
    #[expect(
        clippy::too_many_arguments,
        reason = "the pieces of a next request, read under one vault lock"
    )]
    pub(super) fn context_request(
        &self,
        v: &Vault,
        conversation_id: &str,
        turn: Option<&Turn>,
        context: &AiTurnContext,
        server_id: Option<&str>,
        offer: &Offer,
        defers: bool,
    ) -> AppResult<Request> {
        let conversation = find_conversation(v, conversation_id)?;
        let (list, deferred, raw_from, last_entry_id) =
            self.turn_entries(v, conversation_id, turn, |entries| {
                let from = entries.context_from(conversation.context_start.as_deref());
                let deferred = defers || mcp_deferred(&entries.list);
                let raw_from = self.raw_from(conversation_id, &entries.ids[from..]);
                let last_entry_id = entries.ids.last().cloned();
                let list = entries.list[from..].to_vec();
                Ok((list, deferred, raw_from, last_entry_id))
            })?;
        next_request(
            v,
            context,
            server_id,
            offer,
            list,
            deferred,
            raw_from,
            last_entry_id,
        )
        .map_err(|message| AppError::invalid("model_id", message))
    }
}

/// Every request of a turn, every Compact request, side question's and suggestion's is built
/// here, so the last three have their turn's prefix. The error is a sentence for the panel.
#[expect(
    clippy::too_many_arguments,
    reason = "assembles the turn's next Request from pre-resolved context parts"
)]
pub(super) fn next_request(
    v: &Vault,
    context: &AiTurnContext,
    server_id: Option<&str>,
    offer: &Offer,
    entries: Vec<Arc<AiEntry>>,
    deferred: bool,
    raw_from: usize,
    last_entry_id: Option<String>,
) -> Result<Request, String> {
    let (provider, model) = resolve_model(v, &context.provider_id, &context.model_id)?;
    let (system, mut tools) = prompt(v, context, None, server_id);
    // After the built-in tools, those of the MCP servers, with or without a tab, or, once the
    // conversation's MCP tools are deferred, the two tools that stand for them whatever servers
    // are on.
    if deferred {
        tools.extend(tools::deferred_mcp_tools());
    } else {
        tools.extend(offer.tool_defs(provider.protocol));
    }
    Ok(Request {
        provider_id: context.provider_id.clone(),
        provider,
        model,
        effort: context.effort.map(Into::into),
        system,
        tools,
        entries,
        raw_from,
        last_entry_id,
    })
}

/// Whether a request built from these entries would carry nothing, or end with an assistant
/// message (newer models reject that as a prefill). The adapter skips blank assistant entries
/// and places every result right after its call, so those are looked past.
pub(super) fn nothing_to_send(entries: &[Arc<AiEntry>]) -> bool {
    for entry in entries.iter().rev() {
        match &entry.body {
            EntryBody::Tool { .. } => {}
            EntryBody::Assistant(a) if a.text.trim().is_empty() && a.tool_calls.is_empty() => {}
            EntryBody::Assistant(a) => return a.tool_calls.is_empty(),
            EntryBody::User { .. } | EntryBody::Summary { .. } => return false,
        }
    }
    true
}

/// `fallback` is `None` but for the request without tools that a Compact request or a side
/// question falls back to, whose `PromptTools` says what it asks for. `server_id` is the
/// tab's SSH server's identification string.
pub(super) fn prompt(
    v: &Vault,
    context: &AiTurnContext,
    fallback: Option<PromptTools>,
    server_id: Option<&str>,
) -> (String, Vec<ToolDef>) {
    let host = context.host_id.as_deref().and_then(|id| saved_host(v, id));
    let target = context.target.as_ref().map(quick_label);
    // A local tab's computer, named like a host, and its shell.
    let local = local_tab(context);
    let local_named = local.map(|l| local_name(&l.device));
    // A WSL distribution's user is its own, which Windows does not know.
    let local_user = local
        .filter(|l| l.kind != Some(LocalShellKind::Wsl))
        .map(|_| hatoba_local::system::default_user());
    let os = hatoba_local::system::os_label();
    let local_prompt = local.and_then(|l| {
        Some(LocalPrompt {
            device: &l.device,
            os: &os,
            shell: l.shell.as_deref()?,
            place: tool_place(context),
            wsl: l.kind == Some(LocalShellKind::Wsl),
        })
    });
    let provider = v.get(&context.provider_id).and_then(Item::as_ai_provider);
    let model_name = provider
        .and_then(|p| p.models.iter().find(|m| m.id == context.model_id))
        .map_or("", |m| m.name.as_str());
    let settings = v.settings();
    let mut skills: Vec<(String, String)> = enabled_skills(v)
        .into_iter()
        .map(|(_, s)| (s.name, s.description))
        .collect();
    if settings.ai.builtin_skill_enabled {
        skills.push((BUILTIN_NAME.to_owned(), builtin_description()));
    }
    let date = chrono::Local::now().format("%Y-%m-%d").to_string();
    let offered = match (fallback, context.tab) {
        (Some(plain), _) => plain,
        (None, false) => PromptTools::NoTerminal,
        (None, true) => PromptTools::Terminal,
    };
    let system = tools::system_prompt(&PromptContext {
        model: PromptModel {
            id: &context.model_id,
            name: model_name,
            provider: provider.map_or("", |p| p.name.as_str()),
        },
        host_name: host
            .as_ref()
            .map(|h| h.name)
            .or(target.as_deref())
            .or(local_named.as_deref()),
        host_user: host
            .as_ref()
            .map(|h| h.username)
            .or(context.target.as_ref().map(|t| t.username.as_str()))
            .or(local_user.as_deref()),
        server_id,
        local: local_prompt,
        device: context.device.map(Into::into),
        date: &date,
        instructions: bytes_prefix(
            &settings.ai.custom_instructions,
            MAX_CUSTOM_INSTRUCTIONS_BYTES,
        ),
        host_notes: host.map_or("", |h| bytes_prefix(h.ai_notes, MAX_HOST_AI_NOTES_BYTES)),
        skills: &skills,
        memory: settings.ai.memory,
        tools: offered,
    });
    let defs = if fallback.is_none() {
        builtin_tools(v, context)
    } else {
        Vec::new()
    };
    (system, defs)
}

pub(super) fn builtin_tools(v: &Vault, context: &AiTurnContext) -> Vec<ToolDef> {
    tools::builtin_tools(&ToolSet {
        terminal: context.tab,
        web_search: web_search_for(v, &context.provider_id, &context.model_id).is_some(),
        read_skill: !enabled_skills(v).is_empty() || v.settings().ai.builtin_skill_enabled,
        memory: memory::on(v),
        place: tool_place(context),
    })
}

fn local_tab(context: &AiTurnContext) -> Option<&AiLocalTab> {
    context
        .local
        .as_ref()
        .filter(|_| context.host_id.is_none() && context.target.is_none())
}

fn tool_place(context: &AiTurnContext) -> ToolPlace {
    if context.device.is_some() {
        return ToolPlace::Device;
    }
    match local_tab(context).and_then(|l| l.kind) {
        None => ToolPlace::Ssh,
        Some(LocalShellKind::Unix | LocalShellKind::Wsl) => ToolPlace::Local,
        Some(LocalShellKind::Powershell | LocalShellKind::Cmd | LocalShellKind::GitBash) => {
            ToolPlace::LocalWindows
        }
    }
}

/// At most the first `max` bytes of `s`, cut at a character. Saving refuses longer text; text
/// synced from elsewhere (an older build counted characters) is cut.
pub(super) fn bytes_prefix(s: &str, max: usize) -> &str {
    let mut end = max.min(s.len());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Read once when a turn starts, so every request of the turn has the same system prompt.
/// Only with a connected tab.
pub(super) fn turn_server_id(env: &dyn AiEnv, context: &AiTurnContext) -> Option<String> {
    if !context.tab {
        return None;
    }
    context
        .session_id
        .as_deref()
        .and_then(|id| env.server_id(id))
}

pub(super) fn resolve_model(
    v: &Vault,
    provider_id: &str,
    model_id: &str,
) -> Result<(ProviderConfig, ModelSpec), String> {
    let provider = v
        .get(provider_id)
        .and_then(Item::as_ai_provider)
        .ok_or_else(|| "The model's provider no longer exists. Choose another model.".to_owned())?;
    let model = provider
        .models
        .iter()
        .find(|m| m.id == model_id)
        .ok_or_else(|| {
            format!("The model \"{model_id}\" is not in its provider's model list. Choose another model.")
        })?;
    Ok((
        provider_config(provider_id, provider),
        model_spec(provider, model),
    ))
}

/// What the row leaves unknown comes from models.dev for the provider's protocol, so a model
/// saved before models.dev knew it, or typed in, gets the same as one fetched now.
pub fn model_spec(provider: &AiProvider, model: &CoreModel) -> ModelSpec {
    let mut spec = ModelSpec {
        id: model.id.clone(),
        context_window: model.context_window,
        max_output_tokens: model.max_output_tokens,
        efforts: model
            .efforts
            .as_ref()
            .map(|levels| levels.iter().copied().map(model_effort).collect()),
        adaptive_thinking: model.adaptive_thinking,
    };
    spec.fill_known(request_protocol(provider));
    spec
}

/// A ChatGPT provider speaks Responses whatever its stored protocol says.
fn request_protocol(provider: &AiProvider) -> Protocol {
    if provider.chatgpt.is_some() {
        Protocol::Responses
    } else {
        protocol(provider.protocol)
    }
}

/// When the form saves `provider` with another protocol than `before` had, the levels and
/// adaptive thinking a row holds as models.dev gave them for the old protocol are dropped, so
/// models.dev fills what the new one takes. The form shows a row's unknown fields as
/// models.dev has them and saves what it shows, so without this a gateway's Claude model
/// moved to Chat Completions would keep sending Anthropic's levels there.
pub fn drop_levels_of_old_protocol(before: &AiProvider, provider: &mut AiProvider) {
    let old = request_protocol(before);
    if old == request_protocol(provider) {
        return;
    }
    for model in &mut provider.models {
        let Some(known) = known_model(&model.id, old) else {
            continue;
        };
        let levels = model
            .efforts
            .as_ref()
            .map(|levels| levels.iter().copied().map(model_effort).collect::<Vec<_>>());
        if known.efforts.is_some() && levels == known.efforts {
            model.efforts = None;
        }
        if known.adaptive_thinking.is_some() && model.adaptive_thinking == known.adaptive_thinking {
            model.adaptive_thinking = None;
        }
    }
}

/// A ChatGPT provider is a Responses provider at OpenAI's API, whose requests carry an access
/// token of this device's session.
pub fn provider_config(id: &str, p: &AiProvider) -> ProviderConfig {
    if p.chatgpt.is_some() {
        return ProviderConfig {
            protocol: Protocol::Responses,
            base_url: chatgpt::BASE_URL.to_owned(),
            api_key: Zeroizing::default(),
            auth_header: AuthHeader::Authorization,
            chatgpt: Some(hatoba_ai::chatgpt::ChatgptAuth {
                sessions: chatgpt::sessions().clone(),
                id: id.to_owned(),
            }),
        };
    }
    ProviderConfig {
        protocol: protocol(p.protocol),
        base_url: p.base_url.clone(),
        api_key: p.api_key.clone(),
        auth_header: AiAuthHeader::from(p.auth_header).into(),
        chatgpt: None,
    }
}

fn protocol(p: CoreProtocol) -> Protocol {
    AiProtocol::from(p).into()
}

fn model_effort(e: CoreEffort) -> Effort {
    AiEffort::from(e).into()
}
