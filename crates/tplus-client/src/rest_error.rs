//! Error type for the client's REST calls.
//!
//! The OMS's non-2xx REST responses are the `{"error": {...}}` envelope
//! around an [`ApiErrorBody`]; [`RestError`] preserves the HTTP status plus
//! that body when the response parses as one, or the raw response text
//! otherwise. A request that gets no complete response before its deadline fails
//! with [`RequestTimeoutError`] instead.

use shared_messages::ApiErrorBody;
use std::fmt;
use std::time::Duration;

/// Either the parsed error envelope, or the raw body text when it doesn't match that shape.
#[derive(Debug, Clone, PartialEq)]
pub enum RestErrorPayload {
    Api(ApiErrorBody),
    Raw(String),
}

/// A non-2xx response from a REST call.
/// Downcast from the `anyhow::Error` returned by e.g. [`crate::TplusWsClient::create_order_rest`]
/// with `anyhow::Error::downcast_ref::<RestError>()`.
#[derive(Debug, Clone, PartialEq)]
pub struct RestError {
    pub status: reqwest::StatusCode,
    pub payload: RestErrorPayload,
}

impl RestError {
    /// Build from a response's status and raw text body, parsing it as the
    /// OMS `{"error": {...}}` envelope where possible.
    pub fn from_response(status: reqwest::StatusCode, text: &str) -> Self {
        #[derive(serde::Deserialize)]
        struct Envelope {
            error: ApiErrorBody,
        }
        let payload = serde_json::from_str::<Envelope>(text)
            .map(|envelope| RestErrorPayload::Api(envelope.error))
            .unwrap_or_else(|_| RestErrorPayload::Raw(text.to_string()));
        Self { status, payload }
    }
}

impl fmt::Display for RestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.payload {
            RestErrorPayload::Api(body) => {
                write!(f, "{} {}: {}", self.status, body.code, body.message)
            }
            RestErrorPayload::Raw(text) => write!(f, "{}: {}", self.status, text),
        }
    }
}

impl std::error::Error for RestError {}

/// A REST request that got no complete response, body included, before its
/// deadline: the client's request timeout (see
/// [`crate::TplusWsClient::with_request_timeout`]) or, when that is off, the HTTP
/// client's own. Downcast from the `anyhow::Error` a REST call returns with
/// `anyhow::Error::downcast_ref::<RequestTimeoutError>()`.
///
/// Every method returns it, reads and writes alike. For a write (any method other
/// than `GET`, `HEAD` or `OPTIONS`, including the few `POST` routes that only read)
/// [`Self::outcome_unknown`] is set: the server may have received and applied the
/// request, so its state is unknown. Reconcile before resubmitting, e.g. look an
/// order up by its id (`/orders/lookup`, [`crate::TplusClient::get_order`])
/// before creating it again, the way the OMS's own `504 TIMEOUT_UNKNOWN_STATE` asks.
/// The client never resends a timed-out request itself, `SERVER_BUSY` retries
/// included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestTimeoutError {
    pub method: reqwest::Method,
    /// The URL path, without the query.
    pub path: String,
    /// The deadline that passed; `None` when it was the HTTP client's own.
    pub timeout: Option<Duration>,
    /// Whether the request may have taken effect: true for every method but
    /// `GET`, `HEAD` and `OPTIONS`.
    pub outcome_unknown: bool,
}

impl RequestTimeoutError {
    pub fn new(
        method: reqwest::Method,
        path: impl Into<String>,
        timeout: Option<Duration>,
    ) -> Self {
        let outcome_unknown = !matches!(
            method,
            reqwest::Method::GET | reqwest::Method::HEAD | reqwest::Method::OPTIONS
        );
        Self {
            method,
            path: path.into(),
            timeout,
            outcome_unknown,
        }
    }
}

impl fmt::Display for RequestTimeoutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {} timed out", self.method, self.path)?;
        if let Some(timeout) = self.timeout {
            write!(f, " after {timeout:?}")?;
        }
        if self.outcome_unknown {
            write!(
                f,
                "; it may have been applied, so reconcile before resubmitting"
            )?;
        }
        Ok(())
    }
}

impl std::error::Error for RequestTimeoutError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_error_envelope() {
        let err = RestError::from_response(
            reqwest::StatusCode::BAD_REQUEST,
            r#"{"error":{"code":"INSUFFICIENT_MARGIN","message":"nope","retryable":false,"details":{"order_id":"abc"}}}"#,
        );
        assert_eq!(err.status, reqwest::StatusCode::BAD_REQUEST);
        match err.payload {
            RestErrorPayload::Api(body) => {
                assert_eq!(body.code, "INSUFFICIENT_MARGIN");
                assert_eq!(body.message, "nope");
                assert_eq!(body.retryable, Some(false));
                assert_eq!(body.details.unwrap()["order_id"], "abc");
            }
            RestErrorPayload::Raw(_) => panic!("expected an Api payload"),
        }
    }

    #[test]
    fn falls_back_to_raw_text_for_a_non_envelope_body() {
        let err = RestError::from_response(
            reqwest::StatusCode::BAD_GATEWAY,
            r#"{"message":"upstream unavailable"}"#,
        );
        assert_eq!(err.status, reqwest::StatusCode::BAD_GATEWAY);
        assert!(matches!(err.payload, RestErrorPayload::Raw(_)));
    }

    #[test]
    fn falls_back_to_raw_text_for_non_json() {
        let err = RestError::from_response(reqwest::StatusCode::BAD_GATEWAY, "upstream exploded");
        assert_eq!(
            err.payload,
            RestErrorPayload::Raw("upstream exploded".to_string())
        );
    }

    #[test]
    fn a_timed_out_write_has_an_unknown_outcome_and_a_read_does_not() {
        let write = RequestTimeoutError::new(reqwest::Method::POST, "/orders/create", None);
        assert!(write.outcome_unknown);
        assert!(write.to_string().contains("reconcile"));
        let read =
            RequestTimeoutError::new(reqwest::Method::GET, "/time", Some(Duration::from_secs(10)));
        assert!(!read.outcome_unknown);
        assert_eq!(read.to_string(), "GET /time timed out after 10s");
    }

    #[test]
    fn is_downcastable_from_anyhow() {
        let err: anyhow::Error =
            RestError::from_response(reqwest::StatusCode::BAD_REQUEST, "boom").into();
        assert!(err.downcast_ref::<RestError>().is_some());
    }
}
