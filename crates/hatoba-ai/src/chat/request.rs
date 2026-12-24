//! Every protocol shares one plan: the entries in order, each assistant entry followed by the
//! results of its calls, so every request is valid even when results were stored out of order,
//! twice, or not at all.
//!
//! - An assistant entry is sent as its `raw` message when its provider and model are the
//!   request's; otherwise it is rebuilt from `text` and `tool_calls`, which leaves out whatever
//!   only `raw` held (reasoning, signatures).
//! - Another model's `raw` goes too while the request asks for reasoning, if its reasoning is
//!   signed or encrypted ([`reasoning_is_sealed`]). Anthropic and OpenAI want the whole history
//!   back after a model switch: they leave out what the new model cannot read, and it keeps the
//!   rest. Chat Completions has no such reasoning, only fields that differ from vendor to vendor.
//! - Responses requests are stateless (`store: false`), so a replayed `raw` item array goes back
//!   without the items' `id`s, which would name items the provider never stored, and without
//!   reasoning items that have neither `encrypted_content` nor reasoning text to stand for
//!   themselves ([`responses_items`]).
//! - Chat Completions and Responses tool-call arguments are always a JSON object in what is sent:
//!   a call cut off mid-stream (`finish: length`) stores text such as `{"command":"ls`, and
//!   servers that parse assistant tool-call arguments (vLLM does) refuse every later request that
//!   carries it. A `raw` message holding such arguments is not replayed, and a rebuilt call sends
//!   `{}` for them ([`chat_arguments`]).
//! - A user entry's notes, which Hatoba wrote, go apart from what the user sent: in a text block of
//!   their own to Anthropic, in a `user` message of their own to the other two.
//! - An assistant entry with blank text and no tool calls is skipped: no protocol accepts an empty
//!   assistant message, and it carries nothing the model needs.
//! - **A request that offers no tools has no structured tool blocks.** The history may hold calls
//!   and results, and Anthropic rejects `tool_use` / `tool_result` blocks in a request without
//!   `tools` (several Chat Completions servers do the same with `tool_calls` and `tool`
//!   messages). The history is then sent as text: an assistant entry that made calls is rebuilt
//!   from its fields, never from `raw`, with its text followed by one description per call
//!   ([`flattened_assistant_text`]), and each result becomes a `user` message that names the call
//!   it answers ([`flattened_result_text`]). Assistant entries without calls still replay `raw`,
//!   unless it holds tool blocks (`tool_use`, `tool_result` and variants such as `server_tool_use`
//!   for Anthropic; `tool_calls` or `function_call` for Chat Completions; `function_call` and other
//!   `*_call` items for Responses), in which case they are rebuilt from `text`.
//!
//! **Thinking level.** With `with_effort` false (the retry after a 400 that named these fields)
//! neither protocol sends any of them.
//!
//! - Chat Completions: `xhigh` or `max` go out only for a model whose levels include them.
//! - Responses: a level is `reasoning: {effort, summary: "auto"}`, so the reasoning comes back
//!   summarized for the panel, with `include: ["reasoning.encrypted_content"]`, so the reasoning
//!   items in `raw` can go back to the model in a stateless request. At Default only a model that
//!   reasons anyway ([`reasons_by_default`]) gets them, without `effort`, since providers refuse
//!   `reasoning` and encrypted reasoning for models without it. With `with_summary` false (the
//!   retry after a 4xx about summaries, which an unverified OpenAI organization gets) `summary` is
//!   left out and the level stays.
//! - Anthropic: on a model with adaptive thinking a level also sends
//!   `thinking: {type: "adaptive", display: "summarized"}`, which turns thinking on for models that
//!   otherwise answer without it (Opus 4.8 and 4.7). At Default only a model that thinks anyway
//!   ([`thinks_by_default`]) gets that `thinking`, which changes nothing but the display: its
//!   thinking comes back summarized instead of empty, so the panel can show it. Other models get no
//!   `thinking` at Default, so they behave as before. `budget_tokens` and
//!   `thinking: {type: "disabled"}` are never sent: current models refuse both.
//! - Anthropic, on a model that writes progress updates ([`writes_progress_updates`]): the text it
//!   writes for the user between tool calls comes back as `thinking` blocks, which the summarized
//!   display mixes with reasoning beyond telling apart. Such a model gets `display: "updates"`
//!   instead, with the beta header [`UPDATES_BETA`]: its reasoning comes back empty and each
//!   progress update as text, which the panel shows as answer text. With `with_updates` false (the
//!   retry after a 4xx that may refuse that display or its header, which a vendor or gateway that
//!   does not pass the header on returns) it gets the summarized display.
//! - Anthropic `max_tokens` is the model's output limit, at most 128,000, or 16,000 when the limit
//!   is unknown. Thinking counts against it, but a larger guess could exceed what an
//!   Anthropic-compatible vendor allows and fail every request, so an unknown limit stays 16,000
//!   at every level.

use std::borrow::{Borrow, Cow};

use bytes::Bytes;
use serde::Serialize;
use serde::ser::SerializeMap;
use serde_json::{Value, json};

