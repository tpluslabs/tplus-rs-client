//! Transport policy for the client's REST calls: a per-request timeout, bounded
//! retries of `SERVER_BUSY` admission rejections, and renewing the session token
//! shortly before it expires.

use crate::api::directory_url;
use crate::rest_error::RestError;
use anyhow::anyhow;
use oms_messages::auth::AuthToken;
use orderbook_messages::user::UserPublicKey;
use reqwest::{Client, Response};
use serde::de::DeserializeOwned;
use std::sync::{PoisonError, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use url::Url;

/// Default per-request timeout.
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Default margin before a token's expiry at which it is renewed.
pub const DEFAULT_TOKEN_REFRESH_MARGIN: Duration = Duration::from_secs(60);
/// Deadline of a proactive renewal: the nonce request and the `/auth` request
/// together, sent once each with no `SERVER_BUSY` retry, whatever the client's
/// request timeout. A renewal that misses it counts as failed, and the call goes
/// on with the current token.
pub const RENEWAL_TIMEOUT: Duration = Duration::from_secs(5);

/// Retries of a REST request the OMS refused with `503 SERVER_BUSY`.
///
/// The OMS sends `SERVER_BUSY` from its admission gates (the service-wide
/// backpressure gate, in front of every route, and the per-market orderbook gate
/// in create/replace, ahead of any check), so a refused request had no effect and
/// is safe to send again, writes included. The wait is the response's
/// `Retry-After` header in whole seconds (the OMS rounds it up) or, without one
/// (the orderbook gate sends none), the body's `error.details.retry_after_ms`. A
/// request is retried only when that wait is at most `max_delay`, after waiting
/// it; any other `503`, a longer wait, or a `SERVER_BUSY` naming no wait is
/// returned as it is. A `Retry-After` that is not a whole number of seconds (an
/// HTTP-date, say) is not parsed: the body's wait is used instead. A request that
/// timed out (see [`crate::RequestTimeoutError`]) is never retried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServerBusyRetry {
    /// Attempts in all, the first included. `1` sends once.
    pub max_attempts: u32,
    /// Longest `Retry-After` the client waits out.
    pub max_delay: Duration,
}

impl Default for ServerBusyRetry {
    /// Four attempts, waiting at most five seconds each time.
    fn default() -> Self {
        Self {
            max_attempts: 4,
            max_delay: Duration::from_secs(5),
        }
    }
}

/// How a client sends its REST requests and keeps its session token fresh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HttpPolicy {
    pub request_timeout: Option<Duration>,
    pub server_busy_retry: Option<ServerBusyRetry>,
    pub token_refresh_margin: Option<Duration>,
}

impl Default for HttpPolicy {
    fn default() -> Self {
        Self {
            request_timeout: Some(DEFAULT_REQUEST_TIMEOUT),
            server_busy_retry: Some(ServerBusyRetry::default()),
            token_refresh_margin: Some(DEFAULT_TOKEN_REFRESH_MARGIN),
        }
    }
}

impl HttpPolicy {
    /// No timeout, no `SERVER_BUSY` retry and no proactive renewal.
    pub const NONE: Self = Self {
        request_timeout: None,
        server_busy_retry: None,
        token_refresh_margin: None,
    };

    /// Whether `token` is within the refresh margin of its expiry.
    pub fn needs_refresh(&self, token: &AuthToken) -> bool {
        self.token_refresh_margin.is_some_and(|margin| {
            now_ns().saturating_add(u64::try_from(margin.as_nanos()).unwrap_or(u64::MAX))
                >= token.expiry_ns
        })
    }
}

/// The response body as `T`, or a [`RestError`] for a non-2xx status.
pub(crate) async fn parse_json_response<T: DeserializeOwned>(
    response: Response,
) -> anyhow::Result<T> {
    let path = response.url().path().to_owned();
    let status = response.status();
    let text = response.text().await?;
    if !status.is_success() {
        return Err(RestError::from_response(status, &text).into());
    }

    serde_json::from_str(&text).map_err(|err| anyhow!("Failed to parse {path}: {err}. Raw: {text}"))
}

/// A base URL and HTTP client for unauthenticated `GET` requests.
#[derive(Clone, Debug)]
pub(crate) struct PublicHttp {
    base: Url,
    client: Client,
}

impl PublicHttp {
    pub fn new(base: Url) -> anyhow::Result<Self> {
        let client = Client::builder().timeout(DEFAULT_REQUEST_TIMEOUT).build()?;
        Ok(Self {
            base: directory_url(&base),
            client,
        })
    }

    pub(crate) async fn get_json<T: DeserializeOwned>(&self, path: &str) -> anyhow::Result<T> {
        let response = self.client.get(self.base.join(path)?).send().await?;
        parse_json_response(response).await
    }
}

pub(crate) fn now_ns() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// After a failed renewal, how long the client presents the current token before
/// trying to renew again.
pub const RENEWAL_RETRY_DELAY: Duration = Duration::from_secs(5);

