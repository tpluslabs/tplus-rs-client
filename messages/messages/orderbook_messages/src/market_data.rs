mod history;
mod models;

pub use history::{HistoricalUserOrder, HistoricalUserTrade};
pub use models::{
    PublicKlinesPage, PublicTicker, PublicTickerOpenInterest, PublicTimebar, PublicTrade,
};

use crate::interval::Interval;
use crate::json::{map_as_vec, map_as_vec_rev, map_from_vec};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::str::FromStr;
use utoipa::ToSchema;

/// Query for a page of klines. Every field is optional; [`Default`] is the newest page
/// of stored bars.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct TimebarQuery {
    /// Newest instant to cover; defaults to the time the request is served. The candlestick
    /// holding it is returned whole, so a coarse interval can include activity after it.
    pub end_timestamp_ns: Option<u64>,
    /// Zero-based. Defaults to 0.
    pub page: Option<usize>,
    /// Bars per page. Defaults to 100, clamped by the serving side's ceiling.
    pub limit: Option<usize>,
    /// Bucket width to fold into. Defaults to the stored base width (no folding).
    /// Also accepted as `resolution`, what a TradingView datafeed calls this.
    #[serde(alias = "resolution", deserialize_with = "optional_interval")]
    pub interval: Option<Interval>,
}

impl TimebarQuery {
    pub fn at(interval: Interval) -> Self {
        Self {
            interval: Some(interval),
            ..Default::default()
        }
    }

    pub fn ending_at(end_timestamp_ns: u64) -> Self {
        Self {
            end_timestamp_ns: Some(end_timestamp_ns),
            ..Default::default()
        }
    }
}

/// Query strings carry the interval as free text, so it parses via `FromStr`.
fn optional_interval<'de, D>(deserializer: D) -> Result<Option<Interval>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Option::<String>::deserialize(deserializer)?;
    match raw.as_deref().map(str::trim) {
        None | Some("") => Ok(None),
        Some(token) => Interval::from_str(token)
            .map(Some)
            .map_err(serde::de::Error::custom),
    }
}

#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Clone, Serialize, Deserialize, Eq, PartialEq, Debug, ToSchema)]
pub struct Timebar {
    #[musli(name = 0)]
    #[schema(value_type = String, example = "105040.25")]
    pub open: Decimal,

    #[musli(name = 1)]
    #[schema(value_type = String, example = "105180.50")]
    pub close: Decimal,

    #[musli(name = 2)]
    #[schema(value_type = String, example = "105040.00")]
    pub low: Decimal,

    #[musli(name = 3)]
    #[schema(value_type = String, example = "105180.50")]
    pub high: Decimal,

    #[musli(name = 4)]
    #[schema(value_type = String, example = "45500.00")]
    pub volume: Decimal,

    /// Timebar open timestamp in nanoseconds
    #[musli(name = 5)]
    #[schema(example = 1750146943000000000u64)]
    pub open_timestamp_ns: u64,

    /// Timebar close timestamp in nanoseconds
    #[musli(name = 6)]
    #[schema(example = 1750146944000000000u64)]
    pub close_timestamp_ns: u64,
}

#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Default, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct MarketDepthSnapshot {
    #[musli(name = 0)]
    #[serde(serialize_with = "map_as_vec")]
    #[serde(deserialize_with = "map_from_vec")]
    #[schema(value_type = [(String, String)], example = "[[\"0.00500000\",\"0.00100000\"]]")]
    /// Ask levels as `[price, quantity]` decimal-string pairs, lowest price first.
    pub asks: BTreeMap<Decimal, Decimal>,
    #[musli(name = 1)]
    #[serde(serialize_with = "map_as_vec_rev")]
    #[serde(deserialize_with = "map_from_vec")]
    #[schema(value_type = [(String, String)], example = "[[\"0.00400000\",\"0.00100000\"], [\"0.00300000\",\"0.00200000\"]]")]
    /// Bid levels as `[price, quantity]` decimal-string pairs, highest price first.
    pub bids: BTreeMap<Decimal, Decimal>,
    #[musli(name = 2)]
    pub sequence_number: u64,
    /// The depth may not reflect the book: present when true, omitted
    /// otherwise. A reset replaces the depth whole and clears this; until
    /// then, treat the depth as unreliable.
    #[musli(name = 3, default)]
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stale: bool,
    /// When the orderbook last changed a level of the book that this depth
    /// describes, on the orderbook's clock, in nanoseconds since the Unix
    /// epoch: the time of the book served, not of the reply. Null while no
    /// book is held.
    #[musli(name = 4, default, skip_encoding_if = Option::is_none)]
    #[serde(default)]
    #[schema(example = 1750146943123456789u64)]
    pub timestamp_ns: Option<u64>,
    /// `timestamp_ns` in milliseconds.
    #[musli(name = 5, default, skip_encoding_if = Option::is_none)]
    #[serde(default)]
    #[schema(example = 1750146943123u64)]
    pub timestamp_ms: Option<u64>,
}
