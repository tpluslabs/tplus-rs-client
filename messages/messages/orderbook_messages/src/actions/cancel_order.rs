use crate::user::UserPublicKey;
use crate::{asset_index::AssetIdentifier, user_order_id::UserOrderId};
use serde::{Deserialize, Serialize};
use shared_messages::TplusProtocolVersion;
use utoipa::ToSchema;

/// A request to cancel an order.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct CancelOrderRequest {
    pub cancel: CancelOrder,
    /// Client-set timestamp (nanoseconds since Unix epoch) of when the cancel was sent.
    pub post_sign_timestamp: u64,
    /// Timestamp (nanoseconds since Unix epoch) of cancel reception by the OMS. Set by the server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(ignore)]
    pub receive_timestamp_ns: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct CancelOrder {
    pub signer: UserPublicKey,
    #[schema(value_type = String)]
    pub order_id: UserOrderId,
    #[schema(example = "200", value_type = String)]
    pub asset_id: AssetIdentifier,
    pub protocol_version: TplusProtocolVersion,
}
