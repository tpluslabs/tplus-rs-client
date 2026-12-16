//! Response bodies of public OMS routes whose types are not (yet) in the public
//! message crates. Replace each with the message-crate type once one is published.
//!
//! The OMS serves every type here itself, so their docs are its OpenAPI
//! descriptions. A type doc written `cfg_attr(doc, ..)` is rustdoc-only: the OMS
//! spec gives that schema no description.

use crate::ApiErrorCode;
use oms_messages::JsonBookOrder;
use oms_messages::amend_order::AmendOrderStatus;
use oms_messages::position::PositionResponse;
use oms_messages::replace_order::ReplaceOrderStatus;
use orderbook_messages::AssetIdentifier;
use orderbook_messages::events::OrderFailureReason;
use orderbook_messages::user_order_id::UserOrderId;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[cfg_attr(doc, doc = "`GET /time`: one reading of the OMS clock.")]
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ServerTimeResponse {
    /// OMS time in nanoseconds since the Unix epoch.
    pub server_time_ns: u64,
    /// The same reading in milliseconds, rounded down.
    pub server_time_ms: u64,
}

#[cfg_attr(
    doc,
    doc = "One entry of `GET /registry/vaults`: a chain's deposit vault."
)]
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct VaultEntry {
    /// VM chain id.
    #[serde(rename = "chainId")]
    pub chain_id: u64,
    /// Tplus chain-type route: `0` EVM, `1` Solana, `2` Bitcoin.
    #[serde(rename = "routingId")]
    pub routing_id: u8,
    /// `0x`-prefixed hex of the 32-byte vault address.
    pub address: String,
}

#[cfg_attr(
    doc,
    doc = "`PATCH /account/{user_id}/sub-account/{account_index}/name`."
)]
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RenameSubAccountResponse {
    /// Index of the sub-account that was renamed.
    pub account_index: u64,
    /// Sub-account name before the rename.
    pub old_name: String,
    /// Sub-account name now in effect.
    pub new_name: String,
}

/// Per-item outcome within a batch-replace response.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BatchReplaceOrderResult {
    /// Id of the order this item replaced.
    #[schema(value_type = String)]
    pub order_id: UserOrderId,
    /// Whether the orderbook accepted (`Received`) or rejected this replace.
    pub status: ReplaceOrderStatus,
    /// Why the replace was rejected; `null` unless `status` is `Rejected`.
    pub reason: Option<OrderFailureReason>,
    /// API error code for `reason`; `null` unless `status` is `Rejected`.
    pub code: Option<ApiErrorCode>,
    /// Whether the client should retry the replace; `null` unless `status` is `Rejected`.
    pub retryable: Option<bool>,
}

#[cfg_attr(
    doc,
    doc = "`PATCH /orders/batch-replace`: one result per submitted replace."
)]
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BatchReplaceResponse {
    /// One result per submitted replace, in submission order.
    pub results: Vec<BatchReplaceOrderResult>,
}

/// Per-item outcome within a batch-amend response.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BatchAmendOrderResult {
    /// Id of the order this item amended.
    #[schema(value_type = String)]
    pub order_id: UserOrderId,
    /// Whether the orderbook accepted (`Received`) or rejected this amend.
    pub status: AmendOrderStatus,
    /// Why the amend was rejected; `null` unless `status` is `Rejected`.
    pub reason: Option<OrderFailureReason>,
    /// API error code for `reason`; `null` unless `status` is `Rejected`.
    pub code: Option<ApiErrorCode>,
    /// Whether the client should retry the amend; `null` unless `status` is `Rejected`.
    pub retryable: Option<bool>,
}

#[cfg_attr(
    doc,
    doc = "`PATCH /orders/batch-amend`: one result per submitted amend."
)]
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BatchAmendResponse {
    /// One result per submitted amend, in submission order.
    pub results: Vec<BatchAmendOrderResult>,
}

/// One page of a user's orders, with pagination metadata.
// TODO: use `Page<T>` style pagination.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, serde::Deserialize, ToSchema)]
pub struct UserOrdersPageResponse {
    /// Orders on this page.
    pub orders: Vec<JsonBookOrder>,
    /// Zero-based index of this page.
    #[schema(example = 0)]
    pub page: usize,
    /// Maximum number of orders per page.
    #[schema(example = 100)]
    pub limit: usize,
    /// Total number of orders across all pages.
    #[schema(example = 253)]
    pub total_orders: usize,
    /// Total number of pages at the current `limit`.
    #[schema(example = 3)]
    pub total_pages: usize,
    /// Number of orders actually returned on this page.
    #[schema(example = 100)]
    pub cursor_size: usize,
    /// `true` if another page follows this one.
    #[schema(example = true)]
    pub has_next_page: bool,
    /// Index of the next page, or `null` if this is the last page.
    #[schema(example = 1)]
    pub next_page: Option<usize>,
}

