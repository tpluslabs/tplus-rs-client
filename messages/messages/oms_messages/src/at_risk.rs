//! Payload of the OMS `/liquidation/at_risk/ws` stream.
//!
//! The liquidator owns the margin-monitor liquidation/ADL loops; the OMS keeps
//! the user-facing WebSocket surface. After each margin scan the liquidator
//! publishes the market-wide at-risk aggregates on the `oms` topic and OMS
//! instances relay them verbatim to their `/liquidation/at_risk/ws` clients.
//!
//! This is a market-wide, per-asset aggregate stream, not per-user. Each event
//! contains one aggregate per asset scanned, across *all* users; it carries no
//! user or account identifier, so there is nothing to filter by. There is no
//! snapshot sent on connect and no removal event for an asset omitted from a
//! later batch: a consumer must treat a later-missing asset as merely absent
//! from that batch, not as removed or closed.

use orderbook_messages::AssetIdentifier;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Aggregated liquidation prices across multiple account
///
/// Note:
/// - Exact for isolated-asset
/// - Estimate for cross-asset (exact liquidation price depends on shape of market move)
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct LiquidationPriceEstimate {
    /// Average price
    #[musli(name = 0)]
    #[schema(value_type = String, example = "125.3")]
    pub average_price: Decimal,
    /// Min price
    #[musli(name = 1)]
    #[schema(value_type = String, example = "115.9")]
    pub min_price: Decimal,
    /// Max price
    #[musli(name = 2)]
    #[schema(value_type = String, example = "134.2")]
    pub max_price: Decimal,
}

/// Aggregated per-asset netting picture across the scanned at-risk accounts.
/// Quantities are sums; the rates are the table's, identical for every account.
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct AtRiskNetting {
    /// Summed pre-netting long quantity: residual plus offset.
    #[musli(name = 0)]
    #[schema(value_type = String, example = "1.0")]
    pub gross_long: Decimal,
    /// Summed pre-netting short quantity.
    #[musli(name = 1)]
    #[schema(value_type = String, example = "1.0")]
    pub gross_short: Decimal,
    /// Summed long quantity the offsets consumed.
    #[musli(name = 2)]
    #[schema(value_type = String, example = "0.95")]
    pub offset_long: Decimal,
    /// Summed short quantity the offsets consumed.
    #[musli(name = 3)]
    #[schema(value_type = String, example = "0.95")]
    pub offset_short: Decimal,
    /// Summed long quantity the offsets left behind -- what liquidation would
    /// actually trade, and what the price estimates are computed on.
    #[musli(name = 4)]
    #[schema(value_type = String, example = "0.05")]
    pub residual_long: Decimal,
    /// Summed short quantity the offsets left behind.
    #[musli(name = 5)]
    #[schema(value_type = String, example = "0.05")]
    pub residual_short: Decimal,
    /// Summed closeout charged on the consumed legs, in quote value.
    #[musli(name = 6)]
    #[schema(value_type = String, example = "7.6")]
    pub closeout: Decimal,
    /// The native row's residual `r` in effect (ppm), `null` without a row.
    #[musli(name = 7, default, skip_encoding_if = Option::is_none)]
    pub residual_ppm: Option<u32>,
    /// The native row's closeout cost `c` in effect (ppm).
    #[musli(name = 8, default, skip_encoding_if = Option::is_none)]
    pub cost_ppm: Option<u32>,
    /// At-risk accounts holding this asset that carry an open margin call.
    #[musli(name = 9)]
    pub margin_called_accounts: u32,
}

#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct AtRiskOfLiquidation {
    /// At risk asset
    #[musli(name = 0)]
    pub asset_identifier: AssetIdentifier,
    /// Short quantity (to be bought back in case of liquidation)
    #[musli(name = 1)]
    #[schema(value_type = String, example = "21000")]
    pub short_quantity: Decimal,
    /// Long quantity (to be sold in case of liquidation)
    #[musli(name = 2)]
    #[schema(value_type = String, example = "40000")]
    pub long_quantity: Decimal,
    /// Short liquidation price estimate
    #[musli(name = 3)]
    pub estimated_short_liquidation_price: LiquidationPriceEstimate,
    /// Long liquidation price estimate
    #[musli(name = 4)]
    pub estimated_long_liquidation_price: LiquidationPriceEstimate,
    /// Per-asset netting picture; `None` when nothing on the asset nets.
    /// NB: no `skip_serializing_if` -- the overlay codec (bitcode) needs a
    /// stable field shape and panics when a field comes and goes.
    #[musli(name = 5, default, skip_encoding_if = Option::is_none)]
    #[serde(default)]
    pub netting: Option<AtRiskNetting>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A v0 fixture with every field populated (and one zero quantity)
    /// deserializes into the client types and re-serializes to an equal
    /// `serde_json::Value`.
    #[test]
    fn at_risk_of_liquidation_fixture_round_trips() {
        let fixture = json!({
            "asset_identifier": "200",
            "short_quantity": "0",
            "long_quantity": "40000",
            "estimated_short_liquidation_price": {
                "average_price": "125.3",
                "min_price": "115.9",
                "max_price": "134.2"
            },
            "estimated_long_liquidation_price": {
                "average_price": "99000.5",
                "min_price": "95000.0",
                "max_price": "102000.75"
            },
            "netting": {
                "gross_long": "1.0",
                "gross_short": "1.0",
                "offset_long": "0.95",
                "offset_short": "0.95",
                "residual_long": "0.05",
                "residual_short": "0.05",
                "closeout": "7.6",
                "residual_ppm": 50000,
                "cost_ppm": 20000,
                "margin_called_accounts": 2
            }
        });

        let update: AtRiskOfLiquidation = serde_json::from_value(fixture.clone()).unwrap();
        assert_eq!(update.asset_identifier, AssetIdentifier::Index(200));
        assert_eq!(update.short_quantity, Decimal::ZERO);
        assert_eq!(
            update.estimated_long_liquidation_price.average_price,
            "99000.5".parse::<Decimal>().unwrap()
        );
        assert_eq!(update.netting.as_ref().unwrap().margin_called_accounts, 2);
        assert_eq!(serde_json::to_value(&update).unwrap(), fixture);
    }

    /// `netting` post-dates the first version of this payload, so a body
    /// without it must still decode (`#[serde(default)]`). It does not
    /// re-serialize to the same JSON: the field carries no
    /// `skip_serializing_if`, deliberately, because the overlay's bitcode
    /// codec needs a stable field shape — so `None` goes back out as `null`.
    #[test]
    fn at_risk_without_netting_still_decodes() {
        let fixture = json!({
            "asset_identifier": "200",
            "short_quantity": "0",
            "long_quantity": "40000",
            "estimated_short_liquidation_price": {
                "average_price": "125.3",
                "min_price": "115.9",
                "max_price": "134.2"
            },
            "estimated_long_liquidation_price": {
                "average_price": "99000.5",
                "min_price": "95000.0",
                "max_price": "102000.75"
            }
        });

        let update: AtRiskOfLiquidation = serde_json::from_value(fixture).unwrap();
        assert!(update.netting.is_none());
        assert_eq!(
            serde_json::to_value(&update).unwrap()["netting"],
            serde_json::Value::Null
        );
    }
}
