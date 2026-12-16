use orderbook_messages::actions::{AmendOrderRequest, CreateOrderRequest, ReplaceOrderRequest};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Orders to submit in one `POST /orders/batch-create` request, or the body
/// of one control-WebSocket `{"BatchCreateRequest": {...}}` frame. Each
/// `CreateOrderRequest` is signed exactly as a single order create.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BatchCreateRequest {
    /// The orders to create, at most 50, in submission order.
    pub orders: Vec<CreateOrderRequest>,
}

/// Orders to replace in one `POST /orders/batch-replace` request, or the body of one
/// control-WebSocket `{"BatchReplaceRequest": {...}}` frame. Each item is checked like a single
/// replace.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BatchReplaceRequest {
    /// The replaces, at most 50, each naming a different order.
    pub replaces: Vec<ReplaceOrderRequest>,
}

/// Orders to amend in one `POST /orders/batch-amend` request, or the body of one
/// control-WebSocket `{"BatchAmendRequest": {...}}` frame. Each item is checked like a single
/// amend.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BatchAmendRequest {
    /// The amends, at most 50, each naming a different order.
    pub amends: Vec<AmendOrderRequest>,
}
