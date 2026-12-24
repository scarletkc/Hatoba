//! Why a request failed, which decides whether it is sent again and what the panel says to do.

use std::time::Duration;

use serde_json::Value;

use crate::error::AiError;

/// Only what the provider's answer says for certain; anything else is [`Cause::Other`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    /// The key or the sign-in was refused.
    Access,
    UnknownModel,
    ContextTooLong,
    /// The account's quota, credit or plan limit is used up, so waiting a few minutes won't help.
    Quota,
    RateLimit,
    /// The provider failed or is overloaded.
    Provider,
    /// No connection to the provider, or it broke off.
    Network,
    Other,
}

/// A failed request of [`stream_chat_retrying`](super::stream_chat_retrying).
#[derive(Debug, PartialEq)]
pub struct ChatError {
    pub error: AiError,
    pub cause: Cause,
    /// How long the provider asked to wait.
    pub(crate) retry_after: Option<Duration>,
}

impl From<AiError> for ChatError {
    fn from(error: AiError) -> Self {
        let cause = match &error {
            AiError::Http { status, message } => Cause::of(*status, &Value::Null, message),
            AiError::Network(_) | AiError::Connect(_) | AiError::Setup(_) => Cause::Network,
            AiError::SignIn(_) => Cause::Access,
            _ => Cause::Other,
        };
        Self {
            error,
            cause,
            retry_after: None,
        }
    }
}

/// The status an error event of a stream names, as a number or as text.
pub(super) fn status_in(error: &Value) -> Option<u16> {
    ["status", "code"]
        .iter()
        .filter_map(|key| {
            let value = error.get(key)?;
            match value.as_str() {
                Some(text) => text.parse().ok(),
                None => value.as_u64().and_then(|n| u16::try_from(n).ok()),
            }
        })
        .find(|status| (400..600).contains(status))
}

/// OpenAI's type for a request it can't take as it is.
pub(super) fn is_invalid_request(error: &Value) -> bool {
    error.get("type").and_then(Value::as_str) == Some("invalid_request_error")
}

impl ChatError {
    /// An error event of a stream, whose `body` is the event's data.
    pub(super) fn in_stream(status: u16, message: String, body: &Value) -> Self {
        Self {
            cause: Cause::of(status, body, &message),
            error: AiError::Http { status, message },
            retry_after: None,
        }
    }
}

const QUOTA_CODES: [&str; 7] = [
    "insufficient_quota",
    "billing_hard_limit_reached",
    "billing_not_active",
    "billing_error",
    "exceeded_current_quota_error",
    "insufficient_user_quota",
    "subscription_sharing_usage_limit_exceeded",
];
/// Anthropic refuses an account without credit as an `invalid_request_error`, and OpenRouter's
/// daily limit has the code of any other 429.
const QUOTA_MESSAGES: [&str; 3] = [
    "credit balance is too low",
    "reached your specified api usage limits",
    "free-models-per-day",
];
const CONTEXT_CODES: [&str; 3] = [
    "context_length_exceeded",
    "request_too_large",
    "exceed_context_size_error",
];
const CONTEXT_MESSAGES: [&str; 6] = [
    "prompt is too long",
    "exceed context limit",
    "maximum context length",
    "exceeds the maximum number of tokens allowed",
    "exceeds the context window",
    // OpenAI and Groq, of a request over the limit per minute on its own, which no wait helps.
    "request too large for",
];
/// A 403 is about the key only when it says so: most are about the country, the account or what the
/// request asks for.
const FORBIDDEN_KEY_CODES: [&str; 2] = [
    // Anthropic: the key has no permission for this.
    "permission_error",
    "subscription_sharing_user_not_eligible",
];
const MODEL_MESSAGES: [&str; 2] = ["model not exist", "not a valid model id"];

impl Cause {
    /// `body` is the error's JSON, or `Null` without one: `{"error": {…}}`, the inner object
    /// alone, or an array of the first (Gemini).
    pub(crate) fn of(status: u16, body: &Value, message: &str) -> Self {
        let body = body.get(0).unwrap_or(body);
        let error = body.get("error").filter(|e| e.is_object()).unwrap_or(body);
        let has = |codes: &[&str]| {
            ["code", "type"]
                .iter()
                .filter_map(|key| error.get(key)?.as_str())
                .any(|code| codes.contains(&code))
        };
        let message = message.to_ascii_lowercase();
        let says = |phrases: &[&str]| phrases.iter().any(|phrase| message.contains(phrase));
        let refused = (400..500).contains(&status);
        if status == 402
            || has(&QUOTA_CODES)
            || (refused && says(&QUOTA_MESSAGES))
            || (status == 429 && daily_quota(error))
        {
            Self::Quota
        } else if has(&CONTEXT_CODES) || (refused && says(&CONTEXT_MESSAGES)) {
            Self::ContextTooLong
        } else if has(&["model_not_found"])
            // A 404 that names no model is usually a wrong base URL.
            || (status == 404 && (message.contains("model") || message.contains("no endpoints")))
            || (status == 400 && says(&MODEL_MESSAGES))
        {
            Self::UnknownModel
        } else if status == 401
            || (status == 403 && (has(&FORBIDDEN_KEY_CODES) || says(&["api key"])))
            || (status == 400 && says(&["api key not valid"]))
        {
            Self::Access
        } else if status == 429 {
            Self::RateLimit
        } else if status == 408 || (500..600).contains(&status) {
            Self::Provider
        } else {
            Self::Other
        }
    }
}

