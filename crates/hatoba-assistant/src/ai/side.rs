use std::sync::Arc;

use hatoba_ai::chat::{ChatError, Output, StreamEvent, stream_chat_retrying};
use hatoba_ai::entry::{
    AiEntry, AssistantEntry, EntryBody, ToolStatus, Usage, fix_up_missing_results,
};
use hatoba_ai::tools::blocks::leading_blocks;
use hatoba_ai::tools::{PromptTools, escape_closing_tag};
use hatoba_core::Vault;
use hatoba_core::sync::SharedVault;
use tokio_util::sync::CancellationToken;

use super::compact::{compact_output_tokens, with_notes_that_fit};
use super::entries::find_conversation;
use super::notes::{mcp_note, next_message_notes, skills_note};
use super::request::{next_request, prompt, turn_server_id};
use super::setup::setup_notes;
use super::view::{error_kind, retry_view};
use super::{AiEnv, AiManager, Request, unlocked};
use crate::dto::{AiSideAnswer, AiSideEvent, AiSideQuestionInput, AiTurnContext};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::now_ms;

impl AiManager {
    /// Stores nothing and leaves a running turn as it is: the turn's stop does not reach it,
    /// while [`Self::side_stop`], a newer side question of the conversation (even one that is
    /// refused), deleting the conversation and the lock do.
    pub async fn side_question(
        &self,
        vault: &SharedVault,
        env: &dyn AiEnv,
        input: AiSideQuestionInput,
        on_event: &(dyn Fn(AiSideEvent) + Send + Sync),
    ) -> AppResult<AiSideAnswer> {
        let AiSideQuestionInput {
            conversation_id,
            question_id,
            text,
            context: next_context,
            approval_call_id,
        } = input;
        let stopped = || AppError::new(ErrorCode::Cancelled, "the side question was stopped");
        let next_server_id = turn_server_id(env, &next_context);
        // The running turn's next request, whose prefix the provider has cached, or the next
        // message's when no turn runs, read under one vault guard: a turn starts and gives way to
        // a new message under it, so its context goes with the entries read here.
        let (side, request) = {
            let v = unlocked(vault)?;
            let side = self.start_side(&conversation_id, question_id);
            find_conversation(&v, &conversation_id)?;
            if self.is_compacting(&conversation_id) {
                return Err(AppError::invalid(
                    "conversation_id",
                    "the conversation is being compacted",
                ));
            }
            let turn = self.running(&conversation_id);
            let (context, server_id, timing) = match &turn {
                Some(turn) => (
                    &turn.context,
                    turn.server_id.as_deref(),
                    SideTiming::DuringTurn {
                        approval: approval_call_id.as_deref(),
                    },
                ),
                None => (&next_context, next_server_id.as_deref(), SideTiming::Idle),
            };
            let request =
                self.side_request(&v, &conversation_id, context, server_id, timing, &text)?;
            (side, request)
        };
        let cancel = side.token().clone();
        let response = match self
            .side_answer(vault, &conversation_id, request, &cancel, on_event)
            .await
        {
            Ok(response) => response,
            Err(_) if cancel.is_cancelled() => return Err(stopped()),
            Err(e) => {
                tracing::warn!(
                    conversation_id = %conversation_id,
                    kind = error_kind(&e.error),
                    status = ?e.error.status(),
                    "AI side question failed"
                );
                return Err(e.into());
            }
        };
        if cancel.is_cancelled() {
            return Err(stopped());
        }
        drop(side);
        // An endpoint can still return calls without tools; none of them runs.
        if !response.tool_calls.is_empty() {
            tracing::info!(
                conversation_id = %conversation_id,
                tool_calls = response.tool_calls.len(),
                "AI side question answered with tool calls again"
            );
            return Err(AppError::new(
                ErrorCode::Ai,
                "the model answered with tool calls instead of text",
            ));
        }
        tracing::info!(conversation_id = %conversation_id, "AI side question answered");
        Ok(AiSideAnswer {
            text: response.text,
            finish: response.finish.into(),
        })
    }

