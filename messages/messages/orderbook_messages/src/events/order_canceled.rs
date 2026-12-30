use crate::tplus_order_id::TplusOrderId;
use crate::{asset_index::AssetIdentifier, user_order_id::UserOrderId};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Debug, Serialize, Deserialize, Clone, ToSchema)]
pub struct OrderCanceled {
    #[musli(name = 0)]
    #[schema(value_type = String, example = "rt6G7V8gRAG4p7lfidkeUw==")]
    pub order_id: UserOrderId,
    #[musli(name = 1)]
    #[schema(example = "200", value_type = String)]
    pub asset_id: AssetIdentifier, // TODO include this or not ?
    #[musli(name = 2)]
    pub user_id: String, // TODO include this or not ?
    #[musli(name = 3)]
    #[schema(example = 1750146943779456128u64)]
    pub timestamp_ns: u64,
    #[musli(name = 4)]
    pub operator_pubkey: String,
    #[musli(name = 5, default, skip_encoding_if = Option::is_none)]
    pub initial_receive_timestamp_ns: Option<u64>,
    /// Book-wide order-event sequence, assigned by the orderbook when it emits the event.
    ///
    /// Strictly increasing across every order event the book emits, so for one order it
    /// orders events that share a frozen `timestamp_ns`. `0` means the event predates
    /// sequencing (unknown).
    #[musli(name = 6, default)]
    #[serde(default)]
    pub sequence: u64,
    /// The order's T+ order id, `"0x"` and 32 lowercase hex digits ([`TplusOrderId`]); `null` for
    /// an order the orderbook admitted before the id existed.
    #[musli(name = 7, default, skip_encoding_if = Option::is_none)]
    #[schema(value_type = Option<String>, example = "0x00000003000000020000011f71fb04cb")]
    pub tplus_order_id: Option<TplusOrderId>,
}
