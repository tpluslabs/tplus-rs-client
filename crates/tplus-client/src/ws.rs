use crate::AssetResponse;
use crate::FundingRateHistoryPage;
use crate::FundingRateHistoryQuery;
use crate::FundingRateResponse;
use crate::MarketTypeFilter;
use crate::PositionResponse;
use crate::UserInventoryResponse;
use crate::http::{
    HttpPolicy, OwnedToken, RENEWAL_TIMEOUT, ServerBusyRetry, TokenCell, busy_retry_delay, now_ns,
};
use crate::queries::{CancelAllOrdersOptions, OrdersQuery};
use crate::requests::{
    sign_add_single_signer_request, sign_clear_position_request,
    sign_update_multisig_config_request,
};
use crate::responses::{
    BatchAmendOrderResult, BatchAmendResponse, BatchReplaceOrderResult, BatchReplaceResponse,
    RenameSubAccountResponse, ServerTimeResponse, UserOrdersPageResponse,
    UserPositionsPageResponse, UserTradingFeeTiersResponse, VaultEntry,
};
use crate::rest_error::{RequestTimeoutError, RestError};
use crate::signer::{AccountSigner, AddSignerTerms, SignerLogin, sign_payload};
use crate::stream_socket::{ClearPositionOutcome, OrderKey, OrderResponses, StreamSocket};
use crate::util::{describe_api_error, get_user_id, parse_list_or_wrapped, parse_list_page};
use crate::{
    ApiErrorCode, HistoricalUserOrder, HistoricalUserTrade, TplusClient, UserOrdersQuery,
    UserTradesQuery,
};
use anyhow::anyhow;
use async_trait::async_trait;
use oms_messages::amend_order::{AmendOrderResponse, AmendOrderStatus};
use oms_messages::auth::{
    AuthRequest, AuthToken, LogoutRequest, LogoutResponse, Nonce, NonceResponse,
};
use oms_messages::cancel_all_after::{CancelAllAfterRequest, CancelAllAfterResponse};
use oms_messages::cancel_order::{CancelOrderResponse, CancelOrderStatus};
use oms_messages::create_order::{CreateOrderResponse, CreateOrderStatus};
use oms_messages::market_readiness::MarketReadinessResponse;
use oms_messages::orders::{
    BATCH_CREATE_MAX_ORDERS, BatchCancelRequest, BatchCancelResponse, BatchCreateOrderResult,
    BatchCreateResponse,
};
use oms_messages::protocol_values::ProtocolValuesFrame;
use oms_messages::rebalancing::{
    RebalancingBackingEntry, RebalancingFeeQuoteRequest, RebalancingFeeQuoteResponse,
};
use oms_messages::registry::{AssetDecimals, AssetDecimalsRequest};
use oms_messages::replace_order::{ReplaceOrderResponse, ReplaceOrderStatus};
use oms_messages::{
    AccountControlRequest, BatchAmendRequest, BatchCreateRequest, BatchReplaceRequest,
    BulkCancelRequest, CancelAllOrdersResponse, CreateMarketRequest, CreateMarketResponse,
    IntentReport, IntentReportResponse, JsonBookOrder, ObRequest, ObResponse,
    SettlementInitResponse,
};
use oms_messages::{CreateSyncBookRequest, CreateSyncBookResponse};
use orderbook_messages::AssetAddress;
use orderbook_messages::account_index::AccountIndex;
use orderbook_messages::actions::{
    AmendOrder, AmendOrderRequest, CancelOrder, CancelOrderRequest, CreateOrderRequest,
    ReplaceOrder, ReplaceOrderRequest, TradeTarget, UserOrder,
};
use orderbook_messages::approval::SettlementApproval;
use orderbook_messages::asset_config::AssetConfigJSON;
use orderbook_messages::asset_index::AssetIdentifier;
use orderbook_messages::margin_tables::{AssetNettingRow, VenueFadeRow};
use orderbook_messages::market::{Market, MarketResponse, MarketsPage};
use orderbook_messages::multisig::{
    AdditionalSigner, MultisigConfig, MultisigPermissionLevel, SignerKey,
};
use orderbook_messages::risk_params_map::RiskParamsMap;
use orderbook_messages::user_order_id::UserOrderId;
use orderbook_messages::user_requests::ClearPositionRequestInner;
use orderbook_messages::user_requests::{
    AddSingleSignerRequest, AddSingleSignerRequestPayload, InnerUpdateMultisigConfigRequest,
    QueuedTransferView, QueuedWithdrawalView,
};
use reqwest::{Client, RequestBuilder};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, Error, RootCertStore, SignatureScheme};
use serde::Serialize;
use shared_messages::representation_rate::{
    RepresentationPreviewRequest, RepresentationPreviewResponse, RepresentationRatesResponse,
};
use shared_messages::{PROTOCOL_VERSION, SignableMessage};
use std::collections::BTreeMap;
use std::fmt::{Debug, Formatter};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio_tungstenite::Connector;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderMap, HeaderName, HeaderValue};
use tracing::debug;
use url::Url;

pub const DEFAULT_API_BASE_URL: &str = "http://localhost:8000";
pub const DEFAULT_MARKET_DATA_BASE_URL: &str = "http://localhost:8011";

const MARKETS_PAGE_LIMIT: usize = 1000;
const ORDERS_PAGE_LIMIT: usize = 1000;
const POSITIONS_PAGE_LIMIT: usize = 1000;
/// The OMS waits up to 15 s for the clearing engine on the withdrawal-status and
/// queued-transfer reads.
const CE_QUEUE_READ_TIMEOUT: Duration = Duration::from_secs(30);
/// The OMS waits up to 10 s for the orderbook to start a sync book.
const SYNC_BOOK_CREATE_TIMEOUT: Duration = Duration::from_secs(20);
/// The OMS waits on the clearing engine, then up to 20 s for the orderbook to start a new market
/// and up to 20 s for it to become active.
const MARKET_CREATE_TIMEOUT: Duration = Duration::from_secs(60);

/// Build the signed `CreateOrderRequest` of `order` exactly as every create path of
/// this client (the `/stream` sends and waits, the persistent sockets and
/// `POST /orders/create`) sends it, for a caller driving its own socket: wrap it as
/// `ObRequest::CreateOrderRequest`, the `data` of a [`crate::stream_request_frame`].
///
/// `user` signs `order.signable_part()`: the master key's signature
/// for an account's own key, or an empty master signature plus the additional
/// signer's co-signature for a delegated user (see [`AccountSigner::signing_parts`]). There is
/// no nonce: `post_sign_timestamp` is the current wall-clock time in nanoseconds and
/// `receive_timestamp_ns` is left for the OMS to stamp. Fails for a sync taker keyed by
/// a canonical asset index instead of a token address.
pub fn build_create_order_request(
    order: &UserOrder,
    user: &dyn AccountSigner,
) -> anyhow::Result<CreateOrderRequest> {
    if matches!(
        order.details,
        orderbook_messages::order_type::OrderType::SyncTaker { .. }
    ) && matches!(order.base_asset, AssetIdentifier::Index(_))
    {
        anyhow::bail!(
            "a sync taker trades a token market, keyed by its token address; got canonical asset {}",
            order.base_asset
        );
    }
    let (signature, additional_signers) = sign_payload(user, order.signable_part()?.as_slice())?;
    Ok(CreateOrderRequest {
        order: order.clone(),
        signature,
        post_sign_timestamp: SystemTime::now()
            .duration_since(UNIX_EPOCH)?
            .as_nanos()
            .try_into()?,
        receive_timestamp_ns: None,
        additional_signers,
    })
}

/// Build the `CancelOrderRequest` of `order_id` on `asset_id` exactly as every
/// single-order cancel of this client (the `/stream` sends and waits, the persistent
/// sockets and `DELETE /orders/cancel`) sends it, for a caller driving its own socket:
/// wrap it as `ObRequest::CancelOrderRequest`.
///
/// Nothing is signed: the request names `user`'s public key as `signer` and the current
/// [`shared_messages::PROTOCOL_VERSION`], and the OMS authorizes it by the
/// authenticated session. `post_sign_timestamp` is the current wall-clock time in
/// nanoseconds; there is no nonce, and `receive_timestamp_ns` is left for the OMS.
pub fn build_cancel_order_request(
    order_id: UserOrderId,
    asset_id: AssetIdentifier,
    user: &dyn AccountSigner,
) -> anyhow::Result<CancelOrderRequest> {
    Ok(CancelOrderRequest {
        cancel: CancelOrder {
            signer: user.account(),
            order_id,
            asset_id,
            protocol_version: PROTOCOL_VERSION,
        },
        post_sign_timestamp: SystemTime::now()
            .duration_since(UNIX_EPOCH)?
            .as_nanos()
            .try_into()?,
        receive_timestamp_ns: None,
    })
}

/// Reject an empty `order_ids` batch or one containing a repeated id, before
/// anything is sent: shared by `batch_cancel_orders_rest` and the `/stream` batch
/// cancel.
fn validate_cancel_order_ids(order_ids: &[UserOrderId]) -> anyhow::Result<()> {
    if order_ids.is_empty() {
        anyhow::bail!("batch cancel requires at least one order id");
    }
    let mut seen = std::collections::HashSet::with_capacity(order_ids.len());
    for order_id in order_ids {
        if !seen.insert(order_id) {
            anyhow::bail!("batch cancel: duplicate order id {order_id}");
        }
    }
    Ok(())
}

/// Reject an empty batch, one over [`BATCH_CREATE_MAX_ORDERS`], or one naming
/// the same `(order_id, base_asset)` pair twice, before anything is sent.
fn validate_create_order_batch(orders: &[UserOrder]) -> anyhow::Result<()> {
    if orders.is_empty() {
        anyhow::bail!("create_orders requires at least one order");
    }
    if orders.len() > BATCH_CREATE_MAX_ORDERS {
        anyhow::bail!(
            "create_orders accepts at most {BATCH_CREATE_MAX_ORDERS} orders, got {}",
            orders.len()
        );
    }
    let mut seen = std::collections::HashSet::with_capacity(orders.len());
    for order in orders {
        if !seen.insert((order.order_id.clone(), order.base_asset)) {
            anyhow::bail!(
                "create_orders: duplicate order for (order_id, base_asset) ({}, {})",
                order.order_id.as_ref(),
                order.base_asset
            );
        }
    }
    Ok(())
}

/// Build the signed `BatchCreateRequest` exactly as [`TplusWsClient::create_orders_wait_ack`]
/// sends it: one `CreateOrderRequest` per order, each signed exactly like a single
/// [`TplusWsClient::create_order_wait_ack`].
fn build_batch_create_request(
    orders: &[UserOrder],
    user: &dyn AccountSigner,
) -> anyhow::Result<BatchCreateRequest> {
    let requests = orders
        .iter()
        .map(|order| build_create_order_request(order, user))
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(BatchCreateRequest { orders: requests })
}

/// Build the signed `ReplaceOrderRequest` of `replace` exactly as this client's
/// `/stream` replaces and `replace_order_rest` (`PATCH /orders/replace`) send it, for a
/// caller driving its own socket: wrap it as `ObRequest::ReplaceOrderRequest`.
///
/// `user` signs `replace.signable_part()` as [`build_create_order_request`] signs an
/// order (master signature, or a delegated user's co-signature); `additional_signers`
/// (replacement co-signatures the caller collected over the same payload) are appended
/// after it. The request names `user`'s public key as `signer`. There is no nonce:
/// `post_sign_timestamp` is the current wall-clock time in nanoseconds and
/// `receive_timestamp_ns` is left for the OMS.
pub fn build_replace_order_request(
    replace: ReplaceOrder,
    additional_signers: Vec<AdditionalSigner>,
    user: &dyn AccountSigner,
) -> anyhow::Result<ReplaceOrderRequest> {
    let (signature, mut signers) = sign_payload(user, replace.signable_part()?.as_slice())?;
    signers.extend(additional_signers);
    Ok(ReplaceOrderRequest {
        signer: user.account(),
        request: replace,
        signature,
        additional_signers: signers,
        post_sign_timestamp: SystemTime::now()
            .duration_since(UNIX_EPOCH)?
            .as_nanos()
            .try_into()?,
        receive_timestamp_ns: None,
    })
}

/// Build the `AmendOrderRequest` of `amend` exactly as every amend path of this client
/// (the `/stream` send and wait, `PATCH /orders/amend`) sends it, for a caller driving
/// its own socket: wrap it as `ObRequest::AmendOrderRequest`.
///
/// Nothing is signed: an amend rides on the order's existing authorization. The request
/// names `user`'s public key as `user_id`; `oms_operator_pubkey` is empty and
/// `receive_timestamp_ns` unset, both filled by the OMS. `amend.timestamp_ns` and
/// `amend.expected_authorization_revision` are the caller's; there is no nonce.
pub fn build_amend_order_request(
    amend: AmendOrder,
    target: TradeTarget,
    user: &dyn AccountSigner,
) -> AmendOrderRequest {
    AmendOrderRequest {
        request: amend,
        user_id: user.account(),
        target,
        oms_operator_pubkey: String::new(),
        receive_timestamp_ns: None,
    }
}

/// The cancel-all `/stream` request of `options`.
pub(crate) fn cancel_all_request(options: &CancelAllOrdersOptions) -> BulkCancelRequest {
    let sub_account = options.sub_account.map(AccountIndex::new);
    match options.asset_id {
        Some(asset_id) => BulkCancelRequest::CancelAllOrdersForAssetRequest {
            asset_id,
            max_ts: options.max_ts,
            sub_account,
        },
        None => BulkCancelRequest::CancelAllOrdersRequest {
            max_ts: options.max_ts,
            sub_account,
        },
    }
}

/// A `BatchAmendRequest` as both `/stream` and `PATCH /orders/batch-amend` carry it.
fn build_batch_amend_request(
    amends: Vec<(AmendOrder, TradeTarget)>,
    user: &dyn AccountSigner,
) -> BatchAmendRequest {
    BatchAmendRequest {
        amends: amends
            .into_iter()
            .map(|(amend, target)| build_amend_order_request(amend, target, user))
            .collect(),
    }
}