    /// An answer that calls tools is dropped (none of its calls runs), `restarted` tells the
    /// panel to discard what streamed, and the question goes once more without tools, with the
    /// system prompt that says so. Returns the last answer.
    async fn side_answer(
        &self,
        vault: &SharedVault,
        conversation_id: &str,
        request: SideRequest,
        cancel: &CancellationToken,
        on_event: &(dyn Fn(AiSideEvent) + Send + Sync),
    ) -> Result<AssistantEntry, ChatError> {
        let SideRequest {
            mut request,
            plain_system,
            ..
        } = request;
        // Nothing reaches the panel once the side question is stopped.
        let send = |event: AiSideEvent| {
            if !cancel.is_cancelled() {
                on_event(event);
            }
        };
        let last_entry_id = request.last_entry_id.clone();
        let raw_ignored = std::sync::atomic::AtomicBool::new(false);
        let mut forward = |event: StreamEvent| match event {
            StreamEvent::Text(delta) => send(AiSideEvent::Text { delta }),
            StreamEvent::Reasoning(delta) => send(AiSideEvent::Reasoning { delta }),
            // The side panel shows only that the model thinks, which any reasoning event says.
            StreamEvent::Thinking => send(AiSideEvent::Reasoning {
                delta: String::new(),
            }),
            StreamEvent::RawIgnored => {
                raw_ignored.store(true, std::sync::atomic::Ordering::Relaxed);
                self.note_raw_ignored(conversation_id, last_entry_id.as_deref());
            }
            StreamEvent::Retrying(next) => send(AiSideEvent::Retrying {
                retry: retry_view(&next),
            }),
            _ => {}
        };
        let response = stream_chat_retrying(
            &|| self.route(vault, &request),
            &request.chat(),
            Output::Shown,
            cancel,
            &mut forward,
        )
        .await?;
        log_side_request_usage(conversation_id, SIDE_QUESTION, false, response.usage);
        if response.tool_calls.is_empty() {
            return Ok(response);
        }
        tracing::info!(
            conversation_id,
            tool_calls = response.tool_calls.len(),
            "AI side question answered with tool calls; asking again without tools"
        );
        send(AiSideEvent::Restarted);
        without_tools(&mut request, plain_system, &raw_ignored);
        let response = stream_chat_retrying(
            &|| self.route(vault, &request),
            &request.chat(),
            Output::Shown,
            cancel,
            &mut forward,
        )
        .await?;
        log_side_request_usage(conversation_id, SIDE_QUESTION, true, response.usage);
        Ok(response)
    }

    /// Its last user message is laid out like a message's: what `timing` adds (the notes), the
    /// [`setup_notes`], the attachment blocks the input area put before the question, then the
    /// instruction and the typed question. Nothing of it is stored.
    fn side_request(
        &self,
        v: &Vault,
        conversation_id: &str,
        context: &AiTurnContext,
        server_id: Option<&str>,
        timing: SideTiming<'_>,
        question: &str,
    ) -> AppResult<SideRequest> {
        let (attachments, typed) = side_parts(question);
        let typed = typed.trim();
        if typed.is_empty() {
            return Err(AppError::invalid("text", "The question is empty."));
        }
        let conversation = find_conversation(v, conversation_id)?;
        let (notes, mut list, raw_from, last_entry_id) =
            self.sync_entries(v, conversation_id, |entries| {
                let from = entries.context_from(conversation.context_start.as_deref());
                let notes = match timing {
                    SideTiming::Idle => {
                        let listed = self
                            .0
                            .mcp
                            .settled_offer(v, context)
                            .map_or_else(String::new, |offer| {
                                mcp_note(v, context, &entries.list[from..], &offer)
                            });
                        next_message_notes(v, conversation_id, &conversation, entries, context)
                            + &listed
                            + &skills_note(v, &entries.list[from..])
                    }
                    SideTiming::DuringTurn { .. } => String::new(),
                };
                let mut raw_from = self.raw_from(conversation_id, &entries.ids[from..]);
                let last_entry_id = entries.ids.last().cloned();
                let mut list = entries.list[from..].to_vec();
                if let Some(turn) = self.running(conversation_id) {
                    turn.add_relisted(&entries.ids[from..], &mut list, &mut raw_from);
                }
                Ok((notes, list, raw_from, last_entry_id))
            })?;
        if let SideTiming::DuringTurn { approval } = timing {
            side_results(&mut list, approval);
        }
        let next = next_request(v, context, list, raw_from, last_entry_id)
            .map_err(|message| AppError::invalid("model_id", message))?;
        let setup = setup_notes(v, context, server_id, &next.entries);
        let attachments = attachments.trim_end_matches('\n');
        let attachments = if attachments.is_empty() {
            String::new()
        } else {
            format!("{attachments}\n\n")
        };
        let message = format!(
            "{notes}{setup}{attachments}{SIDE_QUESTION_INSTRUCTION}\n\n<side_question>\n{}\n</side_question>",
            escape_closing_tag(typed, "side_question")
        );
        Ok(SideRequest::new(
            v,
            context,
            next,
            message,
            PromptTools::SideQuestion,
        ))
    }
}

/// The request offers the conversation's tools, so it first asks for text only, then for an
/// answer that leaves the conversation as it is: a turn may be running, and nothing keeps
/// the answer.
pub(super) const SIDE_QUESTION_INSTRUCTION: &str = "Respond with text only. Do not call any tools.\n\n\
     The user asks the side question below while this conversation goes on. Answer it from the \
     conversation so far, briefly and in the user's language. The answer is shown to the user \
     once and is not kept in the conversation, and any task in progress goes on without it, so \
     do not carry on with the task or say that you will do something.";

pub(super) const SIDE_AWAITING_APPROVAL: &str =
    "No result yet: this call is waiting for the user's approval and has not run.";

