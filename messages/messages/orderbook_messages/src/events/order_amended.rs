use crate::tplus_order_id::TplusOrderId;
use crate::{asset_index::AssetIdentifier, user_order_id::UserOrderId};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// The book's authoritative outcome of an [`crate::actions::AmendOrder`].
///
/// Everything the OMS needs to install the new order state is stated here, so it never has to
/// reconstruct quantities from fill state it may have seen out of order: `new_quantity` and
/// `remaining_quantity` are what the book actually applied, not what the request asked for.
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct OrderAmended {
    /// Id of the amended order.
    #[schema(value_type = String, example = "rt6G7V8gRAG4p7lfidkeUw==")]
    pub order_id: UserOrderId,
    /// Asset of the amended order (stringified `AssetIdentifier`).
    #[schema(example = "200", value_type = String)]
    pub asset_id: AssetIdentifier,
    /// Owner's user id (hex-encoded public key).
    pub user_id: String,
    /// Applied **lifetime-total** quantity — the effective order line after the amendment,
    /// filled quantity included.
    #[schema(example = 1000)]
    pub new_quantity: u64,
    /// Working remainder still resting in the book after the amendment, i.e. the applied
    /// lifetime total minus everything already filled.
    #[schema(example = 750)]
    pub remaining_quantity: u64,
    /// The revision now in force: this amendment's own `timestamp_ns`.
    ///
    /// An amend advances the revision even though it carries no signature. The next *amend*
    /// must present this value as its expected revision, so two amendments racing against the
    /// same pre-state cannot both apply — the loser's precondition is stale.
    ///
    /// A replace presents nothing: it signs the complete effective terms, so it needs no
    /// knowledge of the prior state. It does clear any installed amendment, so the terms it
    /// signed are the ones that take effect.
    ///
    /// Always set, which is why this is not an `Option` the way
    /// [`crate::actions::AmendOrder::expected_authorization_revision`] is: an order that has
    /// been amended is by definition no longer on its original terms.
    #[schema(example = 1750146943779456128u64)]
    pub authorization_revision: u64,
    /// Decimals the quantities are expressed in.
    #[schema(example = 2)]
    pub book_quantity_decimals: i8,
    /// Book timestamp (nanoseconds since Unix epoch) at which the amendment was applied.
    #[schema(example = 1750146943779456128u64)]
    pub timestamp_ns: u64,
    /// Public key of the orderbook operator that produced the event.
    pub operator_pubkey: String,
    /// When the originating request was first received (ns since the Unix epoch); `null` if unknown.
    #[serde(default)]
    pub initial_receive_timestamp_ns: Option<u64>,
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
