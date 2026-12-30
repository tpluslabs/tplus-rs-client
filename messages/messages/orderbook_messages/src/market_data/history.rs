//! Rows of a user's durable order and trade history, as the market-data service serves them
//! (`GET /orders/user/{user_id}`, `GET /trades/user/{user_id}`).

use crate::account_index::TradingAccountIndex;
use crate::asset_index::AssetIdentifier;
use crate::events::OrderRemovalReason;
use crate::match_finalization_result::RollbackReason;
use crate::order_side::OrderSide;
use crate::tplus_order_id::TplusOrderId;
use crate::user_order_id::UserOrderId;
use crate::{TradeStatus, ViewOrderStatus};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

// One order of a user's order history: its latest snapshot, with fixed-point values normalized
// to decimals. (Its schema description is set where the market-data service builds its API
// document.)
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct HistoricalUserOrder {
    #[schema(value_type = String)]
    pub order_id: UserOrderId,
    /// The order's T+ order id, `"0x"` and 32 lowercase hex digits: two orders that reused one
    /// `order_id` on one market are two rows, told apart by it. `null` for an order the orderbook
    /// did not admit, or a row written before the field; an ADL order, which enters no
    /// orderbook, has the one the liquidator drew for it.
    #[schema(value_type = Option<String>, example = "0x00000003000000020000011f71fb04cb")]
    pub tplus_order_id: Option<TplusOrderId>,
    #[schema(value_type = String)]
    pub base_asset: AssetIdentifier,
    #[schema(value_type = u64)]
    pub account_index: TradingAccountIndex,
    pub is_spot: bool,
    pub side: OrderSide,
    #[schema(value_type = Option<String>)]
    pub limit_price: Option<Decimal>,
    #[schema(value_type = Option<String>)]
    pub quantity: Option<Decimal>,
    #[schema(value_type = Option<String>)]
    pub amount: Option<Decimal>,
    #[schema(value_type = String)]
    pub finalized_filled_quantity: Decimal,
    /// Notional filled and finalized. The exact total of the order's finalized fills; a total of
    /// more digits than a decimal holds (about 28) is rounded up to the book's price decimals.
    /// When the exact total is unknown, each fill is rounded up to the book's price decimals
    /// before it is added.
    #[schema(value_type = String)]
    pub finalized_filled_amount: Decimal,
    /// Quantity-weighted average price of the order's finalized fills: their exact total divided
    /// by their quantity. `null` while nothing is finalized, when that exact total is unknown
    /// (for a row written before the field, for example), and when a decimal cannot hold the
    /// price.
    #[schema(value_type = Option<String>, example = "43814.3")]
    pub finalized_avg_fill_price: Option<Decimal>,
    #[schema(value_type = String)]
    pub finalized_trading_fees_amount: Decimal,
    pub good_until_timestamp_ns: Option<u64>,
    pub timestamp_ns: u64,
    pub is_immediate_or_cancel: bool,
    pub is_fill_or_kill: bool,
    pub is_liquidation: bool,
    pub is_auto_deleverage: bool,
    pub is_reduce_only: bool,
    pub canceled: bool,
    pub status: ViewOrderStatus,
    /// Why the order left the book: the `reason` of its `Removed` event on the OMS orders
    /// stream. `null` while the order is live, for an order reported canceled whose `Removed`
    /// event has not arrived, for one that ended without it, and for a row written before the
    /// field. Independent of `status`.
    pub removal_reason: Option<OrderRemovalReason>,
    #[schema(value_type = Option<String>)]
    pub trigger_above_price: Option<Decimal>,
    #[schema(value_type = Option<String>)]
    pub trigger_below_price: Option<Decimal>,
    pub trigger_touched: Option<bool>,
    #[schema(value_type = Option<String>)]
    pub trigger_enabled_quantity: Option<Decimal>,
    #[schema(value_type = Option<String>)]
    pub parent_id: Option<UserOrderId>,
    /// For a take-profit or stop-loss child order, the order id of its parent order, as the
    /// orderbook stated it: which of the orders placed under `parent_id` this one was attached
    /// to. `null` for an order without a parent, for a child order whose parent the orderbook
    /// did not name, and for a row written before the field.
    #[schema(value_type = Option<String>, example = "0x00000003000000020000011f71fb04ca")]
    pub parent_tplus_order_id: Option<TplusOrderId>,
    pub last_update_timestamp_ns: u64,
}