pub(super) const SIDE_PENDING: &str =
    "No result yet: this call is still running, or has not started.";

/// It is the conversation's next request, as [`next_request`] builds it for a turn, with a
/// last user message after it. It offers the same tools with the same system prompt and
/// replays the same entries, so the provider reads its prefix from the cache the
/// conversation's requests wrote. A Compact request asks for less output
/// ([`compact_output_tokens`]), which is not part of that prefix; a side question asks for
/// as much as the next request. `plain_system` is the system prompt of the fallback without
/// tools ([`AiManager::summarize`], [`AiManager::side_answer`]).
pub(super) struct SideRequest {
    pub(super) request: Request,
    pub(super) plain_system: String,
    /// For a running turn, which would ask for its last results again without them.
    pub(super) keeps_last_reply: bool,
}

/// The fallback when the provider answered with tool calls: the same request, without tools.
/// Once the provider refused a replayed `raw`, the fallback replays none.
pub(super) fn without_tools(
    request: &mut Request,
    plain_system: String,
    raw_ignored: &std::sync::atomic::AtomicBool,
) {
    request.tools = Vec::new();
    request.system = plain_system;
    if raw_ignored.load(std::sync::atomic::Ordering::Relaxed) {
        request.raw_from = request.entries.len();
    }
}

impl SideRequest {
    fn new(
        v: &Vault,
        context: &AiTurnContext,
        mut next: Request,
        message: impl Into<String>,
        plain: PromptTools,
    ) -> Self {
        next.entries
            .push(Arc::new(AiEntry::user(now_ms(), message)));
        let (plain_system, _) = prompt(v, context, Some(plain));
        Self {
            request: next,
            plain_system,
            keeps_last_reply: false,
        }
    }

    pub(super) fn compact(
        v: &Vault,
        context: &AiTurnContext,
        server_id: Option<&str>,
        mut next: Request,
        instruction: &str,
    ) -> Self {
        next.model.max_output_tokens = Some(compact_output_tokens(&next.model));
        let notes = setup_notes(v, context, server_id, &next.entries);
        let message = with_notes_that_fit(&next, &notes, instruction);
        Self::new(v, context, next, message, PromptTools::Compact)
    }
}

#[derive(Clone, Copy)]
enum SideTiming<'a> {
    /// No turn runs: the request is the next message's, so the question starts with the notes
    /// that message would start with, and calls without a result go as cancelled.
    Idle,
    DuringTurn {
        approval: Option<&'a str>,
    },
}

/// Text that starts with a note is all typed, since only Hatoba writes notes.
pub(super) fn side_parts(text: &str) -> (&str, &str) {
    let (blocks, typed) = leading_blocks(text);
    if blocks.iter().any(|b| b.kind.note) {
        return ("", text);
    }
    (&text[..text.len() - typed.len()], typed)
}

/// Only the calls of the turn's newest response, which the context ends with but for
/// results, get a result that says the call waits for the user's approval (the call
/// `approval`, whose card waits) or has not finished. Any other call without a result (one
/// left by a crash, or merged from another device) goes as cancelled, as in the turn's own
/// requests.
fn side_results(context: &mut Vec<Arc<AiEntry>>, approval: Option<&str>) {
    let newest = context
        .iter()
        .rposition(|e| !matches!(e.body, EntryBody::Tool { .. }))
        .filter(|&i| matches!(context[i].body, EntryBody::Assistant(_)));
    let open_now = newest.map_or(0, |i| fix_up_missing_results(&context[i..]).len());
    let missing = fix_up_missing_results(context);
    let older = missing.len().saturating_sub(open_now);
    let now = now_ms();
    // In conversation order, so each result answers the call it is meant for (`pair_results`).
    for (n, call_id) in missing.into_iter().enumerate() {
        let entry = if n < older {
            AiEntry::cancelled_result(now, call_id)
        } else if approval == Some(call_id.as_str()) {
            AiEntry::tool(now, call_id, ToolStatus::Ok, SIDE_AWAITING_APPROVAL)
        } else {
            AiEntry::tool(now, call_id, ToolStatus::Ok, SIDE_PENDING)
        };
        context.push(Arc::new(entry));
    }
}

pub(super) const COMPACT: &str = "compact";
const SIDE_QUESTION: &str = "side_question";

/// Logs token counts only, never the text, so the share the prompt cache served can be
/// measured.
pub(super) fn log_side_request_usage(
    conversation_id: &str,
    request: &str,
    fallback: bool,
    usage: Option<Usage>,
) {
    let usage = usage.unwrap_or_default();
    tracing::info!(
        conversation_id,
        request,
        fallback,
        input_tokens = usage.input_tokens,
        cache_read_tokens = usage.cache_read_tokens,
        cache_write_tokens = usage.cache_write_tokens,
        output_tokens = usage.output_tokens,
        estimated = usage.estimated,
        "AI side request response"
    );
}
