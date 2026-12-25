//! - Chat Completions: a server that rejects `stream_options` gets the request again without it,
//!   and usage is then estimated. When that happens twice in a row for a base URL and model, each
//!   time with the retry arriving whole, their requests omit `stream_options` until the app
//!   restarts.
//! - Anthropic Messages: no `temperature`, other beta headers or `eager_input_streaming`, so any
//!   Anthropic-compatible vendor accepts the request. A 4xx that may refuse `display: "updates"`
//!   (not one about the key, the URL, the size or the rate) sends the request once more with
//!   summarized display. When that happens twice in a row for a base URL and model, each time with
//!   the summarized answer arriving whole, their requests keep the summarized display until the app
//!   restarts. A request that replayed `raw` and is refused with a 400 about thinking, signatures
//!   or blocks (newer Claude models bind signed thinking to the exact prefix) is sent once more
//!   with every assistant entry rebuilt from its fields. That retry comes first, keeping the
//!   progress updates and the level, unless the error also names the display, its beta header or
//!   the effort fields.
//! - Anthropic Messages and Responses: a request that replayed another model's `raw` and is refused
//!   with any 4xx but one about the key, the URL, the size or the rate is sent once more with every
//!   assistant entry rebuilt from its fields, since a gateway can refuse what Anthropic and OpenAI
//!   sort out themselves. So is a Responses request that replayed any reasoning, when the error
//!   names reasoning but no level. When that retry is refused too and an option (the progress
//!   updates, or the reasoning fields) is left out next, the entries go back in, since the option
//!   can be all that was refused. [`StreamEvent::RawIgnored`] says that they stayed out, and the
//!   conversation's later requests replay only what came after ([`ChatRequest::raw_from`]).
//! - Responses: `store: false` (no `previous_response_id`, nothing kept on the provider). Only
//!   `response.completed` and `response.incomplete` end a response; `response.failed` and `error`
//!   events are errors. A request refused with a 4xx about reasoning summaries is sent once more
//!   without `reasoning.summary`, keeping the level; twice in a row for a base URL and model, each
//!   time with the retry arriving whole, omits `reasoning.summary` until the app restarts.
//! - A request refused with a 4xx that names its thinking or effort fields (`reasoning_effort`,
//!   `output_config`, `effort`, adaptive thinking, `display`; for Responses also `reasoning` and
//!   encrypted reasoning) is sent once more without any of them, and when it carried a level,
//!   [`StreamEvent::EffortIgnored`] says so.
//! - A request that offers no tools contains no `tool_use` / `tool_result` blocks, `tool_calls` or
//!   `tool` messages, whatever the history holds: calls and results are sent as text (see
//!   `request`). Anthropic refuses such blocks without `tools`, and so do several Chat Completions
//!   servers.
//! - A ChatGPT provider's function tools go in one namespace,
//!   [`chatgpt::NAMESPACE`](crate::chatgpt::NAMESPACE), which the route requires; the calls come
//!   back with their own names and that `namespace`, which a rebuilt call sends back too. A 401
//!   refreshes the session once and sends the request again.
//! - A System One provider cannot chat: [`stream_chat`] refuses it with [`AiError::Config`].
//! - [`stream_chat_retrying`] sends a request that failed for a passing reason again, on top of all
//!   of these (see `retry`).
//!
//! No adapter logs a request, a response or the key.

mod anthropic;
mod cause;
mod openai;
mod request;
mod responses;
mod retry;
mod sse;

#[cfg(test)]
mod tests;

use std::borrow::Borrow;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use bytes::Bytes;
use futures::StreamExt;
use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

pub use self::cause::{Cause, ChatError};
pub use self::retry::{Output, Retrying, Route, stream_chat_retrying};