use super::ChatRequest;
use crate::entry::{AiEntry, AssistantEntry, EntryBody, ToolCall, ToolStatus, pair_results};
use crate::provider::{Effort, ModelSpec, Protocol};
use crate::tools::blocks::{split_notes, split_summary};
use crate::tools::escape_closing_tag;

pub(crate) const DEFAULT_MAX_TOKENS: u64 = 16_000;

/// The longest output current Claude models stream.
pub(crate) const MAX_TOKENS_CAP: u64 = 128_000;

pub(crate) struct Built {
    /// `None` when the request could not be encoded, which sending it reports.
    pub json: Option<Bytes>,
    pub request_bytes: usize,
    #[cfg(test)]
    pub body: Value,
    pub replayed: Replayed,
    pub sent_effort: bool,
    pub sent_summary: bool,
    pub effort: Option<Effort>,
    pub beta: Option<&'static str>,
}

/// What the `raw` messages in a request hold that the provider can refuse.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Replayed {
    pub raw: bool,
    pub reasoning: bool,
    pub other_models: bool,
}

fn encode_built<T: Serialize>(
    payload: &T,
    replayed: Replayed,
    sent_effort: bool,
    sent_summary: bool,
    effort: Option<Effort>,
    beta: Option<&'static str>,
) -> Built {
    let encoded = serde_json::to_string(payload).ok();
    let request_bytes = encoded.as_deref().map_or(0, str::len);
    #[cfg(test)]
    let body = encoded
        .as_deref()
        .and_then(|json| serde_json::from_str(json).ok())
        .unwrap_or(Value::Null);
    Built {
        json: encoded.map(Bytes::from),
        request_bytes,
        #[cfg(test)]
        body,
        replayed,
        sent_effort,
        sent_summary,
        effort,
        beta,
    }
}

pub(crate) const UPDATES_BETA: &str = "thinking-display-updates-2026-08-18";

