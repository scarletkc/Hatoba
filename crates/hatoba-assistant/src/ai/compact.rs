use std::collections::HashMap;
use std::sync::Arc;

use hatoba_ai::AiError;
use hatoba_ai::chat::{StreamEvent, ToolDef, stream_chat};
use hatoba_ai::entry::{AiEntry, AssistantEntry, EntryBody};
use hatoba_ai::provider::ModelSpec;
use hatoba_ai::tools::{self, escape_closing_tag};
use hatoba_core::Vault;
use hatoba_core::model::Item;
use hatoba_core::sync::SharedVault;
use tokio_util::sync::CancellationToken;

use super::entries::{CachedEntries, Entries, append, cancel_open_calls, find_conversation};
use super::notes::{mcp_deferred, noted_permission};
use super::places::conversation_memory_place;
use super::request::{next_request, resolve_model, turn_server_id};
use super::side::{COMPACT, SideRequest, log_side_request_usage};
use super::view::{entry_view, error_kind, error_text};
use super::{AiEnv, AiManager, OpGuard, Request, Turn, lock, memory, unlocked};
use crate::dto::{AiEntryView, AiTurnContext, AiTurnEvent};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::mcp::Offer;
use crate::now_ms;

impl AiManager {
    /// The conversation counts as compacting until the summary is stored, which refuses a side
    /// question.
    pub async fn compact(
        &self,
        vault: &SharedVault,
        env: &dyn AiEnv,
        conversation_id: &str,
        context: &AiTurnContext,
        instructions: Option<&str>,
    ) -> AppResult<AiEntryView> {
        let mut stored = false;
        let prepared = self.prepare_compact(vault, conversation_id, context, &mut stored);
        if stored {
            env.changed();
        }
        let op = prepared?;
        // The MCP tools the next request offers, so the Compact request offers them too.
        let offer = self.0.mcp.offer(vault, context, &op.cancel).await;
        let server_id = turn_server_id(env, context);
        let compact = {
            let v = unlocked(vault)?;
            if op.cancel.is_cancelled() {
                return Err(AppError::new(
                    ErrorCode::Cancelled,
                    "compaction was stopped",
                ));
            }
            self.compact_request(
                &v,
                conversation_id,
                context,
                server_id.as_deref(),
                &offer,
                &compact_instruction(instructions),
                false,
            )?
        };
        let summary = match self.summarize(conversation_id, compact, &op.cancel).await {
            Ok(summary) => summary,
            Err(e) => {
                tracing::warn!(
                    conversation_id,
                    kind = error_kind(&e),
                    status = ?e.status(),
                    "AI compaction failed"
                );
                return Err(e.into());
            }
        };
        let Some(summary) = summary else {
            return Err(AppError::new(
                ErrorCode::Ai,
                "the model returned no summary",
            ));
        };
        let view = {
            let mut v = unlocked(vault)?;
            if op.cancel.is_cancelled() {
                return Err(AppError::new(
                    ErrorCode::Cancelled,
                    "compaction was stopped",
                ));
            }
            let view = self.store_summary(&mut v, conversation_id, &summary)?;
            // The summary no longer holds the files the model read or prior stale raw blocks.
            self.0.seen.forget(conversation_id);
            self.forget_no_raw(conversation_id);
            view
        };
        drop(op);
        tracing::info!(conversation_id, "AI conversation compacted");
        env.changed();
        Ok(view)
    }

