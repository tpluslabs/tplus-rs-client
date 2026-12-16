use crate::account_index::TradingAccountIndex;
use crate::match_finalization_result::RollbackReason;
use crate::tplus_order_id::TplusOrderId;
use crate::AssetIdentifier;
use crate::{trade_id::TradeId, user_order_id::UserOrderId};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Trade {
    #[schema(example = "200", value_type = String)]
    pub asset_id: AssetIdentifier,
    #[schema(value_type = u64)]
    pub trade_id: TradeId,
    #[schema(value_type = String, example = "105400.25")]
    pub price: Decimal,
    #[schema(value_type = String, example = "0.1500")]
    pub quantity: Decimal,
    #[schema(example = 1750146943779456128u64)]
    pub timestamp_ns: u64,
    pub buyer_is_maker: bool,
    pub status: TradeStatus,
    /// True when the taker order was a forced-liquidation order. The
    /// counter-party (maker) side is unchanged — clients that want a
    /// "liquidated" UI signal should check this flag rather than relying
    /// on a separate event.
    pub is_liquidation: bool,
    /// True when the order was an auto-deleverage order (backstop ADL).
    pub is_auto_deleverage: bool,
}

impl From<&UserTrade> for Trade {
    fn from(trade: &UserTrade) -> Self {
        Trade {
            asset_id: trade.asset_id,
            trade_id: trade.trade_id,
            price: trade.price,
            quantity: trade.quantity,
            timestamp_ns: trade.timestamp_ns,
            buyer_is_maker: (trade.is_maker && trade.is_buyer)
                || (!trade.is_maker && !trade.is_buyer),
            status: trade.status.clone(),
            is_liquidation: trade.is_liquidation,
            is_auto_deleverage: trade.is_auto_deleverage,
        }
    }
}

#[derive(Debug, Eq, PartialEq, Clone, Copy, Serialize, Deserialize, ToSchema)]
pub enum TradeStatus {
    Confirmed,
    Finalized,
    Rollbacked,
}

#[messages_common::response_schema_fields]
#[derive(Debug, Eq, PartialEq, Clone, Serialize, Deserialize, ToSchema)]
pub struct UserTrade {
    #[schema(example = "200", value_type = String)]
    pub asset_id: AssetIdentifier,
    #[schema(value_type = u64)]
    pub trade_id: TradeId,
    #[schema(value_type = String, example = "rt6G7V8gRAG4p7lfidkeUw==")]
    pub order_id: UserOrderId,
    #[schema(value_type = String, example = "105400.25")]
    pub price: Decimal,
    #[schema(value_type = String, example = "0.1")]
    pub quantity: Decimal,
    #[schema(example = 1750146943779456128u64)]
    pub timestamp_ns: u64,
    pub is_maker: bool,
    pub is_buyer: bool,
    pub status: TradeStatus,
    /// Reason for rollback when status is Rollbacked; `null` except for the user whose order was at fault.
    #[serde(default)]
    pub rollback_reason: Option<RollbackReason>,
    /// True when the taker order was a forced-liquidation order.
    #[serde(default)]
    pub is_liquidation: bool,
    /// True when the order was an auto-deleverage order (backstop ADL).
    #[serde(default)]
    pub is_auto_deleverage: bool,
    /// Sub-account the order traded against (`1` = default margin, …; account 0 is the Funding account and never trades).
    pub sub_account: TradingAccountIndex,
    /// Trading fee for this user on the fill. Positive = paid, negative = rebate (USD).
    #[schema(value_type = String, example = "0.42")]
    pub trading_fee: Decimal,
    /// The T+ order id of the order this side of the trade filled, `"0x"` and 32 lowercase hex
    /// digits ([`TplusOrderId`]); `null` when the service reporting the trade no longer knows it,
    /// as in history recorded before the id existed.
    #[schema(value_type = Option<String>, example = "0x00000003000000020000011f71fb04cb")]
    pub tplus_order_id: Option<TplusOrderId>,
}