/// The Claude generation a model id names: `claude-opus-5-5` and `us.anthropic.claude-fable-5-1`
/// are 5, `claude-opus-4-8` is 4, `claude-3-5-sonnet-20241022` is 3. `None` for other ids.
pub(crate) fn claude_generation(id: &str) -> Option<u32> {
    let id = id.to_ascii_lowercase();
    let rest = &id[id.find("claude-")? + "claude-".len()..];
    let part = rest
        .split('-')
        .find(|part| part.starts_with(|c: char| c.is_ascii_digit()))?;
    let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// Whether the model thinks when a request leaves `thinking` out: Claude models of the 5
/// generation and later. Opus 4.8 and 4.7 do not.
pub(crate) fn thinks_by_default(model: &ModelSpec) -> bool {
    claude_generation(&model.id).is_some_and(|generation| generation >= 5)
}

/// Whether a Claude model writes progress updates between tool calls, which Anthropic returns as
/// `thinking` blocks: Fable 5, Mythos 5.1, Opus 5.5, Sonnet 5.5 and their later versions. Opus 5,
/// Sonnet 5, Mythos 5 and Haiku models write that text as `text` blocks.
pub(crate) fn writes_progress_updates(id: &str) -> bool {
    let id = id.to_ascii_lowercase();
    // Vertex appends `@date`, OpenRouter writes `claude-opus-5.5`.
    let id = id.split('@').next().unwrap_or_default();
    let Some(start) = id.find("claude-") else {
        return false;
    };
    let mut parts = id[start + "claude-".len()..].split(['-', '.']);
    let family = parts.next().unwrap_or_default();
    // A version number has one or two digits; a date suffix has eight.
    let mut number = || {
        parts
            .next()
            .filter(|part| part.len() <= 2)
            .and_then(|part| part.parse::<u32>().ok())
    };
    let Some(major) = number() else {
        return false;
    };
    let minor = number().unwrap_or(0);
    let since = match family {
        "fable" => (5, 0),
        "mythos" => (5, 1),
        "opus" | "sonnet" => (5, 5),
        _ => return false,
    };
    (major, minor) >= since
}

/// Whether an Anthropic request may send `thinking: {type: "adaptive"}`: what the model list or
/// models.dev said, or, without that, whether the model thinks by default
/// (all of those support it).
fn adaptive_thinking(model: &ModelSpec) -> bool {
    model
        .adaptive_thinking
        .unwrap_or_else(|| thinks_by_default(model))
}

/// Whether a Responses model reasons when a request leaves `reasoning` out, by its id (the part
/// after the last `/`, as OpenRouter's `openai/gpt-5` names it): OpenAI's o-series (`o3`,
/// `o4-mini`), GPT-5 and later except the `-chat` models, Codex models, and gpt-oss.
pub(crate) fn reasons_by_default(model: &ModelSpec) -> bool {
    let id = model.id.trim().to_ascii_lowercase();
    let id = id.rsplit('/').next().unwrap_or_default();
    let o_series = id
        .strip_prefix('o')
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
    let gpt_generation = id
        .strip_prefix("gpt-")
        .map(|rest| {
            rest.chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
        })
        .and_then(|digits| digits.parse::<u32>().ok());
    o_series
        || gpt_generation.is_some_and(|generation| generation >= 5 && !id.contains("-chat"))
        || id.contains("codex")
        || id.starts_with("gpt-oss")
}

enum Turn<'a> {
    User(Cow<'a, str>),
    Assistant {
        entry: &'a AssistantEntry,
        raw: bool,
    },
    AssistantText(String),
    ToolResult {
        id: &'a str,
        status: ToolStatus,
        content: &'a str,
    },
}

fn raw_usable(protocol: Protocol, raw: &Value, tools_offered: bool) -> bool {
    let shaped = match protocol {
        Protocol::ChatCompletions => raw.is_object() && raw_arguments_are_objects(raw),
        // Responses items, from before the provider's protocol changed, are no content blocks.
        Protocol::Anthropic => raw
            .as_array()
            .is_some_and(|blocks| !blocks.is_empty() && !blocks.iter().any(is_responses_item)),
        Protocol::Responses => raw.as_array().is_some_and(|items| {
            !items.is_empty()
                && items.iter().all(is_responses_item)
                && items.iter().all(|item| {
                    item_type(item) != "function_call"
                        || match item.get("arguments") {
                            Some(Value::String(text)) => is_json_object(text),
                            Some(Value::Object(_)) => true,
                            _ => false,
                        }
                })
        }),
        // Never the protocol of a chat request.
        Protocol::SystemOne => false,
    };
    shaped && (tools_offered || !raw_has_tool_blocks(protocol, raw))
}

fn item_type(item: &Value) -> &str {
    item.get("type").and_then(Value::as_str).unwrap_or_default()
}

/// Whether `item` is a Responses output item: a message, reasoning, or a call (`function_call`,
/// and the `*_call` items of hosted tools). No Anthropic content block type is one of these.
fn is_responses_item(item: &Value) -> bool {
    let kind = item_type(item);
    item.is_object() && (matches!(kind, "message" | "reasoning") || kind.ends_with("_call"))
}

/// Whether every tool call in a Chat Completions `raw` message carries arguments that are a JSON
/// object: the text of one, or an object itself (servers that send the arguments parsed). Blank,
/// cut-off or missing arguments are not, and the message is then rebuilt rather than replayed.
fn raw_arguments_are_objects(raw: &Value) -> bool {
    let is_object = |arguments: Option<&Value>| match arguments {
        Some(Value::Object(_)) => true,
        Some(Value::String(text)) => is_json_object(text),
        _ => false,
    };
    let calls = match raw.get("tool_calls") {
        Some(Value::Array(calls)) => calls
            .iter()
            .all(|call| is_object(call.pointer("/function/arguments"))),
        _ => true,
    };
    let legacy = match raw.get("function_call") {
        Some(function_call @ Value::Object(_)) => is_object(function_call.get("arguments")),
        _ => true,
    };
    calls && legacy
}

fn raw_has_tool_blocks(protocol: Protocol, raw: &Value) -> bool {
    match protocol {
        Protocol::ChatCompletions => ["tool_calls", "function_call"]
            .into_iter()
            .any(|key| raw.get(key).is_some_and(|value| !value.is_null())),
        Protocol::Anthropic => raw.as_array().is_some_and(|blocks| {
            blocks.iter().any(|block| {
                block
                    .get("type")
                    .and_then(Value::as_str)
                    .is_some_and(|kind| {
                        // `tool_use`, `tool_result`, `server_tool_use`, `mcp_tool_use`,
                        // `web_search_tool_result`, …
                        kind == "tool_use"
                            || kind == "tool_result"
                            || kind.ends_with("_tool_use")
                            || kind.ends_with("_tool_result")
                    })
            })
        }),
        // `function_call`, `custom_tool_call`, `web_search_call`, …
        Protocol::Responses => raw.as_array().is_some_and(|items| {
            items.iter().any(|item| {
                let kind = item_type(item);
                kind.ends_with("_call") || kind.ends_with("_call_output")
            })
        }),
        Protocol::SystemOne => false,
    }
}

fn is_reasoning(item: &Value) -> bool {
    matches!(
        item_type(item),
        "thinking" | "redacted_thinking" | "reasoning"
    )
}

/// Whether only the provider can read the reasoning in `raw`, so that it can tell which model the
/// reasoning is for. Reasoning in plain text, as gpt-oss returns it, is its own model's format.
fn reasoning_is_sealed(raw: &Value) -> bool {
    let filled = |item: &Value, key: &str| {
        item.get(key)
            .and_then(Value::as_str)
            .is_some_and(|value| !value.is_empty())
    };
    raw.as_array()
        .into_iter()
        .flatten()
        .all(|item| match item_type(item) {
            "thinking" => filled(item, "signature"),
            "reasoning" => filled(item, "encrypted_content"),
            _ => true,
        })
}

/// `other_models`: whether another model's `raw` may go too (see the module docs).
fn plan<'a, E: Borrow<AiEntry>>(
    req: &ChatRequest<'a, E>,
    protocol: Protocol,
    raw_from: usize,
    other_models: bool,
) -> (Vec<Turn<'a>>, Replayed) {
    let entries: &'a [E] = req.entries;
    let pairs = pair_results(entries);
    // Without tools the history carries no tool blocks (see the module docs).
    let tools_offered = !req.tools.is_empty();
    let mut turns = Vec::new();
    let mut replayed = Replayed::default();
    for (i, entry) in entries.iter().enumerate() {
        match &entry.borrow().body {
            EntryBody::User { text, .. } => {
                // The adapters send no blank part.
                let (notes, sent) = split_notes(text);
                turns.extend([notes, sent].map(|part| Turn::User(Cow::Borrowed(part))));
            }
            EntryBody::Summary { text } => turns.push(Turn::User(Cow::Owned(summary_text(text)))),
            EntryBody::Tool { .. } => {}
            EntryBody::Assistant(a) => {
                if a.text.trim().is_empty() && a.tool_calls.is_empty() {
                    continue;
                }
                if tools_offered || a.tool_calls.is_empty() {
                    let own = a.model_id == req.model.id;
                    let raw = i >= raw_from
                        && a.provider_id == req.provider_id
                        && (own || other_models && reasoning_is_sealed(&a.raw))
                        && raw_usable(protocol, &a.raw, tools_offered);
                    if raw {
                        replayed.raw = true;
                        replayed.other_models |= !own;
                        replayed.reasoning |= a
                            .raw
                            .as_array()
                            .is_some_and(|items| items.iter().any(is_reasoning));
                    }
                    turns.push(Turn::Assistant { entry: a, raw });
                } else {
                    turns.push(Turn::AssistantText(flattened_assistant_text(a)));
                }
                for (c, call) in a.tool_calls.iter().enumerate() {
                    let (status, content) =
                        match pairs.get(&(i, c)).map(|&pos| &entries[pos].borrow().body) {
                            Some(EntryBody::Tool {
                                status, content, ..
                            }) => (*status, content.as_str()),
                            _ => (ToolStatus::Cancelled, ""),
                        };
                    turns.push(if tools_offered {
                        Turn::ToolResult {
                            id: call.id.as_str(),
                            status,
                            content,
                        }
                    } else {
                        Turn::User(Cow::Owned(flattened_result_text(call, status, content)))
                    });
                }
            }
        }
    }
    (turns, replayed)
}