    fn prepare_compact(
        &self,
        vault: &SharedVault,
        conversation_id: &str,
        context: &AiTurnContext,
        stored: &mut bool,
    ) -> AppResult<OpGuard<'_>> {
        let mut v = unlocked(vault)?;
        let conversation = find_conversation(&v, conversation_id)?;
        if self.is_running(conversation_id) {
            return Err(AppError::invalid("conversation_id", "a turn is running"));
        }
        // The summary would be built before the revert is recorded.
        self.not_reverting(conversation_id)?;
        let mut entries = Entries::load(&v, conversation_id)?;
        if !cancel_open_calls(&mut v, conversation_id, &mut entries, HashMap::new())?.is_empty() {
            *stored = true;
        }
        self.seed_entries(
            conversation_id,
            CachedEntries::from_parts(entries, v.ai_entries_stamp()),
        );
        self.forget_file_bases(conversation_id);
        self.forget_verdicts(conversation_id);
        let can_compact = self.sync_entries(&v, conversation_id, |cached| {
            let from = cached
                .entries
                .context_from(conversation.context_start.as_deref());
            Ok(compactable(&cached.entries.list[from..]))
        })?;
        if !can_compact {
            return Err(AppError::invalid("conversation_id", "nothing to compact"));
        }
        resolve_model(&v, &context.provider_id, &context.model_id)
            .map_err(|message| AppError::invalid("model_id", message))?;
        Ok(self.start_compaction(conversation_id))
    }

    /// An answer that calls tools or has no text is dropped (none of its calls runs or is
    /// stored), and the request goes once more without tools, with the system prompt that says
    /// so. `None` when that answer is no summary either: an endpoint can still return calls
    /// without tools, and their text is then only what comes before them.
    async fn summarize(
        &self,
        conversation_id: &str,
        compact: SideRequest,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, AiError> {
        let SideRequest {
            mut request,
            plain_system,
        } = compact;
        let http = self.http();
        let last_entry_id = request.last_entry_id.clone();
        let raw_ignored = std::sync::atomic::AtomicBool::new(false);
        let mut note_raw = |event: StreamEvent| {
            if matches!(event, StreamEvent::RawIgnored) {
                raw_ignored.store(true, std::sync::atomic::Ordering::Relaxed);
                self.note_raw_ignored(conversation_id, last_entry_id.as_deref());
            }
        };
        let response = stream_chat(
            &http,
            &request.provider,
            &request.chat(),
            cancel,
            &mut note_raw,
        )
        .await?;
        log_side_request_usage(conversation_id, COMPACT, false, response.usage);
        if let Some(summary) = summary_of(&response) {
            return Ok(Some(summary));
        }
        tracing::info!(
            conversation_id,
            tool_calls = response.tool_calls.len(),
            "AI compaction answered without a summary; asking again without tools"
        );
        request.tools = Vec::new();
        request.system = plain_system;
        if raw_ignored.load(std::sync::atomic::Ordering::Relaxed) {
            request.raw_from = request.entries.len();
        }
        let response = stream_chat(
            &http,
            &request.provider,
            &request.chat(),
            cancel,
            &mut note_raw,
        )
        .await?;
        log_side_request_usage(conversation_id, COMPACT, true, response.usage);
        if !response.tool_calls.is_empty() {
            tracing::info!(
                conversation_id,
                tool_calls = response.tool_calls.len(),
                "AI compaction answered with tool calls again"
            );
        }
        Ok(summary_of(&response))
    }

    /// The conversation counts as compacting from the start, which refuses a side question.
    /// `existing_offer` reuses the offer `start_turn` already resolved when present.
    pub(super) async fn compact_before(
        &self,
        vault: &SharedVault,
        env: &dyn AiEnv,
        conversation_id: &str,
        turn: &Turn,
        defers: bool,
        existing_offer: Option<&Offer>,
    ) -> Result<(), CompactFailure> {
        let _compaction = self.start_compaction(conversation_id);
        let owned_offer;
        let offer = match existing_offer {
            Some(offer) => offer,
            None => {
                owned_offer = self.0.mcp.offer(vault, &turn.context, &turn.cancel).await;
                &owned_offer
            }
        };
        let compact = {
            let v = lock(vault);
            if turn.cancel.is_cancelled() || !v.is_unlocked() {
                return Err(CompactFailure::Stopped);
            }
            self.compact_request(
                &v,
                conversation_id,
                &turn.context,
                turn.server_id.as_deref(),
                offer,
                COMPACT_INSTRUCTION,
                defers,
            )
            .map_err(|e| CompactFailure::Failed {
                status: None,
                message: e.detail,
            })?
        };
        self.auto_compact(vault, env, conversation_id, turn, compact)
            .await
    }

    /// The conversation counts as compacting until the summary is stored, which refuses a side
    /// question.
    pub(super) async fn auto_compact(
        &self,
        vault: &SharedVault,
        env: &dyn AiEnv,
        conversation_id: &str,
        turn: &Turn,
        compact: SideRequest,
    ) -> Result<(), CompactFailure> {
        let _compaction = self.start_compaction(conversation_id);
        tracing::info!(conversation_id, "AI context nearly full; compacting");
        let summary = match self.summarize(conversation_id, compact, &turn.cancel).await {
            Ok(summary) => summary,
            Err(_) if turn.cancel.is_cancelled() => return Err(CompactFailure::Stopped),
            Err(AiError::Cancelled) => return Err(CompactFailure::Stopped),
            Err(e) => {
                tracing::warn!(
                    conversation_id,
                    kind = error_kind(&e),
                    status = ?e.status(),
                    "AI automatic compaction failed"
                );
                return Err(CompactFailure::Failed {
                    status: e.status(),
                    message: error_text(&e),
                });
            }
        };
        let Some(summary) = summary else {
            tracing::warn!(conversation_id, "AI automatic compaction got no summary");
            return Err(CompactFailure::Failed {
                status: None,
                message: "The context is nearly full, and the model returned no summary \
                          when asked to compact it."
                    .into(),
            });
        };
        {
            let mut v = lock(vault);
            if turn.cancel.is_cancelled() || !v.is_unlocked() {
                return Err(CompactFailure::Stopped);
            }
            match self.store_summary(&mut v, conversation_id, &summary) {
                Ok(view) => {
                    self.0.seen.forget(conversation_id);
                    self.forget_no_raw(conversation_id);
                    turn.emit(AiTurnEvent::Entry { entry: view });
                }
                Err(e) if e.code == ErrorCode::Locked => return Err(CompactFailure::Stopped),
                Err(e) => {
                    return Err(CompactFailure::Failed {
                        status: None,
                        message: e.detail,
                    });
                }
            }
        }
        tracing::info!(conversation_id, "AI conversation compacted automatically");
        env.changed();
        Ok(())
    }

    /// `defers`: the message it comes before defers the MCP tools, which its stored entries do
    /// not say yet.
    #[expect(
        clippy::too_many_arguments,
        reason = "the pieces of compact, read under one vault lock"
    )]
    fn compact_request(
        &self,
        v: &Vault,
        conversation_id: &str,
        context: &AiTurnContext,
        server_id: Option<&str>,
        offer: &Offer,
        instruction: &str,
        defers: bool,
    ) -> AppResult<SideRequest> {
        let conversation = find_conversation(v, conversation_id)?;
        let (list, deferred, raw_from, last_entry_id) =
            self.sync_entries(v, conversation_id, |cached| {
                let entries = &cached.entries;
                let from = entries.context_from(conversation.context_start.as_deref());
                let deferred = defers || mcp_deferred(&entries.list);
                let raw_from = self.raw_from(conversation_id, &entries.ids[from..]);
                let last_entry_id = entries.ids.last().cloned();
                let list = entries.list[from..].to_vec();
                Ok((list, deferred, raw_from, last_entry_id))
            })?;
        if !compactable(&list) {
            return Err(AppError::invalid("conversation_id", "nothing to compact"));
        }
        let next = next_request(
            v,
            context,
            server_id,
            offer,
            list,
            deferred,
            raw_from,
            last_entry_id,
        )
        .map_err(|message| AppError::invalid("model_id", message))?;
        Ok(SideRequest::compact(v, context, next, instruction))
    }

    /// The model sees nothing before a summary, so the summary starts with the `permission_mode`
    /// note of the mode the model was told of, which the request puts before the summary's
    /// block: the mode stays that one, also for the rest of a turn compacted between tool
    /// calls. A conversation whose messages never named one gets no note, and its next message
    /// names the mode. The `memory` note follows it, with the memories as they are now.
    fn store_summary(
        &self,
        v: &mut Vault,
        conversation_id: &str,
        summary: &str,
    ) -> AppResult<AiEntryView> {
        let mut conversation = find_conversation(v, conversation_id)?;
        let noted = self.sync_entries(v, conversation_id, |cached| {
            Ok(noted_permission(&cached.entries.list))
        })?;
        let place = conversation_memory_place(v, &conversation);
        let text = format!(
            "{}{}{summary}",
            noted.map(tools::permission_mode_block).unwrap_or_default(),
            memory::note(v, place.as_ref())
        );
        let entry = Arc::new(AiEntry::summary(now_ms(), text));
        let before = v.ai_entries_stamp();
        let entry_id = append(v, conversation_id, &entry)?;
        let after = v.ai_entries_stamp();
        let view = entry_view(&entry_id, &entry);
        self.record_appended_entry(conversation_id, before, entry_id.clone(), entry, after);
        conversation.context_start = Some(entry_id);
        v.put(Some(conversation_id), Item::AiConversation(conversation))?;
        Ok(view)
    }
}