/// Gemini words a limit per minute and one per day the same, and names the limit in the details.
fn daily_quota(error: &Value) -> bool {
    let list = |value: &Value, key: &str| value.get(key).and_then(Value::as_array).cloned();
    list(error, "details")
        .unwrap_or_default()
        .iter()
        .flat_map(|detail| list(detail, "violations").unwrap_or_default())
        .any(|v| {
            v.get("quotaId")
                .and_then(Value::as_str)
                .is_some_and(|id| id.contains("PerDay"))
        })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::net::message_of;

    #[test]
    fn provider_errors_have_their_causes() {
        let cases = [
            // OpenAI
            (
                401,
                json!({"error": {"message": "Incorrect API key provided: sk-ab***yz.", "type": "invalid_request_error", "param": null, "code": "invalid_api_key"}}),
                Cause::Access,
            ),
            (
                429,
                json!({"error": {"message": "You exceeded your current quota, please check your plan and billing details.", "type": "insufficient_quota", "param": null, "code": "insufficient_quota"}}),
                Cause::Quota,
            ),
            (
                429,
                json!({"error": {"message": "Rate limit reached for gpt-5 in organization org-x on tokens per min (TPM): Limit 30000, Used 29000, Requested 4000.", "type": "tokens", "param": null, "code": "rate_limit_exceeded"}}),
                Cause::RateLimit,
            ),
            (
                429,
                json!({"error": {"message": "Request too large for gpt-4o in organization org-x on tokens per min (TPM): Limit 30000, Requested 45123. The input or output tokens must be reduced in order to run successfully.", "type": "tokens", "param": null, "code": "rate_limit_exceeded"}}),
                Cause::ContextTooLong,
            ),
            (
                404,
                json!({"error": {"message": "The model `gpt-9` does not exist or you do not have access to it.", "type": "invalid_request_error", "param": null, "code": "model_not_found"}}),
                Cause::UnknownModel,
            ),
            (
                403,
                json!({"error": {"message": "Project `proj_x` does not have access to model `gpt-5`", "type": "invalid_request_error", "param": null, "code": "model_not_found"}}),
                Cause::UnknownModel,
            ),
            (
                400,
                json!({"error": {"message": "Your input exceeds the context window of this model. Please adjust your input and try again.", "type": "invalid_request_error", "param": "input", "code": "context_length_exceeded"}}),
                Cause::ContextTooLong,
            ),
            (
                400,
                json!({"error": {"message": "Invalid value for 'temperature'.", "type": "invalid_request_error", "param": "temperature", "code": null}}),
                Cause::Other,
            ),
            (
                500,
                json!({"error": {"message": "The server had an error while processing your request.", "type": "server_error", "param": null, "code": null}}),
                Cause::Provider,
            ),
            (
                403,
                json!({"error": {"message": "Country, region, or territory not supported", "type": "request_forbidden", "param": null, "code": "unsupported_country_region_territory"}}),
                Cause::Other,
            ),
            // Anthropic
            (
                401,
                json!({"type": "error", "error": {"type": "authentication_error", "message": "invalid x-api-key"}}),
                Cause::Access,
            ),
            (
                404,
                json!({"type": "error", "error": {"type": "not_found_error", "message": "model: claude-opus-9"}}),
                Cause::UnknownModel,
            ),
            (
                400,
                json!({"type": "error", "error": {"type": "invalid_request_error", "message": "prompt is too long: 215034 tokens > 200000 maximum"}}),
                Cause::ContextTooLong,
            ),
            (
                400,
                json!({"type": "error", "error": {"type": "invalid_request_error", "message": "input length and `max_tokens` exceed context limit: 188240 + 21333 > 200000, decrease input length or `max_tokens` and try again"}}),
                Cause::ContextTooLong,
            ),
            (
                413,
                json!({"type": "error", "error": {"type": "request_too_large", "message": "Request exceeds the maximum size"}}),
                Cause::ContextTooLong,
            ),
            (
                400,
                json!({"type": "error", "error": {"type": "invalid_request_error", "message": "Your credit balance is too low to access the Anthropic API. Please go to Plans & Billing to upgrade or purchase credits."}}),
                Cause::Quota,
            ),
            (
                429,
                json!({"type": "error", "error": {"type": "rate_limit_error", "message": "This request would exceed your organization's rate limit of 50,000 input tokens per minute"}}),
                Cause::RateLimit,
            ),
            (
                529,
                json!({"type": "error", "error": {"type": "overloaded_error", "message": "Overloaded"}}),
                Cause::Provider,
            ),
            (
                403,
                json!({"type": "error", "error": {"type": "permission_error", "message": "Your account does not have access to this resource."}}),
                Cause::Access,
            ),
            (
                403,
                json!({"error": {"type": "forbidden", "message": "Request not allowed"}}),
                Cause::Other,
            ),
            // Gemini
            (
                403,
                json!([{"error": {"code": 403, "message": "Your API key was reported as leaked. Please use another API key.", "status": "PERMISSION_DENIED"}}]),
                Cause::Access,
            ),
            (
                400,
                json!([{"error": {"code": 400, "message": "API key not valid. Please pass a valid API key.", "status": "INVALID_ARGUMENT"}}]),
                Cause::Access,
            ),
            (
                404,
                json!([{"error": {"code": 404, "message": "models/gemini-9 is not found for API version v1main, or is not supported for generateContent.", "status": "NOT_FOUND"}}]),
                Cause::UnknownModel,
            ),
            (
                400,
                json!([{"error": {"code": 400, "message": "The input token count (1200000) exceeds the maximum number of tokens allowed (1048576).", "status": "INVALID_ARGUMENT"}}]),
                Cause::ContextTooLong,
            ),
            (
                429,
                json!([{"error": {"code": 429, "message": "You exceeded your current quota, please check your plan and billing details.", "status": "RESOURCE_EXHAUSTED", "details": [
                    {"@type": "type.googleapis.com/google.rpc.QuotaFailure", "violations": [{"quotaId": "GenerateRequestsPerMinutePerProjectPerModel-FreeTier", "quotaValue": "10"}]},
                    {"@type": "type.googleapis.com/google.rpc.RetryInfo", "retryDelay": "34s"}
                ]}}]),
                Cause::RateLimit,
            ),
            (
                429,
                json!([{"error": {"code": 429, "message": "You exceeded your current quota, please check your plan and billing details.", "status": "RESOURCE_EXHAUSTED", "details": [
                    {"@type": "type.googleapis.com/google.rpc.QuotaFailure", "violations": [{"quotaId": "GenerateRequestsPerDayPerProjectPerModel-FreeTier", "quotaValue": "250"}]}
                ]}}]),
                Cause::Quota,
            ),
            (
                503,
                json!([{"error": {"code": 503, "message": "The model is overloaded. Please try again later.", "status": "UNAVAILABLE"}}]),
                Cause::Provider,
            ),
            // OpenRouter
            (
                403,
                json!({"error": {"message": "The input was flagged by moderation", "code": 403}}),
                Cause::Other,
            ),
            (
                402,
                json!({"error": {"message": "Insufficient credits. Add more using https://openrouter.ai/settings/credits", "code": 402}}),
                Cause::Quota,
            ),
            (
                429,
                json!({"error": {"message": "Rate limit exceeded: free-models-per-day. Add 10 credits to unlock 1000 free model requests per day", "code": 429}}),
                Cause::Quota,
            ),
            (
                429,
                json!({"error": {"message": "Rate limit exceeded: free-models-per-min.", "code": 429}}),
                Cause::RateLimit,
            ),
            (
                400,
                json!({"error": {"message": "acme/none is not a valid model ID", "code": 400}}),
                Cause::UnknownModel,
            ),
            (
                404,
                json!({"error": {"message": "No endpoints found for acme/old.", "code": 404}}),
                Cause::UnknownModel,
            ),
            (
                400,
                json!({"error": {"message": "This endpoint's maximum context length is 128000 tokens. However, you requested about 140000 tokens.", "code": 400}}),
                Cause::ContextTooLong,
            ),
            // ChatGPT
            (
                429,
                json!({"error": {"message": "Usage limit exceeded", "code": "subscription_sharing_usage_limit_exceeded"}}),
                Cause::Quota,
            ),
            (
                503,
                json!({"error": {"message": "Unavailable", "code": "subscription_sharing_usage_unavailable"}}),
                Cause::Provider,
            ),
            (
                403,
                json!({"error": {"message": "Not eligible", "code": "subscription_sharing_user_not_eligible"}}),
                Cause::Access,
            ),
            // A wrong base URL, and errors that say nothing Hatoba knows.
            (404, json!({"message": "Not Found"}), Cause::Other),
            (400, json!({"error": "bad request"}), Cause::Other),
            (409, Value::Null, Cause::Other),
            (408, Value::Null, Cause::Provider),
        ];
        for (status, body, cause) in cases {
            let message = message_of(&body).unwrap_or_default();
            assert_eq!(Cause::of(status, &body, &message), cause, "{status} {body}");
        }
    }

    #[test]
    fn an_error_in_a_stream_is_known_by_its_code() {
        let of = |body: Value| ChatError::in_stream(500, String::new(), &body).cause;
        assert_eq!(of(json!({"code": "insufficient_quota"})), Cause::Quota);
        assert_eq!(
            of(json!({"code": "context_length_exceeded"})),
            Cause::ContextTooLong
        );
        assert_eq!(of(json!({"code": "server_error"})), Cause::Provider);
    }
}