/// In a `<summary>` block that the summary cannot close. It says who wrote the summary and what
/// wins over it, so the model neither restates the summary to the user nor argues with it about
/// which tools it has. The notes Hatoba stored before the summary start the message, outside the
/// block, as they start a user's message.
pub(crate) fn summary_text(stored: &str) -> String {
    let (notes, summary) = split_summary(stored);
    format!(
        "{notes}This conversation continues from a summary of its earlier part, which the \
         assistant wrote to replace it:\n\n<summary>\n{}\n</summary>\n\nThe system prompt, the \
         tools of this request and the newest notes are current: where the summary says otherwise \
         about them, they win. Carry on from the summary without mentioning it: answer what \
         follows it, or go on with the task in progress.",
        escape_closing_tag(summary.trim(), "summary")
    )
}

pub(crate) fn tool_result_text(status: ToolStatus, content: &str) -> Cow<'_, str> {
    match (status, content.is_empty()) {
        (ToolStatus::Ok, true) => Cow::Borrowed("(no output)"),
        (ToolStatus::Error, true) => Cow::Borrowed("The tool failed without a message."),
        (ToolStatus::Ok | ToolStatus::Error, false) => Cow::Borrowed(content),
        (ToolStatus::Rejected, true) => Cow::Borrowed("The user rejected this tool call."),
        (ToolStatus::Rejected, false) => Cow::Owned(format!(
            "The user rejected this tool call. The user's reason: {content}"
        )),
        (ToolStatus::Cancelled, true) => {
            Cow::Borrowed("The tool call was cancelled before it finished.")
        }
        (ToolStatus::Cancelled, false) => Cow::Owned(format!(
            "The tool call was cancelled before it finished.\n{content}"
        )),
    }
}

/// The arguments are the stored text, trimmed (`{}` when blank), so cut-off arguments stay as the
/// model wrote them. Neither protocol's tool-call structure is used, and `raw` is never read,
/// because it carries `tool_use` blocks or `tool_calls`.
pub(crate) fn flattened_assistant_text(entry: &AssistantEntry) -> String {
    let mut parts = Vec::with_capacity(entry.tool_calls.len() + 1);
    if !entry.text.trim().is_empty() {
        parts.push(entry.text.trim_end().to_owned());
    }
    for call in &entry.tool_calls {
        let arguments = match call.arguments.trim() {
            "" => "{}",
            arguments => arguments,
        };
        parts.push(format!(
            "[Tool call: {} (id: {})]\nArguments: {arguments}",
            call.name, call.id
        ));
    }
    parts.join("\n\n")
}

