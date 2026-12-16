//! Public market-data JSON models shared by the market data service and the Rust client.
//! Wire messages and persisted records keep their native types.

use super::Timebar;
use crate::ticker::{BookLevel, TickerOpenInterest, TickerPriceState, TickerResponse};
use crate::trade_id::TradeId;
use crate::{AssetIdentifier, Trade, TradeStatus};
use rust_decimal::Decimal;
use serde::{Deserialize, Deserializer, Serialize};
use utoipa::ToSchema;

fn milliseconds(timestamp_ns: u64) -> u64 {
    timestamp_ns.checked_div(1_000_000).unwrap_or_default()
}

/// Public trade with nanosecond and whole-millisecond timestamps.
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
#[serde(from = "TradeInput")]
pub struct PublicTrade {
    /// Market whose trade is reported.
    #[schema(value_type = String, example = "200")]
    pub asset_id: AssetIdentifier,
    /// Identifier of the trade.
    #[schema(value_type = u64)]
    pub trade_id: TradeId,
    /// Price at which the trade executed.
    #[schema(value_type = String)]
    pub price: Decimal,
    /// Asset quantity traded.
    #[schema(value_type = String)]
    pub quantity: Decimal,
    /// Trade timestamp in nanoseconds since Unix epoch.
    pub timestamp_ns: u64,
    /// Trade timestamp in milliseconds since Unix epoch, rounded down.
    pub timestamp_ms: u64,
    /// Whether the buyer supplied the resting order.
    pub buyer_is_maker: bool,
    /// Whether the trade is confirmed, finalized or rolled back.
    pub status: TradeStatus,
    /// Whether the taker order was a forced-liquidation order.
    pub is_liquidation: bool,
    /// Whether the trade is marked as auto-deleveraging.
    pub is_auto_deleverage: bool,
}

impl From<&Trade> for PublicTrade {
    fn from(trade: &Trade) -> Self {
        let Trade {
            asset_id,
            trade_id,
            price,
            quantity,
            timestamp_ns,
            buyer_is_maker,
            status,
            is_liquidation,
            is_auto_deleverage,
        } = trade;
        Self {
            asset_id: *asset_id,
            trade_id: *trade_id,
            price: *price,
            quantity: *quantity,
            timestamp_ns: *timestamp_ns,
            timestamp_ms: milliseconds(*timestamp_ns),
            buyer_is_maker: *buyer_is_maker,
            status: *status,
            is_liquidation: *is_liquidation,
            is_auto_deleverage: *is_auto_deleverage,
        }
    }
}

#[derive(Deserialize)]
struct TradeInput {
    #[serde(flatten)]
    trade: Trade,
    timestamp_ms: Option<u64>,
}

impl From<TradeInput> for PublicTrade {
    fn from(input: TradeInput) -> Self {
        let mut trade = Self::from(&input.trade);
        trade.timestamp_ms = input.timestamp_ms.unwrap_or(trade.timestamp_ms);
        trade
    }
}

/// Public candlestick with timestamps in nanoseconds and whole milliseconds.
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(from = "TimebarInput")]
pub struct PublicTimebar {
    /// First price in the candlestick.
    #[schema(value_type = String)]
    pub open: Decimal,
    /// Last price in the candlestick.
    #[schema(value_type = String)]
    pub close: Decimal,
    /// Lowest price in the candlestick.
    #[schema(value_type = String)]
    pub low: Decimal,
    /// Highest price in the candlestick.
    #[schema(value_type = String)]
    pub high: Decimal,
    /// Asset quantity traded during the candlestick.
    #[schema(value_type = String)]
    pub volume: Decimal,
    /// Open timestamp in nanoseconds since Unix epoch.
    pub open_timestamp_ns: u64,
    /// Close timestamp in nanoseconds since Unix epoch.
    pub close_timestamp_ns: u64,
    /// Open timestamp in milliseconds since Unix epoch, rounded down.
    pub open_timestamp_ms: u64,
    /// Close timestamp in milliseconds since Unix epoch, rounded down.
    pub close_timestamp_ms: u64,
}

