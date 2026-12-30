//! Client for the api-gateway: one origin fronting both the OMS and the MDS.

use crate::TplusClient;
use crate::http::ServerBusyRetry;
use crate::rest_error::{RestError, RestErrorPayload};
use crate::signer::{AccountSigner, SigningFailed, mark_signing_failed};
use crate::ws::TplusWsClient;
use orderbook_messages::multisig::AdditionalSigner;
use orderbook_messages::user::UserPublicKey;
use std::ops::AsyncFnMut;
use std::sync::Arc;
use std::time::Duration;
use tokio_tungstenite::tungstenite;
use url::Url;

pub const DEFAULT_GATEWAY_BASE_URL: &str = "http://localhost:8080";

const OMS_SERVICE: &str = "oms";
const MDS_SERVICE: &str = "mds";
const MDS_REMAP_PREFIX: &str = "market-data/";

/// The OMS and MDS clients behind one api-gateway origin.
pub struct TplusApiClient {
    /// Orders, inventory, positions, margin.
    pub oms: TplusWsClient,
    /// Klines, depth, tickers, and private REST trade and order history. The
    /// gateway serves MDS auth and order history under `/market-data`, since the
    /// OMS owns the unprefixed paths; this handle sends them there.
    pub mds: TplusWsClient,
}

impl TplusApiClient {
    /// Connect using ordinary HTTPS/WSS certificate verification.
    pub fn new(base: Url) -> anyhow::Result<Self> {
        Self::from_gateway_client(TplusWsClient::verified_tls(base)?)
    }

    /// A gateway on localhost, whose self-signed TLS is tolerated.
    pub fn local(base: Url) -> anyhow::Result<Self> {
        Self::from_gateway_client(TplusWsClient::local(base))
    }

    pub fn plain_http(base: Url) -> anyhow::Result<Self> {
        Self::from_gateway_client(TplusWsClient::plain_http(base))
    }

    /// [`TplusWsClient::with_request_timeout`] for both services.
    pub fn with_request_timeout(self, timeout: Option<Duration>) -> Self {
        self.map_services(|client| client.with_request_timeout(timeout))
    }

    /// [`TplusWsClient::with_server_busy_retry`] for both services.
    pub fn with_server_busy_retry(self, retry: Option<ServerBusyRetry>) -> Self {
        self.map_services(|client| client.with_server_busy_retry(retry))
    }

    /// [`TplusWsClient::with_token_refresh_margin`] for both services.
    pub fn with_token_refresh_margin(self, margin: Option<Duration>) -> Self {
        self.map_services(|client| client.with_token_refresh_margin(margin))
    }

    /// [`TplusWsClient::without_transport_defaults`] for both services.
    pub fn without_transport_defaults(self) -> Self {
        self.map_services(TplusWsClient::without_transport_defaults)
    }

    fn map_services(self, apply: impl Fn(TplusWsClient) -> TplusWsClient) -> Self {
        Self {
            oms: apply(self.oms),
            mds: apply(self.mds),
        }
    }

    /// Authenticate with both services.
    pub async fn authenticate(&mut self, user: &dyn AccountSigner) -> anyhow::Result<()> {
        self.oms.authenticate(user).await?;
        self.mds.authenticate(user).await?;
        Ok(())
    }

    /// Run one OMS REST request or WebSocket upgrade, refreshing only OMS auth
    /// and retrying once if its typed response rejects the session token.
    ///
    /// The callback must issue one request or open one stream. Do not include
    /// sends on an established control stream: accepted frames are never replayed.
    /// Transport failures, routing errors, permission failures, and string-only
    /// errors are returned unchanged. Direct `oms` calls retain their existing
    /// behavior and do not refresh automatically.
    ///
    /// The callback's signer is `user` with its errors marked as the signer's, so a
    /// signer that fails, even with a session error of its own, is never retried.
    pub async fn with_oms_auth_retry<T, S: AccountSigner + ?Sized>(
        &mut self,
        user: &S,
        operation: impl AsyncFnMut(&TplusWsClient, &dyn AccountSigner) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        with_auth_retry(&mut self.oms, user, operation).await
    }

    /// Like [`Self::with_oms_auth_retry`], refreshing only the MDS session.
    pub async fn with_mds_auth_retry<T, S: AccountSigner + ?Sized>(
        &mut self,
        user: &S,
        operation: impl AsyncFnMut(&TplusWsClient, &dyn AccountSigner) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        with_auth_retry(&mut self.mds, user, operation).await
    }

