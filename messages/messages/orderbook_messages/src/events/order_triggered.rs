use crate::tplus_order_id::TplusOrderId;
use crate::{user_order_id::UserOrderId, AssetIdentifier};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Event triggered when a conditional order is triggered or it's enabled quantity is updated.
#[messages_common::response_schema_fields]
#[derive(Debug, Serialize, Deserialize, Clone, ToSchema)]
pub struct OrderTriggered {
    #[schema(value_type = String, example = "rt6G7V8gRAG4p7lfidkeUw==")]
    pub order_id: UserOrderId,
    #[schema(example = "200", value_type = String)]
    pub asset_id: AssetIdentifier,
    pub user_id: String,
    #[schema(example = 1750146943779456128u64)]
    pub timestamp_ns: u64,
    /// Quantity enabled - this may differ from original order quantity, if the parent order was partially filled.
    pub quantity: u64,
    pub trigger_touched: bool,
    pub operator_pubkey: String,
    /// Book-wide order-event sequence, assigned by the orderbook when it emits the event.
    ///
    /// Strictly increasing across every order event the book emits, so for one order it
    /// orders events that share a frozen `timestamp_ns`. `0` means the event predates
    /// sequencing (unknown).
    #[serde(default)]
    pub sequence: u64,
    /// The order's T+ order id, `"0x"` and 32 lowercase hex digits ([`TplusOrderId`]); `null` for
    /// an order the orderbook admitted before the id existed.
    #[schema(value_type = Option<String>, example = "0x00000003000000020000011f71fb04cb")]
    pub tplus_order_id: Option<TplusOrderId>,
}