/// The request offers the conversation's tools, so it first asks for text only. The summary
/// leaves out what the assistant can use: every request states that in its system prompt,
/// and a summary written by the fallback without tools would otherwise tell the requests
/// after it that there are none. It leaves out the memories too: the summary is stored with
/// them as they are then, and a copy in the summary would outlive an edit of one.
pub(super) const COMPACT_INSTRUCTION: &str = "Respond with text only. Do not call any tools.\n\n\
     Summarize the conversation so far so that the summary can replace it as the context of the \
     rest of this conversation. Keep everything later work needs: the user's goals and requests, \
     the hosts and systems involved, the commands that were run and their outcomes, files and \
     settings that were changed, decisions made, and open problems and next steps. Leave out what \
     no longer matters, and leave out what the assistant can use, such as its tools, skills and \
     terminal connection: every request states that in its system prompt, and it can change \
     between requests. The memories in a <memory> note are stored with the summary as they are \
     then, so leave out what the note says. Write the summary in the user's language and reply \
     with the summary only.";

/// The turn goes on from the summary alone after this one, so it asks for the task in
/// progress and its next step as well.
pub(super) const COMPACT_MID_TURN_INSTRUCTION: &str = "Respond with text only. Do not call any tools.\n\n\
     The context is nearly full in the middle of a task. Summarize the conversation so far so \
     that the summary can replace it and the task can go on from it. Keep the user's goals and \
     requests, the hosts and systems involved, the task in progress and the step it has reached, \
     what the latest tool results showed, the commands that were run and their outcomes, files \
     and settings that were changed, decisions made, and the next step. Leave out what no longer \
     matters, and leave out what the assistant can use, such as its tools, skills and terminal \
     connection: every request states that in its system prompt, and it can change between \
     requests. The memories in a <memory> note are stored with the summary as they are then, so \
     leave out what the note says. Write the summary in the user's language and reply with the \
     summary only.";

