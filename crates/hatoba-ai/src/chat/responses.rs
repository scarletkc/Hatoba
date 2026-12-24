//! A reasoning item that opens sends [`StreamEvent::Thinking`], since its summary may never come.
//! A stream that ends before `response.completed` or `response.incomplete` was interrupted.
//!
//! `raw` is the array of output items in output order, each as `response.output_item.done` sent
//! it, every field kept: a reasoning item carries `encrypted_content` when the request asked for
//! it. An item whose `done` never came is kept as `added` sent it, with the text and arguments
//! that arrived. A server that sends no item events has its items read from the terminal event's
//! `response.output`, and a whole response from a server that ignored `stream: true` likewise.

use std::collections::BTreeMap;

use reqwest::header::HeaderMap;
use serde_json::{Map, Value, json};

use super::cause::{is_invalid_request, status_in};
use super::openai::synthetic_call_id;
use super::request;
use super::{
    Assembled, Assembler, ChatError, ChatRequest, Emit, ProtocolAdapter, RefusalKey, RefusalMemory,
    StreamEvent, may_refuse_a_part, rejects_effort, rejects_reasoning, rejects_summary,
};
use crate::chatgpt;
use crate::entry::{Finish, ToolCall, Usage};
use crate::error::AiError;
use crate::net::{clean_message, message_of};
use crate::provider::ProviderConfig;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReasoningPart {
    Summary(u64),
    Content(u64),
}

#[derive(Debug, Default)]
struct Item {
    value: Map<String, Value>,
    arguments: String,
    text: String,
    /// Some of its text or reasoning arrived as deltas, so its `done` adds none.
    streamed_text: bool,
    streamed_reasoning: bool,
    done: bool,
    emitted: bool,
}

impl Item {
    fn kind(&self) -> &str {
        self.value
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default()
    }
}

fn str_at<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn status_of(code: &str) -> u16 {
    if let Some(status) = crate::chatgpt::status_of(code) {
        return status;
    }
    match code {
        "rate_limit_exceeded" | "insufficient_quota" => 429,
        "server_overloaded" | "overloaded" | "service_unavailable" => 503,
        "context_length_exceeded" => 400,
        code if code.starts_with("invalid_") => 400,
        _ => 500,
    }
}

pub(crate) fn error_of(error: &Value) -> ChatError {
    let error = error
        .get("error")
        .filter(|e| e.is_object())
        .unwrap_or(error);
    let status = status_in(error).unwrap_or_else(|| match status_of(str_at(error, "code")) {
        500 if is_invalid_request(error) => 400,
        status => status,
    });
    let message = crate::chatgpt::explain(
        str_at(error, "code"),
        error.get("param").and_then(Value::as_str),
    )
    .or_else(|| message_of(&json!({ "error": error })))
    .unwrap_or_else(|| "the provider reported an error".into());
    ChatError::in_stream(status, message, error)
}

fn response_failed() -> ChatError {
    ChatError::in_stream(500, "the response failed".into(), &Value::Null)
}

/// `input_tokens` includes the cached ones.
fn usage_of(usage: &Value) -> Option<Usage> {
    let count = |keys: &[&str]| {
        keys.iter()
            .find_map(|k| usage.get(*k).and_then(Value::as_u64))
    };
    let input = count(&["input_tokens", "prompt_tokens"]);
    let output = count(&["output_tokens", "completion_tokens"]);
    if input.is_none() && output.is_none() {
        return None;
    }
    let input_detail = |key: &str| {
        usage
            .get("input_tokens_details")
            .and_then(|details| details.get(key))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    };
    Some(Usage {
        input_tokens: input.unwrap_or(0),
        output_tokens: output.unwrap_or(0),
        estimated: false,
        cache_read_tokens: input_detail("cached_tokens"),
        cache_write_tokens: input_detail("cache_write_tokens"),
    })
}

pub(crate) fn finish_of(incomplete: Option<&str>, has_calls: bool, refused: bool) -> Finish {
    match incomplete {
        Some("content_filter") => Finish::Refused,
        Some(_) => Finish::Length,
        None if has_calls => Finish::ToolCalls,
        None if refused => Finish::Refused,
        None => Finish::Stop,
    }
}

