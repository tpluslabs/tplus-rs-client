use crate::user::UserPublicKey;
use crate::{asset_index::AssetIdentifier, user_order_id::UserOrderId};
use serde::{Deserialize, Serialize};
use shared_messages::TplusProtocolVersion;
use utoipa::ToSchema;

/// A request to cancel an order.
#[messages_common::wire_codec]
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct CancelOrderRequest {
    #[musli(name = 0)]
    pub cancel: CancelOrder,
    /// Client-set timestamp (nanoseconds since Unix epoch) of when the cancel was sent.
    #[musli(name = 1)]
    pub post_sign_timestamp: u64,
    /// Timestamp (nanoseconds since Unix epoch) of cancel reception by the OMS. Set by the server.
    #[musli(name = 2, default, skip_encoding_if = Option::is_none)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(ignore)]
    pub receive_timestamp_ns: Option<u64>,
}

#[messages_common::wire_codec]
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct CancelOrder {
    #[musli(name = 0)]
    pub signer: UserPublicKey,
    #[musli(name = 1)]
    #[schema(value_type = String)]
    pub order_id: UserOrderId,
    #[musli(name = 2)]
    #[schema(example = "200", value_type = String)]
    pub asset_id: AssetIdentifier,
    #[musli(name = 3)]
    pub protocol_version: TplusProtocolVersion,
}