/// A session token and the user it was issued to.
#[derive(Debug, Clone)]
pub(crate) struct OwnedToken {
    pub token: AuthToken,
    /// The user the handshake ran for; `None` for a token handed in by
    /// [`crate::TplusWsClient::set_auth_token`], which is never renewed.
    pub owner: Option<UserPublicKey>,
}

/// The client's own session token. A clone holds a copy, not a share: clients
/// cloned to act for different users keep their own tokens.
#[derive(Default)]
pub(crate) struct TokenCell {
    token: RwLock<Option<OwnedToken>>,
    /// Held while renewing, so concurrent calls renew once.
    pub refresh: tokio::sync::Mutex<()>,
    /// When the last renewal failed, until one succeeds.
    renewal_failed_at: RwLock<Option<Instant>>,
}

impl Clone for TokenCell {
    fn clone(&self) -> Self {
        Self {
            token: RwLock::new(self.get_owned()),
            refresh: tokio::sync::Mutex::new(()),
            renewal_failed_at: RwLock::new(None),
        }
    }
}

impl TokenCell {
    pub fn get(&self) -> Option<AuthToken> {
        self.get_owned().map(|owned| owned.token)
    }

    pub fn get_owned(&self) -> Option<OwnedToken> {
        self.token
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Store `token` and clear any renewal failure.
    pub fn set(&self, token: Option<OwnedToken>) {
        *self.token.write().unwrap_or_else(PoisonError::into_inner) = token;
        self.renewal_succeeded();
    }

    /// Whether a renewal failed less than [`RENEWAL_RETRY_DELAY`] ago.
    pub fn renewal_backing_off(&self) -> bool {
        self.renewal_failed_at
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some_and(|failed_at| failed_at.elapsed() < RENEWAL_RETRY_DELAY)
    }

    fn renewal_succeeded(&self) {
        *self
            .renewal_failed_at
            .write()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// Record a failed renewal. True for the first failure since the last success,
    /// so a run of failures is logged once.
    pub fn renewal_failed(&self) -> bool {
        self.renewal_failed_at
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .replace(Instant::now())
            .is_none()
    }
}

/// The wait a `503 SERVER_BUSY` response asks for, if `retry` allows waiting it out:
/// its `Retry-After` header in whole seconds, else its body's `error.details.retry_after_ms`.
pub(crate) fn busy_retry_delay(
    headers: &reqwest::header::HeaderMap,
    body: &[u8],
    retry: &ServerBusyRetry,
) -> Option<Duration> {
    let error = serde_json::from_slice::<serde_json::Value>(body).ok()?;
    let error = error.get("error")?;
    if error.get("code").and_then(serde_json::Value::as_str) != Some("SERVER_BUSY") {
        return None;
    }
    let from_header = headers
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map(Duration::from_secs);
    let delay = from_header.or_else(|| {
        error
            .get("details")?
            .get("retry_after_ms")?
            .as_u64()
            .map(Duration::from_millis)
    })?;
    (delay <= retry.max_delay).then_some(delay)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use reqwest::header::{HeaderMap, HeaderValue, RETRY_AFTER};
    use serde_json::Value;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    /// A server answering one `GET {base}{route}` with `body`, and that base, under a path prefix.
    pub(crate) async fn mock_public_get(route: &str, body: Value) -> (MockServer, Url) {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path(format!("/ce{route}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .expect(1)
            .mount(&server)
            .await;
        let base = Url::parse(&format!("{}/ce", server.uri())).expect("a mock server URI parses");
        (server, base)
    }

    fn busy_body(retry_after_ms: u64) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({"error": {
            "code": "SERVER_BUSY",
            "message": "busy",
            "details": {"retry_after_ms": retry_after_ms}
        }}))
        .unwrap()
    }

    fn retry_after(value: &str) -> HeaderMap {
        HeaderMap::from_iter([(RETRY_AFTER, HeaderValue::from_str(value).unwrap())])
    }

    #[test]
    fn retry_after_is_whole_seconds_else_the_bodys_wait() {
        let retry = ServerBusyRetry::default();
        assert_eq!(
            busy_retry_delay(&retry_after("2"), &busy_body(300), &retry),
            Some(Duration::from_secs(2))
        );
        // Not whole seconds: the body's millisecond wait is used.
        for header in ["0.5", "Wed, 21 Oct 2026 07:28:00 GMT"] {
            assert_eq!(
                busy_retry_delay(&retry_after(header), &busy_body(300), &retry),
                Some(Duration::from_millis(300))
            );
        }
        assert_eq!(
            busy_retry_delay(&HeaderMap::new(), &busy_body(300), &retry),
            Some(Duration::from_millis(300))
        );
        assert_eq!(
            busy_retry_delay(&retry_after("6"), &busy_body(300), &retry),
            None
        );
    }
}
