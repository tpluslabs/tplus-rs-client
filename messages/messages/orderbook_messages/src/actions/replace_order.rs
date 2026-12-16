use crate::multisig::AdditionalSigner;
use crate::order_trigger::PriceTrigger;
use crate::user::UserPublicKey;
use crate::{asset_index::AssetIdentifier, user_order_id::UserOrderId};
use serde::{Deserialize, Serialize};
use shared_messages::{encode_signable, SignableMessage, TplusProtocolVersion, PROTOCOL_VERSION};
use utoipa::ToSchema;

/// A signed replacement carrying the **complete effective mutable terms** the order will have
/// once installed.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ReplaceOrder {
    #[schema(value_type = String, example = "rt6G7V8gRAG4p7lfidkeUw==")]
    pub order_id: UserOrderId,
    #[schema(example = "200", value_type = String)]
    pub base_asset: AssetIdentifier,
    /// Client-set timestamp (nanoseconds since Unix epoch). Used for ordering concurrent replaces — a replace with an older timestamp is rejected if a newer one was already applied.
    #[schema(example = 1750146943779456128u64)]
    pub timestamp_ns: u64,
    /// Effective limit price after this replacement.
    #[schema(example = 10542025)]
    pub new_price_limit: u64,
    /// Effective **lifetime-total** quantity after this replacement.
    #[schema(example = 1000)]
    pub new_quantity: u64,
    /// Effective trigger state after this replacement. `None` means the order has no trigger —
    /// it does NOT mean "unchanged". Only settable on an order that is already a
    /// (not-yet-triggered) trigger order.
    #[serde(default)]
    #[schema(required)]
    pub new_trigger: Option<PriceTrigger>,
    /// Decimals `new_quantity` is expressed in.
    #[schema(example = 2)]
    pub book_quantity_decimals: i8,
    /// Decimals `new_price_limit` is expressed in.
    #[schema(example = 2)]
    pub book_price_decimals: i8,
    pub protocol_version: TplusProtocolVersion,
}

impl SignableMessage for ReplaceOrder {
    fn signable_part(&self) -> anyhow::Result<Vec<u8>> {
        encode_signable(&self, &self.protocol_version, &PROTOCOL_VERSION)
    }

    fn version(&self) -> &TplusProtocolVersion {
        &self.protocol_version
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ReplaceOrderRequest {
    pub signer: UserPublicKey,
    pub request: ReplaceOrder,
    pub signature: Vec<u8>,
    /// Client-set timestamp (nanoseconds since Unix epoch) of when the replace was signed.
    pub post_sign_timestamp: u64,
    /// Timestamp (nanoseconds since Unix epoch) of replace reception by the OMS. Set by the server.
    #[serde(default)]
    pub receive_timestamp_ns: Option<u64>,
    #[serde(default)]
    pub additional_signers: Vec<AdditionalSigner>,
}