/// The text the model receives for the result is that of [`tool_result_text`], so the wording for
/// rejected, cancelled and empty results is the same as with tools.
pub(crate) fn flattened_result_text(call: &ToolCall, status: ToolStatus, content: &str) -> String {
    let status_name = match status {
        ToolStatus::Ok => "ok",
        ToolStatus::Error => "error",
        ToolStatus::Rejected => "rejected",
        ToolStatus::Cancelled => "cancelled",
    };
    format!(
        "[Tool result: {} (id: {}), status: {status_name}]\n{}",
        call.name,
        call.id,
        tool_result_text(status, content)
    )
}

fn is_json_object(text: &str) -> bool {
    matches!(serde_json::from_str::<Value>(text), Ok(Value::Object(_)))
}

/// Tool arguments as a JSON object (Anthropic's `tool_use.input` must be one); anything else,
/// including arguments cut off mid-stream, becomes `{}`.
fn arguments_object(arguments: &str) -> Value {
    match serde_json::from_str::<Value>(arguments) {
        Ok(value @ Value::Object(_)) => value,
        _ => json!({}),
    }
}

/// The `arguments` text of a rebuilt Chat Completions tool call: the stored text when it is a JSON
/// object, so the model's own wording goes back unchanged, and `{}` for anything else (blank,
/// cut off, not an object).
fn chat_arguments(arguments: &str) -> Cow<'_, str> {
    if is_json_object(arguments) {
        Cow::Borrowed(arguments)
    } else {
        Cow::Owned(arguments_object(arguments).to_string())
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// Serializes a replayed Chat Completions `raw` message with `"role": "assistant"` without
/// cloning the underlying `serde_json::Value` tree.
struct RawCcAssistant<'a>(&'a Value);

impl Serialize for RawCcAssistant<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serialize_object(self.0, serializer, |map, serializer| {
            let has_role = map.contains_key("role");
            let mut out = serializer.serialize_map(Some(map.len() + usize::from(!has_role)))?;
            let mut emitted_role = false;
            for (k, v) in map {
                if !has_role && !emitted_role && k.as_str() > "role" {
                    out.serialize_entry("role", "assistant")?;
                    emitted_role = true;
                }
                if k == "role" {
                    out.serialize_entry("role", "assistant")?;
                    emitted_role = true;
                } else {
                    out.serialize_entry(k, v)?;
                }
            }
            if !emitted_role {
                out.serialize_entry("role", "assistant")?;
            }
            out.end()
        })
    }
}

/// A replayed `raw` value that is not an object goes out as it is; `write` gets an object's map.
fn serialize_object<S: serde::Serializer>(
    value: &Value,
    serializer: S,
    write: impl FnOnce(&serde_json::Map<String, Value>, S) -> Result<S::Ok, S::Error>,
) -> Result<S::Ok, S::Error> {
    match value.as_object() {
        Some(map) => write(map, serializer),
        None => value.serialize(serializer),
    }
}

#[derive(Serialize)]
struct CcFunctionCall<'a> {
    arguments: Cow<'a, str>,
    name: &'a str,
}

#[derive(Serialize)]
struct CcToolCall<'a> {
    function: CcFunctionCall<'a>,
    id: &'a str,
    #[serde(rename = "type")]
    kind: &'static str,
}

#[derive(Serialize)]
#[serde(untagged)]
enum CcMessage<'a> {
    Plain {
        content: Cow<'a, str>,
        role: &'static str,
    },
    Raw(RawCcAssistant<'a>),
    RebuiltAssistant {
        content: Option<&'a str>,
        role: &'static str,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        tool_calls: Vec<CcToolCall<'a>>,
    },
    Tool {
        content: Cow<'a, str>,
        role: &'static str,
        tool_call_id: &'a str,
    },
}

#[derive(Serialize)]
struct CcToolFunction<'a> {
    description: &'a str,
    name: &'a str,
    parameters: &'a Value,
}

#[derive(Serialize)]
struct CcTool<'a> {
    function: CcToolFunction<'a>,
    #[serde(rename = "type")]
    kind: &'static str,
}

#[derive(Serialize)]
struct CcStreamOptions {
    include_usage: bool,
}

#[derive(Serialize)]
struct CcBody<'a> {
    messages: Vec<CcMessage<'a>>,
    model: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning_effort: Option<&'static str>,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream_options: Option<CcStreamOptions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<Vec<CcTool<'a>>>,
}