#[derive(Debug, Default)]
pub(crate) struct ResponsesStream {
    items: BTreeMap<u64, Item>,
    text: String,
    reasoning: String,
    last_text_item: Option<u64>,
    last_reasoning: Option<(u64, ReasoningPart)>,
    tool_calls: Vec<ToolCall>,
    refused: bool,
    incomplete: Option<String>,
    usage: Option<Usage>,
    done: bool,
}

impl ResponsesStream {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    fn index_of(&self, message: &Value) -> u64 {
        if let Some(index) = message.get("output_index").and_then(Value::as_u64) {
            return index;
        }
        let id = str_at(message, "item_id");
        let named = (!id.is_empty())
            .then(|| {
                self.items
                    .iter()
                    .find(|(_, item)| item.value.get("id").and_then(Value::as_str) == Some(id))
                    .map(|(index, _)| *index)
            })
            .flatten();
        named
            .or_else(|| self.items.keys().next_back().copied())
            .unwrap_or(0)
    }

    fn push_text(&mut self, index: u64, text: &str, emit: &mut Emit<'_>) {
        if text.is_empty() {
            return;
        }
        if !self.text.is_empty() && self.last_text_item != Some(index) {
            self.text.push_str("\n\n");
            emit(StreamEvent::Text("\n\n".into()));
        }
        self.last_text_item = Some(index);
        self.text.push_str(text);
        emit(StreamEvent::Text(text.to_owned()));
    }

    fn push_reasoning(&mut self, index: u64, part: ReasoningPart, text: &str, emit: &mut Emit<'_>) {
        if text.is_empty() {
            return;
        }
        if !self.reasoning.is_empty() && self.last_reasoning != Some((index, part)) {
            self.reasoning.push_str("\n\n");
            emit(StreamEvent::Reasoning("\n\n".into()));
        }
        self.last_reasoning = Some((index, part));
        self.reasoning.push_str(text);
        emit(StreamEvent::Reasoning(text.to_owned()));
    }

    fn item_done(&mut self, index: u64, value: Map<String, Value>, emit: &mut Emit<'_>) {
        let item = self.items.entry(index).or_default();
        let (streamed_text, streamed_reasoning) = (item.streamed_text, item.streamed_reasoning);
        item.value = value;
        item.done = true;
        let value = Value::Object(item.value.clone());
        match str_at(&value, "type") {
            "message" => {
                for part in value
                    .get("content")
                    .and_then(Value::as_array)
                    .map_or(&[][..], Vec::as_slice)
                {
                    match str_at(part, "type") {
                        "output_text" if !streamed_text => {
                            self.push_text(index, str_at(part, "text"), emit);
                        }
                        "refusal" => self.refused = true,
                        _ => {}
                    }
                }
            }
            "reasoning" if !streamed_reasoning => {
                let parts = |key: &str| {
                    value
                        .get(key)
                        .and_then(Value::as_array)
                        .map_or(&[][..], Vec::as_slice)
                };
                for (i, part) in (0u64..).zip(parts("summary")) {
                    self.push_reasoning(
                        index,
                        ReasoningPart::Summary(i),
                        str_at(part, "text"),
                        emit,
                    );
                }
                for (i, part) in (0u64..).zip(parts("content")) {
                    self.push_reasoning(
                        index,
                        ReasoningPart::Content(i),
                        str_at(part, "text"),
                        emit,
                    );
                }
            }
            "function_call" => self.emit_call(index, emit),
            _ => {}
        }
    }

    fn emit_call(&mut self, index: u64, emit: &mut Emit<'_>) {
        let position = self.tool_calls.len();
        let Some(item) = self.items.get_mut(&index) else {
            return;
        };
        if item.emitted || item.kind() != "function_call" {
            return;
        }
        item.emitted = true;
        let value = &mut item.value;
        let arguments = match value.get("arguments") {
            Some(Value::String(s)) if !s.trim().is_empty() => s.clone(),
            Some(object @ Value::Object(_)) => object.to_string(),
            _ if !item.arguments.trim().is_empty() => {
                value.insert("arguments".into(), json!(item.arguments));
                item.arguments.clone()
            }
            _ => "{}".to_owned(),
        };
        let id = match value.get("call_id").and_then(Value::as_str) {
            Some(id) if !id.is_empty() => id.to_owned(),
            _ => {
                let id = synthetic_call_id(position);
                value.insert("call_id".into(), json!(id));
                id
            }
        };
        // A call of a namespaced tool (the ChatGPT route) names the tool by its own name
        // and the namespace apart; a name that comes qualified loses the namespace.
        let name = value
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let name = match value.get("namespace").and_then(Value::as_str) {
            Some(namespace) if !namespace.is_empty() => name
                .strip_prefix(namespace)
                .and_then(|rest| rest.strip_prefix('.'))
                .unwrap_or(name),
            _ => name,
        };
        let call = ToolCall {
            id,
            name: name.to_owned(),
            arguments,
        };
        emit(StreamEvent::ToolCall(call.clone()));
        self.tool_calls.push(call);
    }

