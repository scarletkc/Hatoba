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
use crate::provider::ProviderConfig;

/// How often a request is sent in all, about four minutes of waiting without a `retry-after`.
pub const MAX_ATTEMPTS: u32 = 10;

const FIRST_WAIT: Duration = Duration::from_secs(1);
const LONGEST_WAIT: Duration = Duration::from_secs(60);

/// Limits per minute reset well within it. A provider that asks for longer has an hourly or a
/// daily limit, which the user should hear about at once.
const LONGEST_RETRY_AFTER: Duration = Duration::from_secs(5 * 60);

/// A request that failed and is sent again after `wait`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Retrying {
    pub cause: Cause,
    pub status: Option<u16>,
    pub wait: Duration,
    /// Which of [`MAX_ATTEMPTS`] comes next; `None` while no connection can be made, which goes
    /// on until one can.
    pub attempt: Option<u32>,
}

/// Whether the user sees the response as it arrives. A response that was seen in part is not
/// asked for again, since the new one would start over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    Shown,
    Hidden,
}

/// [`stream_chat`](super::stream_chat) that sends a request that failed for a passing reason
/// again, after a [`StreamEvent::Retrying`] and the wait it names. `cancel` ends the wait at once.
pub async fn stream_chat_retrying<E: Borrow<AiEntry>>(
    http: &reqwest::Client,
    provider: &ProviderConfig,
    req: &ChatRequest<'_, E>,
    output: Output,
    cancel: &CancellationToken,
    on_event: &mut Emit<'_>,
) -> Result<AssistantEntry, ChatError> {
    let mut backoff = Backoff::default();
    loop {
        let mut seen = false;
        let mut forward = |event: StreamEvent| {
            seen |= output == Output::Shown
                && matches!(
                    event,
                    StreamEvent::Text(_) | StreamEvent::Reasoning(_) | StreamEvent::ToolCall(_)
                );
            on_event(event);
        };
        let failure = match stream_once(http, provider, req, 0, cancel, &mut forward).await {
            Ok(entry) => return Ok(entry),
            Err(failure) => failure,
        };
        let Some(next) = backoff.next(&failure).filter(|_| !seen) else {
            return Err(failure);
        };
        tracing::info!(
            status = ?next.status,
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
    /// Failures to connect in a row, which use up no attempt.
    offline: u32,
}

impl Backoff {
    /// `None` when the request is not worth sending again.
    fn next(&mut self, failure: &ChatError) -> Option<Retrying> {
        let retrying = |wait, attempt| Retrying {
            cause: failure.cause,
            status: failure.error.status(),
            wait,
            attempt,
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
        let wait = match failure.retry_after {
            Some(asked) if asked > LONGEST_RETRY_AFTER => return None,
            Some(asked) if asked > Duration::ZERO => asked.max(FIRST_WAIT),
            _ => jittered(doubled(self.failed - 1)),
        };
        Some(retrying(wait, Some(self.failed + 1)))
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