const COMPACT_MAX_TOKENS: u64 = 16_000;

/// In hundredths of the context window: what a context just under the auto-compact
/// threshold leaves free, less a hundredth for the instruction and the error of the
/// estimate, so the request stays inside the window.
const COMPACT_OUTPUT_PERCENT: u64 = 9;

const AUTO_COMPACT_TENTHS: u64 = 9;

/// The same as the panel's meter.
const CHARS_PER_TOKEN: usize = 4;

pub(super) enum CompactFailure {
    Stopped,
    Failed {
        status: Option<u16>,
        message: String,
    },
}

pub(super) fn compact_instruction(instructions: Option<&str>) -> String {
    match instructions.map(str::trim).filter(|s| !s.is_empty()) {
        None => COMPACT_INSTRUCTION.to_owned(),
        Some(extra) => format!(
            "{COMPACT_INSTRUCTION}\n\nThe user gave these instructions for the summary, which \
             come first:\n<compact_instructions>\n{}\n</compact_instructions>",
            escape_closing_tag(extra, "compact_instructions")
        ),
    }
}

fn summary_of(response: &AssistantEntry) -> Option<String> {
    let text = response.text.trim();
    (response.tool_calls.is_empty() && !text.is_empty()).then(|| text.to_owned())
}

fn compactable(context: &[Arc<AiEntry>]) -> bool {
    context
        .iter()
        .any(|e| matches!(e.body, EntryBody::User { .. } | EntryBody::Assistant(_)))
}

/// At most 9% of the context window, so that a context compacted at 90% of it leaves room
/// for the summary. Anthropic refuses a request whose input and `max_tokens` pass the
/// window, and a normal request asks for the model's whole output limit.
pub(super) fn compact_output_tokens(model: &ModelSpec) -> u64 {
    let mut tokens = COMPACT_MAX_TOKENS;
    if let Some(output) = model.max_output_tokens.filter(|n| *n > 0) {
        tokens = tokens.min(output);
    }
    if let Some(window) = model.context_window.filter(|w| *w > 0) {
        tokens = tokens.min(window.saturating_mul(COMPACT_OUTPUT_PERCENT) / 100);
    }
    tokens.max(1)
}

