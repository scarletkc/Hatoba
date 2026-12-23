//! Sending a failed request again, for turns, Compact requests and side questions alike. The
//! suggested next message and Auto's judge don't use it: nobody waits minutes for those.

use std::borrow::Borrow;
use std::time::Duration;

use ring::rand::{SecureRandom, SystemRandom};
use tokio_util::sync::CancellationToken;

use super::cause::{Cause, ChatError};
use super::{ChatRequest, Emit, StreamEvent, stream_once};
use crate::entry::{AiEntry, AssistantEntry};
use crate::error::AiError;
use crate::net;
use crate::provider::ProviderConfig;

/// How often a request is sent in all, about four minutes of waiting without a `retry-after`.
const MAX_ATTEMPTS: u32 = 10;

/// How often one is sent again after a stall, which takes five minutes to notice and may be
/// billed each time.
const MAX_STALL_RETRIES: u32 = 2;

const FIRST_WAIT: Duration = Duration::from_secs(1);
const LONGEST_WAIT: Duration = Duration::from_secs(60);

/// Limits per minute reset well within it. A provider that asks for longer has an hourly or a
/// daily limit, which the user should hear about at once.
const LONGEST_RETRY_AFTER: Duration = Duration::from_secs(5 * 60);

/// A request that failed and is sent again after `wait`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Retrying {
    pub cause: Cause,
    pub error: AiError,
    pub wait: Duration,
    /// Which of `attempts` comes next; `None` while no connection can be made, which goes on
    /// until one can.
    pub attempt: Option<u32>,
    pub attempts: u32,
}

/// What the user sees of the response as it arrives. A response that was seen in part is not
/// asked for again, since the new one would start over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    Shown,
    /// All but the reasoning, of which the user learns only that there is some.
    WithoutReasoning,
    Hidden,
}

/// The client and the provider a request goes to, asked for before each attempt: a wait can be
/// long, and its cause a setting the user corrects meanwhile. An error ends the request.
pub type Route<'a> =
    dyn Fn() -> Result<(reqwest::Client, ProviderConfig), AiError> + Send + Sync + 'a;

/// [`stream_chat`](super::stream_chat) that sends a request that failed for a passing reason
/// again, after a [`StreamEvent::Retrying`] and the wait it names. `cancel` ends the wait at once.
pub async fn stream_chat_retrying<E: Borrow<AiEntry>>(
    route: &Route<'_>,
    req: &ChatRequest<'_, E>,
    output: Output,
    cancel: &CancellationToken,
    on_event: &mut Emit<'_>,
) -> Result<AssistantEntry, ChatError> {
    let mut backoff = Backoff::default();
    loop {
        let mut seen = false;
        let mut forward = |event: StreamEvent| {
            seen |= match event {
                StreamEvent::Text(_) | StreamEvent::ToolCall(_) => output != Output::Hidden,
                StreamEvent::Reasoning(_) => output == Output::Shown,
                _ => false,
            };
            on_event(event);
        };
        let (http, provider) = match route() {
            Ok(to) => to,
            // The lock, which stops every request, hides the provider too.
            Err(_) if cancel.is_cancelled() => return Err(AiError::Cancelled.into()),
            Err(error) => return Err(error.into()),
        };
        let failure = match stream_once(&http, &provider, req, 0, cancel, &mut forward).await {
            Ok(entry) => return Ok(entry),
            Err(failure) => failure,
        };
        let Some(next) = backoff.next(&failure).filter(|_| !seen) else {
            return Err(failure);
        };
        tracing::info!(
            status = ?next.error.status(),
            cause = ?next.cause,
            attempt = ?next.attempt,
            wait = ?next.wait,
            "AI request will be sent again"
        );
        let wait = next.wait;
        on_event(StreamEvent::Retrying(next));
        tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(AiError::Cancelled.into()),
            () = tokio::time::sleep(wait) => {}
        }
    }
}

#[derive(Default)]
struct Backoff {
    failed: u32,
    stalled: u32,
    /// Failures to connect in a row, which use up no attempt.
    offline: u32,
}

impl Backoff {
    /// `None` when the request is not worth sending again.
    fn next(&mut self, failure: &ChatError) -> Option<Retrying> {
        let retrying = |wait, attempt| Retrying {
            cause: failure.cause,
            error: failure.error.clone(),
            wait,
            attempt,
            attempts: MAX_ATTEMPTS,
        };
        if matches!(failure.error, AiError::Connect(_)) {
            let wait = doubled(self.offline);
            self.offline = self.offline.saturating_add(1);
            return Some(retrying(wait, None));
        }
        self.offline = 0;
        let passing = matches!(failure.cause, Cause::RateLimit | Cause::Provider)
            || matches!(failure.error, AiError::Network(_));
        self.failed += 1;
        if !passing || self.failed >= MAX_ATTEMPTS {
            return None;
        }
        let mut attempts = MAX_ATTEMPTS;
        if matches!(&failure.error, AiError::Network(message) if message == net::STALLED) {
            self.stalled += 1;
            if self.stalled > MAX_STALL_RETRIES {
                return None;
            }
            attempts = attempts.min(self.failed + 1 + MAX_STALL_RETRIES - self.stalled);
        }
        let wait = match failure.retry_after {
            Some(asked) if asked > LONGEST_RETRY_AFTER => return None,
            Some(asked) if asked > Duration::ZERO => asked.max(FIRST_WAIT),
            _ => jittered(doubled(self.failed - 1)),
        };
        Some(Retrying {
            attempts,
            ..retrying(wait, Some(self.failed + 1))
        })
    }
}

fn doubled(times: u32) -> Duration {
    FIRST_WAIT
        .saturating_mul(2u32.saturating_pow(times))
        .min(LONGEST_WAIT)
}

/// Up to a quarter less, so that clients a provider turned away together don't all come back
/// together.
fn jittered(wait: Duration) -> Duration {
    let mut byte = [0u8];
    // Without randomness the wait is only the full one.
    let _ = SystemRandom::new().fill(&mut byte);
    wait.mul_f64(1.0 - f64::from(byte[0]) / 1024.0)
}
