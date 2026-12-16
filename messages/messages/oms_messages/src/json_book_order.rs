use orderbook_messages::account_index::TradingAccountIndex;
use orderbook_messages::events::OrderRemovalReason;
use orderbook_messages::order_side::OrderSide;
use orderbook_messages::tplus_order_id::TplusOrderId;
use orderbook_messages::user_order_id::UserOrderId;
use orderbook_messages::{AssetIdentifier, ViewOrderStatus};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct JsonBookOrder {
    #[schema(value_type = String, example = "rt6G7V8gRAG4p7lfidkeUw==")]
    pub order_id: UserOrderId,
    #[schema(example = "200", value_type = String)]
    pub base_asset: AssetIdentifier,
    pub account_index: TradingAccountIndex,
    pub is_spot: bool,
    pub side: OrderSide,
    #[schema(value_type = Option<String>, example = "105420.25")]
    pub limit_price: Option<Decimal>,
    #[schema(value_type = Option<String>, example = "1000")]
    pub quantity: Option<Decimal>,
    #[schema(value_type = Option<String>, example = "1000")]
    pub amount: Option<Decimal>,
    #[schema(value_type = Option<String>, example = "1000")]
    pub max_sellable_amount: Option<Decimal>,
    #[schema(value_type = Option<String>, example = "1000")]
    pub max_sellable_quantity: Option<Decimal>,
    /// Locally finalized order quantity; sync fills may still await chain settlement.
    #[schema(value_type = String, example = "200")]
    pub finalized_filled_quantity: Decimal,
    #[schema(value_type = String, example = "400")]
    pub confirmed_filled_quantity: Decimal,
    /// Locally finalized order amount; not a settlement confirmation.
    #[schema(value_type = String, example = "21000")]
    pub finalized_filled_amount: Decimal,
    #[schema(value_type = String, example = "42000")]
    pub confirmed_filled_amount: Decimal,
    #[schema(value_type = String, example = "210")]
    pub finalized_trading_fees_amount: Decimal,
    #[schema(value_type = String, example = "420")]
    pub confirmed_trading_fees_amount: Decimal,
    #[schema(example = json!(null))]
    pub good_until_timestamp_ns: Option<u64>,
    #[schema(example = 1750146943779456128u64)]
    pub timestamp_ns: u64,
    pub in_flight: bool,
    pub canceled: bool,
    #[schema(example = "Open")]
    pub status: ViewOrderStatus,
    #[schema(value_type = Option<String>)]
    pub trigger_above_price: Option<Decimal>,
    #[schema(value_type = Option<String>)]
    pub trigger_below_price: Option<Decimal>,
    pub trigger_touched: Option<bool>,
    #[schema(value_type = Option<String>)]
    pub trigger_enabled_quantity: Option<Decimal>,
    #[schema(value_type = Option<String>, example = "rt6G7V8gRAG4p7lfidkeUw==")]
    pub parent_id: Option<UserOrderId>,
    #[schema(example = 1750146943779456128u64)]
    pub last_update_timestamp_ns: u64,
    pub is_immediate_or_cancel: bool,
    pub is_fill_or_kill: bool,
    pub is_liquidation: bool,
    pub is_auto_deleverage: bool,
    pub is_reduce_only: bool,
    /// `true` when the order can only rest as a maker and never takes liquidity.
    #[serde(default)]
    pub is_post_only: bool,
    /// `true` for a sync order. With `is_post_only` it is a market maker's sync quote,
    /// resting in that maker's sync book; otherwise it is a sync taker.
    #[serde(default)]
    pub is_sync_order: bool,
    #[schema(example = 5000)]
    pub max_trading_fees_rate: u64,
    /// Revision of the authorization the order rests on: the `timestamp_ns` of its last amend or
    /// replace, whichever landed later; `null` while it rests on its original signed terms. An
    /// amend must send this value as its `expected_authorization_revision`, or the orderbook
    /// rejects it as stale.
    #[schema(example = 1750146943779456128u64)]
    pub authorization_revision: Option<u64>,
    /// The order's T+ order id, `"0x"` and 32 lowercase hex digits ([`TplusOrderId`]); `null` until
    /// the orderbook admits the order, and in history recorded before the id existed.
    #[schema(value_type = Option<String>, example = "0x00000003000000020000011f71fb04cb")]
    pub tplus_order_id: Option<TplusOrderId>,
    /// Why the order left the book: the `reason` of its `Removed` event on the orders stream.
    /// `null` while the order is live, for an order already marked `canceled` whose `Removed`
    /// event has not arrived yet, and for an order that ended without one (refused by the
    /// orderbook at creation, for example). It does not change `status`.
    pub removal_reason: Option<OrderRemovalReason>,
    /// For a take-profit or stop-loss child order, the order id of its parent order, as the
    /// orderbook states it: which of the orders placed under `parent_id` this one is attached
    /// to, once that client order id has been used again. `null` for an order without a parent,
    /// until the orderbook admits the child order, and for a child order whose parent the
    /// orderbook did not name.
    #[schema(value_type = Option<String>, example = "0x00000003000000020000011f71fb04ca")]
    pub parent_tplus_order_id: Option<TplusOrderId>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use utoipa::openapi::{schema::Schema, RefOr};
    use utoipa::PartialSchema;

    fn unset_order() -> JsonBookOrder {
        JsonBookOrder {
            order_id: UserOrderId::default(),
            base_asset: AssetIdentifier::Index(1),
            account_index: TradingAccountIndex::DEFAULT,
            is_spot: false,
            side: OrderSide::Buy,
            limit_price: None,
            quantity: None,
            amount: None,
            max_sellable_amount: None,
            max_sellable_quantity: None,
            finalized_filled_quantity: Decimal::ZERO,
            confirmed_filled_quantity: Decimal::ZERO,
            finalized_filled_amount: Decimal::ZERO,
            confirmed_filled_amount: Decimal::ZERO,
            finalized_trading_fees_amount: Decimal::ZERO,
            confirmed_trading_fees_amount: Decimal::ZERO,
            good_until_timestamp_ns: None,
            timestamp_ns: 0,
            in_flight: false,
            canceled: false,
            status: ViewOrderStatus::Open,
            trigger_above_price: None,
            trigger_below_price: None,
            trigger_touched: None,
            trigger_enabled_quantity: None,
            parent_id: None,
            last_update_timestamp_ns: 0,
            is_immediate_or_cancel: false,
            is_fill_or_kill: false,
            is_liquidation: false,
            is_auto_deleverage: false,
            is_reduce_only: false,
            is_post_only: false,
            is_sync_order: false,
            max_trading_fees_rate: 0,
            authorization_revision: None,
            tplus_order_id: None,
            removal_reason: None,
            parent_tplus_order_id: None,
        }
    }

    /// Every field is written, `null` included, so the schema must mark every one required.
    #[test]
    fn unset_fields_write_exactly_the_required_keys() {
        let order = unset_order();
        let RefOr::T(Schema::Object(schema)) = JsonBookOrder::schema() else {
            panic!("not an object schema");
        };
        let serde_json::Value::Object(written) = serde_json::to_value(&order).unwrap() else {
            panic!("not a JSON object");
        };
        assert_eq!(
            written.get("removal_reason"),
            Some(&serde_json::Value::Null)
        );
        let mut written: Vec<String> = written.into_iter().map(|(key, _)| key).collect();
        let mut required = schema.required;
        written.sort();
        required.sort();
        assert_eq!(written, required);
    }

    /// A child order's view names its parent order by order id, written like the order's own
    /// id; an order without a named parent writes `null`.
    #[test]
    fn a_child_order_names_its_parent_order_by_order_id() {
        let parent = "0x00000003000000020000011f71fb04ca"
            .parse::<TplusOrderId>()
            .unwrap();
        let order = JsonBookOrder {
            parent_tplus_order_id: Some(parent),
            ..unset_order()
        };
        let written = serde_json::to_value(&order).unwrap();
        assert_eq!(written["parent_tplus_order_id"], parent.to_string());
        assert_eq!(written["tplus_order_id"], serde_json::Value::Null);
        assert_eq!(
            serde_json::from_value::<JsonBookOrder>(written).unwrap(),
            order
        );
        assert_eq!(
            serde_json::to_value(unset_order()).unwrap()["parent_tplus_order_id"],
            serde_json::Value::Null
        );
    }

    /// The reason is written as the orders stream spells it on the `Removed` event.
    #[test]
    fn removal_reason_is_written_as_the_removed_event_spells_it() {
        for (reason, spelling) in [
            (OrderRemovalReason::Completed, "Completed"),
            (OrderRemovalReason::Canceled, "Canceled"),
            (OrderRemovalReason::Expired, "Expired"),
            (OrderRemovalReason::Rejected, "Rejected"),
            (OrderRemovalReason::SelfTradePrevented, "SelfTradePrevented"),
        ] {
            let order = JsonBookOrder {
                removal_reason: Some(reason),
                ..unset_order()
            };
            let written = serde_json::to_value(&order).unwrap();
            assert_eq!(written["removal_reason"], spelling);
            assert_eq!(
                serde_json::from_value::<JsonBookOrder>(written).unwrap(),
                order
            );
        }
    }
}
