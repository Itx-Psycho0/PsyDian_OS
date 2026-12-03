//! The AI provider abstraction (<https://psydianos.github.io/docs/architecture/genai-architecture.html> section 19).
//! The kernel never knows which provider answered.

pub mod anthropic;
pub mod mock;
pub mod openai;

use crate::config::{Config, ProviderKind};
use crate::context::Context;
use std::fmt;
use std::time::Duration;

/// Why a provider could not produce an answer. Each maps to an `error`
/// frame code the kernel shows to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderError {
    NotConfigured(String),
    Auth,
    RateLimited,
    Timeout,
    Unavailable(String),
    BadRequest(String),
    Refused,
    Truncated,
    InvalidResponse(String),
}

impl ProviderError {
    /// The `code` of the error frame (at most 32 characters).
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotConfigured(_) => "AI_NOT_CONFIGURED",
            Self::Auth => "AI_AUTH_FAILED",
            Self::RateLimited => "AI_RATE_LIMITED",
            Self::Timeout => "AI_TIMEOUT",
            Self::Unavailable(_) => "AI_SERVICE_UNAVAILABLE",
            Self::BadRequest(_) => "AI_BAD_REQUEST",
            Self::Refused => "AI_REFUSED",
            Self::Truncated | Self::InvalidResponse(_) => "AI_INVALID_RESPONSE",
        }
    }

    /// A short message for the user (shown by the kernel).
    pub fn user_message(&self) -> String {
        match self {
            Self::NotConfigured(why) => format!("The AI Bridge is not configured: {why}."),
            Self::Auth => "The AI service rejected the API key.".into(),
            Self::RateLimited => "Too many AI requests. Wait a minute and try again.".into(),
            Self::Timeout => "The AI service did not answer in time.".into(),
            Self::Unavailable(_) => "The AI service could not be reached. Try again later.".into(),
            Self::BadRequest(_) => "The AI service rejected the request (check AI_MODEL).".into(),
            Self::Refused => "The AI service declined to answer this question.".into(),
            Self::Truncated => "The AI answer was cut off.".into(),
            Self::InvalidResponse(_) => {
                "The AI service sent an answer the bridge could not use.".into()
            }
        }
    }
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotConfigured(d)
            | Self::Unavailable(d)
            | Self::BadRequest(d)
            | Self::InvalidResponse(d) => {
                write!(f, "{}: {}", self.code(), d)
            }
            _ => f.write_str(self.code()),
        }
    }
}

pub trait Provider: Send {
    /// Provider and model, for the log.
    fn describe(&self) -> String;

    /// Returns the model's raw text answer (expected to be the JSON object
    /// described in the system prompt).
    fn complete(
        &self,
        system: &str,
        user: &str,
        context: &Context,
    ) -> Result<String, ProviderError>;
}

pub fn from_config(config: &Config) -> Box<dyn Provider> {
    match config.provider {
        ProviderKind::Anthropic => Box::new(anthropic::Anthropic::new(config)),
        ProviderKind::Gemini
        | ProviderKind::OmniRoute
        | ProviderKind::OpenRouter
        | ProviderKind::OpenAiCompatible => Box::new(openai::OpenAiCompatible::new(config)),
        ProviderKind::Mock => Box::new(mock::Mock),
    }
}

/// HTTP agent with an overall deadline per call.
pub(crate) fn agent(timeout: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(timeout)
        .user_agent(concat!("psydian-ai-bridge/", env!("CARGO_PKG_VERSION")))
        .build()
}

/// Maps a ureq failure. `error_message` extracts the service's own error
/// text from a JSON error body.
pub(crate) fn http_error(error: ureq::Error) -> ProviderError {
    match error {
        ureq::Error::Status(code, response) => {
            let body = response.into_string().unwrap_or_default();
            status_error(code, &body)
        }
        ureq::Error::Transport(transport) => {
            let text = transport.to_string();
            if text.contains("timed out") || text.contains("Timeout") {
                ProviderError::Timeout
            } else {
                ProviderError::Unavailable(text)
            }
        }
    }
}

