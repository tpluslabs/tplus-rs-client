//! `GET /ticker/{asset_id}` and `GET /tickers` on the market-data service.

use crate::AssetIdentifier;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// A single book level: price and total size resting at that price.
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct BookLevel {
    #[musli(name = 0)]
    #[schema(value_type = String, example = "105399.75")]
    pub price: Decimal,
    #[musli(name = 1)]
    #[schema(value_type = String, example = "2.5")]
    pub size: Decimal,
}

/// The best bid and ask of a depth the market data service holds, as its top-of-book
/// streams send it.
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DepthTop {
    /// Market whose top is reported.
    #[musli(name = 0)]
    #[schema(value_type = String, example = "1")]
    pub asset_id: AssetIdentifier,
    /// Highest bid and its total size, or null when there are no bids.
    #[musli(name = 1, default, skip_encoding_if = Option::is_none)]
    pub best_bid: Option<BookLevel>,
    /// Lowest ask and its total size, or null when there are no asks.
    #[musli(name = 2, default, skip_encoding_if = Option::is_none)]
    pub best_ask: Option<BookLevel>,
    /// Time the MDS built this frame, in nanoseconds since Unix epoch.
    #[musli(name = 3)]
    pub timestamp_ns: u64,
    /// The same frame creation time in whole milliseconds since Unix epoch.
    #[musli(name = 4)]
    pub timestamp_ms: u64,
    /// When the orderbook last changed a level of the book this top is read
    /// from, on the orderbook's clock, in nanoseconds since the Unix epoch.
    /// Null while no book is held.
    #[musli(name = 5, default, skip_encoding_if = Option::is_none)]
    #[serde(default)]
    #[schema(example = 1750146943123456789u64)]
    pub book_timestamp_ns: Option<u64>,
    /// `book_timestamp_ns` in milliseconds.
    #[musli(name = 6, default, skip_encoding_if = Option::is_none)]
    #[serde(default)]
    #[schema(example = 1750146943123u64)]
    pub book_timestamp_ms: Option<u64>,
}

/// Outstanding exposure per side in asset quantity, `null` when too large to render.
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct TickerOpenInterest {
    #[musli(name = 0, default, skip_encoding_if = Option::is_none)]
    #[schema(value_type = Option<String>, example = "1234.5678")]
    pub long: Option<Decimal>,
    #[musli(name = 1, default, skip_encoding_if = Option::is_none)]
    #[schema(value_type = Option<String>, example = "1230.1234")]
    pub short: Option<Decimal>,
    /// When the clearing engine measured it, which lags the ticker's own timestamp.
    #[musli(name = 2)]
    #[schema(example = 1750146943779456128u64)]
    pub timestamp_ns: u64,
}

impl TickerOpenInterest {
    pub fn new(long: Option<Decimal>, short: Option<Decimal>, timestamp_ns: u64) -> Self {
        Self {
            long,
            short,
            timestamp_ns,
        }
    }
}

/// How far an asset's prices can be trusted, from the service's own price feeds.
#[messages_common::wire_codec]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TickerPriceState {
    /// Waiting for the first run of fresh oracle prices; orders that add risk are refused.
    #[musli(name = 0)]
    #[default]
    WarmingUp,
    /// Oracle price is fresh.
    #[musli(name = 1)]
    Ready,
    /// Oracle price is stale; orders that add risk are refused.
    #[musli(name = 2)]
    Degraded,
    /// Oracle, mark and impact prices are all stale or missing; trading and liquidations stop.
    #[musli(name = 3)]
    CircuitBreaker,
}

#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TickerResponse {
    #[musli(name = 0)]
    #[schema(example = "200", value_type = String)]
    pub asset_id: AssetIdentifier,
    #[musli(name = 1, default, skip_encoding_if = Option::is_none)]
    #[schema(value_type = Option<String>, example = "105400.25")]
    pub last_price: Option<Decimal>,
    #[musli(name = 2, default, skip_encoding_if = Option::is_none)]
    #[schema(value_type = Option<String>, example = "105350.00")]
    pub mark_price: Option<Decimal>,
    /// Last oracle price. Still reported while the oracle is stale: check `price_state`.
    #[musli(name = 3, default, skip_encoding_if = Option::is_none)]
    #[schema(value_type = Option<String>, example = "105360.00")]
    pub index_price: Option<Decimal>,
    /// Whether the asset's prices are fresh enough to trade on.
    #[musli(name = 4)]
    pub price_state: TickerPriceState,
    /// Highest resting bid (price + size).
    #[musli(name = 5, default, skip_encoding_if = Option::is_none)]
    pub best_bid: Option<BookLevel>,
    /// Lowest resting ask (price + size).
    #[musli(name = 6, default, skip_encoding_if = Option::is_none)]
    pub best_ask: Option<BookLevel>,
    /// Outstanding exposure per side, `null` until the market first reports it.
    #[musli(name = 7, default, skip_encoding_if = Option::is_none)]
    pub open_interest: Option<TickerOpenInterest>,
    #[musli(name = 8)]
    #[schema(value_type = String, example = "1234.5678")]
    pub volume_24h: Decimal,
    #[musli(name = 9, default, skip_encoding_if = Option::is_none)]
    #[schema(value_type = Option<String>, example = "106000.00")]
    pub high_24h: Option<Decimal>,
    #[musli(name = 10, default, skip_encoding_if = Option::is_none)]
    #[schema(value_type = Option<String>, example = "104000.00")]
    pub low_24h: Option<Decimal>,
    #[musli(name = 11, default, skip_encoding_if = Option::is_none)]
    #[schema(value_type = Option<String>, example = "400.25")]
    pub price_change_24h: Option<Decimal>,
    #[musli(name = 12, default, skip_encoding_if = Option::is_none)]
    #[schema(value_type = Option<String>, example = "1.25")]
    pub price_change_pct_24h: Option<Decimal>,
    #[musli(name = 13)]
    #[schema(example = 1750146943779456128u64)]
    pub timestamp_ns: u64,
    /// When the orderbook last changed a level of the book `best_bid` and
    /// `best_ask` are read from, on the orderbook's clock, in nanoseconds
    /// since the Unix epoch. Null while no book is held.
    #[musli(name = 14, default, skip_encoding_if = Option::is_none)]
    #[serde(default)]
    #[schema(example = 1750146943123456789u64)]
    pub book_timestamp_ns: Option<u64>,
}
