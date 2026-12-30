//! Public response/query models for `GET /funding-rate/{asset_id}` and
//! `GET /funding-rate/history`.
//!
//! The OMS producer imports these types directly, keeping the Rust client and
//! server on one definition for the wire format and generated OpenAPI schema.

use orderbook_messages::asset_index::AssetIdentifier;
use rust_decimal::Decimal;
use serde::de::Error as _;
use serde::{Deserialize, Serialize};
use std::str::FromStr;
use utoipa::ToSchema;

#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct FundingRateResponse {
    /// Market asset identifier.
    #[musli(name = 0)]
    #[schema(example = "200", value_type = String)]
    pub asset_id: AssetIdentifier,
    /// Latest current funding rate computed from Interest Engine state. This can update between actual funding payments.
    #[musli(name = 1)]
    #[schema(value_type = String, example = "0.00125")]
    pub rate: Decimal,
    /// Asset borrow rate received with the funding snapshot.
    #[musli(name = 2)]
    #[schema(value_type = String, example = "0.00075")]
    pub borrow_rate: Decimal,
    /// Quote borrow rate received with the funding snapshot.
    #[musli(name = 3)]
    #[schema(value_type = String, example = "0.00025")]
    pub quote_borrow_rate: Decimal,
    /// Estimated asset lending (supply) rate. `borrow_rate` is the borrow
    /// rate borrowers pay; suppliers earn `borrow_rate * min(borrowed, supplied)
    /// / supplied` from protocol-wide aggregates (`ProtocolValues`). `null` if
    /// protocol values are unavailable. An estimate only (per-user solvency caps
    /// omitted).
    #[musli(name = 4, default, skip_encoding_if = Option::is_none)]
    #[schema(value_type = Option<String>, example = "0.00037")]
    pub lending_rate: Option<Decimal>,
    /// Estimated USD (quote) lending rate for this market, using
    /// `quote_borrow_rate` and protocol-wide USD spot supply. Same formula
    /// and caveats as `lending_rate`.
    #[musli(name = 5, default, skip_encoding_if = Option::is_none)]
    #[schema(value_type = Option<String>, example = "0.00012")]
    pub quote_lending_rate: Option<Decimal>,
    /// Timestamp when this funding rate was recorded.
    #[musli(name = 6)]
    #[schema(example = 1750146943779456128u64)]
    pub timestamp_ns: u64,
    /// Scheduled timestamp for the next funding interval.
    #[musli(name = 7)]
    #[schema(example = 1750150543779456128u64)]
    pub next_funding_timestamp_ns: u64,
    /// Previously applied funding rate for this market, if known.
    #[musli(name = 8, default, skip_encoding_if = Option::is_none)]
    #[schema(value_type = Option<String>, example = "0.00100")]
    pub previous_funding_rate: Option<Decimal>,
    /// Timestamp for the previously applied funding rate, if known.
    #[musli(name = 9, default, skip_encoding_if = Option::is_none)]
    #[schema(example = 1750143343779456128u64)]
    pub previous_timestamp_ns: Option<u64>,
    /// Mark price captured near funding snapshot time.
    #[musli(name = 10, default, skip_encoding_if = Option::is_none)]
    #[schema(value_type = Option<String>, example = "105350.00")]
    pub mark_price_at_funding: Option<Decimal>,
}

/// Timestamp filters use half-open interval semantics:
/// `start_timestamp_ns <= timestamp_ns < end_timestamp_ns`.
#[derive(Debug, Clone, Deserialize)]
pub struct FundingRateHistoryQuery {
    /// Optional asset filter. When omitted, returns all assets.
    #[serde(default, deserialize_with = "deserialize_optional_asset_identifier")]
    pub asset_id: Option<AssetIdentifier>,
    /// Inclusive lower bound (nanoseconds).
    pub start_timestamp_ns: Option<u64>,
    /// Exclusive upper bound (nanoseconds).
    pub end_timestamp_ns: Option<u64>,
    /// Zero-based page number (default: 0).
    pub page: Option<usize>,
    /// Items per page (default: 100, clamped to 1..=1000).
    pub limit: Option<usize>,
}

fn deserialize_optional_asset_identifier<'de, D>(
    deserializer: D,
) -> Result<Option<AssetIdentifier>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Option::<String>::deserialize(deserializer)?;
    raw.map(|s| AssetIdentifier::from_str(&s).map_err(D::Error::custom))
        .transpose()
}

/// One page of funding-rate history entries, newest first.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct FundingRateHistoryPage {
    pub items: Vec<FundingRateResponse>,
    #[serde(flatten)]
    pub meta: shared_messages::PageMeta,
}