/// Maps an HTTP error status and its body to a provider error.
pub(crate) fn status_error(code: u16, body: &str) -> ProviderError {
    let detail = error_message(body).unwrap_or_else(|| format!("HTTP {code}"));
    match code {
        401 | 403 => ProviderError::Auth,
        // Gemini answers a wrong key with 400 "API key not valid".
        400 if detail.contains("API key") => ProviderError::Auth,
        408 => ProviderError::Timeout,
        429 => ProviderError::RateLimited,
        400 | 404 | 413 | 422 => ProviderError::BadRequest(detail),
        _ => ProviderError::Unavailable(format!("HTTP {code}: {detail}")),
    }
}

/// The human-readable message in an error body. Most services send
/// `{"error": {"message": ...}}`; Gemini's OpenAI-compatible endpoint wraps
/// that object in a one-element array.
fn error_message(body: &str) -> Option<String> {
    let value = serde_json::from_str::<serde_json::Value>(body).ok()?;
    let object = match &value {
        serde_json::Value::Array(items) => items.first()?,
        other => other,
    };
    object
        .pointer("/error/message")
        .or_else(|| object.get("message"))
        .and_then(|m| m.as_str())
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty())
}

/// Whether one quick retry is worth it (overloaded or a dropped connection).
pub(crate) fn retryable(error: &ProviderError) -> bool {
    matches!(error, ProviderError::Unavailable(_))
}

/// Pause before the single retry.
const RETRY_DELAY: Duration = Duration::from_millis(800);

/// Runs `send` once and, if the service was overloaded or unreachable and
/// less than a third of the time budget is used, once more with the time that
/// is left. `send` gets the timeout for that attempt.
pub(crate) fn send_with_retry<T>(
    timeout: Duration,
    mut send: impl FnMut(Duration) -> Result<T, ProviderError>,
) -> Result<T, ProviderError> {
    let started = std::time::Instant::now();
    match send(timeout) {
        Err(error) if retryable(&error) && started.elapsed() < timeout / 3 => {
            std::thread::sleep(RETRY_DELAY);
            send(timeout.saturating_sub(started.elapsed()))
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gemini_array_errors_keep_their_message() {
        let body = r#"[{"error":{"code":503,"message":"This model is currently experiencing high demand.","status":"UNAVAILABLE"}}]"#;
        assert_eq!(
            status_error(503, body),
            ProviderError::Unavailable(
                "HTTP 503: This model is currently experiencing high demand.".into()
            )
        );
        let bad_key = r#"[{"error":{"code":400,"message":"API key not valid. Please pass a valid API key."}}]"#;
        assert_eq!(status_error(400, bad_key), ProviderError::Auth);
    }

    #[test]
    fn object_errors_and_empty_bodies_still_work() {
        let body = r#"{"error":{"type":"overloaded_error","message":"Overloaded"}}"#;
        assert_eq!(
            status_error(529, body),
            ProviderError::Unavailable("HTTP 529: Overloaded".into())
        );
        assert_eq!(
            status_error(502, ""),
            ProviderError::Unavailable("HTTP 502: HTTP 502".into())
        );
        assert_eq!(status_error(429, "[]"), ProviderError::RateLimited);
    }

    #[test]
    fn retries_once_when_the_service_is_overloaded() {
        let mut calls = 0;
        let result = send_with_retry(Duration::from_secs(30), |_| {
            calls += 1;
            if calls == 1 {
                Err(ProviderError::Unavailable("HTTP 503: busy".into()))
            } else {
                Ok("answer")
            }
        });
        assert_eq!(result, Ok("answer"));
        assert_eq!(calls, 2);

        // A second failure is reported, not retried again.
        let mut calls = 0;
        let result: Result<(), _> = send_with_retry(Duration::from_secs(30), |_| {
            calls += 1;
            Err(ProviderError::Unavailable("HTTP 503: busy".into()))
        });
        assert!(matches!(result, Err(ProviderError::Unavailable(_))));
        assert_eq!(calls, 2);
    }

    #[test]
    fn does_not_retry_errors_a_retry_cannot_fix() {
        for error in [
            ProviderError::Auth,
            ProviderError::RateLimited,
            ProviderError::Timeout,
        ] {
            let mut calls = 0;
            let result: Result<(), _> = send_with_retry(Duration::from_secs(30), |_| {
                calls += 1;
                Err(error.clone())
            });
            assert_eq!(result, Err(error));
            assert_eq!(calls, 1);
        }
    }
}