/// One row of a user's trade history. A persisted row may aggregate fills of one order and
/// status; its price is then their quantity-weighted average.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct HistoricalUserTrade {
    #[schema(value_type = String)]
    pub asset_id: AssetIdentifier,
    #[schema(value_type = String)]
    pub order_id: UserOrderId,
    /// The T+ order id of the order that traded, `"0x"` and 32 lowercase hex digits: it tells apart
    /// two orders that reused one `order_id` on one market. `null` for a row written before the
    /// field.
    #[schema(value_type = Option<String>, example = "0x00000003000000020000011f71fb04cb")]
    pub tplus_order_id: Option<TplusOrderId>,
    #[schema(value_type = String)]
    pub price: Decimal,
    #[schema(value_type = String)]
    pub quantity: Decimal,
    pub timestamp_ns: u64,
    pub is_maker: bool,
    pub is_buyer: bool,
    pub status: TradeStatus,
    pub rollback_reason: Option<RollbackReason>,
    /// True when the taker order was a forced-liquidation order.
    pub is_liquidation: bool,
    /// True when the order was an auto-deleverage order.
    pub is_auto_deleverage: bool,
    #[schema(value_type = u64)]
    pub sub_account: TradingAccountIndex,
    #[schema(value_type = String)]
    pub trading_fee: Decimal,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    /// A T+ order id for tests: `n` in the last eight bytes, so ids order as their `n`.
    const fn tplus_id(n: u64) -> TplusOrderId {
        let be = n.to_be_bytes();
        let mut bytes = [0u8; 16];
        let mut i = 0;
        while i < 8 {
            bytes[8 + i] = be[i];
            i += 1;
        }
        TplusOrderId::from_bytes(bytes)
    }

    /// An order row as the market-data service writes it.
    fn order_json() -> Value {
        json!({
            "order_id": "order-1", "tplus_order_id": "0x000000000000000000000000000003e9",
            "base_asset": "1", "account_index": 1, "is_spot": false,
            "side": "Buy", "limit_price": "100.5", "quantity": "2", "amount": null,
            "finalized_filled_quantity": "1", "finalized_filled_amount": "100.5",
            "finalized_avg_fill_price": "100.5",
            "finalized_trading_fees_amount": "0.1", "good_until_timestamp_ns": null,
            "timestamp_ns": 10, "is_immediate_or_cancel": false, "is_fill_or_kill": false,
            "is_liquidation": false, "is_auto_deleverage": false, "is_reduce_only": false,
            "canceled": false, "status": "Completed", "removal_reason": "SelfTradePrevented",
            "trigger_above_price": null, "trigger_below_price": null, "trigger_touched": null,
            "trigger_enabled_quantity": null, "parent_id": "parent-1",
            "parent_tplus_order_id": "0x000000000000000000000000000003e8",
            "last_update_timestamp_ns": 20
        })
    }

    /// A trade row as the market-data service writes it.
    fn trade_json() -> Value {
        json!({
            "asset_id": "1", "order_id": "order-1",
            "tplus_order_id": "0x000000000000000000000000000003e9",
            "price": "100.5", "quantity": "2", "timestamp_ns": 10, "is_maker": true,
            "is_buyer": false, "status": "Rollbacked", "rollback_reason": null,
            "is_liquidation": false, "is_auto_deleverage": false, "sub_account": 1,
            "trading_fee": "0.1"
        })
    }

    #[test]
    fn an_order_row_round_trips_its_wire_json() {
        let order: HistoricalUserOrder = serde_json::from_value(order_json()).unwrap();
        assert_eq!(order.tplus_order_id, Some(tplus_id(1001)));
        assert_eq!(order.parent_tplus_order_id, Some(tplus_id(1000)));
        assert_eq!(
            order.removal_reason,
            Some(OrderRemovalReason::SelfTradePrevented)
        );
        assert_eq!(serde_json::to_value(&order).unwrap(), order_json());
    }

    #[test]
    fn a_trade_row_round_trips_its_wire_json() {
        let trade: HistoricalUserTrade = serde_json::from_value(trade_json()).unwrap();
        assert_eq!(trade.tplus_order_id, Some(tplus_id(1001)));
        assert_eq!(trade.status, TradeStatus::Rollbacked);
        assert_eq!(serde_json::to_value(&trade).unwrap(), trade_json());
    }

    #[test]
    fn rows_written_before_the_newer_fields_still_parse() {
        let mut order = order_json();
        for field in [
            "tplus_order_id",
            "parent_tplus_order_id",
            "removal_reason",
            "finalized_avg_fill_price",
        ] {
            order.as_object_mut().unwrap().remove(field);
        }
        let order: HistoricalUserOrder = serde_json::from_value(order).unwrap();
        assert_eq!(order.tplus_order_id, None);
        assert_eq!(order.parent_tplus_order_id, None);
        assert_eq!(order.removal_reason, None);
        assert_eq!(order.finalized_avg_fill_price, None);

        let mut trade = trade_json();
        trade.as_object_mut().unwrap().remove("tplus_order_id");
        let trade: HistoricalUserTrade = serde_json::from_value(trade).unwrap();
        assert_eq!(trade.tplus_order_id, None);
    }
}
