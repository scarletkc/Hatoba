use std::sync::Arc;

use hatoba_ai::chat::{StreamEvent, stream_chat};
use hatoba_ai::entry::{AiEntry, EntryBody, Finish};
use hatoba_core::Vault;
use hatoba_core::sync::SharedVault;

use super::compact::compact_output_tokens;
use super::request::turn_server_id;
use super::side::log_side_request_usage;
use super::view::error_kind;
use super::{AiEnv, AiManager, guard, unlocked};
use crate::dto::AiTurnContext;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::now_ms;

impl AiManager {
    /// The message the user might send next after `reply_id`, the reply the user saw, asked
    /// with the context of the turn that wrote it: `None` when the conversation does not end
    /// with that reply finished, as when a sync brought entries after it, when its provider was
    /// saved after the turn's last request, or when the model wrote nothing usable. Stores
    /// nothing. A newer suggestion of the conversation,
    /// [`Self::suggestion_stop`], deleting the conversation and the lock stop it.
    pub async fn suggest_message(
        &self,
        vault: &SharedVault,
        env: &dyn AiEnv,
        conversation_id: &str,
        reply_id: &str,
        context: &AiTurnContext,
    ) -> AppResult<Option<String>> {
        let server_id = turn_server_id(env, context);
        let (op, mut request) = {
            let v = unlocked(vault)?;
            let op = self.start_suggestion(conversation_id);
            if self.is_compacting(conversation_id) {
                return Ok(None);
            }
            // The MCP tools that the next message's request offers, of the servers that run now;
            // none starts for a suggestion.
            let offer = self.0.mcp.running_offer(&v, context);
            let turn = self.running(conversation_id);
            let request = self.context_request(
                &v,
                conversation_id,
                turn.as_deref(),
                context,
                server_id.as_deref(),
                &offer,
                false,
            )?;
            // Without a Send, the conversation goes only where it went, and only with what the
            // user saw: a provider saved since, say with a new base URL, or entries after the
            // reply, such as a sync brings, keep it here.
            if !self.answered_by_now(&v, conversation_id, &context.provider_id)
                || request.last_entry_id.as_deref() != Some(reply_id)
                || !ends_with_reply(&request.entries)
            {
                return Ok(None);
            }
            (op, request)
        };
        // The reply grew the context since the turn's last request, and Anthropic refuses a
        // request whose input and `max_tokens` pass the window. One line needs less than a
        // summary.
        request.model.max_output_tokens = Some(compact_output_tokens(&request.model));
        request
            .entries
            .push(Arc::new(AiEntry::user(now_ms(), SUGGEST_INSTRUCTION)));
        let cancel = op.token().clone();
        let stopped = || AppError::new(ErrorCode::Cancelled, "the suggestion was stopped");
        let last_entry_id = request.last_entry_id.clone();
        let mut forward = |event: StreamEvent| {
            if matches!(event, StreamEvent::RawIgnored) {
                self.note_raw_ignored(conversation_id, last_entry_id.as_deref());
            }
        };
        let response = match stream_chat(
            &self.http(),
            &request.provider,
            &request.chat(),
            &cancel,
            &mut forward,
        )
        .await
        {
            Ok(response) => response,
            Err(_) if cancel.is_cancelled() => return Err(stopped()),
            Err(e) => {
                tracing::warn!(
                    conversation_id,
                    kind = error_kind(&e),
                    status = ?e.status(),
                    "AI suggestion failed"
                );
                return Err(e.into());
            }
        };
        if cancel.is_cancelled() {
            return Err(stopped());
        }
        log_side_request_usage(conversation_id, SUGGESTION, false, response.usage);
        if !response.tool_calls.is_empty() || response.finish != Finish::Stop {
            return Ok(None);
        }
        Ok(suggestion(&response.text))
    }

    pub(super) fn note_answered_by(&self, v: &Vault, conversation_id: &str, provider_id: &str) {
        let mut map = guard(&self.0.answered_by);
        match provider_version(v, provider_id) {
            Some(version) => map.insert(conversation_id.to_owned(), version),
            None => map.remove(conversation_id),
        };
    }

    fn answered_by_now(&self, v: &Vault, conversation_id: &str, provider_id: &str) -> bool {
        let now = provider_version(v, provider_id);
        now.is_some() && guard(&self.0.answered_by).get(conversation_id) == now.as_ref()
    }
}

fn provider_version(v: &Vault, provider_id: &str) -> Option<(String, i64)> {
    v.get(provider_id)
        .map(|item| (provider_id.to_owned(), item.updated_at()))
}

/// The request offers the conversation's tools, so that the provider reads its prefix from the
/// cache the conversation's requests wrote; the instruction asks for text only. The model
/// writes as the user here, so the label in capitals sets this request apart from the
/// conversation's. The instruction stands where the user's next message would, so it says who
/// sends it and where the reply goes, as a side question's does. Models differ in how long they
/// think about it, and a lower thinking level would miss the cache, so it asks in words for a
/// quick answer. A model asked to reply with
/// nothing may write a note instead, such as "(No suggestion)", in any language: empty tags
/// are something to write, and whatever is outside the tags is dropped.
pub(super) const SUGGEST_INSTRUCTION: &str = "[SUGGESTION MODE: write what the user would type \
     to you next, as the user, NOT as yourself.]\n\n\
     Respond with text only. Do not call any tools.\n\n\
     Hatoba sends this message, not the user. Your reply is not shown in the conversation: \
     Hatoba puts it in the user's empty input box as a suggestion for their next message, which \
     they can send, change or ignore.\n\n\
     Write the message the user is most likely to send you next in this conversation, as they \
     would type it: in their language, tone and wording, in one short line. Base it on what they \
     asked for and on your last reply, such as the next step of their task, their answer to a \
     question you asked, or the option they would pick. It is a simple guess, so make it \
     quickly, without long reasoning.\n\n\
     Reply with the message alone between <suggestion> and </suggestion>, without quotes. If \
     you can't tell what they would send, reply with <suggestion></suggestion>.";

const SUGGESTION: &str = "suggestion";

/// The input box shows one line of it, and a message that long is no quick guess.
const MAX_SUGGESTION_CHARS: usize = 200;

/// A reply the user saw to its end, which the user's next message answers.
fn ends_with_reply(entries: &[Arc<AiEntry>]) -> bool {
    matches!(
        entries.last().map(|e| &e.body),
        Some(EntryBody::Assistant(a))
            if a.tool_calls.is_empty()
                && !a.interrupted
                && a.finish == Finish::Stop
                && !a.text.trim().is_empty()
    )
}

/// The text between the tags; a reply without them holds none.
pub(super) fn suggestion(reply: &str) -> Option<String> {
    let (_, rest) = reply.split_once("<suggestion>")?;
    let (text, _) = rest.split_once("</suggestion>")?;
    let text = unquoted(text.trim()).trim();
    let line_break = ['\n', '\r', '\u{85}', '\u{2028}', '\u{2029}'];
    if text.is_empty() || text.contains(line_break) || text.chars().count() > MAX_SUGGESTION_CHARS {
        return None;
    }
    Some(text.to_owned())
}

/// A message wrapped whole in one pair of quotes, which the input box should not get.
fn unquoted(text: &str) -> &str {
    for (open, close) in [('"', '"'), ('“', '”'), ('「', '」'), ('『', '』')] {
        if let Some(inner) = text.strip_prefix(open).and_then(|t| t.strip_suffix(close))
            && !inner.contains([open, close])
        {
            return inner;
        }
    }
    text
}
