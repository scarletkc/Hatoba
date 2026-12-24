use hatoba_ai::AiError;
use hatoba_ai::chat::{Retrying, StreamEvent};
use hatoba_ai::entry::{AiEntry, EntryBody};
use hatoba_core::Vault;
use hatoba_core::model::AiConversation;

use super::judge::auto_view;
use crate::dto::{
    AiConversationView, AiEntryView, AiRetry, AiToolCall, AiTurnEvent, AiUsage, QuickTarget,
};

pub fn conversation_view(v: &Vault, id: &str, c: &AiConversation) -> AiConversationView {
    conversation_view_at(id, c, v.ai_last_activity(id))
}

pub fn conversation_view_at(
    id: &str,
    c: &AiConversation,
    last_activity: i64,
) -> AiConversationView {
    AiConversationView {
        id: id.to_owned(),
        title: c.title.clone(),
        host_id: c.host_id.clone(),
        quick_target: c.quick_target.as_ref().map(|t| QuickTarget {
            address: t.address.clone(),
            port: t.port,
            username: t.username.clone(),
        }),
        origin: c.origin.clone(),
        local: c.local.clone(),
        pinned: c.pinned,
        context_start: c.context_start.clone(),
        effort: c.effort.map(Into::into),
        created_at: c.created_at,
        updated_at: c.updated_at,
        last_activity,
    }
}

pub fn entry_view(entry_id: &str, entry: &AiEntry) -> AiEntryView {
    let entry_id = entry_id.to_owned();
    let created_at = entry.created_at;
    match &entry.body {
        EntryBody::User { text, .. } => AiEntryView::User {
            entry_id,
            created_at,
            text: text.clone(),
        },
        EntryBody::Assistant(a) => AiEntryView::Assistant {
            entry_id,
            created_at,
            provider_id: a.provider_id.clone(),
            model_id: a.model_id.clone(),
            text: a.text.clone(),
            reasoning: a.reasoning.clone(),
            tool_calls: a
                .tool_calls
                .iter()
                .map(|c| AiToolCall {
                    id: c.id.clone(),
                    name: c.name.clone(),
                    arguments: c.arguments.clone(),
                })
                .collect(),
            finish: a.finish.into(),
            usage: a.usage.map(|u| AiUsage {
                input_tokens: u.input_tokens,
                output_tokens: u.output_tokens,
                estimated: u.estimated,
                cache_read_tokens: u.cache_read_tokens,
                cache_write_tokens: u.cache_write_tokens,
            }),
            interrupted: a.interrupted,
        },
        EntryBody::Tool {
            tool_call_id,
            status,
            content,
            auto,
        } => AiEntryView::Tool {
            entry_id,
            created_at,
            tool_call_id: tool_call_id.clone(),
            status: (*status).into(),
            content: content.clone(),
            auto: auto.as_ref().map(auto_view),
        },
        EntryBody::Summary { text } => AiEntryView::Summary {
            entry_id,
            created_at,
            text: text.clone(),
        },
    }
}

pub(super) fn stream_event(event: StreamEvent) -> Option<AiTurnEvent> {
    Some(match event {
        StreamEvent::Text(delta) => AiTurnEvent::Text { delta },
        StreamEvent::Reasoning(delta) => AiTurnEvent::Reasoning { delta },
        StreamEvent::Thinking => AiTurnEvent::Thinking,
        StreamEvent::ToolCall(call) => AiTurnEvent::ToolCall {
            id: call.id,
            name: call.name,
            arguments: call.arguments,
        },
        StreamEvent::Usage(usage) => AiTurnEvent::Usage {
            input_tokens: usage.input_tokens,
            output_tokens: usage.output_tokens,
            estimated: usage.estimated,
            cache_read_tokens: usage.cache_read_tokens,
            cache_write_tokens: usage.cache_write_tokens,
        },
        StreamEvent::EffortIgnored => AiTurnEvent::EffortIgnored,
        StreamEvent::Retrying(next) => AiTurnEvent::Retrying {
            retry: retry_view(&next),
        },
        StreamEvent::RawIgnored => return None,
    })
}

pub(super) fn retry_view(next: &Retrying) -> AiRetry {
    AiRetry {
        cause: next.cause.into(),
        status: next.error.status(),
        message: next.error.detail(),
        wait_ms: u32::try_from(next.wait.as_millis()).unwrap_or(u32::MAX),
        attempt: next.attempt,
        attempts: next.attempts,
    }
}

/// The `error` event's message: the provider's own message for an HTTP error (its status goes
/// in `status`), otherwise the failure.
pub(super) fn error_text(e: &AiError) -> String {
    match e {
        AiError::Http { message, .. } => message.clone(),
        other => other.to_string(),
    }
}

/// The kind of a failure, for logs (never its message, which may quote the provider).
pub fn error_kind(e: &AiError) -> &'static str {
    match e {
        AiError::InvalidUrl(_) => "invalid_url",
        AiError::Config(_) => "config",
        AiError::Http { .. } => "http",
        AiError::Network(_) | AiError::Connect(_) => "network",
        AiError::Setup(_) => "setup",
        AiError::Protocol(_) => "protocol",
        AiError::Blocked(_) => "blocked",
        AiError::UnsupportedContentType(_) => "content_type",
        AiError::SignIn(_) => "sign_in",
        AiError::Outdated(_) => "outdated",
        AiError::NoModelList => "no_model_list",
        AiError::Cancelled => "cancelled",
    }
}