    fn end(&mut self, response: Option<&Value>, incomplete: bool, emit: &mut Emit<'_>) {
        let response = response.unwrap_or(&Value::Null);
        if let Some(usage) = response.get("usage").and_then(usage_of) {
            self.usage = Some(usage);
        }
        if incomplete || str_at(response, "status") == "incomplete" {
            self.incomplete = Some(
                response
                    .pointer("/incomplete_details/reason")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            );
        }
        if self.items.is_empty() {
            let output = response.get("output").and_then(Value::as_array);
            for (index, item) in (0u64..).zip(output.map_or(&[][..], Vec::as_slice)) {
                if let Value::Object(item) = item {
                    self.item_done(index, item.clone(), emit);
                }
            }
        }
        self.done = true;
    }

    fn on_message(&mut self, message: &Value, emit: &mut Emit<'_>) -> Result<(), ChatError> {
        let delta = || str_at(message, "delta");
        match str_at(message, "type") {
            "response.output_item.added" => {
                if let Some(Value::Object(value)) = message.get("item") {
                    // The model thinks, whether or not a summary comes of it.
                    if value.get("type").and_then(Value::as_str) == Some("reasoning") {
                        emit(StreamEvent::Thinking);
                    }
                    let index = message
                        .get("output_index")
                        .and_then(Value::as_u64)
                        .unwrap_or_else(|| self.items.keys().next_back().map_or(0, |i| i + 1));
                    let item = self.items.entry(index).or_default();
                    if !item.done {
                        item.value = value.clone();
                    }
                }
            }
            "response.output_item.done" => {
                if let Some(Value::Object(value)) = message.get("item") {
                    let index = self.index_of(message);
                    self.item_done(index, value.clone(), emit);
                }
            }
            "response.output_text.delta" => {
                let index = self.index_of(message);
                let item = self.items.entry(index).or_default();
                item.streamed_text = true;
                item.text.push_str(delta());
                self.push_text(index, delta(), emit);
            }
            "response.refusal.delta" => self.refused = true,
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                let index = self.index_of(message);
                self.items.entry(index).or_default().streamed_reasoning = true;
                let part = if str_at(message, "type") == "response.reasoning_text.delta" {
                    ReasoningPart::Content(
                        message
                            .get("content_index")
                            .and_then(Value::as_u64)
                            .unwrap_or(0),
                    )
                } else {
                    ReasoningPart::Summary(
                        message
                            .get("summary_index")
                            .and_then(Value::as_u64)
                            .unwrap_or(0),
                    )
                };
                self.push_reasoning(index, part, delta(), emit);
            }
            "response.function_call_arguments.delta" => {
                let index = self.index_of(message);
                self.items
                    .entry(index)
                    .or_default()
                    .arguments
                    .push_str(delta());
            }
            "response.function_call_arguments.done" => {
                if let Some(arguments) = message.get("arguments").and_then(Value::as_str) {
                    let index = self.index_of(message);
                    arguments.clone_into(&mut self.items.entry(index).or_default().arguments);
                }
            }
            "response.completed" => self.end(message.get("response"), false, emit),
            "response.incomplete" => self.end(message.get("response"), true, emit),
            "response.failed" => {
                let error = message
                    .pointer("/response/error")
                    .filter(|e| e.is_object())
                    .unwrap_or(&Value::Null);
                return Err(if error.is_null() {
                    response_failed()
                } else {
                    error_of(error)
                });
            }
            "error" => return Err(error_of(message)),
            // `response.created`, `response.in_progress`, content and summary part events,
            // annotations, and event types added later.
            _ => {}
        }
        Ok(())
    }
}

