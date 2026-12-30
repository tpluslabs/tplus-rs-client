//! T+ HTTP/WebSocket client: the [`TplusClient`] trait, the [`TplusWsClient`]
//! REST/WS implementation, the [`UserOrderBuilder`], and OMS request-signing
//! helpers (see [`requests`]).
//!
//! On-chain functionality lives in `tplus-evm` and `tplus-client-managers`.
use async_trait::async_trait;

pub use oms_messages;
pub use oms_messages::amend_order::{AmendOrderResponse, AmendOrderStatus};
pub use oms_messages::auth::AuthToken;
pub use oms_messages::cancel_order::{CancelOrderResponse, CancelOrderStatus};
pub use oms_messages::create_order::{CreateOrderResponse, CreateOrderStatus};
pub use oms_messages::rebalancing::{
    RebalancingBackingEntry, RebalancingFeeQuoteRequest, RebalancingFeeQuoteResponse,
};
pub use oms_messages::replace_order::{ReplaceOrderResponse, ReplaceOrderStatus};
pub use oms_messages::{BatchCreateRequest, JsonBookOrder};
pub use orderbook_messages;
pub use orderbook_messages::actions::{AmendOrder, AmendSource, TradeTarget};
use orderbook_messages::{
    AssetIdentifier,
    market::{Market, MarketsPage},
};
pub use orderbook_messages::{UserOrdersQuery, UserTradesQuery};
pub use shared_messages;

mod admission_preview;
mod api;
mod api_error_code;
mod builder;
mod decimals;
mod http;
mod market_data;
mod market_data_stream;
mod operator;
mod ordered_batch;
pub mod persistent;
mod queries;
pub mod requests;
mod responses;
pub mod rest_error;
pub mod signer;
mod stream;
mod stream_message;
mod stream_socket;
mod util;
mod ws;