pub(crate) fn chat_completions<E: Borrow<AiEntry>>(
    req: &ChatRequest<'_, E>,
    stream_options: bool,
    with_effort: bool,
) -> Built {
    let (turns, replayed) = plan(req, Protocol::ChatCompletions, 0, false);
    let mut messages = Vec::with_capacity(turns.len() + 1);
    if !req.system.is_empty() {
        messages.push(CcMessage::Plain {
            role: "system",
            content: Cow::Borrowed(req.system),
        });
    }
    for turn in turns {
        match turn {
            Turn::User(text) => {
                if !text.trim().is_empty() {
                    messages.push(CcMessage::Plain {
                        role: "user",
                        content: text,
                    });
                }
            }
            Turn::Assistant { entry, raw: true } => {
                messages.push(CcMessage::Raw(RawCcAssistant(&entry.raw)));
            }
            Turn::Assistant { entry, raw: false } => {
                let tool_calls = entry
                    .tool_calls
                    .iter()
                    .map(|call| CcToolCall {
                        id: call.id.as_str(),
                        kind: "function",
                        function: CcFunctionCall {
                            name: call.name.as_str(),
                            arguments: chat_arguments(&call.arguments),
                        },
                    })
                    .collect();
                messages.push(CcMessage::RebuiltAssistant {
                    role: "assistant",
                    content: (!entry.text.is_empty()).then_some(entry.text.as_str()),
                    tool_calls,
                });
            }
            Turn::AssistantText(text) => messages.push(CcMessage::Plain {
                role: "assistant",
                content: Cow::Owned(text),
            }),
            Turn::ToolResult {
                id,
                status,
                content,
            } => messages.push(CcMessage::Tool {
                role: "tool",
                tool_call_id: id,
                content: tool_result_text(status, content),
            }),
        }
    }
    let tools = (!req.tools.is_empty()).then(|| {
        req.tools
            .iter()
            .map(|t| CcTool {
                kind: "function",
                function: CcToolFunction {
                    name: t.name.as_str(),
                    description: t.description.as_str(),
                    parameters: &t.input_schema,
                },
            })
            .collect()
    });
    let effort = if with_effort {
        req.model.effort_for(req.effort)
    } else {
        None
    };
    let payload = CcBody {
        messages,
        model: req.model.id.as_str(),
        reasoning_effort: effort.map(Effort::as_str),
        stream: true,
        stream_options: stream_options.then_some(CcStreamOptions {
            include_usage: true,
        }),
        tools,
    };
    encode_built(&payload, replayed, effort.is_some(), false, effort, None)
}

/// Serializes a replayed Responses item without its `"id"` field, without cloning the item.
struct RawWithoutId<'a>(&'a Value);

impl Serialize for RawWithoutId<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serialize_object(self.0, serializer, |map, serializer| {
            let len = map.len() - usize::from(map.contains_key("id"));
            let mut out = serializer.serialize_map(Some(len))?;
            for (k, v) in map {
                if k != "id" {
                    out.serialize_entry(k, v)?;
                }
            }
            out.end()
        })
    }
}

/// A replayed Responses `raw` array as input items: each item without its `id` (a stateless
/// request cannot refer to stored items), and without reasoning items that carry neither
/// `encrypted_content` nor reasoning text, which the provider could only look up by `id`.
fn responses_items(raw: &Value) -> impl Iterator<Item = RawWithoutId<'_>> {
    let filled = |item: &Value, key: &str| match item.get(key) {
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(parts)) => !parts.is_empty(),
        _ => false,
    };
    raw.as_array()
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .filter(move |item| {
            item_type(item) != "reasoning"
                || filled(item, "encrypted_content")
                || filled(item, "content")
        })
        .map(RawWithoutId)
}

#[derive(Serialize)]
#[serde(untagged)]
enum ResponsesInput<'a> {
    Message {
        content: Cow<'a, str>,
        role: &'static str,
        #[serde(rename = "type")]
        kind: &'static str,
    },
    Raw(RawWithoutId<'a>),
    FunctionCall {
        arguments: Cow<'a, str>,
        call_id: &'a str,
        name: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        namespace: Option<&'a str>,
        #[serde(rename = "type")]
        kind: &'static str,
    },
    FunctionCallOutput {
        call_id: &'a str,
        output: Cow<'a, str>,
        #[serde(rename = "type")]
        kind: &'static str,
    },
}

#[derive(Serialize)]
struct ResponsesTool<'a> {
    description: &'a str,
    name: &'a str,
    parameters: &'a Value,
    strict: bool,
    #[serde(rename = "type")]
    kind: &'static str,
}

#[derive(Serialize)]
struct ResponsesNamespace<'a> {
    description: &'static str,
    name: &'a str,
    tools: Vec<ResponsesTool<'a>>,
    #[serde(rename = "type")]
    kind: &'static str,
}