impl From<&Timebar> for PublicTimebar {
    fn from(bar: &Timebar) -> Self {
        let Timebar {
            open,
            close,
            low,
            high,
            volume,
            open_timestamp_ns,
            close_timestamp_ns,
        } = bar;
        Self {
            open: *open,
            close: *close,
            low: *low,
            high: *high,
            volume: *volume,
            open_timestamp_ns: *open_timestamp_ns,
            close_timestamp_ns: *close_timestamp_ns,
            open_timestamp_ms: milliseconds(*open_timestamp_ns),
            close_timestamp_ms: milliseconds(*close_timestamp_ns),
        }
    }
}

#[derive(Deserialize)]
struct TimebarInput {
    #[serde(flatten)]
    timebar: Timebar,
    open_timestamp_ms: Option<u64>,
    close_timestamp_ms: Option<u64>,
}

impl From<TimebarInput> for PublicTimebar {
    fn from(input: TimebarInput) -> Self {
        let mut bar = Self::from(&input.timebar);
        bar.open_timestamp_ms = input.open_timestamp_ms.unwrap_or(bar.open_timestamp_ms);
        bar.close_timestamp_ms = input.close_timestamp_ms.unwrap_or(bar.close_timestamp_ms);
        bar
    }
}

/// Public candlestick page, including the optional history truncation boundary.
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, Serialize, ToSchema)]
#[schema(as = KlinesPage)]
pub struct PublicKlinesPage<I = Vec<PublicTimebar>> {
    /// Candlesticks in the requested page.
    #[schema(value_type = Vec<PublicTimebar>)]
    pub items: I,
    /// Whether an older page exists.
    pub has_next_page: bool,
    /// Index of the next page, or null when this is the last page.
    pub next_page: Option<usize>,
    /// Oldest instant covered after a scan was truncated, in nanoseconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub truncated_before_ns: Option<u64>,
    /// The same optional truncation boundary in milliseconds, rounded down.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub truncated_before_ms: Option<u64>,
}

impl<I> PublicKlinesPage<I> {
    pub fn new(
        items: I,
        has_next_page: bool,
        next_page: Option<usize>,
        truncated_before_ns: Option<u64>,
    ) -> Self {
        Self {
            items,
            has_next_page,
            next_page,
            truncated_before_ns,
            truncated_before_ms: truncated_before_ns.map(milliseconds),
        }
    }
}

#[derive(Deserialize)]
struct KlinesPageInput {
    items: Vec<PublicTimebar>,
    has_next_page: bool,
    next_page: Option<usize>,
    truncated_before_ns: Option<u64>,
    truncated_before_ms: Option<u64>,
}

impl<'de> Deserialize<'de> for PublicKlinesPage {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let input = KlinesPageInput::deserialize(deserializer)?;
        let mut page = Self::new(
            input.items,
            input.has_next_page,
            input.next_page,
            input.truncated_before_ns,
        );
        page.truncated_before_ms = input.truncated_before_ms.or(page.truncated_before_ms);
        Ok(page)
    }
}

/// Ticker open interest with its own measurement timestamp in both units.
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
#[serde(from = "InterestInput")]
pub struct PublicTickerOpenInterest {
    /// Long-side outstanding quantity, or null when unavailable.
    #[schema(value_type = Option<String>)]
    pub long: Option<Decimal>,
    /// Short-side outstanding quantity, or null when unavailable.
    #[schema(value_type = Option<String>)]
    pub short: Option<Decimal>,
    /// Measurement timestamp in nanoseconds since Unix epoch.
    pub timestamp_ns: u64,
    /// Measurement timestamp in milliseconds since Unix epoch, rounded down.
    pub timestamp_ms: u64,
}

impl From<&TickerOpenInterest> for PublicTickerOpenInterest {
    fn from(interest: &TickerOpenInterest) -> Self {
        let TickerOpenInterest {
            long,
            short,
            timestamp_ns,
        } = interest;
        Self {
            long: *long,
            short: *short,
            timestamp_ns: *timestamp_ns,
            timestamp_ms: milliseconds(*timestamp_ns),
        }
    }
}

#[derive(Deserialize)]
struct InterestInput {
    #[serde(flatten)]
    interest: TickerOpenInterest,
    timestamp_ms: Option<u64>,
}

impl From<InterestInput> for PublicTickerOpenInterest {
    fn from(input: InterestInput) -> Self {
        let mut interest = Self::from(&input.interest);
        interest.timestamp_ms = input.timestamp_ms.unwrap_or(interest.timestamp_ms);
        interest
    }
}