impl Assembler for ResponsesStream {
    fn on_data(
        &mut self,
        name: Option<&str>,
        data: &str,
        emit: &mut Emit<'_>,
    ) -> Result<(), ChatError> {
        if data == "[DONE]" {
            return Ok(());
        }
        let parsed = serde_json::from_str::<Value>(data);
        let Ok(mut message) = parsed else {
            if name == Some("error") {
                return Err(ChatError::in_stream(500, clean_message(data), &Value::Null));
            }
            return Err(AiError::Protocol("a stream event is not valid JSON".into()).into());
        };
        // The event name stands in for a `type` the data leaves out.
        if message.get("type").is_none()
            && let (Some(name), Value::Object(map)) = (name, &mut message)
        {
            map.insert("type".into(), json!(name));
        }
        self.on_message(&message, emit)
    }

    /// A whole response from a server that ignored `stream: true`.
    fn on_json(&mut self, body: Value, emit: &mut Emit<'_>) -> Result<(), ChatError> {
        let error = body.get("error").filter(|e| e.is_object());
        if str_at(&body, "status") == "failed" || (error.is_some() && body.get("output").is_none())
        {
            return Err(error.map_or_else(response_failed, error_of));
        }
        self.end(Some(&body), false, emit);
        Ok(())
    }

    fn is_done(&self) -> bool {
        self.done
    }

    fn assemble(mut self, emit: &mut Emit<'_>) -> Result<Assembled, AiError> {
        let open: Vec<u64> = self
            .items
            .iter()
            .filter(|(_, item)| !item.emitted && item.kind() == "function_call")
            .map(|(index, _)| *index)
            .collect();
        for index in open {
            self.emit_call(index, emit);
        }
        let finish = finish_of(
            self.incomplete.as_deref(),
            !self.tool_calls.is_empty(),
            self.refused,
        );
        let raw = Value::Array(
            self.items
                .into_values()
                .map(|mut item| {
                    // A message whose `done` never came, or whose text came without an
                    // `added` (some servers send only the deltas).
                    if !item.done
                        && matches!(item.kind(), "message" | "")
                        && !item.text.is_empty()
                        && item
                            .value
                            .get("content")
                            .and_then(Value::as_array)
                            .is_none_or(Vec::is_empty)
                    {
                        item.value.insert("type".into(), json!("message"));
                        item.value
                            .entry("role")
                            .or_insert_with(|| json!("assistant"));
                        item.value.insert(
                            "content".into(),
                            json!([{"type": "output_text", "text": item.text, "annotations": []}]),
                        );
                    }
                    Value::Object(item.value)
                })
                .collect(),
        );
        Ok(Assembled {
            text: self.text,
            reasoning: self.reasoning,
            tool_calls: self.tool_calls,
            finish,
            usage: self.usage,
            raw,
        })
    }
}

/// Reads the ChatGPT route's `x-request-id` header so a mid-stream error can report it.
pub(super) fn chatgpt_request_id(provider: &ProviderConfig, headers: &HeaderMap) -> Option<String> {
    provider
        .is_chatgpt()
        .then(|| {
            headers
                .get("x-request-id")?
                .to_str()
                .ok()
                .map(str::to_owned)
        })
        .flatten()
}

pub(super) fn attach_request_id(
    mut result: Result<Assembled, ChatError>,
    request_id: Option<String>,
) -> Result<Assembled, ChatError> {
    if let (Err(failure), Some(id)) = (&mut result, request_id)
        && let AiError::Http { message, .. } = &mut failure.error
    {
        message.push_str(&format!(" (request ID {id})"));
    }
    result
}

static REFUSED_SUMMARY: RefusalMemory = RefusalMemory::new();

pub(super) struct ResponsesAdapter {
    key: RefusalKey,
    with_summary: bool,
    confirming_summary: bool,
    allow_raw: bool,
    with_effort: bool,
}

impl ResponsesAdapter {
    pub(super) fn new<E>(provider: &ProviderConfig, req: &ChatRequest<'_, E>) -> Self {
        let key = (provider.base_url.clone(), req.model.id.clone());
        let with_summary = !REFUSED_SUMMARY.refused(&key);
        Self {
            key,
            with_summary,
            confirming_summary: false,
            allow_raw: true,
            with_effort: true,
        }
    }
}

impl ProtocolAdapter for ResponsesAdapter {
    type Stream = ResponsesStream;
    const PATH: &'static str = "/responses";

