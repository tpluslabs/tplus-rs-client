//! Structured detail for a rejected order.
//!
//! Returned to the (authenticated, owning) client by both the REST error body and the
//! WebSocket [`CreateOrderResponse`](crate::create_order::CreateOrderResponse). All
//! monetary amounts are human-readable USD decimals, serialized as strings.

use orderbook_messages::order_side::OrderSide;
use orderbook_messages::AssetIdentifier;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Why an order was rejected, with the matching breakdown.
///
/// Exactly one of `margin` / `inventory` is set, per `reason`.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OrderRejectionDetails {
    /// Which kind of rejection this is; selects the populated breakdown below.
    pub reason: OrderRejectionKind,
    /// Margin breakdown; set when `reason` is `insufficient_margin`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin: Option<MarginRejectionDetails>,
    /// Spot-inventory breakdown; set when `reason` is `insufficient_inventory`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inventory: Option<InventoryRejectionDetails>,
}

/// Discriminator for [`OrderRejectionDetails`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum OrderRejectionKind {
    InsufficientMargin,
    InsufficientInventory,
}

/// Margin-rejection breakdown (all amounts in USD).
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MarginRejectionDetails {
    /// Final trading capacity after open-order pressure and this order. Rejected when
    /// this is not strictly above ~1 USD.
    #[schema(value_type = String, example = "-12.50")]
    pub trading_capacity_usd: Decimal,
    /// Additional surplus needed to clear the trading threshold (`> 0` ⇒ short by this).
    #[schema(value_type = String, example = "13.50")]
    pub trading_shortfall_usd: Decimal,
    /// Initial-margin surplus of the sub-account before subtracting open-order pressure.
    #[schema(value_type = String, example = "40.00")]
    pub im_surplus_before_pressure_usd: Decimal,
    /// Total open-order pressure on the order's side (sum of `pressure_by_asset`).
    #[schema(value_type = String, example = "52.50")]
    pub total_open_order_pressure_usd: Decimal,
    /// Largest open-order pressure contributors, descending (up to 3).
    pub pressure_by_asset: Vec<AssetPressure>,
    /// Largest positions by margin impact, with the prices used to value them (up to 3).
    pub top_positions_by_impact: Vec<PositionImpact>,
}

/// Open-order pressure consumed by a single asset's resting orders.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AssetPressure {
    /// The asset whose resting orders contribute this pressure.
    pub asset: AssetIdentifier,
    /// Open-order pressure attributed to this asset, in USD.
    #[schema(value_type = String, example = "52.50")]
    pub pressure_usd: Decimal,
}

/// One position's contribution to the margin surplus, with the prices used.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PositionImpact {
    /// The asset held in this position.
    pub asset: AssetIdentifier,
    /// Signed margin surplus contribution of this position, in USD (positive = collateral,
    /// negative = liability).
    #[schema(value_type = String, example = "-30.00")]
    pub margin_impact_usd: Decimal,
    /// Raw spot price of the collateral leg (before the IM factor and CF/LF haircuts,
    /// which are applied to the value, not the price).
    #[schema(value_type = String, example = "2750.40")]
    pub collateral_price: Decimal,
    /// Raw spot price of the liability leg (before the IM factor and CF/LF haircuts).
    #[schema(value_type = String, example = "2750.40")]
    pub liability_price: Decimal,
    /// The IM factor the solvency check applied to this asset's value (additive haircut;
    /// 1 = no haircut). Left out when it could not be resolved.
    #[schema(value_type = String, example = "0.98")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub im_factor: Option<Decimal>,
}

/// Spot-inventory rejection breakdown.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct InventoryRejectionDetails {
    /// The order's base asset whose spot capacity was exceeded.
    pub asset: AssetIdentifier,
    /// Side of the rejected order.
    pub side: OrderSide,
    /// Buy order: how much more USD of buying power the order needs than is available
    /// (open buys plus this order, minus what the account can cover).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = String, example = "100.00")]
    pub buy_shortfall_usd: Option<Decimal>,
    /// Sell order: how much more of the asset the order tries to sell than is available
    /// (open sells plus this order, minus what the account holds).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = String, example = "5.0")]
    pub sell_shortfall_qty: Option<Decimal>,
}