use self::anthropic::AnthropicAdapter;
use self::openai::ChatCompletionsAdapter;
use self::responses::{ResponsesAdapter, ResponsesStream, attach_request_id, chatgpt_request_id};
use self::sse::{SseEvent, SseParser};
use crate::entry::{AiEntry, AssistantEntry, Finish, ToolCall, Usage};
use crate::error::AiError;
use crate::net;
use crate::provider::{
    CHATGPT_503_RETRIES, Effort, ModelSpec, Protocol, ProviderConfig, validate_base_url,
};
use crate::tokens::tokens_of_bytes;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolDef {
    pub name: String,
    pub description: String,
    pub input_schema: serde_json::Value,
}

/// Its `Debug` shows counts, never conversation content.
pub struct ChatRequest<'a, E = AiEntry> {
    pub provider_id: &'a str,
    pub model: &'a ModelSpec,
    pub system: &'a str,
    /// Empty sends no `tools` field, and then the request has no structured tool blocks either: the
    /// calls and results already in `entries` are sent as plain text, because providers refuse
    /// `tool_use` / `tool_result` blocks and `tool_calls` / `tool` messages without tools.
    pub tools: &'a [ToolDef],
    pub entries: &'a [E],
    pub effort: Option<Effort>,
    /// Index in `entries` starting from which Anthropic and Responses requests may replay stored
    /// `raw` messages (`0` allows all entries; `entries.len()` skips all). Entries before this
    /// index belong to a prefix whose replayed reasoning was already rejected.
    pub raw_from: usize,
}

impl<E> Clone for ChatRequest<'_, E> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<E> Copy for ChatRequest<'_, E> {}

impl<E> std::fmt::Debug for ChatRequest<'_, E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatRequest")
            .field("provider_id", &self.provider_id)
            .field("model", &self.model)
            .field("system_chars", &self.system.chars().count())
            .field("tools", &self.tools.len())
            .field("entries", &self.entries.len())
            .field("effort", &self.effort)
            .field("raw_from", &self.raw_from)
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StreamEvent {
    Text(String),
    Reasoning(String),
    Thinking,
    ToolCall(ToolCall),
    Usage(Usage),
    EffortIgnored,
    /// The request only succeeded after dropping replayed `raw` blocks for this conversation.
    RawIgnored,
    /// The request failed and goes again after a wait ([`stream_chat_retrying`]).
    Retrying(Retrying),
}

#[derive(Debug, PartialEq)]
pub(crate) struct Assembled {
    pub text: String,
    pub reasoning: String,
    pub tool_calls: Vec<ToolCall>,
    pub finish: Finish,
    pub usage: Option<Usage>,
    pub raw: serde_json::Value,
}

/// Where a reply's events go as they arrive.
pub(crate) type Emit<'a> = dyn FnMut(StreamEvent) + Send + 'a;

