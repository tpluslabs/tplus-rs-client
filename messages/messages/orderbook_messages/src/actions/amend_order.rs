use crate::actions::TradeTarget;
use crate::{asset_index::AssetIdentifier, user::UserPublicKey, user_order_id::UserOrderId};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Who asked for an amendment, and therefore which rules apply to it.
#[messages_common::wire_codec]
#[derive(Debug, PartialEq, Eq, Clone, Copy, Default, Serialize, Deserialize, ToSchema)]
pub enum AmendSource {
    /// A user-initiated amendment. Must leave a non-zero quantity resting: reducing an order
    /// to nothing is a cancellation, and a zero-quantity order would sit dormant in the book.
    #[musli(name = 0)]
    #[default]
    User,
    /// An OMS risk reduction (auto-reduce). Permitted to specify zero, because "this order can
    /// no longer be supported at all" is a real outcome of a solvency check and the book
    /// removes the order rather than leaving it resting — see `OrderbookEvent::Canceled`.
    #[musli(name = 1)]
    AutoReduce,
}

/// A quantity-only amendment to an order already resting in the book.
///
/// An amend changes **only** the order's quantity, and can only reduce it.
///
/// Use [`super::ReplaceOrder`] when the user is signing new effective terms;
/// use this when only the resting quantity moves.
#[messages_common::wire_codec]
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct AmendOrder {
    /// Id of the order to amend.
    #[musli(name = 0)]
    #[schema(value_type = String, example = "rt6G7V8gRAG4p7lfidkeUw==")]
    pub order_id: UserOrderId,
    /// Market asset that contains the order.
    #[musli(name = 1)]
    #[schema(example = "200", value_type = String)]
    pub base_asset: AssetIdentifier,
    /// Effective **lifetime-total** quantity after this amendment.
    ///
    /// Must be greater than zero unless [`AmendOrder::source`] is
    /// [`AmendSource::AutoReduce`] — see [`AmendOrder::validate`].
    #[musli(name = 2)]
    #[schema(example = 1000)]
    pub new_quantity: u64,
    /// Decimals `new_quantity` is expressed in.
    #[musli(name = 3)]
    #[schema(example = 2)]
    pub book_quantity_decimals: i8,
    /// The revision the sender believes is currently in force: the `timestamp_ns` of either the
    /// active [`super::ReplaceOrder`] or the last [`AmendOrder`] applied to this order,
    /// whichever came later. `None` means the order is expected to still rest on its originally
    /// signed terms, never having been replaced or amended.
    ///
    /// NB: this is a precondition, not an authorization — an amend carries no signature. The
    /// book rejects the amend when the order has since moved to a different revision, so an
    /// amend computed against stale terms cannot silently apply to terms the user never agreed
    /// to. On success the revision advances to this request's `timestamp_ns`, which is what the
    /// next *amend* must present (see [`crate::events::OrderAmended`]).
    #[musli(name = 4, default, skip_encoding_if = Option::is_none)]
    #[serde(default)]
    #[schema(example = 1750146943779456128u64)]
    pub expected_authorization_revision: Option<u64>,
    /// Client-set timestamp (nanoseconds since Unix epoch). Orders concurrent amendments — an
    /// amend with an older timestamp is rejected if a newer one was already applied.
    #[musli(name = 5)]
    #[schema(example = 1750146943779456128u64)]
    pub timestamp_ns: u64,
    /// Who initiated this amendment. Gates whether a zero quantity is legal.
    #[musli(name = 6, default)]
    #[serde(default)]
    pub source: AmendSource,
}

impl AmendOrder {
    /// Rejects a zero new total from a user.
    ///
    /// A user reducing an order to nothing must go through cancellation: a zero-quantity amend
    /// would leave a dormant order resting in the book, and those accumulate. Auto-reduce is
    /// exempt — a solvency check can legitimately conclude an order cannot be supported at all,
    /// and the book removes it outright rather than leaving it resting.
    pub fn validate(&self) -> anyhow::Result<()> {
        if self.new_quantity == 0 && self.source != AmendSource::AutoReduce {
            anyhow::bail!(
                "AmendOrder: new_quantity must be greater than zero for a {:?} amend — cancel instead",
                self.source
            );
        }

        Ok(())
    }
}

/// [`AmendOrder`] as a caller sends it to the OMS and the OMS forwards it to the orderbook.
///
/// A caller sends `request` and `user_id`; the OMS sets the other fields before forwarding.
/// The book authenticates the forwarding OMS operator, not the user — the amendment rides on
/// the authorization already installed on the order (see
/// [`AmendOrder::expected_authorization_revision`]).
#[messages_common::wire_codec]
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct AmendOrderRequest {
    #[musli(name = 0)]
    pub request: AmendOrder,
    #[musli(name = 1)]
    #[schema(example = "f3890140682a1347ad20bf0ec77f68f6a6306f496523c7849ff90981872414f0", value_type = String)]
    pub user_id: UserPublicKey,
    /// Not read: the book finds the order by `user_id` and `request.order_id`.
    #[musli(name = 2, default)]
    #[serde(default)]
    pub target: TradeTarget,
    /// Set by the OMS, replacing any value a caller sends.
    #[musli(name = 3, default)]
    #[serde(default)]
    pub oms_operator_pubkey: String,
    /// Timestamp (nanoseconds since Unix epoch) of amend reception by the OMS. Set by the server.
    #[musli(name = 4, default, skip_encoding_if = Option::is_none)]
    #[serde(default)]
    pub receive_timestamp_ns: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    fn amend(new_quantity: u64) -> AmendOrder {
        AmendOrder {
            order_id: UserOrderId::from_str("amend-test").expect("order id"),
            base_asset: AssetIdentifier::Index(1),
            new_quantity,
            book_quantity_decimals: 2,
            expected_authorization_revision: None,
            timestamp_ns: 1750146943779456128,
            source: AmendSource::User,
        }
    }

    #[test]
    fn rejects_zero_quantity() {
        // A zero-quantity amend must not be a backdoor cancel — it would leave the order
        // resting in the book with nothing to fill.
        assert!(amend(0).validate().is_err());
    }

    #[test]
    fn accepts_positive_quantity() {
        assert!(amend(1).validate().is_ok());
        assert!(amend(u64::MAX).validate().is_ok());
    }

    #[test]
    fn caller_body_without_oms_set_fields_deserializes() {
        let body = serde_json::json!({
            "request": {
                "order_id": "amend-test",
                "base_asset": "1",
                "new_quantity": 1000,
                "book_quantity_decimals": 2,
                "timestamp_ns": 1750146943779456128u64,
            },
            "user_id": hex::encode(UserPublicKey::default().0),
        });

        let request: AmendOrderRequest = serde_json::from_value(body).expect("caller body");

        assert_eq!(request.request, amend(1000));
        assert_eq!(request.target, TradeTarget::default());
        assert_eq!(request.oms_operator_pubkey, "");
        assert_eq!(request.receive_timestamp_ns, None);
    }
}
