use orderbook_messages::events::OrderFailureReason;
use orderbook_messages::user_order_id::UserOrderId;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// The OMS's acknowledgement of a quantity amendment.
///
/// `Received` only means the OMS accepted the request and forwarded it; the authoritative
/// outcome arrives as an `OrderAmended` event on the order stream.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AmendOrderResponse {
    /// Order id of the amended order, echoed back for correlation.
    #[schema(value_type = String, example = "rt6G7V8gRAG4p7lfidkeUw==")]
    pub order_id: UserOrderId,
    /// `Received` if the OMS accepted the amendment and forwarded it to the orderbook,
    /// `Rejected` if it was refused (see `reason`). The authoritative outcome arrives as an
    /// `OrderAmended` event on the order stream.
    pub status: AmendOrderStatus,
    /// Why the amendment was refused. Present only when `status` is `Rejected`.
    pub reason: Option<OrderFailureReason>,
    /// Trace id of the request that produced this response, for correlating with service logs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,
    /// Span id of the request that produced this response, for correlating with service logs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span_id: Option<String>,
    /// API error code for `reason`, the same one a REST order error carries; set when `status` is `Rejected`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// Whether the client should retry the amendment; set when `status` is `Rejected`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retryable: Option<bool>,
}

/// Whether the OMS accepted and forwarded the amendment (`Received`) or refused it
/// (`Rejected`). `Received` is not the final outcome - that arrives as an `OrderAmended`
/// event.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
pub enum AmendOrderStatus {
    Received,
    Rejected,
}
