//! Pre-trade intent signals: what a user is looking at and how much of it they
//! are contemplating trading, reported by the frontend and relayed to designated
//! market makers as a short-window aggregate.
//!
//! The point of the aggregate is that designated market makers learn about
//! demand without learning whose it is. Reports are keyed by `(user, asset)`
//! server-side purely so a user who revises a figure replaces their own previous
//! one; the identity never reaches [`IntentAggregateUpdate`].

use orderbook_messages::asset_index::AssetIdentifier;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// A user's *current* interest in one asset, replacing whatever they last
/// reported for it.
///
/// Replace, not accumulate: a user who reports `5` and then `10` has moved to
/// `10`, and the aggregate moves by `+5`, not `+15`. Reporting
/// `watching: false` with `quantity: 0` withdraws them from the asset entirely.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct IntentReport {
    /// Asset the user is looking at.
    #[schema(value_type = String, example = "200")]
    pub asset_id: AssetIdentifier,
    /// Whether the user currently has this market open in front of them.
    pub watching: bool,
    /// How much of the asset the user is contemplating trading right now, in
    /// human-readable units. Zero means "no size in mind" — the user may still
    /// be `watching`. Digits past the 18th decimal are dropped.
    ///
    /// Direction is deliberately absent: this is demand-for-liquidity, not an
    /// order, and it is not matched, reserved against, or margin-checked.
    #[schema(value_type = String, example = "1.5")]
    pub quantity: Decimal,
}

/// Response body of `POST /intent` (202 Accepted): the report is recorded. Always the empty
/// JSON object `{}`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct IntentReportResponse {}

/// One asset's aggregate movement over a flush window, published to designated
/// market makers.
///
/// Both the deltas and the running totals are sent. The totals make sending the
/// current state on connect unnecessary: a designated market maker that joins
/// mid-session has absolute state for an asset as soon as that asset next moves.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct IntentAggregateUpdate {
    /// Asset this aggregate is for.
    #[schema(value_type = String, example = "200")]
    pub asset_id: AssetIdentifier,
    /// Change in the number of users watching, over this window. Signed:
    /// users leaving make it negative.
    #[schema(example = -2)]
    pub watchers_delta: i64,
    /// Change in contemplated quantity over this window. Signed, and it is a
    /// net figure: one user going 5 -> 10 while another withdraws 10 nets -5.
    #[schema(value_type = String, example = "-5.0")]
    pub quantity_delta: Decimal,
    /// Users watching this asset once this window is applied.
    #[schema(example = 12)]
    pub watchers: u64,
    /// Total contemplated quantity once this window is applied.
    #[schema(value_type = String, example = "340.0")]
    pub quantity: Decimal,
    /// End of the flush window that produced this update (ns since the Unix epoch).
    #[schema(example = 1750146943779456128u64)]
    pub window_end_ns: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_intent_report_response_is_the_empty_object() {
        assert_eq!(
            serde_json::to_string(&IntentReportResponse::default()).unwrap(),
            "{}"
        );
        let response: IntentReportResponse = serde_json::from_value(json!({})).unwrap();
        assert_eq!(serde_json::to_value(response).unwrap(), json!({}));
    }
}
