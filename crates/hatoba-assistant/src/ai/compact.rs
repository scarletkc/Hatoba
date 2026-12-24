use std::collections::HashMap;
use std::sync::Arc;

use hatoba_ai::chat::{Cause, ChatError, Output, StreamEvent, stream_chat_retrying};
use hatoba_ai::entry::{AiEntry, AssistantEntry, EntryBody};
use hatoba_ai::provider::ModelSpec;
use hatoba_ai::tokens::estimate_tokens;
use hatoba_ai::tools::{self, escape_closing_tag};
use hatoba_core::Vault;
use hatoba_core::model::Item;
use hatoba_core::sync::SharedVault;
use tokio_util::sync::CancellationToken;

use super::entries::{Entries, append, cancel_open_calls, find_conversation};
use super::notes::{current_notes, noted_permission};
use super::places::conversation_memory_place;
use super::request::{resolve_model, turn_server_id};
use super::side::{COMPACT, SideRequest, log_side_request_usage, without_tools};
use super::view::{entry_view, error_kind, error_text, retry_view};
use super::{AiEnv, AiManager, OpGuard, Request, Turn, guard, lock, memory, unlocked};
use crate::dto::{AiEntryView, AiRetry, AiTurnContext, AiTurnEvent};
use crate::error::{AiErrorCause, AppError, AppResult, ErrorCode};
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
        on_retry: &(dyn Fn(AiRetry) + Send + Sync),
    ) -> AppResult<AiEntryView> {
        let mut stored = false;
        let prepared = self.prepare_compact(vault, conversation_id, context, &mut stored);
        if stored {
            env.changed();
        }
        let op = prepared?;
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
                None,
                context,
                server_id.as_deref(),
                &compact_instruction(instructions),
            )?
        };
        // The summary lists the tools of the servers, which start while the model writes it.
        self.0.mcp.warm(vault, context.disabled_mcp_servers.clone());
        let summary = match self
            .summarize(vault, conversation_id, compact, &op.cancel, on_retry)
            .await
        {
            Ok(summary) => summary,
            Err(e) => {
                tracing::warn!(
                    conversation_id,
                    kind = error_kind(&e.error),
                    status = ?e.error.status(),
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
        let offer = self.0.mcp.offer(vault, context, &op.cancel).await;
        let view = {
            let mut v = unlocked(vault)?;
            if op.cancel.is_cancelled() {
                return Err(AppError::new(
                    ErrorCode::Cancelled,
                    "compaction was stopped",
                ));
            }
            let view = self.store_summary(
                &mut v,
                conversation_id,
                None,
                (context, server_id.as_deref()),
                &offer,
                &summary,
            )?;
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
        self.forget_file_bases(conversation_id);
        self.forget_verdicts(conversation_id);
        let from = entries.context_from(conversation.context_start.as_deref());
        if !compactable(&entries.list[from..]) {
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
        vault: &SharedVault,
        conversation_id: &str,
        compact: SideRequest,
        cancel: &CancellationToken,
        on_retry: &(dyn Fn(AiRetry) + Send + Sync),
    ) -> Result<Option<String>, ChatError> {
        let SideRequest {
            mut request,
            plain_system,
            keeps_last_reply,
        } = compact;
        let last_entry_id = request.last_entry_id.clone();
        let raw_ignored = std::sync::atomic::AtomicBool::new(false);
        let mut on_event = |event: StreamEvent| match event {
            StreamEvent::RawIgnored => {
                raw_ignored.store(true, std::sync::atomic::Ordering::Relaxed);
                self.note_raw_ignored(conversation_id, last_entry_id.as_deref());
            }
            StreamEvent::Retrying(next) => on_retry(retry_view(&next)),
            _ => {}
        };
        let response = self
            .ask_for_summary(vault, &mut request, keeps_last_reply, cancel, &mut on_event)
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
        without_tools(&mut request, plain_system, &raw_ignored);
        let response = self
            .ask_for_summary(vault, &mut request, keeps_last_reply, cancel, &mut on_event)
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

    /// The request is as long as the one it makes room for, so a model that had no room for that
    /// one has none for this one either, until its oldest part is left out.
    async fn ask_for_summary(
        &self,
        vault: &SharedVault,
        request: &mut Request,
        keeps_last_reply: bool,
        cancel: &CancellationToken,
        on_event: &mut (dyn FnMut(StreamEvent) + Send + '_),
    ) -> Result<AssistantEntry, ChatError> {
        loop {
            let result = stream_chat_retrying(
                &|| self.route(vault, request),
                &request.chat(),
                Output::Hidden,
                cancel,
                on_event,
            )
            .await;
            match result {
                Err(e)
                    if e.cause == Cause::ContextTooLong
                        && leave_out_oldest(request, keeps_last_reply) =>
                {
                    tracing::info!(
                        entries = request.entries.len(),
                        "AI compaction is too long for the model; asking again without the oldest part"
                    );
                }
                result => return result,
            }
        }
    }

    /// The conversation counts as compacting from the start, which refuses a side question.
    /// `keeps_last_reply`: for a retry, which goes on from the last results.
    pub(super) async fn compact_before(
        &self,
        vault: &SharedVault,
        env: &dyn AiEnv,
        conversation_id: &str,
        turn: &Turn,
        offer: &Arc<Offer>,
        keeps_last_reply: bool,
    ) -> Result<(), CompactFailure> {
        let _compaction = self.start_compaction(conversation_id);
        let compact = {
            let v = lock(vault);
            if turn.cancel.is_cancelled() || !v.is_unlocked() {
                return Err(CompactFailure::Stopped);
            }
            let compact = self
                .compact_request(
                    &v,
                    conversation_id,
                    Some(turn),
                    &turn.context,
                    turn.server_id.as_deref(),
                    COMPACT_INSTRUCTION,
                )
                .map_err(|e| CompactFailure::Failed {
                    status: None,
                    message: e.detail,
                    cause: AiErrorCause::Other,
                })?;
            SideRequest {
                keeps_last_reply,
                ..compact
            }
        };
        self.auto_compact(vault, env, conversation_id, turn, compact, offer)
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
        offer: &Arc<Offer>,
    ) -> Result<(), CompactFailure> {
        let _compaction = self.start_compaction(conversation_id);
        tracing::info!(conversation_id, "AI context nearly full; compacting");
        let on_retry = |retry| turn.emit(AiTurnEvent::Retrying { retry });
        let summary = match self
            .summarize(vault, conversation_id, compact, &turn.cancel, &on_retry)
            .await
        {
            Ok(summary) => summary,
            Err(_) if turn.cancel.is_cancelled() => return Err(CompactFailure::Stopped),
            Err(e) => {
                tracing::warn!(
                    conversation_id,
                    kind = error_kind(&e.error),
                    status = ?e.error.status(),
                    "AI automatic compaction failed"
                );
                return Err(CompactFailure::Failed {
                    status: e.error.status(),
                    message: error_text(&e.error),
                    cause: e.cause.into(),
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
                cause: AiErrorCause::Other,
            });
        };
        {
            let mut v = lock(vault);
            if turn.cancel.is_cancelled() || !v.is_unlocked() {
                return Err(CompactFailure::Stopped);
            }
            match self.store_summary(
                &mut v,
                conversation_id,
                Some(turn),
                (&turn.context, turn.server_id.as_deref()),
                offer,
                &summary,
            ) {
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
                        cause: AiErrorCause::Other,
                    });
                }
            }
        }
        tracing::info!(conversation_id, "AI conversation compacted automatically");
        env.changed();
        Ok(())
    }

    /// `turn`: the turn it compacts in, if any.
    fn compact_request(
        &self,
        v: &Vault,
        conversation_id: &str,
        turn: Option<&Turn>,
        context: &AiTurnContext,
        server_id: Option<&str>,
        instruction: &str,
    ) -> AppResult<SideRequest> {
        let next = self.context_request(v, conversation_id, turn, context)?;
        if !compactable(&next.entries) {
            return Err(AppError::invalid("conversation_id", "nothing to compact"));
        }
        Ok(SideRequest::compact(
            v,
            context,
            server_id,
            next,
            instruction,
        ))
    }

    /// The model sees nothing before a summary, so the summary starts with the `permission_mode`
    /// note of the mode the model was told of, which the request puts before the summary's
    /// block: the mode stays that one, also for the rest of a turn compacted between tool
    /// calls. A conversation whose messages never named one gets no note, and its next message
    /// names the mode. The `memory` note follows it, with the memories as they are now, then the
    /// [`current_notes`]. They are always there, also when a message follows, so that they have one
    /// place: that message has only what changed since.
    fn store_summary(
        &self,
        v: &mut Vault,
        conversation_id: &str,
        turn: Option<&Turn>,
        (context, server_id): (&AiTurnContext, Option<&str>),
        offer: &Arc<Offer>,
        summary: &str,
    ) -> AppResult<AiEntryView> {
        let mut conversation = find_conversation(v, conversation_id)?;
        let noted = self.turn_entries(v, conversation_id, turn, |entries| {
            Ok(noted_permission(&entries.list))
        })?;
        let place = conversation_memory_place(v, &conversation);
        let current = current_notes(v, context, server_id, &[], offer);
        let text = format!(
            "{}{}{current}{summary}",
            noted.map(tools::permission_mode_block).unwrap_or_default(),
            memory::note(v, place.as_ref())
        );
        let entry = Arc::new(AiEntry::summary(now_ms(), text));
        let before = v.ai_entries_stamp();
        let entry_id = append(v, conversation_id, &entry)?;
        let after = v.ai_entries_stamp();
        let view = entry_view(&entry_id, &entry);
        match turn {
            Some(turn) => {
                turn.record_appended_entry(before, entry_id.clone(), entry, after);
                // The summary was written without the reply that broke off, and the answer may
                // still fail. So that reply stays, before the summary and out of the context.
                *guard(&turn.cut_off) = None;
            }
            None => {
                self.record_appended_entry(conversation_id, before, entry_id.clone(), entry, after)
            }
        }
        conversation.context_start = Some(entry_id);
        v.put(Some(conversation_id), Item::AiConversation(conversation))?;
        self.0.mcp.record_offer(conversation_id, Arc::clone(offer));
        Ok(view)
    }
}

/// The request offers the conversation's tools, so it first asks for text only. The summary
/// leaves out what the assistant can use: every request offers its tools and a note says the
/// rest, and a summary written by the fallback without tools would otherwise tell the requests
/// after it that there are none. It leaves out what the notes of the memories, the environment,
/// the instructions and the host say too: the summary is stored with them as they are then, and
/// a copy in the summary would outlive a change of one.
pub(super) const COMPACT_INSTRUCTION: &str = "Respond with text only. Do not call any tools.\n\n\
     Summarize the conversation so far so that the summary can replace it as the context of the \
     rest of this conversation. Keep everything later work needs: the user's goals and requests, \
     the hosts and systems involved, the commands that were run and their outcomes, files and \
     settings that were changed, decisions made, and open problems and next steps. Leave out what \
     no longer matters, and leave out what the assistant can use, such as its tools, skills and \
     terminal connection: the assistant is told that anew, and it can change between requests. \
     The <memory>, <environment>, <user_instructions> and <host_notes> notes are stored with the \
     summary as they are then, so leave out what they say. Write the summary in the user's \
     language and reply with the summary only.";

/// The turn goes on from the summary alone after this one, so it asks for the task in
/// progress and its next step as well.
pub(super) const COMPACT_MID_TURN_INSTRUCTION: &str = "Respond with text only. Do not call any \
     tools.\n\n\
     The context is nearly full in the middle of a task. Summarize the conversation so far so \
     that the summary can replace it and the task can go on from it. Keep the user's goals and \
     requests, the hosts and systems involved, the task in progress and the step it has reached, \
     what the latest tool results showed, the commands that were run and their outcomes, files \
     and settings that were changed, decisions made, and the next step. Leave out what no longer \
     matters, and leave out what the assistant can use, such as its tools, skills and terminal \
     connection: the assistant is told that anew, and it can change between requests. The \
     <memory>, <environment>, <user_instructions> and <host_notes> notes are stored with the \
     summary as they are then, so leave out what they say. Write the summary in the user's \
     language and reply with the summary only.";

const COMPACT_MAX_TOKENS: u64 = 16_000;

/// In hundredths of the context window: what a context just under the auto-compact
/// threshold leaves free, less a hundredth for the instruction and the error of the
/// estimate, so the request stays inside the window.
const COMPACT_OUTPUT_PERCENT: u64 = 9;

const AUTO_COMPACT_TENTHS: u64 = 9;

pub(super) enum CompactFailure {
    Stopped,
    Failed {
        status: Option<u16>,
        message: String,
        cause: AiErrorCause,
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

/// Leaves out about a fifth of what a Compact request summarizes, oldest first: replies with their
/// tool results, and only once none is left what the user sent, which says what the work is for.
/// The newest message stays. A reply after it goes last, or never with `keeps_last_reply`: a turn
/// that lost its last results would ask for them again, and fill the context again. `false` when
/// nothing else is left.
fn leave_out_oldest(request: &mut Request, keeps_last_reply: bool) -> bool {
    let entries = &request.entries;
    let is_reply =
        |e: &Arc<AiEntry>| matches!(e.body, EntryBody::Assistant(_) | EntryBody::Tool { .. });
    let Some((_instruction, summarized)) = entries.split_last() else {
        return false;
    };
    let tokens = |e: &Arc<AiEntry>| estimate_tokens(&entry_text(e));
    let enough = (summarized.iter().map(tokens).sum::<u64>() / 5).max(1);
    let newest = |wanted: &dyn Fn(&Arc<AiEntry>) -> bool| summarized.iter().rposition(wanted);
    let message = newest(&|e| !is_reply(e)).unwrap_or(0);
    let reply = newest(&|e| matches!(e.body, EntryBody::Assistant(_))).unwrap_or(0);
    let last = message.max(reply);
    let older = if keeps_last_reply || (0..last).any(|i| i != message) {
        &summarized[..last]
    } else {
        summarized
    };
    let replies = older.iter().any(is_reply);
    let mut kept = vec![true; entries.len()];
    let mut left_out = 0;
    for (i, entry) in older.iter().enumerate() {
        // A result goes with its call.
        if left_out >= enough && !matches!(entry.body, EntryBody::Tool { .. }) {
            break;
        }
        if i != message && is_reply(entry) == replies {
            kept[i] = false;
            left_out += tokens(entry);
        }
    }
    if kept.iter().all(|kept| *kept) {
        return false;
    }
    request.raw_from = kept[..request.raw_from]
        .iter()
        .filter(|kept| **kept)
        .count();
    let mut kept = kept.into_iter();
    request.entries.retain(|_| kept.next().unwrap_or(true));
    true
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

/// `instruction` as the last message of a request that asks for [`compact_output_tokens`], after
/// `notes` unless they would push it past the context window. The user's instructions and a host's
/// notes can be 48 KB, and a refused Compact request would leave a full conversation without a way
/// to shrink. The summary is stored with the notes either way.
pub(super) fn with_notes_that_fit(request: &Request, notes: &str, instruction: &str) -> String {
    let message = format!("{notes}{instruction}");
    let tokens = context_tokens(&request.entries)
        .saturating_add(estimate_tokens(&message))
        .saturating_add(compact_output_tokens(&request.model));
    match request.model.context_window {
        Some(window) if window > 0 && tokens > window => instruction.to_owned(),
        _ => message,
    }
}

/// Never when the context is empty or ends with a summary (it was just compacted, and no
/// entry has followed it since), or the model cannot be resolved (the turn then says why).
pub(super) fn compaction_before(
    v: &Vault,
    context: &AiTurnContext,
    list: &[Arc<AiEntry>],
    text: &str,
) -> bool {
    let Ok((_, model)) = resolve_model(v, &context.provider_id, &context.model_id) else {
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
    over_threshold(
        context_tokens(list).saturating_add(estimate_tokens(text)),
        usable_window(v, &model),
    )
}

/// How large a conversation's context may grow: the model's context window, or the auto-compact
/// limit when that is smaller or the window is unknown. It is compacted at 90% of this.
pub(super) fn usable_window(v: &Vault, model: &ModelSpec) -> u64 {
    let limit = v.settings().ai.auto_compact_limit();
    model
        .context_window
        .filter(|w| *w > 0)
        .map_or(limit, |window| window.min(limit))
}

fn over_threshold(tokens: u64, window: u64) -> bool {
    tokens.saturating_mul(10) > window.saturating_mul(AUTO_COMPACT_TENTHS)
}

/// Only between tool calls, when the context ends with a tool result: a new message is
/// checked before it is stored ([`compaction_before`]), because a summary stored after it
/// would leave it outside the context. After a compaction the context ends with the
/// summary, so it is never compacted twice in a row.
pub(super) fn compaction_due(request: &Request) -> bool {
    matches!(
        request.entries.last().map(|e| &e.body),
        Some(EntryBody::Tool { .. })
    ) && over_threshold(context_tokens(&request.entries), request.usable_window)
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