pub use admission_preview::{AdmissionPreview, AdmissionPreviewError, admission_preview};
pub use api::{DEFAULT_GATEWAY_BASE_URL, TplusApiClient};
pub use api_error_code::ApiErrorCode;
pub use builder::{DEFAULT_MAX_TRADING_FEES_RATE_PPM, UserOrderBuilder};
pub use http::{
    DEFAULT_REQUEST_TIMEOUT, DEFAULT_TOKEN_REFRESH_MARGIN, RENEWAL_RETRY_DELAY, RENEWAL_TIMEOUT,
    ServerBusyRetry,
};
pub use market_data::{
    DepthTop, GrossPaymentTotals, KlinesPage, OpenInterestHistoryPage, OpenInterestHistoryQuery,
    PaymentTotal, PaymentTotalsPage, PaymentTotalsQuery, PriceHistoryPage, PriceHistoryQuery,
    PriceSample, PublicTicker, PublicTickerOpenInterest, PublicTimebar, PublicTrade, TradeTotal,
    TradeTotalsPage, TradeTotalsQuery,
};
pub use market_data_stream::{DepthUpdate, MarketDataMessage, MarketDataSocket};
pub use oms_messages::account_stats::{
    AccountMarginInfo, AccountStatsUpdate, AssetNettingInfo, MarginCallInfo, NettingAllocationInfo,
    PositionMarginInfo, SubAccountUpdate,
};
pub use oms_messages::at_risk::{AtRiskNetting, AtRiskOfLiquidation, LiquidationPriceEstimate};
pub use oms_messages::funding::{
    FundingRateHistoryPage, FundingRateHistoryQuery, FundingRateResponse,
};
pub use oms_messages::inventory::{
    MarginPositionJson, MarginPositionResponse, MarginPositionSideJson, MarginPositionSideResponse,
    ReservedInventoryJson, SettlementLockJson, SubAccountInventoryResponse, SubAccountJson,
    TokenBalancesJson, UserInventoryJson, UserInventoryResponse,
};
pub use oms_messages::market::{AssetResponse, ChainAssetConfig, MarketTypeFilter};
pub use oms_messages::market_readiness::{MarketNotReadyReason, MarketReadinessResponse};
pub use oms_messages::order_event::{CreatedOrder, OrderEvent, OrderEventJson};
pub use oms_messages::orders::{
    BATCH_CREATE_MAX_ORDERS, BatchCancelRequest, BatchCancelResponse, BatchCreateOrderResult,
    BatchCreateResponse,
};
pub use oms_messages::position::{PositionKind, PositionResponse, PositionSide, PositionUpdate};
pub use oms_messages::registry::{AssetDecimals, AssetDecimalsRequest};
pub use oms_messages::{ClearPositionEvent, ObResponse, SyncFillEvent};
pub use operator::clearing_engine::ClearingEngineClient;
pub use operator::orderbook::OrderbookOperatorClient;
pub use orderbook_messages::UserTrade;
pub use orderbook_messages::XmVenueClass;
pub use orderbook_messages::events::{
    GrossInterestPayment, InterestEpochOccurred, InterestPaymentOccurred, SyncFillFailure,
    SyncFillQuote, SyncSettlementApproved, UserActivityEvent,
};
pub use orderbook_messages::market_data::{HistoricalUserOrder, HistoricalUserTrade};
pub use ordered_batch::{
    ActionOutcome, ActionResult, ORDERED_BATCH_ACTION_TIMEOUT, ORDERED_BATCH_MAX_ACTIONS,
    ORDERED_BATCH_MIN_POLL_INTERVAL, ORDERED_BATCH_POLL_INTERVAL, ORDERED_BATCH_TIMEOUT,
    OrderedBatchLimits, OrderedBatchReport, OrderedBatchStep, TradingAction, TransferAmount,
    validate_ordered_batch,
};
pub use persistent::{
    ClosedBeforeState, ConnectionEvent, ConnectionLost, ConnectionState, InvalidPersistentConfig,
    KeepalivePolicy, NotConnected, PersistentEvent, PersistentSocket, PersistentStream,
    PersistentWsConfig, QueueFull, ReconnectPolicy, RequestExpired, RequestTimedOut,
};
pub use queries::{CancelAllOrdersOptions, OrdersQuery};
pub use requests::{
    next_user_action_nonce, sign_add_single_signer_request, sign_cancel_transfer_request,
    sign_clear_position_request, sign_request, sign_resume_withdrawals_request,
    sign_settlement_request, sign_token_liability_repayment_request, sign_transfer_request,
    sign_update_multisig_config_request, sign_withdrawal_request, signing_payload,
};
pub use responses::{
    BatchAmendOrderResult, BatchAmendResponse, BatchReplaceOrderResult, BatchReplaceResponse,
    RenameSubAccountResponse, ServerTimeResponse, TradingFeeTierSource, UserMakerFeeTier,
    UserMarketFeeTiers, UserOrdersPageResponse, UserPositionsPageResponse, UserTakerFeeTier,
    UserTradingFeeTiersResponse, VaultEntry,
};
pub use rest_error::{RequestTimeoutError, RestError, RestErrorPayload};
pub use signer::{
    AccountSigner, AddSignerTerms, EvmDelegatedUser, SignerLogin, delegated_user, is_delegated,
    signing_parts,
};
pub use stream::{
    StreamChannel, StreamSubscriptions, stream_cancel_all_after_frame, stream_request_frame,
    stream_subscribe_frame, stream_unsubscribe_frame,
};
pub use stream_message::{StreamEvent, StreamMessage};
pub use stream_socket::{StreamSocket, WsRequestError};
pub use ws::{
    DEFAULT_API_BASE_URL, DEFAULT_MARKET_DATA_BASE_URL, TplusWsClient, build_amend_order_request,
    build_cancel_order_request, build_create_order_request, build_replace_order_request,
    install_ring_crypto_provider, local_reqwest_client,
};

#[async_trait]
pub trait TplusClient {
    type Stream: Send + Unpin;