/// A `BatchReplaceRequest` as both `/stream` and `PATCH /orders/batch-replace` carry
/// it: each replace signed on its own, all stamped with one send time.
fn build_batch_replace_request(
    replaces: Vec<ReplaceOrder>,
    user: &dyn AccountSigner,
) -> anyhow::Result<BatchReplaceRequest> {
    let post_sign_timestamp: u64 = SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_nanos()
        .try_into()?;
    let replaces = replaces
        .into_iter()
        .map(|replace| {
            let (signature, additional_signers) =
                sign_payload(user, replace.signable_part()?.as_slice())?;
            Ok(ReplaceOrderRequest {
                signer: user.account(),
                request: replace,
                signature,
                additional_signers,
                post_sign_timestamp,
                receive_timestamp_ns: None,
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(BatchReplaceRequest { replaces })
}

// The `/stream` requests, each validated and built in one place for every method that
// sends it: on a `StreamSocket` and on a `PersistentSocket`, waiting or not.

pub(crate) fn create_order_stream_request(
    order: &UserOrder,
    user: &dyn AccountSigner,
) -> anyhow::Result<ObRequest> {
    Ok(ObRequest::CreateOrderRequest(build_create_order_request(
        order, user,
    )?))
}

pub(crate) fn amend_order_stream_request(
    amend: AmendOrder,
    target: TradeTarget,
    user: &dyn AccountSigner,
) -> ObRequest {
    ObRequest::AmendOrderRequest(build_amend_order_request(amend, target, user))
}

pub(crate) fn cancel_order_stream_request(
    order_id: UserOrderId,
    asset_id: AssetIdentifier,
    user: &dyn AccountSigner,
) -> anyhow::Result<ObRequest> {
    Ok(ObRequest::CancelOrderRequest(build_cancel_order_request(
        order_id, asset_id, user,
    )?))
}

pub(crate) fn replace_order_stream_request(
    replace: ReplaceOrder,
    additional_signers: Vec<AdditionalSigner>,
    user: &dyn AccountSigner,
) -> anyhow::Result<ObRequest> {
    Ok(ObRequest::ReplaceOrderRequest(build_replace_order_request(
        replace,
        additional_signers,
        user,
    )?))
}

pub(crate) fn clear_position_stream_request(
    inner: ClearPositionRequestInner,
    user: &dyn AccountSigner,
) -> anyhow::Result<AccountControlRequest> {
    Ok(AccountControlRequest::ClearPositionRequest(
        sign_clear_position_request(inner, user)?,
    ))
}

pub(crate) fn intent_stream_request(report: &IntentReport) -> AccountControlRequest {
    AccountControlRequest::IntentRequest(report.clone())
}

pub(crate) fn create_orders_stream_request(
    orders: &[UserOrder],
    user: &dyn AccountSigner,
) -> anyhow::Result<AccountControlRequest> {
    validate_create_order_batch(orders)?;
    Ok(AccountControlRequest::BatchCreateRequest(
        build_batch_create_request(orders, user)?,
    ))
}

pub(crate) fn batch_replace_stream_request(
    replaces: Vec<ReplaceOrder>,
    user: &dyn AccountSigner,
) -> anyhow::Result<AccountControlRequest> {
    validate_batch_order_ids(
        "batch replace",
        replaces.iter().map(|replace| &replace.order_id),
    )?;
    Ok(AccountControlRequest::BatchReplaceRequest(
        build_batch_replace_request(replaces, user)?,
    ))
}

pub(crate) fn batch_amend_stream_request(
    amends: Vec<(AmendOrder, TradeTarget)>,
    user: &dyn AccountSigner,
) -> anyhow::Result<AccountControlRequest> {
    validate_batch_order_ids(
        "batch amend",
        amends.iter().map(|(amend, _)| &amend.order_id),
    )?;
    Ok(AccountControlRequest::BatchAmendRequest(
        build_batch_amend_request(amends, user),
    ))
}

pub(crate) fn batch_cancel_stream_request(
    order_ids: &[UserOrderId],
) -> anyhow::Result<BulkCancelRequest> {
    validate_cancel_order_ids(order_ids)?;
    Ok(BulkCancelRequest::BatchCancelRequest {
        order_ids: order_ids.to_vec(),
    })
}

/// Send `request` once, or per `busy_retry` while it is refused with
/// `SERVER_BUSY`, each attempt under `timeout`, and read the whole response body.
/// A deadline that passes, the client's or the HTTP client's own, ends the call
/// with a [`RequestTimeoutError`] and is never retried.
async fn send_with(
    request: RequestBuilder,
    timeout: Option<Duration>,
    busy_retry: Option<ServerBusyRetry>,
) -> anyhow::Result<reqwest::Response> {
    let (client, request) = request.build_split();
    let mut request = request?;
    if timeout.is_some() {
        *request.timeout_mut() = timeout;
    }
    let method = request.method().clone();
    let path = request.url().path().to_string();
    let timed_out = |error: reqwest::Error| -> anyhow::Error {
        if error.is_timeout() {
            RequestTimeoutError::new(method.clone(), path.clone(), timeout).into()
        } else {
            error.into()
        }
    };
    let max_attempts = busy_retry.map_or(1, |retry| retry.max_attempts);
    let mut attempt = 1;
    loop {
        // A streaming body cannot be cloned, so such a request is sent once.
        let next = (attempt < max_attempts)
            .then(|| request.try_clone())
            .flatten();
        let response = client.execute(request).await.map_err(timed_out)?;
        let status = response.status();
        let headers = response.headers().clone();
        let body = response.bytes().await.map_err(timed_out)?;
        if status == reqwest::StatusCode::SERVICE_UNAVAILABLE
            && let Some((next, retry)) = next.zip(busy_retry)
            && let Some(delay) = busy_retry_delay(&headers, &body, &retry)
        {
            tracing::debug!(?delay, attempt, "server busy; retrying");
            tokio::time::sleep(delay).await;
            request = next;
            attempt += 1;
            continue;
        }
        let mut rebuilt = tokio_tungstenite::tungstenite::http::Response::new(body);
        *rebuilt.status_mut() = status;
        *rebuilt.headers_mut() = headers;
        return Ok(reqwest::Response::from(rebuilt));
    }
}

/// The `CreateOrderResponse` of an `ObResponse`, keyed by its `(order_id, asset_id)`.
fn pick_create_response(response: ObResponse) -> Option<(OrderKey, CreateOrderResponse)> {
    match response {
        ObResponse::CreateOrderResponse {
            response, asset_id, ..
        } => Some(((response.order_id.clone(), asset_id), response)),
        _ => None,
    }
}

/// The `AmendOrderResponse` of an `ObResponse`, keyed by its `(order_id, asset_id)`.
fn pick_amend_response(response: ObResponse) -> Option<(OrderKey, AmendOrderResponse)> {
    match response {
        ObResponse::AmendOrderResponse {
            response, asset_id, ..
        } => Some(((response.order_id.clone(), asset_id), response)),
        _ => None,
    }
}

/// The `ReplaceOrderResponse` of an `ObResponse`, keyed by its `(order_id, asset_id)`.
fn pick_replace_response(response: ObResponse) -> Option<(OrderKey, ReplaceOrderResponse)> {
    match response {
        ObResponse::ReplaceOrderResponse {
            response, asset_id, ..
        } => Some(((response.order_id.clone(), asset_id), response)),
        _ => None,
    }
}

/// The order response's `code` as the batch results carry it: a code this client does
/// not know is kept as [`ApiErrorCode::Unknown`].
fn api_error_code(code: String) -> ApiErrorCode {
    serde_json::from_value(serde_json::Value::String(code.clone()))
        .unwrap_or(ApiErrorCode::Unknown(code))
}

/// Reject an empty batch replace or amend, or one naming an order id twice (the OMS
/// refuses the latter whole), before anything is sent.
fn validate_batch_order_ids<'a>(
    operation: &str,
    order_ids: impl ExactSizeIterator<Item = &'a UserOrderId>,
) -> anyhow::Result<()> {
    if order_ids.len() == 0 {
        anyhow::bail!("{operation} requires at least one order");
    }
    let mut seen = std::collections::HashSet::with_capacity(order_ids.len());
    for order_id in order_ids {
        if !seen.insert(order_id) {
            anyhow::bail!("{operation}: duplicate order id {order_id}");
        }
    }
    Ok(())
}

/// The `CancelOrderResponse` of an `ObResponse`, keyed by its `(order_id, asset_id)`.
fn pick_cancel_response(response: ObResponse) -> Option<(OrderKey, CancelOrderResponse)> {
    match response {
        ObResponse::CancelOrderResponse {
            response, asset_id, ..
        } => Some(((response.order_id.clone(), asset_id), response)),
        _ => None,
    }
}

/// Select the ring crypto backend used by this crate's Rustls dependencies.
///
/// Some consumers also pull in Alloy's AWS-LC-enabled Reqwest stack. When both
/// backends are compiled, Rustls intentionally refuses to guess a process-wide
/// default. Installing ring explicitly keeps WebSocket and local TLS setup
/// usable in those mixed feature graphs. This is idempotent if a provider was
/// already selected by the application.
pub fn install_ring_crypto_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

/// Tokens presented as `<service>-Authorization`, keyed by service.
#[derive(Default)]
struct ServiceTokens(Arc<RwLock<BTreeMap<String, AuthToken>>>);

impl Clone for ServiceTokens {
    fn clone(&self) -> Self {
        Self(Arc::new(RwLock::new(self.snapshot())))
    }
}

impl ServiceTokens {
    fn share(&self) -> Self {
        Self(Arc::clone(&self.0))
    }

    fn snapshot(&self) -> BTreeMap<String, AuthToken> {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn insert(&self, service: &str, token: AuthToken) {
        self.0
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(service.to_string(), token);
    }

    fn remove(&self, service: &str) {
        self.0
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(service);
    }
}

/// T+ client handle (see [`TplusClient`])
#[derive(Clone)]
pub struct TplusWsClient {
    /// URL of the T+ instance to connect to
    pub(crate) base: Url,
    /// HTTP client handle
    pub(crate) client: Client,
    /// WS client handle
    conn: Connector,
    /// Authentication token for use with T+
    auth_token: TokenCell,
    /// Request timeout, `SERVER_BUSY` retries and token renewal.
    policy: HttpPolicy,
    /// Where the MDS routes the api-gateway remaps under `/market-data` go (the
    /// auth handshake and order history), when it is not `base`.
    remapped_base: Option<Url>,
    /// Name this client's own token is scoped to in `<service>-Authorization`.
    auth_service: Option<String>,
    /// Every service's token this client presents, its own included.
    service_tokens: ServiceTokens,
}

impl TplusWsClient {
    pub fn new(base: Url, client: Client, conn: Connector) -> Self {
        Self {
            base,
            client,
            conn,
            auth_token: TokenCell::default(),
            policy: HttpPolicy::default(),
            remapped_base: None,
            auth_service: None,
            service_tokens: ServiceTokens::default(),
        }
    }

    /// Send the routes the api-gateway remaps under `/market-data` to `base`.
    pub(crate) fn set_remapped_base(&mut self, base: Url) {
        self.remapped_base = Some(base);
    }

    pub(crate) fn set_auth_service(&mut self, service: impl Into<String>) {
        let service = service.into();
        if let Some(token) = self.auth_token.get() {
            self.service_tokens.insert(&service, token);
        }
        self.auth_service = Some(service);
    }

    /// Present the same service tokens as `other`, each seeing the other's updates.
    pub(crate) fn share_service_tokens_with(&mut self, other: &TplusWsClient) {
        self.service_tokens = other.service_tokens.share();
    }

    /// Store `token` as this client's own, issued to `owner` (`None`: unknown, and
    /// then never renewed), and present it for this client's service.
    fn record_own_token(&self, token: AuthToken, owner: Option<&dyn AccountSigner>) {
        if let Some(service) = &self.auth_service {
            self.service_tokens.insert(service, token.clone());
        }
        self.auth_token.set(Some(OwnedToken {
            token,
            owner: owner.map(|user| user.account()),
        }));
    }

    /// Time out each REST request after `timeout` (default 10 s); `None` waits as
    /// long as the HTTP client itself does.
    ///
    /// The timeout is one total deadline per attempt, from connecting through reading
    /// the whole response body; there is no separate connect timeout. Each
    /// `SERVER_BUSY` retry (see [`Self::with_server_busy_retry`]) gets a deadline of its
    /// own, so a retried call can take up to the attempts' deadlines plus their waits.
    /// Routes the OMS holds open while it waits on another service (withdrawal status,
    /// queued transfers, `sync_book/create`, `market/create`) get a longer deadline.
    /// WebSocket handshakes are not timed.
    pub fn with_request_timeout(mut self, timeout: Option<Duration>) -> Self {
        self.policy.request_timeout = timeout;
        self
    }

    /// Retry REST requests refused with `503 SERVER_BUSY` per `retry` (default:
    /// [`ServerBusyRetry::default`]); `None` returns the refusal at once.
    pub fn with_server_busy_retry(mut self, retry: Option<ServerBusyRetry>) -> Self {
        self.policy.server_busy_retry = retry;
        self
    }

    /// Renew the session token before an authenticated call when it expires within
    /// `margin` (default 60 s), by the same handshake as [`TplusClient::authenticate`];
    /// `None` never renews ahead of expiry.
    ///
    /// Only a token this client obtained by [`TplusClient::authenticate`] is renewed,
    /// and only for a call made for the user it was issued to: a call for another
    /// user, or a token set with [`Self::set_auth_token`], presents the stored token
    /// unchanged. The renewal is one nonce request and one `/auth` request, each sent
    /// once, with no `SERVER_BUSY` retry, under a joint [`crate::RENEWAL_TIMEOUT`]
    /// deadline. While one call renews, the others present the current token if it
    /// has not expired yet, and wait for the renewal only if it has.
    pub fn with_token_refresh_margin(mut self, margin: Option<Duration>) -> Self {
        self.policy.token_refresh_margin = margin;
        self
    }

    /// Turn off the request timeout, the `SERVER_BUSY` retries and the proactive
    /// token renewal at once: the same as `with_request_timeout(None)`,
    /// `with_server_busy_retry(None)` and `with_token_refresh_margin(None)`. For
    /// benchmarks and load tools, which measure the server as it answers and manage
    /// their tokens themselves.
    pub fn without_transport_defaults(mut self) -> Self {
        self.policy = HttpPolicy::NONE;
        self
    }

    /// Send `request` under this client's policy: its timeout, and its retries of
    /// `SERVER_BUSY` (see [`ServerBusyRetry`]).
    ///
    /// The response body is read before returning, under the same deadline, so a
    /// deadline that passes at any point fails here with a [`RequestTimeoutError`].
    pub(crate) async fn send(&self, request: RequestBuilder) -> anyhow::Result<reqwest::Response> {
        self.send_within(request, Duration::ZERO).await
    }

    /// [`Self::send`] for a route the server may hold open for up to `floor`: the
    /// request timeout, when there is one, is at least `floor`.
    pub(crate) async fn send_within(
        &self,
        request: RequestBuilder,
        floor: Duration,
    ) -> anyhow::Result<reqwest::Response> {
        let timeout = self
            .policy
            .request_timeout
            .map(|timeout| timeout.max(floor));
        send_with(request, timeout, self.policy.server_busy_retry).await
    }

    /// Nonce, signature and token: the handshake of [`TplusClient::authenticate`],
    /// under this client's request timeout and `SERVER_BUSY` retries.
    async fn request_token(&self, user: &dyn AccountSigner) -> anyhow::Result<AuthToken> {
        self.request_token_with(
            user,
            self.policy.request_timeout,
            self.policy.server_busy_retry,
        )
        .await
    }

    /// The proactive renewal: [`Self::request_token`] with each request sent once,
    /// and [`RENEWAL_TIMEOUT`] for the whole handshake.
    async fn renew_token(&self, user: &dyn AccountSigner) -> anyhow::Result<AuthToken> {
        tokio::time::timeout(RENEWAL_TIMEOUT, self.request_token_with(user, None, None))
            .await
            .map_err(|_| anyhow!("renewal handshake timed out after {RENEWAL_TIMEOUT:?}"))?
    }

    async fn request_token_with(
        &self,
        user: &dyn AccountSigner,
        timeout: Option<Duration>,
        busy_retry: Option<ServerBusyRetry>,
    ) -> anyhow::Result<AuthToken> {
        let nonce: Nonce = self.login_nonce(user, timeout, busy_retry).await?;
        ensure_opaque_nonce(&nonce.value)?;
        let (signature, additional_signers) = sign_payload(user, nonce.value.as_bytes())?;
        let auth_request = AuthRequest {
            user_id: user.account(),
            nonce: nonce.value,
            signature,
            additional_signers,
        };
        self.login_token("auth", &auth_request, timeout, busy_retry)
            .await
    }

    /// `GET /nonce/{user_id}` for a login, sent without the session token.
    async fn login_nonce<T: serde::de::DeserializeOwned>(
        &self,
        user: &dyn AccountSigner,
        timeout: Option<Duration>,
        busy_retry: Option<ServerBusyRetry>,
    ) -> anyhow::Result<T> {
        let nonce_url = self.remapped_url(&format!("nonce/{}", get_user_id(&user.account())))?;
        let nonce_response = send_with(self.client.get(nonce_url), timeout, busy_retry).await?;
        let nonce_status = nonce_response.status();
        let nonce_text = nonce_response.text().await?;
        if !nonce_status.is_success() {
            anyhow::bail!(
                "nonce request failed: {}",
                describe_api_error(nonce_status, &nonce_text)
            );
        }
        Ok(serde_json::from_str(&nonce_text)?)
    }

    /// POST a signed login to `path`, without the session token, for the token it mints.
    async fn login_token<T: Serialize + ?Sized>(
        &self,
        path: &str,
        body: &T,
        timeout: Option<Duration>,
        busy_retry: Option<ServerBusyRetry>,
    ) -> anyhow::Result<AuthToken> {
        let auth_response = send_with(
            self.client.post(self.remapped_url(path)?).json(body),
            timeout,
            busy_retry,
        )
        .await?;

        let auth_status = auth_response.status();
        let auth_text = auth_response.text().await?;
        if !auth_status.is_success() {
            anyhow::bail!(
                "authentication failed: {}",
                describe_api_error(auth_status, &auth_text)
            );
        }

        Ok(serde_json::from_str(&auth_text)?)
    }

    /// Log in through `POST /auth/with-signer`: sign an add-signer request for `terms`
    /// over a fresh nonce, and exchange it for a session token, kept and renewed as
    /// [`TplusClient::authenticate`] keeps its own.
    ///
    /// The login registers no signer: the server checks the request's signatures
    /// against the account's stored multisig config, as `POST /auth` does. The
    /// returned request still carries a live `ce_nonce`, so one signature can log in
    /// and then register the signer, through
    /// [`Self::add_signed_multisig_signer`]. On the market-data service, whose nonce
    /// carries no `ce_nonce`, send the OMS login's request instead.
    pub async fn authenticate_with_signer(
        &mut self,
        user: &dyn AccountSigner,
        terms: AddSignerTerms,
    ) -> anyhow::Result<SignerLogin> {
        let timeout = self.policy.request_timeout;
        let busy_retry = self.policy.server_busy_retry;
        let nonce: NonceResponse = self.login_nonce(user, timeout, busy_retry).await?;
        let request = sign_add_signer_terms(nonce, terms, user)?;
        let token = self
            .login_token("auth/with-signer", &request, timeout, busy_retry)
            .await?;
        self.record_own_token(token.clone(), Some(user));
        Ok(SignerLogin { token, request })
    }

    /// Whether `stored` should be renewed now for a call made for `user`.
    fn should_renew(&self, stored: &OwnedToken, user: &dyn AccountSigner) -> bool {
        stored.owner == Some(user.account())
            && self.policy.needs_refresh(&stored.token)
            && !self.auth_token.renewal_backing_off()
    }

    /// The session token to present for `user`, renewed first when it is within the
    /// refresh margin of expiry and was issued to `user` (see
    /// [`Self::with_token_refresh_margin`]).
    ///
    /// A failed renewal never fails the call: the current token is presented, expired
    /// or not, and the server's answer decides (an expired token draws a `401` that
    /// [`crate::TplusApiClient::with_oms_auth_retry`] can act on). After a failure the
    /// client waits [`crate::RENEWAL_RETRY_DELAY`] before trying to renew again.
    pub(crate) async fn fresh_token(&self, user: &dyn AccountSigner) -> anyhow::Result<String> {
        let stored = self
            .auth_token
            .get_owned()
            .ok_or_else(|| anyhow!("Must authenticate"))?;
        if !self.should_renew(&stored, user) {
            return Ok(stored.token.token);
        }
        let _renewing = match self.auth_token.refresh.try_lock() {
            Ok(guard) => guard,
            // Another call is renewing: a token that is still valid goes out now
            // rather than waiting on that handshake; an expired one waits for it.
            Err(_) if now_ns() < stored.token.expiry_ns => return Ok(stored.token.token),
            Err(_) => self.auth_token.refresh.lock().await,
        };
        let stored = self
            .auth_token
            .get_owned()
            .ok_or_else(|| anyhow!("Must authenticate"))?;
        if !self.should_renew(&stored, user) {
            return Ok(stored.token.token);
        }
        match self.renew_token(user).await {
            Ok(renewed) => {
                // Also clears the renewal backoff.
                self.record_own_token(renewed.clone(), Some(user));
                Ok(renewed.token)
            }
            Err(error) => {
                if self.auth_token.renewal_failed() {
                    let expired = now_ns() >= stored.token.expiry_ns;
                    tracing::warn!(
                        expired,
                        "session token renewal failed, presenting the current token: {error:#}"
                    );
                }
                Ok(stored.token.token)
            }
        }
    }

    /// `path` of a route the api-gateway remaps under `/market-data` for the MDS:
    /// under that prefix on a gateway's MDS handle, under `base` otherwise.
    pub(crate) fn remapped_url(&self, path: &str) -> anyhow::Result<Url> {
        Ok(self
            .remapped_base
            .as_ref()
            .unwrap_or(&self.base)
            .join(path)?)
    }

    fn service_token_headers(&self) -> Vec<(String, String)> {
        self.service_tokens
            .snapshot()
            .into_iter()
            .map(|(service, token)| {
                (
                    format!("{service}-Authorization"),
                    format!("Bearer {}", token.token),
                )
            })
            .collect()
    }

    fn insert_service_tokens(&self, headers: &mut HeaderMap) {
        for (name, value) in self.service_token_headers() {
            if let (Ok(name), Ok(value)) =
                (name.parse::<HeaderName>(), HeaderValue::from_str(&value))
            {
                headers.insert(name, value);
            }
        }
    }

    fn with_service_tokens(&self, request: RequestBuilder) -> RequestBuilder {
        self.service_token_headers()
            .into_iter()
            .fold(request, |request, (name, value)| {
                request.header(name, value)
            })
    }

    /// Reuse a token from an earlier `authenticate` (avoids nonce races when
    /// spawning parallel clients).
    ///
    /// The client does not know which user such a token was issued to, so it never
    /// renews it ahead of expiry (see [`Self::with_token_refresh_margin`]): call
    /// [`TplusClient::authenticate`] again once it expires.
    pub fn set_auth_token(&mut self, token: AuthToken) {
        self.record_own_token(token, None);
    }

    /// A client for one service at `base` (the OMS or a standalone MDS), verifying
    /// servers against the bundled web PKI roots over HTTP and WebSocket alike. It
    /// presents only its own token; behind an api-gateway, use
    /// [`crate::TplusApiClient::new`].
    ///
    /// `base` to a remote host must be `https`: this client sends the bearer token and the
    /// signed auth handshake, which a plaintext scheme would expose. A loopback host
    /// (`localhost`, `127.0.0.0/8`, `::1`) may be plain `http`, for a local instance or a
    /// test; for a self-signed local server over TLS use [`Self::local`].
    pub fn verified_tls(base: Url) -> anyhow::Result<Self> {
        if base.scheme() != "https" && !host_is_loopback(&base) {
            anyhow::bail!(
                "verified_tls needs an https base URL for a remote host, got {:?} to {}; \
                 a plaintext scheme would send the auth token in the clear",
                base.scheme(),
                base.host_str().unwrap_or("?"),
            );
        }
        let config = verified_tls_config();
        let http = Client::builder()
            // Reqwest keeps the scoped service-token headers across a redirect.
            .redirect(reqwest::redirect::Policy::none())
            .use_preconfigured_tls(config.clone())
            .build()?;
        Ok(Self::new(base, http, Connector::Rustls(Arc::new(config))))
    }

    /// Configure a client suitable for connections to local instances of T+
    pub fn local(base: Url) -> Self {
        let config = local_tls_config();

        // Same TLS settings as WebSocket; reqwest's own rustls builder can still disagree with Warp.
        // Also disable system proxy so HTTPS_PROXY cannot steal localhost traffic.
        let http = Client::builder()
            .no_proxy()
            .use_preconfigured_tls(config.clone())
            .build()
            .expect("reqwest client");

        Self::new(base, http, Connector::Rustls(Arc::new(config)))
    }

    /// Plain HTTP client for the `market-data-service`.
    ///
    /// MDS mints its own token: per-user reads (`get_user_trades`) need
    /// `authenticate` against this client, not the OMS one.
    pub fn plain_http(base: Url) -> Self {
        let http = Client::builder()
            .no_proxy()
            .build()
            .expect("reqwest client");
        Self::new(base, http, Connector::Plain)
    }

    /// Opens an unauthenticated stream at `path`, relative to the base URL.
    pub(crate) async fn connect_public_stream(
        &self,
        path: &str,
    ) -> anyhow::Result<<Self as TplusClient>::Stream> {
        let ws_url = Self::ws_url(self.base.clone()).join(path)?;
        let (ws_stream, _) = tokio_tungstenite::connect_async_tls_with_config(
            ws_url.to_string(),
            None,
            false,
            Some(self.conn.clone()),
        )
        .await?;
        Ok(ws_stream)
    }

    fn ws_url(mut url: Url) -> Url {
        let ws_scheme = match url.scheme() {
            "ws" | "wss" => return url,
            "http" => "ws",
            "https" => "wss",
            _ => unimplemented!(),
        };
        url.set_scheme(ws_scheme)
            .expect("HTTP URL must accept the corresponding WebSocket scheme");
        url
    }

    /// Attach the `Authorization: Bearer` and `User-Id` headers required by
    /// permissioned REST endpoints. Errors if the client has not authenticated.
    pub(crate) async fn with_auth(
        &self,
        rb: RequestBuilder,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<RequestBuilder> {
        let token = self.fresh_token(user).await?;
        Ok(self.with_service_tokens(
            rb.header("Authorization", format!("Bearer {token}"))
                .header("User-Id", hex::encode(user.account().0)),
        ))
    }

    /// Fetch all available user-history rows by walking 1,000-row pages.
    /// Reuses the single-page read for authentication, limits, and parsing.
    pub async fn get_user_trades_all(
        &self,
        user_id: &str,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Vec<HistoricalUserTrade>> {
        let mut all = Vec::new();
        let mut page = 0usize;
        loop {
            let batch = self
                .get_user_trades(
                    user_id,
                    Some(1000),
                    UserTradesQuery::default(),
                    Some(page),
                    user,
                )
                .await?;
            let batch_len = batch.len();
            all.extend(batch);
            if batch_len < 1000 {
                break;
            }
            page += 1;
        }
        Ok(all)
    }

    /// One page of MDS user-history trades at `path` (see [`TplusClient::get_user_trades`]).
    async fn get_user_trades_page(
        &self,
        path: &str,
        limit: Option<usize>,
        filters: UserTradesQuery,
        page: Option<usize>,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Vec<HistoricalUserTrade>> {
        let mut request_url = self.base.join(path)?;
        if let Some(limit) = limit {
            anyhow::ensure!(limit > 0, "limit must be a positive integer");
            if limit > 1000 {
                tracing::warn!(
                    limit,
                    "limit exceeds 1,000; returning at most 1,000 user-history rows. \
                     Paginate with limit=1000, the same filters, and the next page index to retrieve more."
                );
            }
            request_url
                .query_pairs_mut()
                .append_pair("limit", &limit.min(1000).to_string());
        }
        request_url
            .query_pairs_mut()
            .append_pair("page", &page.unwrap_or(0).to_string());

        let response = self
            .send(
                self.with_auth(self.client.get(request_url.clone()).query(&filters), user)
                    .await?,
            )
            .await?;

        let status = response.status();
        if !status.is_success() {
            let text = response.text().await?;
            return Err(RestError::from_response(status, &text).into());
        }

        let response_text: String = response.text().await?;

        // MDS may return either a bare list (legacy envelope) or a
        // paginated wrapper `{ "trades": [...] }`. Tolerate both.
        parse_list_or_wrapped(&response_text, "trades")
    }

    /// [`TplusClient::get_user_trades`] for one market
    /// (`GET /trades/user/{user_id}/{asset_id}` on the market-data service).
    pub async fn get_user_trades_for_asset(
        &self,
        user_id: &str,
        asset_id: AssetIdentifier,
        limit: Option<usize>,
        filters: UserTradesQuery,
        page: Option<usize>,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Vec<HistoricalUserTrade>> {
        self.get_user_trades_page(
            &format!("trades/user/{user_id}/{asset_id}"),
            limit,
            filters,
            page,
            user,
        )
        .await
    }

    /// Open an authenticated WS connection to `path` (relative to the WS base
    /// URL), sending the same `Authorization`/`User-Id` headers as the other
    /// permissioned subscribe channels.
    async fn connect_authed_ws(
        &self,
        path: &str,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<
        tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
    > {
        self.connect_authed_ws_with_protocol(path, user, None).await
    }

    /// Re-run the authentication handshake for `user`, replacing this client's token.
    pub(crate) async fn reauthenticate(&self, user: &dyn AccountSigner) -> anyhow::Result<()> {
        let token = self.request_token(user).await?;
        self.record_own_token(token, Some(user));
        Ok(())
    }

    /// [`Self::connect_authed_ws`], offering `protocol` (e.g. `tplus.ws.v1`) as the
    /// WebSocket subprotocol.
    pub(crate) async fn connect_authed_ws_with_protocol(
        &self,
        path: &str,
        user: &dyn AccountSigner,
        protocol: Option<&str>,
    ) -> anyhow::Result<
        tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
    > {
        let ws_url = Self::ws_url(self.base.clone()).join(path)?;
        let mut request = ws_url.to_string().into_client_request()?;
        if let Some(protocol) = protocol {
            request
                .headers_mut()
                .insert("Sec-WebSocket-Protocol", HeaderValue::from_str(protocol)?);
        }
        let tok = self.fresh_token(user).await?;
        request.headers_mut().insert(
            "Authorization",
            HeaderValue::from_str(&format!("Bearer {}", tok)).unwrap(),
        );
        request.headers_mut().insert(
            "User-Id",
            HeaderValue::from_str(&format!("{}", user.account())).unwrap(),
        );
        self.insert_service_tokens(request.headers_mut());

        let (ws_stream, _) = tokio_tungstenite::connect_async_tls_with_config(
            request,
            None,
            false,
            Some(self.conn.clone()),
        )
        .await?;
        Ok(ws_stream)
    }

    /// Open the OMS `/stream` socket as a [`StreamSocket`]: the one-shot counterpart of
    /// [`Self::connect_persistent_stream`].
    ///
    /// It takes every order request, through a `*_wait_ack` method of this client
    /// ([`Self::create_order_wait_ack`], [`Self::cancel_order_wait_ack`], ...) or its
    /// `*_send` counterpart ([`Self::create_order_send`], ...), which sends without
    /// waiting and returns the request's `request_id`. Event channels
    /// ([`crate::StreamChannel`]) are added with [`StreamSocket::subscribe`]. Every frame
    /// a wait does not settle on, the welcome and channel events included, is read with
    /// [`StreamSocket::next_message`] (decoded) or [`StreamSocket::next_frame`] (raw). A
    /// socket starts with no subscription.
    pub async fn connect_stream(&self, user: &dyn AccountSigner) -> anyhow::Result<StreamSocket> {
        Ok(StreamSocket::new(self.subscribe_stream(user).await?))
    }

    /// Create `order`, waiting for its OMS `CreateOrderResponse` (not merely the WS send).
    ///
    /// Only replies carrying the request's `request_id` settle the wait: its `submitted`
    /// ack and its `CreateOrderResponse` event, in either order, within one `ack_timeout`.
    /// A `Received` response is `Ok(())`. A `Rejected` one (the OMS's own refusal, such as
    /// a failed margin check, or the orderbook's) fails it with `Order rejected:
    /// <reason>`. The error envelope the OMS sends in place of the ack (an unauthorized
    /// signer, `ORDER_ID_TOO_LONG`, `RATE_LIMITED`/`SERVER_BUSY` load shedding, a
    /// request not sent to the orderbook) fails it at once with a
    /// [`crate::WsRequestError`]. The stream closing first and the timeout are errors
    /// too. Every other frame, including other requests' replies, stays readable through
    /// [`StreamSocket::next_message`].
    pub async fn create_order_wait_ack(
        &self,
        order: &UserOrder,
        user: &dyn AccountSigner,
        stream: &mut StreamSocket,
        ack_timeout: Duration,
    ) -> anyhow::Result<()> {
        let request = create_order_stream_request(order, user)?;
        let mut responses = OrderResponses::new(
            [(order.order_id.clone(), order.base_asset)],
            pick_create_response,
        );
        stream
            .request_ack_and_events(&request, ack_timeout, "create", &mut responses)
            .await?;
        let [response] = <[CreateOrderResponse; 1]>::try_from(responses.into_results())
            .map_err(|_| anyhow!("one create response per order"))?;
        match response.status {
            CreateOrderStatus::Received => Ok(()),
            _ => Err(anyhow!("Order rejected: {:?}", response.reason)),
        }
    }

    /// Send the create of [`Self::create_order_wait_ack`] **without** waiting, returning
    /// its `request_id`. Its ack, `CreateOrderResponse` or error envelope carry that id
    /// and are read like any other frame ([`StreamSocket::next_message`]); a `*_wait_ack`
    /// call made meanwhile keeps them. A caller that does not want them drops them with
    /// [`StreamSocket::take_kept_frames`].
    pub async fn create_order_send(
        &self,
        order: &UserOrder,
        user: &dyn AccountSigner,
        stream: &mut StreamSocket,
    ) -> anyhow::Result<String> {
        stream
            .send_request(&create_order_stream_request(order, user)?)
            .await
    }

    /// Amend an open order, waiting for its OMS `AmendOrderResponse` (not merely the WS
    /// send). It settles like [`Self::create_order_wait_ack`]: on its own ack and
    /// `AmendOrderResponse`, or its own error envelope (a [`crate::WsRequestError`], e.g.
    /// `UNAUTHORIZED` for an amend of another user's order, or load shedding).
    /// `Received` is `Ok(())`; `Rejected` (the OMS's validation, or the orderbook's
    /// reduce-only and revision checks), a timeout, or the stream closing first is an
    /// error. The request is built by [`build_amend_order_request`]. Every other frame
    /// stays readable through [`StreamSocket::next_message`].
    pub async fn amend_order_wait_ack(
        &self,
        amend: AmendOrder,
        target: TradeTarget,
        user: &dyn AccountSigner,
        stream: &mut StreamSocket,
        ack_timeout: Duration,
    ) -> anyhow::Result<()> {
        let mut responses = OrderResponses::new(
            [(amend.order_id.clone(), amend.base_asset)],
            pick_amend_response,
        );
        let request = amend_order_stream_request(amend, target, user);
        stream
            .request_ack_and_events(&request, ack_timeout, "amend", &mut responses)
            .await?;
        let [response] = <[AmendOrderResponse; 1]>::try_from(responses.into_results())
            .map_err(|_| anyhow!("one amend response per order"))?;
        match response.status {
            AmendOrderStatus::Received => Ok(()),
            AmendOrderStatus::Rejected => Err(anyhow!("Amend rejected: {:?}", response.reason)),
        }
    }

    /// Send the amend of [`Self::amend_order_wait_ack`] **without** waiting, returning its
    /// `request_id`, as [`Self::create_order_send`] does. Its `AmendOrderResponse` carries
    /// that id.
    pub async fn amend_order_send(
        &self,
        amend: AmendOrder,
        target: TradeTarget,
        user: &dyn AccountSigner,
        stream: &mut StreamSocket,
    ) -> anyhow::Result<String> {
        stream
            .send_request(&amend_order_stream_request(amend, target, user))
            .await
    }

    /// Cancel one order, waiting for its OMS `CancelOrderResponse` (not merely the WS
    /// send). It settles like [`Self::amend_order_wait_ack`]: on its own ack and
    /// `CancelOrderResponse`, or its own error envelope (a [`crate::WsRequestError`],
    /// e.g. `UNAUTHORIZED` or load shedding). `Received` is `Ok(())`; `Rejected` (for
    /// example an order the orderbook does not find open), a timeout, or the stream
    /// closing first is an error. Every other frame stays readable through
    /// [`StreamSocket::next_message`].
    pub async fn cancel_order_wait_ack(
        &self,
        order_id: UserOrderId,
        asset_id: AssetIdentifier,
        user: &dyn AccountSigner,
        stream: &mut StreamSocket,
        ack_timeout: Duration,
    ) -> anyhow::Result<()> {
        let mut responses =
            OrderResponses::new([(order_id.clone(), asset_id)], pick_cancel_response);
        let request = cancel_order_stream_request(order_id, asset_id, user)?;
        stream
            .request_ack_and_events(&request, ack_timeout, "cancel", &mut responses)
            .await?;
        let [response] = <[CancelOrderResponse; 1]>::try_from(responses.into_results())
            .map_err(|_| anyhow!("one cancel response per order"))?;
        match response.status {
            CancelOrderStatus::Received => Ok(()),
            CancelOrderStatus::Rejected => Err(anyhow!("Cancel rejected: {:?}", response.reason)),
        }
    }

    /// Send the cancel of [`Self::cancel_order_wait_ack`] **without** waiting, returning
    /// its `request_id`, as [`Self::create_order_send`] does. Its `CancelOrderResponse`
    /// carries that id.
    pub async fn cancel_order_send(
        &self,
        order_id: UserOrderId,
        asset_id: AssetIdentifier,
        user: &dyn AccountSigner,
        stream: &mut StreamSocket,
    ) -> anyhow::Result<String> {
        stream
            .send_request(&cancel_order_stream_request(order_id, asset_id, user)?)
            .await
    }

    /// Replace an open order, waiting for its OMS `ReplaceOrderResponse` (not merely the
    /// WS send). The request is built by [`build_replace_order_request`]; pass no
    /// `additional_signers` for an order the authenticated user alone signs. It settles
    /// like [`Self::amend_order_wait_ack`]: on its own ack and `ReplaceOrderResponse`, or
    /// its own error envelope (a [`crate::WsRequestError`], e.g. `UNAUTHORIZED` for a
    /// signer that is not the authenticated user, or load shedding). `Received` is
    /// `Ok(())`; `Rejected` (the OMS's preflight, such as a failed margin check, or the
    /// orderbook's), a timeout, or the stream closing first is an error. Every other
    /// frame stays readable through [`StreamSocket::next_message`].
    pub async fn replace_order_wait_ack(
        &self,
        replace: ReplaceOrder,
        additional_signers: Vec<AdditionalSigner>,
        user: &dyn AccountSigner,
        stream: &mut StreamSocket,
        ack_timeout: Duration,
    ) -> anyhow::Result<()> {
        let mut responses = OrderResponses::new(
            [(replace.order_id.clone(), replace.base_asset)],
            pick_replace_response,
        );
        let request = replace_order_stream_request(replace, additional_signers, user)?;
        stream
            .request_ack_and_events(&request, ack_timeout, "replace", &mut responses)
            .await?;
        let [response] = <[ReplaceOrderResponse; 1]>::try_from(responses.into_results())
            .map_err(|_| anyhow!("one replace response per order"))?;
        match response.status {
            ReplaceOrderStatus::Received => Ok(()),
            ReplaceOrderStatus::Rejected => Err(anyhow!("Replace rejected: {:?}", response.reason)),
        }
    }

    /// Send the replace of [`Self::replace_order_wait_ack`] **without** waiting, returning
    /// its `request_id`, as [`Self::create_order_send`] does. Its `ReplaceOrderResponse`
    /// carries that id.
    pub async fn replace_order_send(
        &self,
        replace: ReplaceOrder,
        additional_signers: Vec<AdditionalSigner>,
        user: &dyn AccountSigner,
        stream: &mut StreamSocket,
    ) -> anyhow::Result<String> {
        stream
            .send_request(&replace_order_stream_request(
                replace,
                additional_signers,
                user,
            )?)
            .await
    }

    /// Create a batch of orders, waiting for its submission ack AND every per-order
    /// `CreateOrderResponse`, all carrying its `request_id`, within one overall
    /// `ack_timeout` spanning both. Frames may arrive in any order. Returns exactly one
    /// [`BatchCreateOrderResult`] per submitted order, in submission order: a per-order
    /// `Rejected` outcome is a *successful* entry carrying its reason, not an error.
    /// Whole-batch failures are errors: local validation (nothing sent), the batch's error
    /// envelope in place of the ack (a [`crate::WsRequestError`]: `BATCH_TOO_LARGE`,
    /// `RATE_LIMITED`, `SERVER_BUSY`, ...), the stream closing early, and the timeout,
    /// which names the still-outstanding order ids. Every other frame, including a
    /// repeated response and other requests' replies, stays readable through
    /// [`StreamSocket::next_message`].
    pub async fn create_orders_wait_ack(
        &self,
        orders: &[UserOrder],
        user: &dyn AccountSigner,
        stream: &mut StreamSocket,
        ack_timeout: Duration,
    ) -> anyhow::Result<Vec<BatchCreateOrderResult>> {
        let request = create_orders_stream_request(orders, user)?;
        let mut responses = OrderResponses::new(
            orders
                .iter()
                .map(|order| (order.order_id.clone(), order.base_asset)),
            pick_create_response,
        );
        stream
            .request_ack_and_events(&request, ack_timeout, "batch create", &mut responses)
            .await?;
        Ok(responses
            .into_results()
            .into_iter()
            .map(|response| BatchCreateOrderResult {
                order_id: response.order_id,
                status: response.status,
                reason: response.reason,
                tplus_order_id: response.tplus_order_id,
                code: response.code,
                retryable: response.retryable,
            })
            .collect())
    }

    /// Send the batch create of [`Self::create_orders_wait_ack`] **without** waiting,
    /// returning its `request_id`, as [`Self::create_order_send`] does. It fails on the
    /// same local validation, with nothing sent. Its ack and one `CreateOrderResponse` per
    /// order carry that id.
    pub async fn create_orders_send(
        &self,
        orders: &[UserOrder],
        user: &dyn AccountSigner,
        stream: &mut StreamSocket,
    ) -> anyhow::Result<String> {
        stream
            .send_request(&create_orders_stream_request(orders, user)?)
            .await
    }

    /// Replace a batch of open orders, waiting for its submission ack AND every per-item
    /// `ReplaceOrderResponse`, all carrying its `request_id`, within one overall
    /// `ack_timeout`. Each replace is signed on its own, as
    /// [`Self::batch_replace_orders_rest`] signs it. Returns one
    /// [`BatchReplaceOrderResult`] per replace, in submission order, as
    /// [`Self::batch_replace_orders_rest`] does: a per-item `Rejected` outcome (an
    /// unauthorized signer, a failed preflight, the orderbook's refusal) is a
    /// *successful* entry carrying its reason, code and retryability, not an error.
    /// Whole-batch failures are errors, as for [`Self::create_orders_wait_ack`]: local
    /// validation (an empty batch, or one naming an order id twice; nothing sent), the
    /// batch's error envelope in place of the ack (a [`crate::WsRequestError`]:
    /// `BATCH_TOO_LARGE` over 50 replaces, `RATE_LIMITED`, `SERVER_BUSY`, ...), the stream
    /// closing early, and the timeout, which names the outstanding order ids. Every other
    /// frame stays readable through [`StreamSocket::next_message`].
    pub async fn batch_replace_orders_wait_ack(
        &self,
        replaces: Vec<ReplaceOrder>,
        user: &dyn AccountSigner,
        stream: &mut StreamSocket,
        ack_timeout: Duration,
    ) -> anyhow::Result<Vec<BatchReplaceOrderResult>> {
        let keys: Vec<OrderKey> = replaces
            .iter()
            .map(|replace| (replace.order_id.clone(), replace.base_asset))
            .collect();
        let request = batch_replace_stream_request(replaces, user)?;
        let mut responses = OrderResponses::new(keys, pick_replace_response);
        stream
            .request_ack_and_events(&request, ack_timeout, "batch replace", &mut responses)
            .await?;
        Ok(responses
            .into_results()
            .into_iter()
            .map(|response| BatchReplaceOrderResult {
                order_id: response.order_id,
                status: response.status,
                reason: response.reason,
                code: response.code.map(api_error_code),
                retryable: response.retryable,
            })
            .collect())
    }

    /// Send the batch replace of [`Self::batch_replace_orders_wait_ack`] **without**
    /// waiting, returning its `request_id`, as [`Self::create_order_send`] does. It fails
    /// on the same local validation, with nothing sent. Its ack and one
    /// `ReplaceOrderResponse` per replace carry that id.
    pub async fn batch_replace_orders_send(
        &self,
        replaces: Vec<ReplaceOrder>,
        user: &dyn AccountSigner,
        stream: &mut StreamSocket,
    ) -> anyhow::Result<String> {
        stream
            .send_request(&batch_replace_stream_request(replaces, user)?)
            .await
    }

    /// Amend a batch of open orders, waiting for its submission ack AND every per-item
    /// `AmendOrderResponse`, all carrying its `request_id`, within one overall
    /// `ack_timeout`. Each item is built like a lone amend (no user signature). Returns
    /// one [`BatchAmendOrderResult`] per amend, in submission order, as
    /// [`Self::batch_amend_orders_rest`] does: a per-item `Rejected` outcome is a
    /// *successful* entry carrying its reason, code and retryability. Whole-batch failures
    /// are errors, as for [`Self::batch_replace_orders_wait_ack`] (`BATCH_TOO_LARGE` over
    /// 50 amends).
    pub async fn batch_amend_orders_wait_ack(
        &self,
        amends: Vec<(AmendOrder, TradeTarget)>,
        user: &dyn AccountSigner,
        stream: &mut StreamSocket,
        ack_timeout: Duration,
    ) -> anyhow::Result<Vec<BatchAmendOrderResult>> {
        let keys: Vec<OrderKey> = amends
            .iter()
            .map(|(amend, _)| (amend.order_id.clone(), amend.base_asset))
            .collect();
        let request = batch_amend_stream_request(amends, user)?;
        let mut responses = OrderResponses::new(keys, pick_amend_response);
        stream
            .request_ack_and_events(&request, ack_timeout, "batch amend", &mut responses)
            .await?;
        Ok(responses
            .into_results()
            .into_iter()
            .map(|response| BatchAmendOrderResult {
                order_id: response.order_id,
                status: response.status,
                reason: response.reason,
                code: response.code.map(api_error_code),
                retryable: response.retryable,
            })
            .collect())
    }

    /// Send the batch amend of [`Self::batch_amend_orders_wait_ack`] **without** waiting,
    /// returning its `request_id`, as [`Self::create_order_send`] does. It fails on the
    /// same local validation, with nothing sent. Its ack and one `AmendOrderResponse` per
    /// amend carry that id.
    pub async fn batch_amend_orders_send(
        &self,
        amends: Vec<(AmendOrder, TradeTarget)>,
        user: &dyn AccountSigner,
        stream: &mut StreamSocket,
    ) -> anyhow::Result<String> {
        stream
            .send_request(&batch_amend_stream_request(amends, user)?)
            .await
    }

    /// Send a `BatchCancelRequest` for `order_ids` on `stream` and wait for the OMS
    /// request-level `submitted` ack carrying its `request_id` (not merely the WS
    /// send), returning that `request_id`.
    ///
    /// Only this request's own reply settles the wait, so acks and errors of other
    /// requests on the same stream are never taken for this one's; they, and every
    /// other frame read meanwhile, stay readable through
    /// [`StreamSocket::next_message`]. Fails on local validation (empty or
    /// repeated-id batch, nothing sent), on this request's error reply (a
    /// [`crate::WsRequestError`]: a refusal, or `RATE_LIMITED`/`SERVER_BUSY` load
    /// shedding), when the stream closes first, and after `ack_timeout`.
    ///
    /// The ack only means the batch was submitted; it carries no count. Ids the OMS
    /// does not find among the caller's open orders are dropped silently with no
    /// response frame, and outcomes for the dispatched ids arrive later as
    /// `CancelOrderResponse` events carrying the returned `request_id` on this same
    /// connection; this method does not wait for them. Reconciling the requested list
    /// against what was actually cancelled requires an open-orders query
    /// ([`TplusClient::get_open_orders`]).
    pub async fn cancel_orders_wait_ack(
        &self,
        order_ids: &[UserOrderId],
        stream: &mut StreamSocket,
        ack_timeout: Duration,
    ) -> anyhow::Result<String> {
        stream
            .request_ack(
                &batch_cancel_stream_request(order_ids)?,
                ack_timeout,
                "batch cancel",
            )
            .await
    }

    /// Send the batch cancel of [`Self::cancel_orders_wait_ack`] **without** waiting,
    /// returning its `request_id`, as [`Self::create_order_send`] does. It fails on the
    /// same local validation, with nothing sent.
    pub async fn cancel_orders_send(
        &self,
        order_ids: &[UserOrderId],
        stream: &mut StreamSocket,
    ) -> anyhow::Result<String> {
        stream
            .send_request(&batch_cancel_stream_request(order_ids)?)
            .await
    }

    /// Cancel every open order `options` selects, waiting for its own `submitted` ack and
    /// returning its `request_id`; fails, and keeps every other frame, as
    /// [`Self::cancel_orders_wait_ack`] does. A refused sub-account fails with the error
    /// code `SUB_ACCOUNT_NOT_FOUND`.
    pub async fn cancel_all_orders_wait_ack(
        &self,
        options: &CancelAllOrdersOptions,
        stream: &mut StreamSocket,
        ack_timeout: Duration,
    ) -> anyhow::Result<String> {
        stream
            .request_ack(&cancel_all_request(options), ack_timeout, "cancel-all")
            .await
    }

    /// Send the cancel-all of [`Self::cancel_all_orders_wait_ack`] **without** waiting,
    /// returning its `request_id`, as [`Self::create_order_send`] does.
    pub async fn cancel_all_orders_send(
        &self,
        options: &CancelAllOrdersOptions,
        stream: &mut StreamSocket,
    ) -> anyhow::Result<String> {
        stream.send_request(&cancel_all_request(options)).await
    }

    /// Clear a position, waiting for the clearing engine's outcome: its own `submitted`
    /// ack, then its own `ClearPositionResponse` event, within one `ack_timeout` (the OMS
    /// waits up to 5 s for the clearing engine, so give it more). `inner` is signed as
    /// [`crate::sign_clear_position_request`] does. The OMS sends that event only for a
    /// clear that succeeded, so it returns `Ok(())` once the position is cleared. A failed
    /// clear is the request's error envelope, sent after the ack, and fails it with a
    /// [`crate::WsRequestError`]: `CE_REJECTED` (the clearing engine's reason in
    /// `details.reason`), `TIMEOUT_UNKNOWN_STATE` (the position may still have been
    /// cleared) or `CE_COMMUNICATION_ERROR`; so does a refusal in place of the ack
    /// (`UNAUTHORIZED` when `inner.user` is not the authenticated user, load shedding). A
    /// timeout or the stream closing first is an error too. Every other frame stays
    /// readable through [`StreamSocket::next_message`].
    pub async fn clear_position_wait_ack(
        &self,
        inner: ClearPositionRequestInner,
        user: &dyn AccountSigner,
        stream: &mut StreamSocket,
        ack_timeout: Duration,
    ) -> anyhow::Result<()> {
        let request = clear_position_stream_request(inner, user)?;
        stream
            .request_ack_and_events(
                &request,
                ack_timeout,
                "clear position",
                &mut ClearPositionOutcome::default(),
            )
            .await?;
        Ok(())
    }

    /// Send the clear of [`Self::clear_position_wait_ack`] **without** waiting, returning
    /// its `request_id`, as [`Self::create_order_send`] does. Its ack, then its
    /// `ClearPositionResponse` or error envelope, carry that id.
    pub async fn clear_position_send(
        &self,
        inner: ClearPositionRequestInner,
        user: &dyn AccountSigner,
        stream: &mut StreamSocket,
    ) -> anyhow::Result<String> {
        stream
            .send_request(&clear_position_stream_request(inner, user)?)
            .await
    }

    /// Report what the user is looking at, waiting for its own `submitted` ack (the OMS
    /// answers at once) and returning its `request_id`; fails, and keeps every other
    /// frame, as [`Self::cancel_orders_wait_ack`] does. An invalid report fails with the
    /// error code `INVALID_REQUEST`.
    pub async fn report_intent_wait_ack(
        &self,
        report: &IntentReport,
        stream: &mut StreamSocket,
        ack_timeout: Duration,
    ) -> anyhow::Result<String> {
        stream
            .request_ack(&intent_stream_request(report), ack_timeout, "intent")
            .await
    }

    /// Send the intent report of [`Self::report_intent_wait_ack`] **without** waiting,
    /// returning its `request_id`, as [`Self::create_order_send`] does.
    pub async fn report_intent_send(
        &self,
        report: &IntentReport,
        stream: &mut StreamSocket,
    ) -> anyhow::Result<String> {
        stream.send_request(&intent_stream_request(report)).await
    }

    /// Arm, re-arm or (with `timeout_ms` 0) disarm the cancel-all countdown of the
    /// sub-account `sub_account`, waiting for its own `submitted` ack and returning its
    /// `request_id`; fails, and keeps every other frame, as
    /// [`Self::cancel_orders_wait_ack`] does. A refusal fails with its error code:
    /// `INVALID_REQUEST`, `SUB_ACCOUNT_NOT_FOUND` or `WARMING_UP`.
    pub async fn arm_cancel_all_after_wait_ack(
        &self,
        sub_account: u64,
        timeout_ms: u64,
        stream: &mut StreamSocket,
        ack_timeout: Duration,
    ) -> anyhow::Result<String> {
        stream
            .request_ack(
                &crate::stream::cancel_all_after_request(sub_account, timeout_ms),
                ack_timeout,
                "cancel-all countdown",
            )
            .await
    }

    /// Send the countdown of [`Self::arm_cancel_all_after_wait_ack`] **without** waiting,
    /// returning its `request_id`, as [`Self::create_order_send`] does.
    pub async fn arm_cancel_all_after_send(
        &self,
        sub_account: u64,
        timeout_ms: u64,
        stream: &mut StreamSocket,
    ) -> anyhow::Result<String> {
        stream
            .send_request(&crate::stream::cancel_all_after_request(
                sub_account,
                timeout_ms,
            ))
            .await
    }

    // -----------------------------------------------------------------------
    // REST reads/writes ported from `@tplus/client` (mirrors `tpluspy`).
    // -----------------------------------------------------------------------

    /// Authenticated POST returning the parsed JSON body (empty body is `{}`).
    async fn authed_post_value<T: Serialize + Sync>(
        &self,
        path: &str,
        body: &T,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<serde_json::Value> {
        self.authed_post_value_within(path, body, user, Duration::ZERO)
            .await
    }

    /// [`Self::authed_post_value`] with a request timeout of at least `floor`.
    async fn authed_post_value_within<T: Serialize + Sync>(
        &self,
        path: &str,
        body: &T,
        user: &dyn AccountSigner,
        floor: Duration,
    ) -> anyhow::Result<serde_json::Value> {
        let url = self.base.join(path)?;
        let response = self
            .send_within(
                self.with_auth(self.client.post(url.clone()), user)
                    .await?
                    .json(body),
                floor,
            )
            .await?;
        let status = response.status();
        let text = response.text().await?;
        if !status.is_success() {
            return Err(anyhow::Error::new(RestError::from_response(status, &text))
                .context(format!("POST {url} failed: {status} - {text}")));
        }
        if text.is_empty() {
            return Ok(serde_json::Value::Object(Default::default()));
        }
        Ok(serde_json::from_str(&text)?)
    }

    /// [`Self::authed_post_value`], parsing the 2xx body (`{}` when empty) as `R`.
    async fn authed_post<T: Serialize + Sync, R: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        body: &T,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<R> {
        Ok(serde_json::from_value(
            self.authed_post_value(path, body, user).await?,
        )?)
    }

    /// Authenticated DELETE with the query `query`, parsing the 2xx body as `R`.
    async fn authed_delete<Q: Serialize + Sync, R: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        query: &Q,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<R> {
        let url = self.base.join(path)?;
        let response = self
            .send(
                self.with_auth(self.client.delete(url.clone()).query(query), user)
                    .await?,
            )
            .await?;
        let status = response.status();
        let text = response.text().await?;
        if !status.is_success() {
            return Err(anyhow::Error::new(RestError::from_response(status, &text))
                .context(format!("DELETE {url} failed: {status} - {text}")));
        }
        Ok(serde_json::from_str(&text)?)
    }

    /// Authenticated GET returning the parsed JSON body (empty body is `{}`).
    async fn authed_get_value(
        &self,
        path: &str,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<serde_json::Value> {
        self.authed_get_value_within(path, user, Duration::ZERO)
            .await
    }

    /// [`Self::authed_get_value`] with a request timeout of at least `floor`.
    async fn authed_get_value_within(
        &self,
        path: &str,
        user: &dyn AccountSigner,
        floor: Duration,
    ) -> anyhow::Result<serde_json::Value> {
        let url = self.base.join(path)?;
        let response = self
            .send_within(
                self.with_auth(self.client.get(url.clone()), user).await?,
                floor,
            )
            .await?;
        let status = response.status();
        let text = response.text().await?;
        if !status.is_success() {
            return Err(RestError::from_response(status, &text).into());
        }
        if text.is_empty() {
            return Ok(serde_json::Value::Object(Default::default()));
        }
        Ok(serde_json::from_str(&text)?)
    }

    /// `GET /market/{asset_id}`: the market's full response — book decimals, leverage,
    /// spot/margin availability, `min_order_size` (the quantity step) and
    /// `min_order_value` (the minimum resting order value in quote units). Public read.
    pub async fn get_market(&self, asset_id: AssetIdentifier) -> anyhow::Result<MarketResponse> {
        let url = self.base.join(&format!("market/{}", asset_id))?;
        let response = self.send(self.client.get(url.clone())).await?;
        let status = response.status();
        let text = response.text().await?;
        if !status.is_success() {
            return Err(RestError::from_response(status, &text).into());
        }
        Ok(serde_json::from_str::<MarketResponse>(&text)?)
    }

    /// Unauthenticated `GET url` reading a JSON `T`: `404` becomes `None`, any
    /// other non-2xx errors with the status and response body.
    async fn get_json_404_none<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
    ) -> anyhow::Result<Option<T>> {
        let url = self.base.join(path)?;
        let response = self.send(self.client.get(url.clone())).await?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let text = response.text().await?;
        if !status.is_success() {
            return Err(RestError::from_response(status, &text).into());
        }
        Ok(Some(serde_json::from_str(&text)?))
    }

    /// Fetch `GET /registry/representation-rates`, the rates the clearing engine converts at.
    pub async fn get_representation_rates(
        &self,
    ) -> anyhow::Result<Option<RepresentationRatesResponse>> {
        self.get_json_404_none("registry/representation-rates")
            .await
    }

    /// Sends an unauthenticated request and parses a 2xx JSON body. Any other status becomes
    /// [`RestError`], which keeps the status and the OMS error code.
    async fn send_public_json<T: serde::de::DeserializeOwned>(
        &self,
        request: RequestBuilder,
    ) -> anyhow::Result<T> {
        let response = self.send(request).await?;
        let status = response.status();
        let text = response.text().await?;
        if !status.is_success() {
            return Err(RestError::from_response(status, &text).into());
        }
        Ok(serde_json::from_str(&text)?)
    }

    /// Fetch `GET /registry/assets`: each asset index's tokens, keyed by index, then token.
    pub async fn get_registry_assets(
        &self,
    ) -> anyhow::Result<BTreeMap<String, BTreeMap<String, AssetConfigJSON>>> {
        let url = self.base.join("registry/assets")?;
        self.send_public_json(self.client.get(url)).await
    }

    /// Fetch `GET /registry/rebalancing-backing`: each token's rebalancing anchor, admitted
    /// backing and vault balances. Public read. A non-2xx
    /// status is a [`RestError`]: `503` until this OMS holds the clearing engine's backing.
    pub async fn get_rebalancing_backing(&self) -> anyhow::Result<Vec<RebalancingBackingEntry>> {
        let url = self.base.join("registry/rebalancing-backing")?;
        self.send_public_json(self.client.get(url)).await
    }

    /// Fetch `GET /protocol/values`: a snapshot of the protocol's per-asset totals, per-token
    /// admission and rebalancing inputs and reward settings, the baseline the `protocol-values`
    /// channel of `/stream` then changes. Public read. A non-2xx status is a [`RestError`]:
    /// `503` while this OMS holds no unexpired observation.
    pub async fn get_protocol_values(&self) -> anyhow::Result<ProtocolValuesFrame> {
        let url = self.base.join("protocol/values")?;
        self.send_public_json(self.client.get(url)).await
    }

    /// Fetch `POST /registry/rebalancing-fee-quote`: a non-binding quote of the rebalancing fee
    /// of paying an amount of a token out and the rebalancing reward of admitting it. Public
    /// read. A non-2xx status is a [`RestError`]: `400` for a token or amount the quote cannot
    /// be computed on, `503` until this OMS holds the state it prices on.
    pub async fn get_rebalancing_fee_quote(
        &self,
        request: &RebalancingFeeQuoteRequest,
    ) -> anyhow::Result<RebalancingFeeQuoteResponse> {
        let url = self.base.join("registry/rebalancing-fee-quote")?;
        self.send_public_json(self.client.post(url).json(request))
            .await
    }

    /// Fetch `POST /settlement/representation-preview`, a non-binding token-out quote.
    pub async fn preview_settlement_representation(
        &self,
        request: &RepresentationPreviewRequest,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<RepresentationPreviewResponse> {
        self.preview_representation("settlement/representation-preview", request, user)
            .await
    }

    async fn preview_representation(
        &self,
        path: &str,
        request: &RepresentationPreviewRequest,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<RepresentationPreviewResponse> {
        let response = self.authed_post_value(path, request, user).await?;
        Ok(serde_json::from_value(response)?)
    }

    /// Fetch `GET /asset/{id}` — chain configs and markets for `asset_id`. Public
    /// read. Returns [`AssetResponse`], or `None` if the OMS responds `404`
    /// (no chain config and no market for this asset).
    pub async fn get_asset(
        &self,
        asset_id: AssetIdentifier,
    ) -> anyhow::Result<Option<AssetResponse>> {
        self.get_json_404_none(&format!("asset/{}", asset_id)).await
    }

    /// Fetch `GET /funding-rate/{asset_id}` — the current funding rate cached
    /// by OMS for `asset_id`. Public read. Returns [`FundingRateResponse`], or
    /// `None` if the OMS responds `404` (unknown market).
    pub async fn get_funding_rate(
        &self,
        asset_id: AssetIdentifier,
    ) -> anyhow::Result<Option<FundingRateResponse>> {
        self.get_json_404_none(&format!("funding-rate/{}", asset_id))
            .await
    }

    /// Fetch `GET /funding-rate/history` — a page of historical applied
    /// funding rates matching `query`, newest first. Public read. Returns
    /// [`FundingRateHistoryPage`].
    pub async fn get_funding_rate_history(
        &self,
        query: FundingRateHistoryQuery,
    ) -> anyhow::Result<FundingRateHistoryPage> {
        let mut url = self.base.join("funding-rate/history")?;
        let mut pairs: Vec<(&str, String)> = Vec::new();
        if let Some(v) = query.asset_id {
            pairs.push(("asset_id", v.to_string()));
        }
        if let Some(v) = query.start_timestamp_ns {
            pairs.push(("start_timestamp_ns", v.to_string()));
        }
        if let Some(v) = query.end_timestamp_ns {
            pairs.push(("end_timestamp_ns", v.to_string()));
        }
        if let Some(v) = query.page {
            pairs.push(("page", v.to_string()));
        }
        if let Some(v) = query.limit {
            pairs.push(("limit", v.to_string()));
        }
        if !pairs.is_empty() {
            url.query_pairs_mut().extend_pairs(pairs);
        }

        let response = self.send(self.client.get(url.clone())).await?;
        let status = response.status();
        let text = response.text().await?;
        if !status.is_success() {
            return Err(RestError::from_response(status, &text).into());
        }

        serde_json::from_str(&text)
            .map_err(|err| anyhow!("Failed to parse funding rate history: {err}. Raw: {text}"))
    }

    /// Get the authenticated user's inventory, or `None` if it does not exist.
    pub async fn get_user_inventory(
        &self,
        user_id: &str,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Option<UserInventoryResponse>> {
        self.read_user_inventory(user_id, None, user).await
    }

    async fn read_user_inventory(
        &self,
        user_id: &str,
        sub_account: Option<u64>,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Option<UserInventoryResponse>> {
        let mut url = self.base.join(&format!("inventory/user/{}", user_id))?;
        if let Some(sub_account) = sub_account {
            url.query_pairs_mut()
                .append_pair("sub_account", &sub_account.to_string());
        }
        let response = self
            .send(self.with_auth(self.client.get(url.clone()), user).await?)
            .await?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let text = response.text().await?;
        if !status.is_success() {
            return Err(RestError::from_response(status, &text).into());
        }
        Ok(Some(serde_json::from_str::<UserInventoryResponse>(&text)?))
    }

    /// Get all orders (any status) for `user_id` from the market-data service's
    /// order history (`GET /orders/user/{user_id}`). Tolerates a bare list or a
    /// paginated `{ "orders": [...] }` wrapper.
    ///
    /// Call it on a client of the market-data service: through the api-gateway,
    /// [`crate::TplusApiClient::mds`], which sends it to the gateway's
    /// `/market-data/orders/user/{user_id}` (the unprefixed path is the OMS's
    /// open-orders read, which ignores the history filters and pagination).
    ///
    /// A user with no exported orders is an empty `Vec`. This load is
    /// all-or-error: if any page fails, including with `404` or `429 Too Many
    /// Requests`, it is a [`RestError`] and accumulated pages are discarded rather
    /// than returned as a misleadingly complete result. Callers can retry the whole operation
    /// according to their own timeout and backoff policy.
    pub async fn get_user_orders(
        &self,
        user_id: &str,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Vec<HistoricalUserOrder>> {
        self.get_all_user_orders(
            &format!("orders/user/{user_id}"),
            &UserOrdersQuery::default(),
            user,
        )
        .await
    }

    /// [`Self::get_user_orders`] narrowed by `filters`, which the market-data
    /// service applies before paging. `filters.order_id` keeps every order the
    /// user placed under that client order id, one per order that reused it,
    /// told apart by `tplus_order_id`.
    pub async fn get_user_orders_matching(
        &self,
        user_id: &str,
        filters: &UserOrdersQuery,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Vec<HistoricalUserOrder>> {
        self.get_all_user_orders(&format!("orders/user/{user_id}"), filters, user)
            .await
    }

    /// [`Self::get_user_orders_matching`] for one market
    /// (`GET /orders/user/{user_id}/{asset_id}` on the market-data service).
    pub async fn get_user_orders_for_asset(
        &self,
        user_id: &str,
        asset_id: AssetIdentifier,
        filters: &UserOrdersQuery,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Vec<HistoricalUserOrder>> {
        self.get_all_user_orders(&format!("orders/user/{user_id}/{asset_id}"), filters, user)
            .await
    }

    async fn get_all_user_orders(
        &self,
        path: &str,
        filters: &UserOrdersQuery,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Vec<HistoricalUserOrder>> {
        let mut orders = Vec::new();
        let mut page = 0usize;

        loop {
            let mut url = self.remapped_url(path)?;
            url.query_pairs_mut()
                .append_pair("page", &page.to_string())
                .append_pair("limit", &ORDERS_PAGE_LIMIT.to_string())
                .append_pair("open_only", "false");

            let response = self
                .send(
                    self.with_auth(self.client.get(url.clone()).query(filters), user)
                        .await?,
                )
                .await?;
            // Every non-2xx is an error, `404` included: the market-data service
            // answers a user with no exported orders with an empty page, and `404`s
            // only an unmatched path or a malformed `asset_id`, so a `404` here is a
            // misrouted request (a gateway without the `/market-data` route, say),
            // never an empty history.
            let status = response.status();
            let text = response.text().await?;
            if !status.is_success() {
                return Err(RestError::from_response(status, &text).into());
            }

            let batch = parse_list_page(&text, "orders")?;
            orders.extend(batch.items);
            let Some(next_page) = batch.next_page else {
                return Ok(orders);
            };
            if next_page <= page {
                anyhow::bail!(
                    "Orders response returned non-advancing next_page {next_page} after page {page}"
                );
            }
            page = next_page;
        }
    }

    /// Read the current open-order set in one OMS snapshot.
    ///
    /// The deployed endpoint exposes mutable page-number pagination, not a
    /// snapshot/keyset cursor. Following a second page could silently skip a
    /// still-live order if an earlier order fills between requests. Refuse
    /// oversized results until OMS provides stable continuation metadata.
    /// Call [`Self::cancel_all_orders`] when the desired operation is canceling
    /// every open order; that route is authoritative and does not enumerate.
    async fn get_open_orders_snapshot(
        &self,
        user_id: &str,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Vec<JsonBookOrder>> {
        let mut url = self.base.join(&format!("orders/user/{user_id}"))?;
        url.query_pairs_mut()
            .append_pair("page", "0")
            .append_pair("limit", &ORDERS_PAGE_LIMIT.to_string())
            .append_pair("open_only", "true");

        let response = self
            .send(self.with_auth(self.client.get(url.clone()), user).await?)
            .await?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Ok(Vec::new());
        }
        let text = response.text().await?;
        if !status.is_success() {
            return Err(RestError::from_response(status, &text).into());
        }

        let batch = parse_list_page(&text, "orders")?;
        if batch.next_page.is_some() {
            anyhow::bail!(
                "Open-order response exceeds the {ORDERS_PAGE_LIMIT}-order safe snapshot limit; \
                 mutable page-number pagination cannot guarantee a complete live set. Use the \
                 authoritative cancel_all_orders operation for cancellation"
            );
        }
        Ok(batch.items)
    }

    /// Cancel every open order for the authenticated user.
    ///
    /// NB: the OMS route is `DELETE /orders/cancel-all` with an optional `max_ts`
    /// query (defaults to now) — not a POST with a body. The user is taken from
    /// the auth headers. See [`Self::cancel_all_orders_with`] for `max_ts`.
    pub async fn cancel_all_orders(
        &self,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<CancelAllOrdersResponse> {
        self.cancel_all_orders_with(&CancelAllOrdersOptions::default(), user)
            .await
    }

    /// Cancel every open order for the user against a single asset.
    ///
    /// See [`cancel_all_orders`](Self::cancel_all_orders) — same `DELETE` route,
    /// scoped to one market.
    pub async fn cancel_all_orders_for_asset(
        &self,
        asset_id: AssetIdentifier,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<CancelAllOrdersResponse> {
        let options = CancelAllOrdersOptions {
            asset_id: Some(asset_id),
            ..Default::default()
        };
        self.cancel_all_orders_with(&options, user).await
    }

    /// Cancel every open order of one of the user's sub-accounts, in every
    /// market; the orders of its other sub-accounts stay open.
    ///
    /// The OMS refuses account 0, the Funding account, and a sub-account the
    /// user does not have with `SUB_ACCOUNT_NOT_FOUND` (a `404`), and cancels nothing.
    pub async fn cancel_all_sub_account_orders(
        &self,
        sub_account: u64,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<CancelAllOrdersResponse> {
        let options = CancelAllOrdersOptions {
            sub_account: Some(sub_account),
            ..Default::default()
        };
        self.cancel_all_orders_with(&options, user).await
    }

    /// Arm, re-arm or (with `timeout_ms` 0) disarm the cancel-all countdown
    /// of one of the user's sub-accounts: unless armed again within
    /// `timeout_ms` (5,000 to 600,000), the OMS cancels every open order of the
    /// sub-account. The countdown does not survive an OMS restart; a stopping
    /// OMS cancels the orders of every sub-account with one armed.
    pub async fn cancel_all_after(
        &self,
        sub_account: u64,
        timeout_ms: u64,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<CancelAllAfterResponse> {
        let request = CancelAllAfterRequest {
            sub_account: AccountIndex::new(sub_account),
            timeout_ms,
        };
        let response = self
            .authed_post_value("orders/cancel-all/after", &request, user)
            .await?;
        Ok(serde_json::from_value(response)?)
    }

    /// Cancel every open order of one of the user's sub-accounts in a single
    /// market. See [`cancel_all_sub_account_orders`](Self::cancel_all_sub_account_orders).
    pub async fn cancel_all_sub_account_orders_for_asset(
        &self,
        asset_id: AssetIdentifier,
        sub_account: u64,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<CancelAllOrdersResponse> {
        let options = CancelAllOrdersOptions {
            asset_id: Some(asset_id),
            sub_account: Some(sub_account),
            ..Default::default()
        };
        self.cancel_all_orders_with(&options, user).await
    }

    /// `DELETE /orders/cancel-all[/{asset_id}]` narrowed by `options`: one market,
    /// one sub-account, and/or only orders created before `max_ts`.
    pub async fn cancel_all_orders_with(
        &self,
        options: &CancelAllOrdersOptions,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<CancelAllOrdersResponse> {
        let path = match options.asset_id {
            Some(asset_id) => format!("orders/cancel-all/{asset_id}"),
            None => "orders/cancel-all".to_string(),
        };
        self.authed_delete(&path, &options.rest_query(), user).await
    }

    /// Initialize a settlement via the OMS, returning the CE approval.
    /// `request` is a pre-built, signed settlement request (e.g. a
    /// [`orderbook_messages::user_requests::TxSettlementRequest`]).
    pub async fn init_settlement<T: Serialize + Sync>(
        &self,
        request: &T,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<SettlementApproval> {
        let response = self
            .authed_post_value("settlement/init", request, user)
            .await?;
        Ok(serde_json::from_value::<SettlementInitResponse>(response)?.approval)
    }

    /// Get CE-approved settlement signatures for `user_id` (after init).
    pub async fn get_settlement_signatures(
        &self,
        user_id: &str,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Vec<SettlementApproval>> {
        let result = self
            .authed_get_value(&format!("settlement/signatures/{}", user_id), user)
            .await?;
        match result {
            serde_json::Value::Array(items) => {
                Ok(serde_json::from_value(serde_json::Value::Array(items))?)
            }
            other => anyhow::bail!("Unexpected /settlement/signatures response: {}", other),
        }
    }

    /// Initialize a withdrawal. `request` is a pre-built, signed
    /// [`orderbook_messages::user_requests::WithdrawalRequest`].
    pub async fn init_withdrawal<T: Serialize + Sync>(
        &self,
        request: &T,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<()> {
        let response = self
            .authed_post_value("withdrawal/init", request, user)
            .await?;
        if response.get("success") == Some(&serde_json::Value::Bool(false)) {
            anyhow::bail!(
                "Withdrawal initialization failed: {}",
                response
                    .get("details")
                    .map(|d| d.to_string())
                    .unwrap_or_default()
            );
        }
        Ok(())
    }

    /// Cancel a queued transfer remainder. `request` is a pre-built, signed
    /// [`orderbook_messages::user_requests::CancelTransferRequest`].
    pub async fn cancel_transfer<T: Serialize + Sync>(
        &self,
        request: &T,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<serde_json::Value> {
        self.authed_post_value("account/transfer/cancel", request, user)
            .await
    }

    /// Lift a user's withdrawal suspension. `request` is a pre-built, signed
    /// [`orderbook_messages::user_requests::ResumeWithdrawalsRequest`];
    /// any authenticated user may lift any user's suspension. Errors when the
    /// clearing engine refuses the request.
    pub async fn resume_withdrawals<T: Serialize + Sync>(
        &self,
        request: &T,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<()> {
        let value = self
            .authed_post_value("withdrawal/resume", request, user)
            .await?;
        if value.get("success").and_then(|v| v.as_bool()) == Some(false) {
            anyhow::bail!(
                "resume withdrawals rejected: {}",
                value
                    .get("details")
                    .and_then(|d| d.as_str())
                    .map(|d| d.to_string())
                    .unwrap_or_default()
            );
        }
        Ok(())
    }

    /// Get signature status for chain withdrawals belonging to `user_id`.
    pub async fn get_withdrawal_status(
        &self,
        user_id: &str,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Vec<QueuedWithdrawalView>> {
        let result = self
            .authed_get_value_within(
                &format!("withdrawal/status/{}", user_id),
                user,
                CE_QUEUE_READ_TIMEOUT,
            )
            .await?;
        match result {
            serde_json::Value::Array(_) => Ok(serde_json::from_value(result)?),
            other => anyhow::bail!("Unexpected /withdrawal/status response: {}", other),
        }
    }

    /// Read pending canonical outflows. Different source accounts have independent nonces.
    pub async fn get_queued_transfers(
        &self,
        user_id: &str,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Vec<QueuedTransferView>> {
        match self
            .authed_get_value_within(
                &format!("account/transfer/queue/{}", user_id),
                user,
                CE_QUEUE_READ_TIMEOUT,
            )
            .await?
        {
            result @ serde_json::Value::Array(_) => Ok(serde_json::from_value(result)?),
            other => anyhow::bail!("Unexpected /account/transfer/queue response: {}", other),
        }
    }

    /// Transfer or convert balances. `request` is a
    /// pre-built, signed
    /// [`orderbook_messages::user_requests::TransferRequest`].
    pub async fn request_transfer<T: Serialize + Sync>(
        &self,
        request: &T,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<serde_json::Value> {
        self.authed_post_value("account/transfer/sub-account", request, user)
            .await
    }

    /// Repay a token liability with a signed token request and an independent
    /// repayment nonce. Amounts use token inventory units.
    pub async fn request_token_liability_repayment(
        &self,
        request: &orderbook_messages::user_requests::TokenLiabilityRepaymentRequest,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<serde_json::Value> {
        self.authed_post_value("account/transfer/token-liability-repayment", request, user)
            .await
    }

    /// Clear a position back into the spot account. `request` is a pre-built,
    /// signed [`orderbook_messages::user_requests::ClearPositionRequest`].
    pub async fn request_clear_position<T: Serialize + Sync>(
        &self,
        request: &T,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<serde_json::Value> {
        self.authed_post_value("account/transfer/clear-position", request, user)
            .await
    }

    /// Authenticated PUT returning the parsed JSON body (empty body is `{}`).
    async fn authed_put_value<T: Serialize + Sync>(
        &self,
        path: &str,
        body: &T,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<serde_json::Value> {
        let url = self.base.join(path)?;
        let response = self
            .send(
                self.with_auth(self.client.put(url.clone()), user)
                    .await?
                    .json(body),
            )
            .await?;
        let status = response.status();
        let text = response.text().await?;
        if !status.is_success() {
            return Err(RestError::from_response(status, &text).into());
        }
        if text.is_empty() {
            return Ok(serde_json::Value::Object(Default::default()));
        }
        Ok(serde_json::from_str(&text)?)
    }

    /// One page of `user_id`'s open positions (`GET /positions/{user_id}`), optionally
    /// one sub-account's: a `margin` row per margin position and a `spot` row per non-USD
    /// spot balance. `page` is zero-based (default 0); `limit` defaults to 100 and the
    /// server clamps it to 1..=1,000.
    pub async fn get_user_positions(
        &self,
        user_id: &str,
        sub_account: Option<u64>,
        page: Option<usize>,
        limit: Option<usize>,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<UserPositionsPageResponse> {
        let mut url = self.base.join(&format!("positions/{user_id}"))?;
        {
            let mut params = url.query_pairs_mut();
            if let Some(sub_account) = sub_account {
                params.append_pair("sub_account", &sub_account.to_string());
            }
            if let Some(page) = page {
                params.append_pair("page", &page.to_string());
            }
            if let Some(limit) = limit {
                params.append_pair("limit", &limit.to_string());
            }
        }
        if url.query() == Some("") {
            url.set_query(None);
        }
        let response = self
            .send(self.with_auth(self.client.get(url.clone()), user).await?)
            .await?;
        let status = response.status();
        let text = response.text().await?;
        if !status.is_success() {
            return Err(RestError::from_response(status, &text).into());
        }
        Ok(serde_json::from_str(&text)?)
    }

    /// Every open position of `user_id` (optionally one sub-account's), read
    /// [`Self::get_user_positions`] page by page at the largest page size.
    ///
    /// The pages are separate reads of a changing set: a position opened or closed
    /// between two reads can shift the rows, so a row may be missed or repeated.
    /// One page holds 1,000 positions, so this only arises past that.
    pub async fn get_all_user_positions(
        &self,
        user_id: &str,
        sub_account: Option<u64>,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Vec<PositionResponse>> {
        let mut positions = Vec::new();
        let mut page = 0;
        loop {
            let batch = self
                .get_user_positions(
                    user_id,
                    sub_account,
                    Some(page),
                    Some(POSITIONS_PAGE_LIMIT),
                    user,
                )
                .await?;
            positions.extend(batch.positions);
            let Some(next_page) = batch.next_page.filter(|_| batch.has_next_page) else {
                return Ok(positions);
            };
            if next_page <= page {
                anyhow::bail!(
                    "Positions response returned non-advancing next_page {next_page} after page {page}"
                );
            }
            page = next_page;
        }
    }

    /// Positions for `user_id` on a single asset.
    pub async fn get_user_position_for_asset(
        &self,
        user_id: &str,
        asset_id: AssetIdentifier,
        sub_account: Option<u64>,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Vec<PositionResponse>> {
        let mut path = format!("positions/{}/{}", user_id, asset_id);
        if let Some(sa) = sub_account {
            path.push_str(&format!("?sub_account={}", sa));
        }
        Ok(serde_json::from_value(
            self.authed_get_value(&path, user).await?,
        )?)
    }

    /// Unsigned orders that would close all margin positions in a sub-account.
    pub async fn get_close_all_positions_preview(
        &self,
        user_id: &str,
        sub_account_index: u64,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<serde_json::Value> {
        self.authed_get_value(
            &format!("positions/close-all/{}/{}", user_id, sub_account_index),
            user,
        )
        .await
    }

    /// Solvency / distance-from-liquidation for `user_id`. Superseded by
    /// [`Self::get_user_margin_info`].
    pub async fn get_user_solvency(
        &self,
        user_id: &str,
        sub_account: Option<u64>,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<serde_json::Value> {
        let mut path = format!("solvency/user/{}", user_id);
        if let Some(sa) = sub_account {
            path.push_str(&format!("?sub_account={}", sa));
        }
        self.authed_get_value(&path, user).await
    }

    /// Per-sub-account margin breakdown (equity, available/utilized margin,
    /// MM surplus, leverage) for `user_id`.
    pub async fn get_user_margin_info(
        &self,
        user_id: &str,
        sub_account: Option<u64>,
        include_positions: bool,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<serde_json::Value> {
        let mut params = Vec::new();
        if let Some(sa) = sub_account {
            params.push(format!("sub_account={}", sa));
        }
        if include_positions {
            params.push("include_positions=true".to_string());
        }
        let mut path = format!("margin/user/{}", user_id);
        if !params.is_empty() {
            path.push('?');
            path.push_str(&params.join("&"));
        }
        self.authed_get_value(&path, user).await
    }

    /// The trading fee tiers the orderbook charges `user_id`'s margin orders on every
    /// market, with the qualifying volumes that select them (`GET /fees/user/{user_id}`).
    pub async fn get_user_fee_tiers(
        &self,
        user_id: &str,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<UserTradingFeeTiersResponse> {
        Ok(serde_json::from_value(
            self.authed_get_value(&format!("fees/user/{}", user_id), user)
                .await?,
        )?)
    }

    /// Project margin state for a hypothetical trade without executing it.
    pub async fn simulate_trade<T: Serialize + Sync>(
        &self,
        user_id: &str,
        body: &T,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<serde_json::Value> {
        self.authed_post_value(&format!("account/simulate/{}", user_id), body, user)
            .await
    }

    /// The user's multisig config (master weight, signers, thresholds).
    pub async fn get_multisig_config(
        &self,
        user_id: &str,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<MultisigConfig> {
        Ok(serde_json::from_value(
            self.authed_get_value(&format!("multisig/config/{}", user_id), user)
                .await?,
        )?)
    }

    /// Register `signer` as an additional signer on `user`'s account.
    ///
    /// `session_duration_ns` becomes the signer's maximum signing window, measured from
    /// registration. `max_multisig_permission_level` caps the signer: the clearing engine rejects any
    /// action above it that carries the signer's signature, so a signer capped below high can
    /// trade but never withdraw. `None` leaves the field out of the signed request and the
    /// signer uncapped. The request itself needs the level it asks for (high when `None`), so
    /// a capped (delegated) `user` can only add signers capped at or below its own level.
    ///
    /// The session must already be authenticated as `user`: authentication consumes a nonce,
    /// so it has to complete before the nonce signed into this request is fetched.
    pub async fn add_multisig_signer(
        &self,
        signer: SignerKey,
        weight: u32,
        session_duration_ns: u64,
        max_multisig_permission_level: Option<MultisigPermissionLevel>,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<serde_json::Value> {
        let nonce: NonceResponse = serde_json::from_value(
            self.authed_get_value(&format!("nonce/{}", get_user_id(&user.account())), user)
                .await?,
        )?;
        let terms = AddSignerTerms {
            signer,
            weight,
            session_duration_ns,
            max_multisig_permission_level,
        };
        let request = sign_add_signer_terms(nonce, terms, user)?;
        self.add_signed_multisig_signer(&request, user).await
    }

    /// Send an add-signer request already signed (`POST /multisig/add-signer`), such as
    /// the one [`Self::authenticate_with_signer`] logged in with.
    pub async fn add_signed_multisig_signer(
        &self,
        request: &AddSingleSignerRequest,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<serde_json::Value> {
        self.authed_post_value("multisig/add-signer", request, user)
            .await
    }

    /// Toggle export of the user's trade history to the market-data-service.
    /// `POST /intent` -- tell the OMS what this user is looking at and how much
    /// of it they are contemplating.
    ///
    /// Feeds the anonymous per-asset aggregate market makers read via
    /// [`Self::subscribe_intent`]. Replace, not accumulate: this supersedes the
    /// user's previous report for the same asset, so 5 -> 10 moves the
    /// aggregate by +5. Send `watching: false` with a zero quantity to
    /// withdraw, and re-report within 60 s to stay counted.
    ///
    /// Not an order: nothing is matched, reserved, or margin-checked.
    pub async fn report_intent(
        &self,
        report: &IntentReport,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<IntentReportResponse> {
        self.authed_post("intent", report, user).await
    }

    /// Connect to the aggregated pre-trade intent stream (`GET /intent/ws`).
    ///
    /// Market makers only -- the OMS refuses the upgrade with 403 unless the
    /// authenticated user is flagged `is_mm`. Frames are
    /// [`oms_messages::IntentAggregateUpdate`], one per asset that moved, once per 100 ms
    /// window; an asset that did not move is not sent. Each frame carries
    /// running totals alongside the window's delta, so there is nothing to
    /// fetch on connect.
    pub async fn subscribe_intent(
        &self,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<
        tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
    > {
        let ws_url = Self::ws_url(self.base.clone()).join("intent/ws")?;
        let mut request = ws_url.to_string().into_client_request()?;
        let token = self.fresh_token(user).await?;
        request.headers_mut().insert(
            "Authorization",
            HeaderValue::from_str(&format!("Bearer {token}"))?,
        );
        request.headers_mut().insert(
            "User-Id",
            HeaderValue::from_str(&format!("{}", user.account()))?,
        );
        self.insert_service_tokens(request.headers_mut());

        let (ws_stream, _) = tokio_tungstenite::connect_async_tls_with_config(
            request,
            None,
            false,
            Some(self.conn.clone()),
        )
        .await?;
        Ok(ws_stream)
    }

    /// Replace `user`'s whole multisig config with `new_config` (`POST /multisig/config`).
    ///
    /// Fetches the clearing engine's multisig nonce (`ce_nonce` of `GET /nonce/{user_id}`)
    /// and signs the request as [`crate::sign_update_multisig_config_request`] does. The OMS
    /// cancels every open order of the user once the update applies. A signer whose
    /// `max_signing_window_ns` is `None` may sign orders with no time limit.
    pub async fn update_multisig_config(
        &self,
        new_config: MultisigConfig,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<serde_json::Value> {
        let nonce: NonceResponse = serde_json::from_value(
            self.authed_get_value(&format!("nonce/{}", get_user_id(&user.account())), user)
                .await?,
        )?;
        let request = sign_update_multisig_config_request(
            InnerUpdateMultisigConfigRequest {
                user: user.account(),
                new_config,
                nonce: nonce.ce_nonce,
            },
            user,
        )?;
        self.authed_post_value("multisig/config", &request, user)
            .await
    }

    /// The master accounts that list `signer` among their signers (`POST /multisig/signers`),
    /// as hex user ids. Public read.
    pub async fn get_accounts_for_signer(&self, signer: &SignerKey) -> anyhow::Result<Vec<String>> {
        let url = self.base.join("multisig/signers")?;
        self.send_public_json(self.client.post(url).json(signer))
            .await
    }

    /// Rename one of `user_id`'s sub-accounts
    /// (`PATCH /account/{user_id}/sub-account/{account_index}/name`). The OMS trims `name`
    /// and refuses one that is empty, longer than 32 bytes, holds control characters, or
    /// is `Spot`/`Margin` in any case.
    pub async fn rename_sub_account(
        &self,
        user_id: &str,
        account_index: u64,
        name: &str,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<RenameSubAccountResponse> {
        self.send_signed_json(
            reqwest::Method::PATCH,
            &format!("account/{user_id}/sub-account/{account_index}/name"),
            &serde_json::json!({ "name": name }),
            user,
        )
        .await
    }

    /// Get one sub-account's slice of the user's inventory
    /// (`GET /inventory/user/{user_id}?sub_account=`), or `None` if the user does not exist.
    pub async fn get_sub_account_inventory(
        &self,
        user_id: &str,
        sub_account: u64,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Option<UserInventoryResponse>> {
        self.read_user_inventory(user_id, Some(sub_account), user)
            .await
    }

    /// One reading of the OMS clock (`GET /time`). Public read.
    pub async fn get_server_time(&self) -> anyhow::Result<ServerTimeResponse> {
        let url = self.base.join("time")?;
        self.send_public_json(self.client.get(url)).await
    }

    /// Whether the OMS and a serving orderbook are ready for `asset_id`
    /// (`GET /market/{asset_id}/ready`). Public read.
    pub async fn get_market_readiness(
        &self,
        asset_id: AssetIdentifier,
    ) -> anyhow::Result<MarketReadinessResponse> {
        let url = self.base.join(&format!("market/{asset_id}/ready"))?;
        self.send_public_json(self.client.get(url)).await
    }

    /// The risk parameters of every asset (`GET /registry/risk-parameters`). Public read.
    pub async fn get_risk_parameters(&self) -> anyhow::Result<RiskParamsMap> {
        let url = self.base.join("registry/risk-parameters")?;
        self.send_public_json(self.client.get(url)).await
    }

    /// The netting parameters of every asset (`GET /registry/netting-parameters`).
    /// Public read.
    pub async fn get_netting_parameters(&self) -> anyhow::Result<Vec<AssetNettingRow>> {
        let url = self.base.join("registry/netting-parameters")?;
        self.send_public_json(self.client.get(url)).await
    }

    /// The venue fade parameters (`GET /registry/venue-fade-parameters`). Public read.
    pub async fn get_venue_fade_parameters(&self) -> anyhow::Result<Vec<VenueFadeRow>> {
        let url = self.base.join("registry/venue-fade-parameters")?;
        self.send_public_json(self.client.get(url)).await
    }

    /// Cached decimals of `assets` (`POST /registry/decimals`); an address without
    /// cached decimals is left out. Public read.
    pub async fn get_asset_decimals(
        &self,
        assets: Vec<AssetAddress>,
    ) -> anyhow::Result<AssetDecimals> {
        let url = self.base.join("registry/decimals")?;
        self.send_public_json(self.client.post(url).json(&AssetDecimalsRequest { assets }))
            .await
    }

    /// The deposit vault of every chain (`GET /registry/vaults`). Public read.
    pub async fn get_vaults(&self) -> anyhow::Result<Vec<VaultEntry>> {
        let url = self.base.join("registry/vaults")?;
        self.send_public_json(self.client.get(url)).await
    }

    pub async fn set_mds_export(
        &self,
        user_id: &str,
        enabled: bool,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<serde_json::Value> {
        let body = serde_json::json!({ "enabled": enabled });
        self.authed_put_value(&format!("account/{}/mds-export", user_id), &body, user)
            .await
    }

    /// Revoke every bearer token OMS has issued for `user`.
    ///
    /// This calls `POST /logout`, which revokes ALL of the user's tokens
    /// across every session (not just this client's), so other clients
    /// authenticated as the same user are logged out too. It does NOT close
    /// any already-open WebSocket streams (e.g. from `subscribe_orders`) -
    /// those keep running until the caller drops them.
    ///
    /// Requires a token from a prior `authenticate`/`set_auth_token` call;
    /// returns an error without sending a request otherwise. On a 2xx
    /// response the locally stored token is cleared and `authenticated()`
    /// becomes `false`. On any other response the token is left untouched
    /// and the error carries the response status and body.
    pub async fn logout(&mut self, user: &dyn AccountSigner) -> anyhow::Result<()> {
        let request = LogoutRequest {
            user_id: user.account(),
        };
        let _: LogoutResponse = self.authed_post("logout", &request, user).await?;
        self.auth_token.set(None);
        if let Some(service) = &self.auth_service {
            self.service_tokens.remove(service);
        }
        Ok(())
    }

    // -----------------------------------------------------------------------
    // REST order mutation (create/cancel/replace/amend/batch), built exactly
    // like the WS control-channel ops above.
    // -----------------------------------------------------------------------

    /// Authenticated request with a JSON body. Parses a 2xx response as `R`;
    /// any other status becomes [`RestError`] (the OMS `{"error": {...}}`
    /// envelope when the body parses as one, otherwise the raw body text).
    async fn send_signed_json<T: Serialize + Sync, R: serde::de::DeserializeOwned>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: &T,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<R> {
        let url = self.base.join(path)?;
        let response = self
            .send(
                self.with_auth(self.client.request(method, url), user)
                    .await?
                    .json(body),
            )
            .await?;
        let status = response.status();
        let text = response.text().await?;
        if !status.is_success() {
            return Err(RestError::from_response(status, &text).into());
        }
        Ok(serde_json::from_str(&text)?)
    }

    /// `POST /orders/create` — REST equivalent of [`Self::create_order_wait_ack`],
    /// signed identically; returns the parsed `CreateOrderResponse` instead of
    /// sending it over an already-open `/stream` socket.
    pub async fn create_order_rest(
        &self,
        order: &UserOrder,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<CreateOrderResponse> {
        let request = build_create_order_request(order, user)?;
        self.send_signed_json(reqwest::Method::POST, "orders/create", &request, user)
            .await
    }

    /// `DELETE /orders/cancel` (with a JSON body) — REST equivalent of
    /// [`Self::cancel_order_wait_ack`].
    pub async fn cancel_order_rest(
        &self,
        order_id: UserOrderId,
        asset_id: AssetIdentifier,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<CancelOrderResponse> {
        let request = build_cancel_order_request(order_id, asset_id, user)?;
        self.send_signed_json(reqwest::Method::DELETE, "orders/cancel", &request, user)
            .await
    }

    /// `PATCH /orders/replace` — REST equivalent of [`Self::replace_order_wait_ack`]
    /// (no additional signers).
    pub async fn replace_order_rest(
        &self,
        replace: ReplaceOrder,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<ReplaceOrderResponse> {
        let request = build_replace_order_request(replace, vec![], user)?;
        self.send_signed_json(reqwest::Method::PATCH, "orders/replace", &request, user)
            .await
    }

    /// `PATCH /orders/batch-replace` — replace up to 50 open orders in one request.
    ///
    /// Each replace is signed on its own, exactly like [`Self::replace_order_rest`]. The
    /// OMS answers one result per item, in submission order; a batch naming one order id
    /// twice, or carrying more than 50 items, is refused whole as a [`RestError`].
    pub async fn batch_replace_orders_rest(
        &self,
        replaces: Vec<ReplaceOrder>,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<BatchReplaceResponse> {
        let request = build_batch_replace_request(replaces, user)?;
        self.send_signed_json(
            reqwest::Method::PATCH,
            "orders/batch-replace",
            &request,
            user,
        )
        .await
    }

    /// `PATCH /orders/batch-amend` — lower the quantity of up to 50 resting orders in one
    /// request, each item built like [`Self::amend_order_rest`] (no user signature). The
    /// OMS answers one result per item, in submission order; a batch naming one order id
    /// twice, or carrying more than 50 items, is refused whole as a [`RestError`].
    pub async fn batch_amend_orders_rest(
        &self,
        amends: Vec<(AmendOrder, TradeTarget)>,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<BatchAmendResponse> {
        let request = build_batch_amend_request(amends, user);
        self.send_signed_json(reqwest::Method::PATCH, "orders/batch-amend", &request, user)
            .await
    }

    /// `PATCH /orders/amend` — quantity-only amendment of a resting order.
    ///
    /// Unlike create/cancel/replace, an amend carries no user signature: the
    /// OMS authenticates it via the `Authorization`/`User-Id` headers alone and
    /// stamps its own `oms_operator_pubkey` over whatever is sent here.
    pub async fn amend_order_rest(
        &self,
        amend: AmendOrder,
        target: TradeTarget,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<AmendOrderResponse> {
        let request = build_amend_order_request(amend, target, user);
        self.send_signed_json(reqwest::Method::PATCH, "orders/amend", &request, user)
            .await
    }

    /// `POST /orders/batch-create` — up to [`BATCH_CREATE_MAX_ORDERS`] orders,
    /// each signed exactly as a single [`Self::create_order_rest`] call. Rejects
    /// (before sending any request) an empty batch, a batch over the limit, or a
    /// batch naming the same `(order_id, base_asset)` pair twice.
    pub async fn batch_create_orders_rest(
        &self,
        orders: &[UserOrder],
        user: &dyn AccountSigner,
    ) -> anyhow::Result<BatchCreateResponse> {
        validate_create_order_batch(orders)?;
        let body = build_batch_create_request(orders, user)?;
        self.send_signed_json(reqwest::Method::POST, "orders/batch-create", &body, user)
            .await
    }

    /// `DELETE /orders/cancel-batch` — cancel a batch of orders by id. Rejects
    /// (before sending any request) an empty batch or a batch naming the same
    /// order id twice. Both `"accepted"` and `"partial"` dispatch statuses are
    /// `Ok`; inspect [`BatchCancelResponse::failures`] for partial dispatch.
    pub async fn batch_cancel_orders_rest(
        &self,
        order_ids: &[UserOrderId],
        user: &dyn AccountSigner,
    ) -> anyhow::Result<BatchCancelResponse> {
        validate_cancel_order_ids(order_ids)?;
        let request = BatchCancelRequest {
            order_ids: order_ids.to_vec(),
        };
        self.send_signed_json(
            reqwest::Method::DELETE,
            "orders/cancel-batch",
            &request,
            user,
        )
        .await
    }

    /// Orders for `user_id` on a single asset, with optional `open_only` and paging.
    /// See [`Self::get_user_orders_for_book_with`] for one sub-account's.
    pub async fn get_user_orders_for_book(
        &self,
        user_id: &str,
        asset_id: AssetIdentifier,
        open_only: Option<bool>,
        page: Option<usize>,
        limit: Option<usize>,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Vec<JsonBookOrder>> {
        let query = OrdersQuery {
            sub_account: None,
            open_only,
            page,
            limit,
        };
        self.get_user_orders_for_book_with(user_id, asset_id, &query, user)
            .await
    }

    /// One page of the orders the OMS holds now for `user_id` across every market
    /// (`GET /orders/user/{user_id}`), newest first: its live, working order state, not
    /// the market-data service's history of [`Self::get_user_orders`]. `query` narrows it
    /// to one sub-account and, with `open_only`, to the orders still open; `page` is
    /// zero-based and the server clamps `limit` to 1..=1,000 (default 100). The pages
    /// are separate reads of a changing set, so an order created or ended between two
    /// reads can be missed or repeated.
    pub async fn get_live_user_orders(
        &self,
        user_id: &str,
        query: &OrdersQuery,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<UserOrdersPageResponse> {
        let url = self.base.join(&format!("orders/user/{user_id}"))?;
        let response = self
            .send(
                self.with_auth(self.client.get(url).query(query), user)
                    .await?,
            )
            .await?;
        let status = response.status();
        let text = response.text().await?;
        if !status.is_success() {
            return Err(RestError::from_response(status, &text).into());
        }
        Ok(serde_json::from_str(&text)?)
    }

    /// `GET /orders/user/{user_id}/{asset_id}` with every query parameter the OMS
    /// takes, including `sub_account`: the OMS's own rows, with their live state
    /// (`in_flight`, `confirmed_*`, `max_sellable_*`, `authorization_revision`, ...).
    ///
    /// A user with no orders in the market is an empty `Vec`. The OMS answers
    /// `404` only for a user it does not know (`USER_NOT_FOUND`) or a market that
    /// does not exist (`MARKET_NOT_FOUND`); that is a [`RestError`].
    pub async fn get_user_orders_for_book_with(
        &self,
        user_id: &str,
        asset_id: AssetIdentifier,
        query: &OrdersQuery,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Vec<JsonBookOrder>> {
        let url = self
            .base
            .join(&format!("orders/user/{user_id}/{asset_id}"))?;
        let response = self
            .send(
                self.with_auth(self.client.get(url).query(query), user)
                    .await?,
            )
            .await?;
        let status = response.status();
        let text = response.text().await?;
        if !status.is_success() {
            return Err(RestError::from_response(status, &text).into());
        }
        parse_list_or_wrapped(&text, "orders")
    }

    /// The order holding the client order id `order_id` now in `asset_id`'s market
    /// (`GET /orders/lookup?asset_id=`): [`TplusClient::get_order`] for one market.
    pub async fn get_order_for_asset(
        &self,
        order_id: &str,
        asset_id: AssetIdentifier,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<JsonBookOrder> {
        self.lookup_order(order_id, Some(asset_id), user).await
    }

    async fn lookup_order(
        &self,
        order_id: &str,
        asset_id: Option<AssetIdentifier>,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<JsonBookOrder> {
        let request_url = self.base.join("orders/lookup")?;
        let mut request = self
            .with_auth(self.client.get(request_url), user)
            .await?
            .query(&[("order_id", order_id)]);
        if let Some(asset_id) = asset_id {
            request = request.query(&[("asset_id", asset_id.to_string())]);
        }
        let response = self.send(request).await?;

        let status = response.status();
        let response_text = response.text().await?;
        if !status.is_success() {
            return Err(RestError::from_response(status, &response_text).into());
        }

        match serde_json::from_str::<JsonBookOrder>(&response_text) {
            Ok(order) => Ok(order),
            Err(e) => match serde_json::from_str::<serde_json::Value>(&response_text) {
                Ok(json_value) => anyhow::bail!(
                    "Failed to parse order lookup as JsonBookOrder: {}. Response structure: {}",
                    e,
                    serde_json::to_string_pretty(&json_value)?
                ),
                Err(_) => anyhow::bail!(
                    "Failed to parse order lookup as JsonBookOrder: {}. Raw response: {}",
                    e,
                    response_text
                ),
            },
        }
    }

    /// Create the authenticated market maker's sync book for this asset, or find
    /// the one it already has: the reply's `status` says which.
    pub async fn ensure_sync_book(
        &self,
        asset_id: AssetIdentifier,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<CreateSyncBookResponse> {
        let body = CreateSyncBookRequest { asset_id };
        let value = self
            .authed_post_value_within("sync_book/create", &body, user, SYNC_BOOK_CREATE_TIMEOUT)
            .await?;
        Ok(serde_json::from_value(value)?)
    }
}

/// `user`'s add-signer request for `terms`, signed over `nonce`: the request
/// `/auth/with-signer` logs in with and `/multisig/add-signer` registers.
/// Refuse a login nonce that could be another payload the same key signs, such as the JSON
/// of a withdrawal: a login signs the nonce alone.
fn ensure_opaque_nonce(nonce: &str) -> anyhow::Result<()> {
    let is_opaque = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_');
    anyhow::ensure!(
        !nonce.is_empty() && nonce.bytes().all(is_opaque),
        "refused to sign the login nonce: expected a token of letters, digits, '-' or '_'"
    );
    Ok(())
}

fn sign_add_signer_terms(
    nonce: NonceResponse,
    terms: AddSignerTerms,
    user: &dyn AccountSigner,
) -> anyhow::Result<AddSingleSignerRequest> {
    sign_add_single_signer_request(
        AddSingleSignerRequestPayload {
            user: user.account(),
            oms_nonce: nonce.value,
            ce_nonce: nonce.ce_nonce,
            signer: terms.signer,
            weight: terms.weight,
            session_duration_ns: terms.session_duration_ns,
            max_multisig_permission_level: terms.max_multisig_permission_level,
        },
        user,
    )
}

#[async_trait]
impl TplusClient for TplusWsClient {
    type Stream = tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >;

    fn authenticated(&self) -> bool {
        self.auth_token.get().is_some()
    }

    /// Retrieve an authentication token for use in subsequent (permissioned) API calls
    async fn authenticate(&mut self, user: &dyn AccountSigner) -> anyhow::Result<AuthToken> {
        let token = self.request_token(user).await?;
        self.record_own_token(token.clone(), Some(user));
        Ok(token)
    }

    async fn get_user_trades(
        &self,
        user_id: &str,
        limit: Option<usize>,
        filters: UserTradesQuery,
        page: Option<usize>,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Vec<HistoricalUserTrade>> {
        self.get_user_trades_page(
            &format!("trades/user/{user_id}"),
            limit,
            filters,
            page,
            user,
        )
        .await
    }

    async fn get_open_orders(
        &self,
        user_id: &str,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Vec<JsonBookOrder>> {
        self.get_open_orders_snapshot(user_id, user).await
    }

    async fn get_orders(
        &self,
        order_id: &str,
        asset_id: Option<AssetIdentifier>,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Vec<JsonBookOrder>> {
        let request_url = self.base.join("orders/lookup/all")?;

        let mut request = self
            .with_auth(self.client.get(request_url.clone()), user)
            .await?
            .query(&[("order_id", order_id)]);
        if let Some(asset_id) = asset_id {
            request = request.query(&[("asset_id", asset_id.to_string())]);
        }
        let response = self.send(request).await?;

        let status = response.status();
        let response_text = response.text().await?;
        if !status.is_success() {
            return Err(RestError::from_response(status, &response_text).into());
        }

        match serde_json::from_str::<Vec<JsonBookOrder>>(&response_text) {
            Ok(orders) => Ok(orders),
            Err(e) => match serde_json::from_str::<serde_json::Value>(&response_text) {
                Ok(json_value) => anyhow::bail!(
                    "Failed to parse order lookup as a list of JsonBookOrder: {}. Response structure: {}",
                    e,
                    serde_json::to_string_pretty(&json_value)?
                ),
                Err(_) => anyhow::bail!(
                    "Failed to parse order lookup as a list of JsonBookOrder: {}. Raw response: {}",
                    e,
                    response_text
                ),
            },
        }
    }

    async fn get_order(
        &self,
        order_id: &str,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<JsonBookOrder> {
        self.lookup_order(order_id, None, user).await
    }

    async fn subscribe_trades(&self) -> anyhow::Result<Self::Stream> {
        self.connect_public_stream("trades/ws").await
    }

    async fn subscribe_market_depth(
        &self,
        asset_id: AssetIdentifier,
    ) -> anyhow::Result<Self::Stream> {
        let ws_url =
            Self::ws_url(self.base.clone()).join(&format!("marketdepth/diff/{}", asset_id))?;
        let (ws_stream, _) = tokio_tungstenite::connect_async_tls_with_config(
            ws_url.to_string(),
            None,
            false,
            Some(self.conn.clone()),
        )
        .await?;
        Ok(ws_stream)
    }

    async fn subscribe_market_depth_from_snapshot(
        &self,
        asset_id: AssetIdentifier,
    ) -> anyhow::Result<Self::Stream> {
        let ws_url = Self::ws_url(self.base.clone())
            .join(&format!("marketdepth/diff/{}?snapshot=true", asset_id))?;
        let (ws_stream, _) = tokio_tungstenite::connect_async_tls_with_config(
            ws_url.to_string(),
            None,
            false,
            Some(self.conn.clone()),
        )
        .await?;
        Ok(ws_stream)
    }

    async fn subscribe_klines(&self, asset_id: AssetIdentifier) -> anyhow::Result<Self::Stream> {
        let ws_url = Self::ws_url(self.base.clone()).join(&format!("klines/diff/{}", asset_id))?;
        let (ws_stream, _) = tokio_tungstenite::connect_async_tls_with_config(
            ws_url.to_string(),
            None,
            false,
            Some(self.conn.clone()),
        )
        .await?;
        Ok(ws_stream)
    }

    async fn subscribe_stream(&self, user: &dyn AccountSigner) -> anyhow::Result<Self::Stream> {
        self.connect_authed_ws("stream", user).await
    }

    async fn get_markets(
        &self,
        market_type: Option<MarketTypeFilter>,
        page: Option<usize>,
        limit: Option<usize>,
    ) -> anyhow::Result<MarketsPage> {
        let mut url = self.base.join("markets")?;
        url.query_pairs_mut()
            .append_pair("page", &page.unwrap_or(0).to_string())
            .append_pair("limit", &limit.unwrap_or(MARKETS_PAGE_LIMIT).to_string());
        if let Some(market_type) = market_type {
            url.query_pairs_mut()
                .append_pair("market_type", market_type.as_str());
        }

        let response = self.send(self.client.get(url.clone())).await?;
        let status = response.status();
        let text = response.text().await?;
        if !status.is_success() {
            return Err(RestError::from_response(status, &text).into());
        }

        serde_json::from_str(&text)
            .map_err(|err| anyhow!("Failed to parse markets page: {err}. Raw: {text}"))
    }

    async fn ensure_market(
        &self,
        asset_id: AssetIdentifier,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Market> {
        let request = CreateMarketRequest { asset_id };
        let response = self
            .send_within(
                self.with_auth(self.client.post(self.base.join("market/create")?), user)
                    .await?
                    .json(&request),
                MARKET_CREATE_TIMEOUT,
            )
            .await?;

        let status = response.status();
        let text = response.text().await?;

        debug!(status = ?status, text = ?text, "Create market result");

        // Non-2xx bodies are error-shaped, not CreateMarketResponse-shaped; surface
        // status and body as-is so callers can classify the failure by its `code` / `retryable`.
        if !status.is_success() {
            return Err(anyhow!("market/create -> {status}: {text}"));
        }

        // A market mid-creation/teardown can transiently serve a body that does not
        // decode (e.g. missing fields); include status+body so callers can both
        // diagnose and classify the failure as retryable.
        serde_json::from_str::<CreateMarketResponse>(text.as_ref())
            .map_err(|e| anyhow!("decode market/create response ({status}): {e}; body: {text}"))?
            .market
            .ok_or(anyhow!("No market returned"))
    }
}

/// Whether `url`'s host is a loopback address, where plain `http` sends nothing onto the
/// network: `localhost`, an IPv4 `127.0.0.0/8` address, or IPv6 `::1`.
fn host_is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(host)) => host == "localhost" || host.ends_with(".localhost"),
        None => false,
    }
}

/// rustls config that verifies servers against the bundled web PKI roots.
fn verified_tls_config() -> ClientConfig {
    install_ring_crypto_provider();
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth()
}

/// rustls config that accepts self-signed certs, for local OMS HTTPS / WS.
fn local_tls_config() -> ClientConfig {
    install_ring_crypto_provider();
    let mut config = ClientConfig::builder()
        .with_root_certificates(RootCertStore::empty())
        .with_no_client_auth();
    config
        .dangerous()
        .set_certificate_verifier(Arc::new(NoCertificateVerification));
    config
}

/// HTTP client for local OMS HTTPS (accepts self-signed certs, ignores HTTP_PROXY).
pub fn local_reqwest_client() -> Client {
    Client::builder()
        .no_proxy()
        .use_preconfigured_tls(local_tls_config())
        .build()
        .expect("reqwest client")
}

struct NoCertificateVerification;

impl Debug for NoCertificateVerification {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str("NoCertificateVerification")
    }
}

impl ServerCertVerifier for NoCertificateVerification {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![
            SignatureScheme::RSA_PKCS1_SHA256,
            SignatureScheme::ECDSA_NISTP256_SHA256,
            SignatureScheme::RSA_PSS_SHA256,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::TplusApiClient;
    use orderbook_messages::user::User;
    use std::str::FromStr;

    #[test]
    fn a_sync_taker_on_a_canonical_asset_is_refused_before_sending() {
        let user = User::random();
        let order = |base_asset| {
            crate::UserOrderBuilder::new(
                user.inner,
                base_asset,
                orderbook_messages::order_side::OrderSide::Buy,
                2,
                4,
            )
            .sync_taker(10_050, 25_000)
            .build()
            .unwrap()
        };

        let canonical = order(AssetIdentifier::Index(3));
        let err = build_create_order_request(&canonical, &user).unwrap_err();
        assert!(err.to_string().contains("token market"), "{err}");
        assert!(build_batch_create_request(&[canonical], &user).is_err());

        let token = order(AssetIdentifier::Address(
            orderbook_messages::AssetAddress::new([3u8; 32], shared_messages::ChainId::ETH),
        ));
        assert!(build_create_order_request(&token, &user).is_ok());
    }

    #[test]
    fn batch_amend_request_carries_each_item_as_a_lone_amend() {
        let user = User::random();
        let amend = |order_id: &str| AmendOrder {
            order_id: UserOrderId::from_str(order_id).unwrap(),
            base_asset: AssetIdentifier::Index(7),
            new_quantity: 5,
            book_quantity_decimals: 2,
            expected_authorization_revision: None,
            timestamp_ns: 42,
            source: orderbook_messages::actions::AmendSource::User,
        };
        let target = TradeTarget::margin_account_spot_trade();
        let request = build_batch_amend_request(
            vec![(amend("a"), target.clone()), (amend("b"), target.clone())],
            &user,
        );

        assert_eq!(
            request.amends,
            vec![
                build_amend_order_request(amend("a"), target.clone(), &user),
                build_amend_order_request(amend("b"), target, &user),
            ]
        );
    }

    #[test]
    fn test_share_service_tokens_with_presents_each_services_latest_token() {
        let token = |value: &str| AuthToken {
            token: value.to_string(),
            expiry_ns: u64::MAX,
        };
        let mut client =
            TplusApiClient::plain_http(Url::parse("http://localhost:8080").unwrap()).unwrap();
        client.oms.set_auth_token(token("oms-tok"));
        client.mds.set_auth_token(token("mds-tok"));
        let presented = vec![
            (
                "mds-Authorization".to_string(),
                "Bearer mds-tok".to_string(),
            ),
            (
                "oms-Authorization".to_string(),
                "Bearer oms-tok".to_string(),
            ),
        ];
        assert_eq!(client.oms.service_token_headers(), presented);
        assert_eq!(client.mds.service_token_headers(), presented);

        // A re-issued token reaches the other service's requests, but not a cloned pair's.
        let cloned = client.clone();
        client.oms.set_auth_token(token("oms-tok-2"));
        let reissued = (
            "oms-Authorization".to_string(),
            "Bearer oms-tok-2".to_string(),
        );
        assert!(client.mds.service_token_headers().contains(&reissued));
        assert!(!cloned.mds.service_token_headers().contains(&reissued));
    }

    #[test]
    fn verified_tls_refuses_plaintext_to_a_remote_host_only() {
        let ok = |url: &str| TplusWsClient::verified_tls(Url::parse(url).unwrap()).is_ok();
        // Remote host: https required.
        assert!(ok("https://oms.tplus.cx"));
        assert!(!ok("http://oms.tplus.cx"));
        assert!(!ok("ws://oms.tplus.cx"));
        // Loopback may be plain http (local instance or a test).
        assert!(ok("http://127.0.0.1:8080"));
        assert!(ok("http://localhost:8080"));
        assert!(ok("http://[::1]:8080"));
    }

    #[test]
    fn ws_url_changes_only_the_scheme() {
        for (input, expected) in [
            (
                "http://oms.example.com:8080/api?source=http",
                "ws://oms.example.com:8080/api?source=http",
            ),
            (
                "https://oms-http.example.com/control",
                "wss://oms-http.example.com/control",
            ),
        ] {
            let actual = TplusWsClient::ws_url(Url::parse(input).unwrap());
            assert_eq!(actual.as_str(), expected);
        }
    }

    #[test]
    fn validate_cancel_order_ids_rejects_empty() {
        let err = validate_cancel_order_ids(&[]).unwrap_err();
        assert!(err.to_string().contains("at least one order id"));
    }

    #[test]
    fn validate_cancel_order_ids_rejects_duplicates() {
        let dup = UserOrderId::from_str("dup").unwrap();
        let err = validate_cancel_order_ids(&[dup.clone(), dup]).unwrap_err();
        assert!(err.to_string().contains("duplicate order id"));
    }

    #[test]
    fn validate_cancel_order_ids_accepts_any_unique_non_empty_size() {
        let ids: Vec<UserOrderId> = (0..64)
            .map(|i| UserOrderId::from_str(&format!("order-{i}")).unwrap())
            .collect();
        validate_cancel_order_ids(&ids).unwrap();
    }
}