#[derive(Serialize)]
#[serde(untagged)]
enum ResponsesTools<'a> {
    Plain(Vec<ResponsesTool<'a>>),
    Namespaced([ResponsesNamespace<'a>; 1]),
}

#[derive(Serialize)]
struct ResponsesReasoning {
    #[serde(skip_serializing_if = "Option::is_none")]
    effort: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    summary: Option<&'static str>,
}

#[derive(Serialize)]
struct ResponsesBody<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    include: Option<[&'static str; 1]>,
    input: Vec<ResponsesInput<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    instructions: Option<&'a str>,
    model: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning: Option<ResponsesReasoning>,
    store: bool,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<ResponsesTools<'a>>,
}

/// With a `namespace` the function tools go in one `namespace` tool of that name, and a call
/// rebuilt from its fields names it as its `namespace`, as the calls the model makes do; a replayed
/// `raw` item already does.
pub(crate) fn responses<E: Borrow<AiEntry>>(
    req: &ChatRequest<'_, E>,
    with_effort: bool,
    with_summary: bool,
    namespace: Option<&str>,
) -> Built {
    let effort = if with_effort {
        req.model.effort_for(req.effort)
    } else {
        None
    };
    let reasoning = with_effort && (effort.is_some() || reasons_by_default(req.model));
    let (turns, replayed) = plan(req, Protocol::Responses, req.raw_from, reasoning);
    let mut input = Vec::with_capacity(turns.len());
    for turn in turns {
        match turn {
            Turn::User(text) => {
                if !text.trim().is_empty() {
                    input.push(ResponsesInput::Message {
                        kind: "message",
                        role: "user",
                        content: text,
                    });
                }
            }
            Turn::Assistant { entry, raw: true } => {
                input.extend(responses_items(&entry.raw).map(ResponsesInput::Raw));
            }
            Turn::Assistant { entry, raw: false } => {
                if !entry.text.trim().is_empty() {
                    input.push(ResponsesInput::Message {
                        kind: "message",
                        role: "assistant",
                        content: Cow::Borrowed(entry.text.as_str()),
                    });
                }
                for call in &entry.tool_calls {
                    input.push(ResponsesInput::FunctionCall {
                        kind: "function_call",
                        call_id: call.id.as_str(),
                        name: call.name.as_str(),
                        arguments: chat_arguments(&call.arguments),
                        namespace,
                    });
                }
            }
            Turn::AssistantText(text) => input.push(ResponsesInput::Message {
                kind: "message",
                role: "assistant",
                content: Cow::Owned(text),
            }),
            Turn::ToolResult {
                id,
                status,
                content,
            } => input.push(ResponsesInput::FunctionCallOutput {
                kind: "function_call_output",
                call_id: id,
                output: tool_result_text(status, content),
            }),
        }
    }
    let tools = (!req.tools.is_empty()).then(|| {
        let defs: Vec<ResponsesTool<'_>> = req
            .tools
            .iter()
            .map(|t| ResponsesTool {
                kind: "function",
                name: t.name.as_str(),
                description: t.description.as_str(),
                parameters: &t.input_schema,
                // Strict mode, which the Responses API assumes otherwise, needs every property
                // required and `additionalProperties: false`.
                strict: false,
            })
            .collect();
        match namespace {
            Some(namespace) => ResponsesTools::Namespaced([ResponsesNamespace {
                kind: "namespace",
                name: namespace,
                description: crate::chatgpt::NAMESPACE_DESCRIPTION,
                tools: defs,
            }]),
            None => ResponsesTools::Plain(defs),
        }
    });
    let reasoning_field =
        (reasoning && (effort.is_some() || with_summary)).then(|| ResponsesReasoning {
            effort: effort.map(Effort::as_str),
            summary: with_summary.then_some("auto"),
        });
    let payload = ResponsesBody {
        include: reasoning.then_some(["reasoning.encrypted_content"]),
        input,
        instructions: (!req.system.is_empty()).then_some(req.system),
        model: req.model.id.as_str(),
        reasoning: reasoning_field,
        store: false,
        stream: true,
        tools,
    };
    encode_built(
        &payload,
        replayed,
        reasoning,
        reasoning && with_summary,
        effort,
        None,
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    User,
    Assistant,
}

#[derive(Serialize)]
#[serde(untagged)]
enum AnthropicBlock<'a> {
    Text {
        text: Cow<'a, str>,
        #[serde(rename = "type")]
        kind: &'static str,
    },
    Raw(&'a Value),
    ToolUse {
        id: &'a str,
        input: Value,
        name: &'a str,
        #[serde(rename = "type")]
        kind: &'static str,
    },
    ToolResult {
        content: Cow<'a, str>,
        #[serde(skip_serializing_if = "is_false")]
        is_error: bool,
        tool_use_id: &'a str,
        #[serde(rename = "type")]
        kind: &'static str,
    },
}

#[derive(Serialize)]
struct AnthropicMessage<'a> {
    content: Vec<AnthropicBlock<'a>>,
    role: &'static str,
}

#[derive(Serialize)]
struct AnthropicCacheControl {
    #[serde(rename = "type")]
    kind: &'static str,
}

#[derive(Serialize)]
struct AnthropicThinking {
    display: &'static str,
    #[serde(rename = "type")]
    kind: &'static str,
}

#[derive(Serialize)]
struct AnthropicOutputConfig {
    effort: &'static str,
}

#[derive(Serialize)]
struct AnthropicTool<'a> {
    description: &'a str,
    input_schema: &'a Value,
    name: &'a str,
}

#[derive(Serialize)]
struct AnthropicBody<'a> {
    cache_control: AnthropicCacheControl,
    max_tokens: u64,
    messages: Vec<AnthropicMessage<'a>>,
    model: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_config: Option<AnthropicOutputConfig>,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    system: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    thinking: Option<AnthropicThinking>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<Vec<AnthropicTool<'a>>>,
}

