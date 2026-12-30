use crate::order_trigger::PriceTrigger;
use crate::tplus_order_id::TplusOrderId;
use crate::{asset_index::AssetIdentifier, user_order_id::UserOrderId};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, ToSchema)]
pub struct OrderUpdated {
    #[musli(name = 0)]
    #[schema(value_type = String, example = "rt6G7V8gRAG4p7lfidkeUw==")]
    pub order_id: UserOrderId,
    #[musli(name = 1)]
    #[schema(example = "200", value_type = String)]
    pub asset_id: AssetIdentifier, // TODO include this or not ?
    #[musli(name = 2)]
    pub user_id: String, // TODO include this or not ?
    #[musli(name = 3)]
    #[schema(example = 1000)]
    pub new_quantity: u64,
    #[musli(name = 4)]
    #[schema(example = 10542025)]
    pub new_price: u64,
    #[musli(name = 5)]
    #[schema(example = 1750146943779456128u64)]
    pub timestamp_ns: u64,
    /// The signed-authorization revision this replacement establishes: its own
    /// `ReplaceOrder.timestamp_ns`. Reported so the OMS can track which terms an order rests
    /// on without re-deriving it, and quote it back as the precondition on a later
    /// [`crate::actions::AmendOrder`].
    #[musli(name = 6, default)]
    #[serde(default)]
    #[schema(example = 1750146943779456128u64)]
    pub authorization_revision: u64,
    #[musli(name = 7)]
    pub operator_pubkey: String,
    #[musli(name = 8, default, skip_encoding_if = Option::is_none)]
    pub initial_receive_timestamp_ns: Option<u64>,
    /// Book-wide order-event sequence, assigned by the orderbook when it emits the event.
    ///
    /// Strictly increasing across every order event the book emits, so for one order it
    /// orders events that share a frozen `timestamp_ns`. `0` means the event predates
    /// sequencing (unknown).
    #[musli(name = 9, default)]
    #[serde(default)]
    pub sequence: u64,
    /// The order's T+ order id, `"0x"` and 32 lowercase hex digits ([`TplusOrderId`]); `null` for
    /// an order the orderbook admitted before the id existed.
    #[musli(name = 10, default, skip_encoding_if = Option::is_none)]
    #[schema(value_type = Option<String>, example = "0x00000003000000020000011f71fb04cb")]
    pub tplus_order_id: Option<TplusOrderId>,
    /// The order's whole trigger after this replacement, never a delta. `None` means the order
    /// now has no trigger: one it had before is removed. It does NOT mean "unchanged"; a
    /// trigger the replacement keeps is restated as `Some`.
    #[musli(name = 11, default, skip_encoding_if = Option::is_none)]
    pub new_trigger: Option<PriceTrigger>,
}
