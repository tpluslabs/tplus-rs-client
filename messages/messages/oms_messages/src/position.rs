//! Public wire model for the OMS `/positions/ws/{user_id}` stream (and the
//! REST position responses, which embed [`PositionResponse`]).
//!
//! The OMS producer imports these types directly, keeping the Rust client and
//! server on one definition even as new position fields are added.

use crate::account_stats::NettingAllocationInfo;
use orderbook_messages::asset_index::AssetIdentifier;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Position side: long or short
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum PositionSide {
    Long,
    Short,
    Closed,
}

/// What a position row reports: a margin position, or a spot balance held in
/// a trading account.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, ToSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum PositionKind {
    Margin,
    Spot,
}

/// Event broadcast when a user's positions change (triggered by CE inventory updates).
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PositionUpdate {
    /// User public key, 64 lowercase hex chars (no 0x prefix)
    #[schema(example = "eb886a56f9f0efa64432678cebf1270e9314a758e6eb697a606202a451e3e82e")]
    pub user_id: String,
    /// Current positions for the user
    pub positions: Vec<PositionResponse>,
    /// Server timestamp in nanoseconds
    #[schema(example = 1750146943779456128u64)]
    pub timestamp_ns: u64,
}

#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PositionResponse {
    /// Asset identifier for this position
    #[schema(example = "200", value_type = String)]
    pub asset_id: AssetIdentifier,
    /// Sub-account index (1 = margin, 2+ = isolated); never 0, the Funding account, which holds no positions
    #[schema(example = 1)]
    pub sub_account_index: u64,
    /// Human-readable sub-account name
    #[schema(example = "Based Whale")]
    pub name: String,
    /// Position side: "long" or "short"
    #[schema(example = "long")]
    pub side: PositionSide,
    /// "margin" for a margin position, "spot" for a spot balance. A spot row
    /// is a long with no quote credits or quote liabilities, and an
    /// asset can have both rows in one sub-account.
    #[schema(example = "margin")]
    pub kind: PositionKind,
    /// Absolute position size in human-readable decimal
    #[schema(value_type = String, example = "1.5")]
    pub size: Decimal,
    /// VWAP entry price from finalized trade fills, or balance-ratio
    /// approximation if no trade history is available (e.g. after OMS restart).
    #[schema(value_type = Option<String>, example = "105000.00")]
    pub entry_price: Option<Decimal>,
    /// Current mark price from the price manager
    #[schema(value_type = Option<String>, example = "105350.00")]
    pub mark_price: Option<Decimal>,
    /// Unrealized PnL for the full position. Null when a tracked entry price covers fewer units or the opposite side.
    #[schema(value_type = Option<String>, example = "525.00")]
    pub unrealized_pnl: Option<Decimal>,
    /// Estimated position margin consumption using current risk params.
    #[schema(value_type = Option<String>, example = "3750.00")]
    pub margin: Option<Decimal>,
    /// Position leverage = notional / margin. None when margin is unavailable.
    /// Always 1 for a spot row.
    #[schema(value_type = Option<String>, example = "4.0")]
    pub leverage: Option<Decimal>,
    /// Estimated price at which this position would trigger liquidation.
    /// OMS-side estimate (includes XVM allocation effects); an
    /// approximation, not the CE's authoritative solvency calculation.
    #[schema(value_type = Option<String>, example = "98000.00")]
    pub liquidation_price: Option<Decimal>,
    /// Raw base asset credits in human-readable decimal
    #[schema(value_type = String, example = "1.5")]
    pub base_credits: Decimal,
    /// Raw base asset liabilities in human-readable decimal
    #[schema(value_type = String, example = "0.0")]
    pub base_liabilities: Decimal,
    /// Raw quote credits in human-readable decimal
    #[schema(value_type = String, example = "0.0")]
    pub quote_credits: Decimal,
    /// Raw quote liabilities in human-readable decimal
    #[schema(value_type = String, example = "157500.0")]
    pub quote_liabilities: Decimal,
    /// Quantity of this position paired away by asset netting, in asset
    /// units. Absent when nothing nets it. An asset's offset on one side goes
    /// to its margin row first, up to the row's size, then to its spot row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>, example = "5.0")]
    pub netting_offset: Option<Decimal>,
    /// Shared-allowance offsets the sub-account holds in this position's
    /// netting basket, per venue asset. Empty when it holds none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub netting_allocations: Vec<NettingAllocationInfo>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// v0 `PositionUpdate` fixture round-trips: a long position with every
    /// optional field present, a short position with every optional field
    /// explicitly `null`, a closed position (per `quote_position`'s
    /// compute rules: zero size/base credits/liabilities, only `unrealized_pnl`
    /// set) and a spot row all deserialize and re-serialize back to the same JSON.
    #[test]
    fn position_update_fixture_round_trips() {
        let fixture = json!({
            "user_id": "eb886a56f9f0efa64432678cebf1270e9314a758e6eb697a606202a451e3e82e",
            "positions": [
                {
                    "asset_id": "200",
                    "sub_account_index": 1,
                    "name": "Margin",
                    "side": "long",
                    "kind": "margin",
                    "size": "1.5",
                    "entry_price": "105000.00",
                    "mark_price": "105350.00",
                    "unrealized_pnl": "525.00",
                    "margin": "3750.00",
                    "leverage": "4.0",
                    "liquidation_price": "98000.00",
                    "base_credits": "1.5",
                    "base_liabilities": "0.0",
                    "quote_credits": "0.0",
                    "quote_liabilities": "157500.0"
                },
                {
                    "asset_id": "201",
                    "sub_account_index": 0,
                    "name": "Main",
                    "side": "short",
                    "kind": "margin",
                    "size": "2.0",
                    "entry_price": null,
                    "mark_price": null,
                    "unrealized_pnl": null,
                    "margin": null,
                    "leverage": null,
                    "liquidation_price": null,
                    "base_credits": "0.0",
                    "base_liabilities": "2.0",
                    "quote_credits": "210000.0",
                    "quote_liabilities": "0.0"
                },
                {
                    "asset_id": "202",
                    "sub_account_index": 0,
                    "name": "Main",
                    "side": "closed",
                    "kind": "margin",
                    "size": "0",
                    "entry_price": null,
                    "mark_price": null,
                    "unrealized_pnl": "12.5",
                    "margin": null,
                    "leverage": null,
                    "liquidation_price": null,
                    "base_credits": "0",
                    "base_liabilities": "0",
                    "quote_credits": "0.0",
                    "quote_liabilities": "0.0"
                },
                {
                    "asset_id": "203",
                    "sub_account_index": 2,
                    "name": "Example",
                    "side": "long",
                    "kind": "spot",
                    "size": "5.0",
                    "entry_price": null,
                    "mark_price": "1450.00",
                    "unrealized_pnl": null,
                    "margin": "145.00",
                    "leverage": "1",
                    "liquidation_price": null,
                    "base_credits": "5.0",
                    "base_liabilities": "0.0",
                    "quote_credits": "0.0",
                    "quote_liabilities": "0.0"
                }
            ],
            "timestamp_ns": 1750146943779456128u64
        });

        let update: PositionUpdate = serde_json::from_value(fixture.clone()).unwrap();
        assert_eq!(update.positions.len(), 4);
        assert_eq!(update.positions[0].side, PositionSide::Long);
        assert_eq!(update.positions[1].side, PositionSide::Short);
        assert_eq!(update.positions[2].side, PositionSide::Closed);
        assert_eq!(update.positions[3].kind, PositionKind::Spot);

        let re_encoded = serde_json::to_value(&update).unwrap();
        assert_eq!(re_encoded, fixture);

        let empty_fixture = json!({
            "user_id": "eb886a56f9f0efa64432678cebf1270e9314a758e6eb697a606202a451e3e82e",
            "positions": [],
            "timestamp_ns": 1750146943900000000u64
        });
        let empty_update: PositionUpdate = serde_json::from_value(empty_fixture.clone()).unwrap();
        assert!(empty_update.positions.is_empty());
        assert_eq!(serde_json::to_value(&empty_update).unwrap(), empty_fixture);
    }
}