/// Never when the context is empty or ends with a summary (it was just compacted, and no
/// entry has followed it since), or the model cannot be resolved (the turn then says why).
pub(super) fn compaction_before(
    v: &Vault,
    context: &AiTurnContext,
    list: &[Arc<AiEntry>],
    text: &str,
    saved: u64,
) -> bool {
    let Ok((_, model)) = resolve_model(v, &context.provider_id, &context.model_id) else {
        return false;
    };
    let Some(window) = model.context_window.filter(|w| *w > 0) else {
        return false;
    };
    if !compactable(list)
        || matches!(
            list.last().map(|e| &e.body),
            Some(EntryBody::Summary { .. })
        )
    {
        return false;
    }
    let mut tokens = context_tokens(list).saturating_add(estimate_tokens(text));
    // `saved`: tool definitions the last response's usage counts and the message's requests
    // leave out. Without a usage, the estimate counted no tool definitions.
    if list
        .iter()
        .any(|e| matches!(&e.body, EntryBody::Assistant(a) if a.usage.is_some()))
    {
        tokens = tokens.saturating_sub(saved);
    }
    over_threshold(tokens, window)
}

pub(super) fn deferred_saving(v: &Vault, context: &AiTurnContext, last: &Offer) -> u64 {
    let Ok((provider, _)) = resolve_model(v, &context.provider_id, &context.model_id) else {
        return 0;
    };
    let size = |defs: &[ToolDef]| estimate_tokens(&serde_json::to_string(defs).unwrap_or_default());
    size(&last.tool_defs(provider.protocol)).saturating_sub(size(&tools::deferred_mcp_tools()))
}

pub(super) fn offers_deferred(tools: &[ToolDef]) -> bool {
    tools.iter().any(|t| t.name == tools::CALL_MCP_TOOL)
}

fn over_threshold(tokens: u64, window: u64) -> bool {
    tokens.saturating_mul(10) > window.saturating_mul(AUTO_COMPACT_TENTHS)
}

/// Only between tool calls, when the context ends with a tool result: a new message is
/// checked before it is stored ([`compaction_before`]), because a summary stored after it
/// would leave it outside the context. After a compaction the context ends with the
/// summary, so it is never compacted twice in a row.
pub(super) fn compaction_due(request: &Request) -> bool {
    let Some(window) = request.model.context_window.filter(|w| *w > 0) else {
        return false;
    };
    matches!(
        request.entries.last().map(|e| &e.body),
        Some(EntryBody::Tool { .. })
    ) && over_threshold(context_tokens(&request.entries), window)
}

/// Counted the way the panel's meter counts them.
fn context_tokens(entries: &[Arc<AiEntry>]) -> u64 {
    let last_usage = entries
        .iter()
        .enumerate()
        .rev()
        .find_map(|(i, e)| match &e.body {
            EntryBody::Assistant(a) => a
                .usage
                .map(|u| (i + 1, u.input_tokens.saturating_add(u.output_tokens))),
            _ => None,
        });
    let (from, base) = last_usage.unwrap_or((0, 0));
    entries[from..]
        .iter()
        .map(|e| estimate_tokens(&entry_text(e)))
        .fold(base, u64::saturating_add)
}

/// Matches the meter's `entryText`.
fn entry_text(entry: &AiEntry) -> std::borrow::Cow<'_, str> {
    match &entry.body {
        EntryBody::User { text, .. } | EntryBody::Summary { text } => text.as_str().into(),
        EntryBody::Tool { content, .. } => content.as_str().into(),
        EntryBody::Assistant(a) => {
            let mut text = a.text.clone();
            for call in &a.tool_calls {
                text.push_str(&call.name);
                text.push_str(&call.arguments);
            }
            text.into()
        }
    }
}

/// Counts UTF-16 units like the WebView's `length`.
pub(super) fn estimate_tokens(text: &str) -> u64 {
    text.encode_utf16().count().div_ceil(CHARS_PER_TOKEN) as u64
}