pub(crate) trait Assembler: Sized {
    /// An event's `data`, trimmed and not empty, and its `event` name.
    fn on_data(
        &mut self,
        name: Option<&str>,
        data: &str,
        emit: &mut Emit<'_>,
    ) -> Result<(), ChatError>;
    /// A whole JSON response from a server that ignored `stream: true`.
    fn on_json(&mut self, body: serde_json::Value, emit: &mut Emit<'_>) -> Result<(), ChatError>;
    /// `[DONE]`, `message_stop` or `response.completed`; the rest of the stream is ignored.
    fn is_done(&self) -> bool;
    /// A stop reason came, so a stream that ends without its last event still holds the whole
    /// response.
    fn stopped(&self) -> bool {
        false
    }
    /// The response, once it is known to be whole.
    fn assemble(self, emit: &mut Emit<'_>) -> Result<Assembled, AiError>;

    fn on_event(&mut self, event: &SseEvent, emit: &mut Emit<'_>) -> Result<(), ChatError> {
        let data = event.data.trim();
        if data.is_empty() {
            return Ok(());
        }
        self.on_data(event.event.as_deref(), data, emit)
    }

    fn finish(self, emit: &mut Emit<'_>) -> Result<Assembled, AiError> {
        if !self.is_done() && !self.stopped() {
            return Err(AiError::Network(
                "the stream ended before the response was complete".into(),
            ));
        }
        self.assemble(emit)
    }
}

pub(crate) type RefusalKey = (String, String);

/// One refusal could be a passing error, so it takes this many in a row, each confirmed by the
/// retry without the refused field.
pub(crate) const REFUSAL_STRIKES: u8 = 2;

fn empty_refusal_map() -> Mutex<HashMap<RefusalKey, u8>> {
    Mutex::new(HashMap::new())
}

pub(crate) struct RefusalMemory {
    strikes: LazyLock<Mutex<HashMap<RefusalKey, u8>>>,
}

impl RefusalMemory {
    pub(crate) const fn new() -> Self {
        Self {
            strikes: LazyLock::new(empty_refusal_map),
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<RefusalKey, u8>> {
        self.strikes.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn refused(&self, key: &RefusalKey) -> bool {
        self.lock()
            .get(key)
            .is_some_and(|strikes| *strikes >= REFUSAL_STRIKES)
    }

    pub(crate) fn note_refused(&self, key: &RefusalKey) {
        let mut refused = self.lock();
        let strikes = refused.entry(key.clone()).or_default();
        *strikes = strikes.saturating_add(1);
    }

    pub(crate) fn note_accepted(&self, key: &RefusalKey) {
        self.lock().remove(key);
    }
}

pub(super) trait ProtocolAdapter {
    type Stream: Assembler;
    const PATH: &'static str;

    fn build<E: Borrow<AiEntry>>(
        &self,
        provider: &ProviderConfig,
        req: &ChatRequest<'_, E>,
    ) -> request::Built;

    fn retry(&mut self, built: &request::Built, err: &AiError, on_event: &mut Emit<'_>) -> bool;

    fn stream(&self, built: &request::Built) -> Self::Stream;

    fn request_id(&self, _provider: &ProviderConfig, _headers: &HeaderMap) -> Option<String> {
        None
    }

    fn finish_stream(
        &self,
        _built: &request::Built,
        result: Result<Assembled, ChatError>,
        _request_id: Option<String>,
        _on_event: &mut Emit<'_>,
    ) -> Result<Assembled, ChatError> {
        result
    }
}

async fn run_adapter<P: ProtocolAdapter, E: Borrow<AiEntry>>(
    mut adapter: P,
    http: &reqwest::Client,
    provider: &ProviderConfig,
    req: &ChatRequest<'_, E>,
    resends: u32,
    cancel: &CancellationToken,
    on_event: &mut Emit<'_>,
) -> Result<AssistantEntry, ChatError> {
    let url = net::endpoint(&validate_base_url(&provider.base_url)?, P::PATH);
    loop {
        let built = adapter.build(provider, req);
        let response = post(http, provider, &url, &built, resends, cancel).await?;
        if !response.status().is_success() {
            let err = provider.failure(response, cancel).await;
            if adapter.retry(&built, &err.error, on_event) {
                continue;
            }
            return Err(err);
        }
        let request_id = adapter.request_id(provider, response.headers());
        let result = consume(response, adapter.stream(&built), cancel, on_event).await;
        let assembled = adapter.finish_stream(&built, result, request_id, on_event)?;
        return Ok(into_entry(req, assembled, built.request_bytes, on_event));
    }
}

/// Events arrive in order through `on_event`; [`StreamEvent::Usage`] comes last. `usage` is
/// estimated from text length when the provider reported none.
pub async fn stream_chat<E: Borrow<AiEntry>>(
    http: &reqwest::Client,
    provider: &ProviderConfig,
    req: &ChatRequest<'_, E>,
    cancel: &CancellationToken,
    on_event: &mut Emit<'_>,
) -> Result<AssistantEntry, AiError> {
    stream_once(http, provider, req, CHATGPT_503_RETRIES, cancel, on_event)
        .await
        .map_err(|failure| failure.error)
}

/// `resends`: as for [`ProviderConfig::send_with`].
async fn stream_once<E: Borrow<AiEntry>>(
    http: &reqwest::Client,
    provider: &ProviderConfig,
    req: &ChatRequest<'_, E>,
    resends: u32,
    cancel: &CancellationToken,
    on_event: &mut Emit<'_>,
) -> Result<AssistantEntry, ChatError> {
    match provider.protocol {
        Protocol::ChatCompletions => {
            run_adapter(
                ChatCompletionsAdapter::new(provider, req),
                http,
                provider,
                req,
                resends,
                cancel,
                on_event,
            )
            .await
        }
        Protocol::Anthropic => {
            run_adapter(
                AnthropicAdapter::new(provider, req),
                http,
                provider,
                req,
                resends,
                cancel,
                on_event,
            )
            .await
        }
        Protocol::Responses => {
            run_adapter(
                ResponsesAdapter::new(provider, req),
                http,
                provider,
                req,
                resends,
                cancel,
                on_event,
            )
            .await
        }
        Protocol::SystemOne => Err(AiError::Config(CANNOT_CHAT.into()).into()),
    }
}

const CANNOT_CHAT: &str =
    "the provider answers decision questions for Auto mode (System One) and cannot chat";

/// It still streams, so a long summary never hits a provider's limit on non-streaming requests.
pub async fn complete<E: Borrow<AiEntry>>(
    http: &reqwest::Client,
    provider: &ProviderConfig,
    req: &ChatRequest<'_, E>,
    cancel: &CancellationToken,
) -> Result<AssistantEntry, AiError> {
    stream_chat(http, provider, req, cancel, &mut |_| {}).await
}

pub(crate) fn rejects_stream_options(err: &AiError) -> bool {
    match err {
        AiError::Http { status, message } if (400..500).contains(status) => {
            let message = message.to_ascii_lowercase();
            message.contains("stream_options")
                || message.contains("include_usage")
                || message.contains("stream options")
        }
        _ => false,
    }
}

/// Chat Completions' `reasoning_effort` is refused by servers and models without reasoning;
/// Anthropic's `output_config.effort`, adaptive thinking or `thinking.display` by models without
/// effort and by vendors that do not know them. A replayed-thinking 400 (signatures, blocks) names
/// none of these words.
pub(crate) fn rejects_effort(err: &AiError) -> bool {
    match err {
        AiError::Http { status, message } if (400..500).contains(status) => {
            let message = message.to_ascii_lowercase();
            ["effort", "output_config", "adaptive", "display"]
                .iter()
                .any(|word| message.contains(word))
        }
        _ => false,
    }
}

/// `reasoning` is refused by models without reasoning, and so is encrypted reasoning (`include`).
pub(crate) fn rejects_reasoning(err: &AiError) -> bool {
    match err {
        AiError::Http { status, message } if (400..500).contains(status) => {
            let message = message.to_ascii_lowercase();
            rejects_effort(err)
                || ["reasoning", "encrypted"]
                    .iter()
                    .any(|word| message.contains(word))
        }
        _ => false,
    }
}

/// OpenAI refuses reasoning summaries for an organization it has not verified, and some servers do
/// not support them.
pub(crate) fn rejects_summary(err: &AiError) -> bool {
    match err {
        AiError::Http { status, message } if (400..500).contains(status) => {
            message.to_ascii_lowercase().contains("summar")
        }
        _ => false,
    }
}

/// Whether the error can be about a part of the request that not every provider takes: progress
/// updates or another model's `raw`. Vendors and gateways word that refusal in many ways, so any
/// 4xx but those about the key, the URL, the size or the rate counts. A refusal of the updates
/// counts towards [`REFUSAL_STRIKES`] only when the summarized retry succeeds.
pub(crate) fn may_refuse_a_part(err: &AiError) -> bool {
    matches!(
        err,
        AiError::Http { status, .. }
            if (400..500).contains(status) && !matches!(status, 401 | 404 | 408 | 413 | 429)
    )
}

/// The 400 that newer Claude models return when replayed thinking blocks no longer match the
/// request's prefix (or any other complaint about replayed blocks).
pub(crate) fn rejects_replayed_raw(err: &AiError) -> bool {
    match err {
        AiError::Http {
            status: 400,
            message,
        } => {
            let message = message.to_ascii_lowercase();
            ["thinking", "signature", "block"]
                .iter()
                .any(|word| message.contains(word))
        }
        _ => false,
    }
}

/// Names none of the request's thinking options, so the replayed blocks alone were refused and the
/// retry without `raw` keeps the display and the level. The refusal of thinking whose prefix
/// changed goes on to name a beta header the request could send, so it is told by its own words.
pub(crate) fn rejects_only_replayed_raw(err: &AiError) -> bool {
    let AiError::Http { message, .. } = err else {
        return false;
    };
    rejects_replayed_raw(err)
        && (message
            .to_ascii_lowercase()
            .contains("bound to a different conversation")
            || !names_thinking_option(err))
}

pub(crate) fn names_thinking_option(err: &AiError) -> bool {
    let AiError::Http { message, .. } = err else {
        return false;
    };
    rejects_effort(err) || message.to_ascii_lowercase().contains("beta")
}

async fn post(
    http: &reqwest::Client,
    provider: &ProviderConfig,
    url: &url::Url,
    built: &request::Built,
    resends: u32,
    cancel: &CancellationToken,
) -> Result<reqwest::Response, AiError> {
    let body = built
        .json
        .clone()
        .ok_or_else(|| AiError::Protocol("the request could not be encoded".into()))?;
    provider
        .send_with(resends, cancel, |mut headers| {
            if let Some(beta) = built.beta {
                headers.insert(
                    HeaderName::from_static("anthropic-beta"),
                    HeaderValue::from_static(beta),
                );
            }
            json_post(http, url, headers, body.clone())
        })
        .await
}

fn json_post(
    http: &reqwest::Client,
    url: &url::Url,
    headers: HeaderMap,
    body: Bytes,
) -> reqwest::RequestBuilder {
    http.post(url.clone())
        .headers(headers)
        .header(CONTENT_TYPE, HeaderValue::from_static("application/json"))
        .body(body)
}

/// A response with a status other than success is the provider's error.
pub(crate) async fn post_json(
    http: &reqwest::Client,
    provider: &ProviderConfig,
    url: &url::Url,
    body: Bytes,
    cancel: &CancellationToken,
) -> Result<reqwest::Response, AiError> {
    let response = provider
        .send(cancel, |headers| {
            json_post(http, url, headers, body.clone())
        })
        .await?;
    if !response.status().is_success() {
        return Err(provider.failure(response, cancel).await.error);
    }
    Ok(response)
}

/// A ChatGPT provider only streams, so `stream: true` is added and the stream assembled into what
/// a whole response holds: `output` (every item as its `response.output_item.done` sent it),
/// `usage` and `status`.
pub(crate) async fn responses_json(
    http: &reqwest::Client,
    provider: &ProviderConfig,
    url: &url::Url,
    mut body: serde_json::Map<String, serde_json::Value>,
    cancel: &CancellationToken,
) -> Result<serde_json::Value, AiError> {
    let stream = provider.is_chatgpt();
    if stream {
        body.insert("stream".into(), serde_json::Value::Bool(true));
    }
    let encoded = serde_json::to_vec(&body)
        .map(Bytes::from)
        .map_err(|_| AiError::Protocol("the request could not be encoded".into()))?;
    responses_body(http, provider, url, encoded, stream, cancel).await
}

pub(crate) async fn responses_body(
    http: &reqwest::Client,
    provider: &ProviderConfig,
    url: &url::Url,
    body: Bytes,
    stream: bool,
    cancel: &CancellationToken,
) -> Result<serde_json::Value, AiError> {
    let response = post_json(http, provider, url, body, cancel).await?;
    if !stream {
        return net::read_json(response, cancel).await;
    }
    let assembled = consume_responses(provider, response, cancel, &mut |_| {})
        .await
        .map_err(|failure| failure.error)?;
    let mut whole = serde_json::json!({
        "status": if assembled.finish == Finish::Length { "incomplete" } else { "completed" },
        "output": assembled.raw,
    });
    if let Some(usage) = assembled.usage {
        whole["usage"] = serde_json::json!({
            "input_tokens": usage.input_tokens,
            "output_tokens": usage.output_tokens,
        });
    }
    Ok(whole)
}

/// [`consume`] for a Responses stream. On the ChatGPT route an error the stream reports carries
/// the response's request ID, like one refused before the stream.
async fn consume_responses(
    provider: &ProviderConfig,
    response: reqwest::Response,
    cancel: &CancellationToken,
    on_event: &mut Emit<'_>,
) -> Result<Assembled, ChatError> {
    let request_id = chatgpt_request_id(provider, response.headers());
    let result = consume(response, ResponsesStream::new(), cancel, on_event).await;
    attach_request_id(result, request_id)
}

async fn consume<A: Assembler>(
    response: reqwest::Response,
    mut assembler: A,
    cancel: &CancellationToken,
    on_event: &mut Emit<'_>,
) -> Result<Assembled, ChatError> {
    let content_type = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if content_type.starts_with("application/json") {
        let body = net::read_json(response, cancel).await?;
        assembler.on_json(body, on_event)?;
        return Ok(assembler.finish(on_event)?);
    }
    let mut parser = SseParser::new();
    let mut events = Vec::new();
    let mut stream = response.bytes_stream();
    while !assembler.is_done() {
        let next = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(AiError::Cancelled.into()),
            next = stream.next() => next,
        };
        let ended = match next {
            Some(Ok(chunk)) => {
                parser.push(&chunk, &mut events)?;
                false
            }
            Some(Err(err)) => return Err(net::network_error(&err).into()),
            None => {
                parser.finish(&mut events)?;
                true
            }
        };
        for event in events.drain(..) {
            if assembler.is_done() {
                break;
            }
            assembler.on_event(&event, on_event)?;
        }
        if ended {
            break;
        }
    }
    drop(stream);
    Ok(assembler.finish(on_event)?)
}

fn into_entry<E>(
    req: &ChatRequest<'_, E>,
    assembled: Assembled,
    request_bytes: usize,
    on_event: &mut Emit<'_>,
) -> AssistantEntry {
    let usage = assembled.usage.unwrap_or_else(|| {
        let output_bytes = assembled.text.len()
            + assembled.reasoning.len()
            + assembled
                .tool_calls
                .iter()
                .map(|c| c.name.len() + c.arguments.len())
                .sum::<usize>();
        Usage {
            input_tokens: tokens_of_bytes(request_bytes),
            output_tokens: tokens_of_bytes(output_bytes),
            estimated: true,
            ..Usage::default()
        }
    });
    on_event(StreamEvent::Usage(usage));
    AssistantEntry {
        provider_id: req.provider_id.to_owned(),
        model_id: req.model.id.clone(),
        text: assembled.text,
        reasoning: (!assembled.reasoning.is_empty()).then_some(assembled.reasoning),
        tool_calls: assembled.tool_calls,
        finish: assembled.finish,
        usage: Some(usage),
        raw: assembled.raw,
        // The shell knows which tools the request offered and records it when it stores the entry.
        terminal: None,
        shell: None,
        interrupted: false,
    }
}

#[cfg(test)]
pub(crate) mod tests_support {
    pub(crate) fn responses_error(value: &serde_json::Value) -> crate::error::AiError {
        super::responses::error_of(value).error
    }
}