    fn authenticated(&self) -> bool;
    async fn authenticate(&mut self, user: &dyn AccountSigner) -> anyhow::Result<AuthToken>;
    /// Read one page of MDS user-history rows, newest first.
    /// Omitted `limit` uses the MDS default; supplied limits must be positive. Values above 1,000
    /// emit a tracing warning and are capped at 1,000. `page` defaults to zero.
    /// MDS applies `filters` before pagination. Time bounds are inclusive Unix
    /// nanoseconds; `UserTradesQuery::default()` leaves all fields unfiltered.
    /// To retrieve more, increment `page` with the same capped limit and filters.
    /// This method does not fetch additional pages automatically.
    /// Rows may aggregate multiple fills. Authenticate this client against MDS.
    async fn get_user_trades(
        &self,
        user_id: &str,
        limit: Option<usize>,
        filters: UserTradesQuery,
        page: Option<usize>,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Vec<HistoricalUserTrade>>;
    async fn get_open_orders(
        &self,
        user_id: &str,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Vec<JsonBookOrder>>;
    /// Every order the OMS holds for `user` under the client order id
    /// `order_id` (`GET /orders/lookup/all`), live and recently ended, sorted by market,
    /// then within a market the ended orders that used the id before, in the order the
    /// book admitted them, and the order holding the id now last (the ended ones by admission
    /// time, `tplus_order_id` breaking a tie): within one market the last element is the live
    /// or newest incarnation.
    /// `asset_id` restricts the
    /// lookup to one market; an unknown market is an error. An id the OMS does
    /// not hold answers an empty list.
    async fn get_orders(
        &self,
        order_id: &str,
        asset_id: Option<AssetIdentifier>,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Vec<JsonBookOrder>>;
    /// The order holding the client order id `order_id` now (`GET /orders/lookup`): the
    /// last element [`Self::get_orders`] lists across every market, or an error when the
    /// OMS holds none.
    async fn get_order(
        &self,
        order_id: &str,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<JsonBookOrder>;
    /// Idempotent. Returns the existing market for `asset_id`, or creates and returns one, as
    /// `user`. Creating a market needs `user` to hold a balance of the asset, and costs fifty
    /// ordinary requests of its rate budget.
    async fn ensure_market(
        &self,
        asset_id: AssetIdentifier,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Market>;
    /// One page of markets. `market_type` keeps only spot or margin markets,
    /// applied by the server before paging. `page` defaults to the first, `limit`
    /// to a page big enough to hold every market. Public read.
    async fn get_markets(
        &self,
        market_type: Option<MarketTypeFilter>,
        page: Option<usize>,
        limit: Option<usize>,
    ) -> anyhow::Result<MarketsPage>;
    /// Public finalized trades of every market, on the market-data service's
    /// dedicated `/trades/ws` stream (unauthenticated). Frames are those of
    /// [`TplusWsClient::subscribe_trades_for_asset`], from every market.
    async fn subscribe_trades(&self) -> anyhow::Result<Self::Stream>;
    async fn subscribe_market_depth(
        &self,
        asset_id: AssetIdentifier,
    ) -> anyhow::Result<Self::Stream>;
    /// The depth stream of `asset_id` started from its book snapshot: no REST
    /// read is needed. After the welcome, a frame with `snapshot: true` is a
    /// `MarketDepthSnapshot`, the book to hold in place of any held before;
    /// every other frame is a `JsonPriceLevelUpdated` numbered the book's
    /// `sequence_number` plus one, or at the book's own number with no levels
    /// when it changes `stale` alone. A replaced book arrives as a new book
    /// snapshot: `reset` is never set on this stream. Both frames carry
    /// `timestamp_ns` and `timestamp_ms`: when the orderbook last changed a
    /// level of the book they describe, on the orderbook's clock.
    async fn subscribe_market_depth_from_snapshot(
        &self,
        asset_id: AssetIdentifier,
    ) -> anyhow::Result<Self::Stream>;
    async fn subscribe_klines(&self, asset_id: AssetIdentifier) -> anyhow::Result<Self::Stream>;
    /// The raw OMS `/stream` socket: order requests and event subscriptions together.
    /// Frames differ from the other streams: send [`crate::stream_request_frame`] and
    /// [`crate::stream_subscribe_frame`] frames, and parse every frame received as a
    /// [`shared_messages::WsEnvelope`] ([`crate::StreamMessage::from`] decodes one). For a
    /// socket that sends typed requests, waits for acks and decodes frames, open
    /// [`crate::TplusWsClient::connect_stream`] instead.
    async fn subscribe_stream(&self, _user: &dyn AccountSigner) -> anyhow::Result<Self::Stream> {
        anyhow::bail!("the unified stream is not supported by this client")
    }
}