    fn build<E: std::borrow::Borrow<crate::entry::AiEntry>>(
        &self,
        provider: &ProviderConfig,
        req: &ChatRequest<'_, E>,
    ) -> request::Built {
        let namespace = provider.is_chatgpt().then_some(chatgpt::NAMESPACE);
        let raw_from = if self.allow_raw {
            req.raw_from
        } else {
            usize::MAX
        };
        let req = ChatRequest { raw_from, ..*req };
        request::responses(&req, self.with_effort, self.with_summary, namespace)
    }

    fn retry(&mut self, built: &request::Built, err: &AiError, on_event: &mut Emit<'_>) -> bool {
        if built.sent_summary && rejects_summary(err) {
            self.with_summary = false;
            self.confirming_summary = true;
            return true;
        }
        // Before the reasoning fields, whose refusal can read the same: earlier reasoning is
        // refused when the provider cannot decrypt it, as after a change of the key's
        // organization, and the level need not go with it.
        if !rejects_effort(err)
            && (built.replayed.reasoning && rejects_reasoning(err)
                || built.replayed.other_models && may_refuse_a_part(err))
        {
            self.allow_raw = false;
            // Refused without the summary too, so an answer now does not say it was refused.
            self.confirming_summary = false;
            return true;
        }
        if built.sent_effort && rejects_reasoning(err) {
            // Refused without the earlier replies' reasoning too, so that may be fine.
            self.allow_raw = true;
            self.with_effort = false;
            if built.effort.is_some() {
                on_event(StreamEvent::EffortIgnored);
            }
            return true;
        }
        false
    }

    fn stream(&self, _built: &request::Built) -> Self::Stream {
        ResponsesStream::new()
    }

    fn request_id(&self, provider: &ProviderConfig, headers: &HeaderMap) -> Option<String> {
        chatgpt_request_id(provider, headers)
    }

    fn finish_stream(
        &self,
        built: &request::Built,
        result: Result<Assembled, ChatError>,
        request_id: Option<String>,
        on_event: &mut Emit<'_>,
    ) -> Result<Assembled, ChatError> {
        if result.is_ok() {
            if !self.allow_raw {
                on_event(StreamEvent::RawIgnored);
            }
            if self.confirming_summary {
                REFUSED_SUMMARY.note_refused(&self.key);
            } else if built.sent_summary {
                REFUSED_SUMMARY.note_accepted(&self.key);
            }
        }
        attach_request_id(result, request_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_reasons_calls_and_refusals_map_to_finish() {
        assert_eq!(finish_of(None, false, false), Finish::Stop);
        assert_eq!(finish_of(None, true, false), Finish::ToolCalls);
        assert_eq!(finish_of(None, false, true), Finish::Refused);
        assert_eq!(
            finish_of(Some("max_output_tokens"), true, false),
            Finish::Length
        );
        assert_eq!(finish_of(Some(""), false, false), Finish::Length);
        assert_eq!(
            finish_of(Some("content_filter"), true, false),
            Finish::Refused
        );
    }

    #[test]
    fn error_codes_map_to_statuses() {
        let err = |value: Value| error_of(&value).error;
        assert_eq!(
            err(json!({"code": "rate_limit_exceeded", "message": "Slow down"})),
            AiError::Http {
                status: 429,
                message: "Slow down".into()
            }
        );
        assert_eq!(
            err(json!({"type": "error", "error": {"code": "invalid_prompt", "message": "No"}})),
            AiError::Http {
                status: 400,
                message: "No".into()
            }
        );
        assert_eq!(
            err(json!({"type": "invalid_request_error", "code": "400", "message": "No"})),
            AiError::Http {
                status: 400,
                message: "No".into()
            }
        );
        assert_eq!(
            err(
                json!({"type": "invalid_request_error", "code": "unsupported_value", "message": "No"})
            ),
            AiError::Http {
                status: 400,
                message: "No".into()
            }
        );
        assert_eq!(
            err(json!({"code": "server_error", "message": "Boom"})),
            AiError::Http {
                status: 500,
                message: "Boom".into()
            }
        );
        assert_eq!(
            err(json!({"status": 529, "message": "x"})).status(),
            Some(529)
        );
        assert_eq!(status_of("something_new"), 500);
    }
}