    fn from_gateway_client(mut oms: TplusWsClient) -> anyhow::Result<Self> {
        oms.set_auth_service(OMS_SERVICE);
        let mut mds = oms.clone();
        mds.share_service_tokens_with(&oms);
        mds.set_auth_service(MDS_SERVICE);
        mds.set_remapped_base(directory_url(&oms.base).join(MDS_REMAP_PREFIX)?);
        Ok(Self { oms, mds })
    }
}

async fn with_auth_retry<T, S: AccountSigner + ?Sized>(
    client: &mut TplusWsClient,
    user: &S,
    mut operation: impl AsyncFnMut(&TplusWsClient, &dyn AccountSigner) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    let marked = MarkedSigner(user);
    match operation(client, &marked).await {
        Err(error) if is_session_rejected(&error) => {
            client.authenticate(&user).await?;
            operation(client, &marked).await
        }
        result => result,
    }
}

/// A signer whose [`AccountSigner::signing_parts`] errors are marked [`SigningFailed`]
/// however the operation calls it, through a shared handle too.
struct MarkedSigner<S>(S);

impl<S: AccountSigner> AccountSigner for MarkedSigner<S> {
    fn account(&self) -> UserPublicKey {
        self.0.account()
    }

    fn signing_parts(&self, payload: &[u8]) -> anyhow::Result<(Vec<u8>, Vec<AdditionalSigner>)> {
        self.0.signing_parts(payload).map_err(mark_signing_failed)
    }

    fn to_shared(&self) -> Arc<dyn AccountSigner> {
        Arc::new(MarkedSigner(self.0.to_shared()))
    }
}

fn is_session_rejected(error: &anyhow::Error) -> bool {
    // The signer's own error may be a `RestError` too, from a signing service.
    if error.is::<SigningFailed>() {
        return false;
    }
    if let Some(error) = error.downcast_ref::<RestError>() {
        // A raw 401 can also mean invalid order signatures or multisig policy.
        // Auth middleware rejects the session before execution, naming an
        // expired or evicted token when it still knows the reason. A validated
        // gateway correction also permits one resubmission, with an explicit
        // guarantee that the original operation was not executed.
        return error.status == reqwest::StatusCode::UNAUTHORIZED
            && matches!(&error.payload, RestErrorPayload::Api(body) if
                matches!(
                    body.code.as_str(),
                    "UNAUTHORIZED" | "TOKEN_EXPIRED" | "TOKEN_EVICTED" | "TOKEN_REVOKED"
                )
                || (body.code == "GATEWAY_ROUTE_CHANGED"
                    && body.details.as_ref()
                        .and_then(|details| details.get("request_executed"))
                        .and_then(serde_json::Value::as_bool) == Some(false)));
    }
    matches!(
        error.downcast_ref::<tungstenite::Error>(),
        Some(tungstenite::Error::Http(response)) if response.status() == 401
    )
}

impl Clone for TplusApiClient {
    fn clone(&self) -> Self {
        let oms = self.oms.clone();
        let mut mds = self.mds.clone();
        mds.share_service_tokens_with(&oms);
        Self { oms, mds }
    }
}

/// `url` as a directory, ending in a slash.
pub(crate) fn directory_url(url: &Url) -> Url {
    let mut url = url.clone();
    if !url.path().ends_with('/') {
        url.set_path(&format!("{}/", url.path()));
    }
    url
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gateway() -> TplusApiClient {
        TplusApiClient::plain_http(Url::parse(DEFAULT_GATEWAY_BASE_URL).unwrap()).unwrap()
    }

    #[test]
    fn test_from_gateway_client_sends_mds_auth_and_order_history_to_the_market_data_prefix() {
        let client = gateway();
        // The handshake and order history both join `remapped_url`; other reads go
        // to the root.
        assert_eq!(
            client.mds.remapped_url("orders/user/ab").unwrap().as_str(),
            "http://localhost:8080/market-data/orders/user/ab"
        );
        assert_eq!(
            client.oms.remapped_url("orders/user/ab").unwrap().as_str(),
            "http://localhost:8080/orders/user/ab"
        );
        assert_eq!(client.mds.base.as_str(), "http://localhost:8080/");
    }

    #[test]
    fn test_directory_url_keeps_a_path_prefix_joinable() {
        let url = directory_url(&Url::parse("https://host/api").unwrap());
        assert_eq!(
            url.join(MDS_REMAP_PREFIX).unwrap().as_str(),
            "https://host/api/market-data/"
        );
    }
}