/// Public ticker. Open-interest time comes from its own measurement.
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
#[serde(from = "TickerInput")]
#[schema(as = TickerResponse)]
pub struct PublicTicker {
    #[schema(value_type = String, example = "1")]
    pub asset_id: AssetIdentifier,
    #[schema(value_type = Option<String>, example = "105400.25")]
    pub last_price: Option<Decimal>,
    #[schema(value_type = Option<String>, example = "105350.00")]
    pub mark_price: Option<Decimal>,
    /// Last oracle price, retained while stale; check `price_state` before using it.
    #[schema(value_type = Option<String>, example = "105360.00")]
    pub index_price: Option<Decimal>,
    /// Whether the market's price feeds are fresh enough to trade on.
    pub price_state: TickerPriceState,
    /// Highest resting bid, with its price and total size; null when there are no bids.
    pub best_bid: Option<BookLevel>,
    /// Lowest resting ask, with its price and total size; null when there are no asks.
    pub best_ask: Option<BookLevel>,
    /// Outstanding exposure per side and its measurement time; null until the first report.
    pub open_interest: Option<PublicTickerOpenInterest>,
    #[schema(value_type = String, example = "1234.5678")]
    pub volume_24h: Decimal,
    #[schema(value_type = Option<String>, example = "106000.00")]
    pub high_24h: Option<Decimal>,
    #[schema(value_type = Option<String>, example = "104000.00")]
    pub low_24h: Option<Decimal>,
    #[schema(value_type = Option<String>, example = "400.25")]
    pub price_change_24h: Option<Decimal>,
    #[schema(value_type = Option<String>, example = "1.25")]
    pub price_change_pct_24h: Option<Decimal>,
    #[schema(example = 1750146943779456128u64)]
    pub timestamp_ns: u64,
    /// Ticker timestamp in milliseconds since the Unix epoch, rounded down.
    pub timestamp_ms: u64,
    /// When the orderbook last changed a level of the book `best_bid` and
    /// `best_ask` are read from, on the orderbook's clock, in nanoseconds
    /// since the Unix epoch. Null while no book is held.
    #[schema(example = 1750146943123456789u64)]
    pub book_timestamp_ns: Option<u64>,
    /// `book_timestamp_ns` in milliseconds.
    #[schema(example = 1750146943123u64)]
    pub book_timestamp_ms: Option<u64>,
}

impl From<&TickerResponse> for PublicTicker {
    fn from(ticker: &TickerResponse) -> Self {
        let TickerResponse {
            asset_id,
            last_price,
            mark_price,
            index_price,
            price_state,
            best_bid,
            best_ask,
            open_interest,
            volume_24h,
            high_24h,
            low_24h,
            price_change_24h,
            price_change_pct_24h,
            timestamp_ns,
            book_timestamp_ns,
        } = ticker;
        Self {
            asset_id: *asset_id,
            last_price: *last_price,
            mark_price: *mark_price,
            index_price: *index_price,
            price_state: *price_state,
            best_bid: *best_bid,
            best_ask: *best_ask,
            open_interest: open_interest.as_ref().map(PublicTickerOpenInterest::from),
            volume_24h: *volume_24h,
            high_24h: *high_24h,
            low_24h: *low_24h,
            price_change_24h: *price_change_24h,
            price_change_pct_24h: *price_change_pct_24h,
            timestamp_ns: *timestamp_ns,
            timestamp_ms: milliseconds(*timestamp_ns),
            book_timestamp_ns: *book_timestamp_ns,
            book_timestamp_ms: book_timestamp_ns.map(milliseconds),
        }
    }
}

#[derive(Deserialize)]
struct TickerInput {
    #[serde(flatten)]
    ticker: TickerResponse,
    open_interest: Option<PublicTickerOpenInterest>,
    timestamp_ms: Option<u64>,
}

impl From<TickerInput> for PublicTicker {
    fn from(input: TickerInput) -> Self {
        let mut ticker = Self::from(&input.ticker);
        ticker.open_interest = input.open_interest;
        ticker.timestamp_ms = input.timestamp_ms.unwrap_or(ticker.timestamp_ms);
        ticker
    }
}