/// Appends blocks as a message of `role`, merging into the previous message when it has the
/// same role (Anthropic needs alternating roles).
fn push_blocks<'a>(
    messages: &mut Vec<(Role, Vec<AnthropicBlock<'a>>)>,
    role: Role,
    blocks: Vec<AnthropicBlock<'a>>,
) {
    if blocks.is_empty() {
        return;
    }
    match messages.last_mut() {
        Some((last, content)) if *last == role => content.extend(blocks),
        _ => messages.push((role, blocks)),
    }
}

pub(crate) fn anthropic<E: Borrow<AiEntry>>(
    req: &ChatRequest<'_, E>,
    allow_raw: bool,
    with_effort: bool,
    with_updates: bool,
) -> Built {
    let effort = if with_effort {
        req.model.effort_for(req.effort)
    } else {
        None
    };
    let thinking = with_effort
        && adaptive_thinking(req.model)
        && (effort.is_some() || thinks_by_default(req.model));
    let raw_from = if allow_raw { req.raw_from } else { usize::MAX };
    let (turns, replayed) = plan(req, Protocol::Anthropic, raw_from, thinking);
    let mut messages: Vec<(Role, Vec<AnthropicBlock<'_>>)> = Vec::new();
    for turn in turns {
        match turn {
            Turn::User(text) => {
                if !text.trim().is_empty() {
                    push_blocks(
                        &mut messages,
                        Role::User,
                        vec![AnthropicBlock::Text { kind: "text", text }],
                    );
                }
            }
            Turn::Assistant { entry, raw: true } => {
                let blocks: Vec<AnthropicBlock<'_>> = entry
                    .raw
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(AnthropicBlock::Raw)
                    .collect();
                push_blocks(&mut messages, Role::Assistant, blocks);
            }
            Turn::Assistant { entry, raw: false } => {
                let mut blocks = Vec::new();
                if !entry.text.trim().is_empty() {
                    blocks.push(AnthropicBlock::Text {
                        kind: "text",
                        text: Cow::Borrowed(entry.text.as_str()),
                    });
                }
                for call in &entry.tool_calls {
                    blocks.push(AnthropicBlock::ToolUse {
                        kind: "tool_use",
                        id: call.id.as_str(),
                        name: call.name.as_str(),
                        input: arguments_object(&call.arguments),
                    });
                }
                push_blocks(&mut messages, Role::Assistant, blocks);
            }
            Turn::AssistantText(text) => push_blocks(
                &mut messages,
                Role::Assistant,
                vec![AnthropicBlock::Text {
                    kind: "text",
                    text: Cow::Owned(text),
                }],
            ),
            Turn::ToolResult {
                id,
                status,
                content,
            } => push_blocks(
                &mut messages,
                Role::User,
                vec![AnthropicBlock::ToolResult {
                    kind: "tool_result",
                    tool_use_id: id,
                    content: tool_result_text(status, content),
                    is_error: status != ToolStatus::Ok,
                }],
            ),
        }
    }
    let messages: Vec<AnthropicMessage<'_>> = messages
        .into_iter()
        .map(|(role, mut blocks)| {
            let role = match role {
                Role::User => {
                    // Tool results must open the user message that follows the tool calls.
                    let (mut results, rest): (Vec<_>, Vec<_>) = blocks
                        .into_iter()
                        .partition(|b| matches!(b, AnthropicBlock::ToolResult { .. }));
                    results.extend(rest);
                    blocks = results;
                    "user"
                }
                Role::Assistant => "assistant",
            };
            AnthropicMessage {
                role,
                content: blocks,
            }
        })
        .collect();

    let updates = thinking && with_updates && writes_progress_updates(&req.model.id);
    let tools = (!req.tools.is_empty()).then(|| {
        req.tools
            .iter()
            .map(|t| AnthropicTool {
                name: t.name.as_str(),
                description: t.description.as_str(),
                input_schema: &t.input_schema,
            })
            .collect()
    });
    let payload = AnthropicBody {
        cache_control: AnthropicCacheControl { kind: "ephemeral" },
        max_tokens: req
            .model
            .max_output_tokens
            .map_or(DEFAULT_MAX_TOKENS, |limit| limit.min(MAX_TOKENS_CAP)),
        messages,
        model: req.model.id.as_str(),
        output_config: effort.map(|e| AnthropicOutputConfig { effort: e.as_str() }),
        stream: true,
        system: (!req.system.is_empty()).then_some(req.system),
        thinking: thinking.then_some(AnthropicThinking {
            kind: "adaptive",
            display: if updates { "updates" } else { "summarized" },
        }),
        tools,
    };
    encode_built(
        &payload,
        replayed,
        thinking || effort.is_some(),
        false,
        effort,
        updates.then_some(UPDATES_BETA),
    )
}

#[cfg(test)]
pub(crate) fn orphan_results(entries: &[AiEntry]) -> Vec<usize> {
    use std::collections::HashSet;

    let used: HashSet<usize> = pair_results(entries).into_values().collect();
    entries
        .iter()
        .enumerate()
        .filter(|(i, e)| matches!(e.body, EntryBody::Tool { .. }) && !used.contains(i))
        .map(|(i, _)| i)
        .collect()
}