#[cfg_attr(
    doc,
    doc = "`GET /positions/{user_id}`: one page of the user's open positions."
)]
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UserPositionsPageResponse {
    /// The page of open positions, sorted by sub-account index, then asset id.
    pub positions: Vec<PositionResponse>,
    /// Zero-indexed page number returned.
    #[schema(example = 0)]
    pub page: usize,
    /// Maximum number of positions per page that was requested.
    #[schema(example = 100)]
    pub limit: usize,
    /// Total number of positions matching the query across all pages.
    #[schema(example = 12)]
    pub total_positions: usize,
    /// Total number of pages available for the current `limit`.
    #[schema(example = 1)]
    pub total_pages: usize,
    /// Number of positions actually returned in this page (at most `limit`).
    #[schema(example = 12)]
    pub cursor_size: usize,
    /// `true` if another page follows this one.
    #[schema(example = false)]
    pub has_next_page: bool,
    /// Page number of the next page, or `null` if this is the last page.
    #[schema(example = 1)]
    pub next_page: Option<usize>,
}

/// Which of a market's two trading fee tier lists a selected tier comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TradingFeeTierSource {
    /// The global list, placed on the user's global qualifying volume.
    Global,
    /// The market's per-asset list, placed on the user's qualifying volume in that asset.
    PerAsset,
}

/// The trading fee tier a user's margin orders pay as maker on one market.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UserMakerFeeTier {
    /// The tier list the tier comes from.
    pub source: TradingFeeTierSource,
    /// The tier's qualifying threshold: the user qualifies when the volume of `source`
    /// (`global_volume`, or the market's `asset_volume`) is at least this value. USD
    /// notional (price times quantity) with 6 decimals: `100000000000000` is 100,000,000 USD.
    #[schema(example = 100000000000000_u64)]
    pub min_rolling_volume: u64,
    /// Maker fee rate in ppm of the fill notional (`1000000` is 100%).
    #[schema(example = 0)]
    pub fee_rate_ppm: u32,
    /// Maker rebate in ppm of the fee the taker pays on the same fill (`250000` is 25%), not
    /// of the notional; `null` when the tier has no rebate.
    #[schema(example = 250000)]
    pub rebate_share_ppm: Option<u32>,
}

/// The trading fee tier a user's margin orders pay as taker on one market.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UserTakerFeeTier {
    /// The tier list the tier comes from.
    pub source: TradingFeeTierSource,
    /// The tier's qualifying threshold, as for the maker tier: USD notional with 6
    /// decimals, met when the volume of `source` is at least this value.
    #[schema(example = 100000000000000_u64)]
    pub min_rolling_volume: u64,
    /// Taker fee rate in ppm of the fill notional (`1000000` is 100%).
    #[schema(example = 150)]
    pub fee_rate_ppm: u32,
}

/// A user's trading fee tiers on one market.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UserMarketFeeTiers {
    /// The market's asset.
    #[schema(value_type = String, example = "200")]
    pub asset_id: AssetIdentifier,
    /// The user's qualifying volume in this asset, which places them on the market's
    /// per-asset tiers. USD notional with 6 decimals; `0` when none is known.
    #[schema(example = 12500000000_u64)]
    pub asset_volume: u64,
    /// Tier of the user's margin orders that fill as maker; `null` when no tier applies, and
    /// such a fill pays no maker fee.
    pub maker: Option<UserMakerFeeTier>,
    /// Tier of the user's margin orders that fill as taker; `null` when no tier applies, and
    /// such a fill pays no taker fee.
    pub taker: Option<UserTakerFeeTier>,
}

#[cfg_attr(
    doc,
    doc = "`GET /fees/user/{user_id}`: the trading fee tiers the orderbook charges the user, per market."
)]
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UserTradingFeeTiersResponse {
    /// Hex-encoded user public key.
    pub user_id: String,
    /// Whether the OMS has received the user's volumes from the clearing engine. When
    /// `false`, the volumes read `0` and the tiers are the ones a user with no volume
    /// gets, which is what the orderbook charges such a user too.
    pub volume_known: bool,
    /// Clearing engine time, in nanoseconds since the Unix epoch, of the volumes reported;
    /// `null` when `volume_known` is `false`.
    #[schema(example = 1765720800000000000_u64)]
    pub as_of_ns: Option<u64>,
    /// Whether the user is a designated market maker, who gets the last tier of each list
    /// whatever their volume.
    pub is_mm: bool,
    /// The user's global qualifying volume, which places them on the global tiers: USD
    /// notional (price times quantity) with 6 decimals, traded over the clearing engine's
    /// rolling 14-day window.
    #[schema(example = 150000000000000_u64)]
    pub global_volume: u64,
    /// One entry per market with an active orderbook, margin trading and at least one
    /// trading fee tier, sorted by asset id.
    pub markets: Vec<UserMarketFeeTiers>,
}
