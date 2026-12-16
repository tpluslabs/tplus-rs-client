use crate::rejection_details::OrderRejectionDetails;
use orderbook_messages::events::OrderFailureReason;
use orderbook_messages::tplus_order_id::TplusOrderId;
use orderbook_messages::user_order_id::UserOrderId;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CreateOrderResponse {
    #[schema(value_type = String, example = "rt6G7V8gRAG4p7lfidkeUw==")]
    pub order_id: UserOrderId,
    pub status: CreateOrderStatus,
    pub reason: Option<OrderFailureReason>,
    #[schema(example = 1750146943779456128u64)]
    pub processed_at_ns: u64,
    /// Trace id of the request that produced this response, for correlating with service logs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,
    /// Span id of the request that produced this response, for correlating with service logs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span_id: Option<String>,
    /// Structured solvency detail for a rejection, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<OrderRejectionDetails>,
    /// API error code for `reason`, the same one a REST order error carries; set when `status` is `Rejected`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// Whether the client should retry the order; set when `status` is `Rejected`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retryable: Option<bool>,
    /// The order's T+ order id, `"0x"` and 32 lowercase hex digits ([`TplusOrderId`]); left out
    /// when the order was rejected or the OMS no longer holds its view.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = String, example = "0x00000003000000020000011f71fb04cb")]
    pub tplus_order_id: Option<TplusOrderId>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
pub enum CreateOrderStatus {
    Received,
    Rejected,
}
