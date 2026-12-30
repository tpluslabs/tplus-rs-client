//! Frames of the OMS `/control` WebSocket: the request and its v1 envelope, and the acks,
//! refusals and events that answer it.

use crate::batch::{BatchAmendRequest, BatchCreateRequest, BatchReplaceRequest};
use crate::bulk_cancel::BulkCancelRequest;
use crate::cancel_all_after::CancelAllAfterRequest;
use crate::intent::IntentReport;
use crate::orderbook_request::{ObRequest, ObResponse};
use orderbook_messages::user_requests::ClearPositionRequest;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// A `/control` request under the `tplus.ws.v1` protocol.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct WsEnvelopeIn {
    /// Echoed as `request_id` on every frame that answers this request.
    #[schema(example = "req_1")]
    pub request_id: Option<String>,
    /// The request. It may also be a JSON string holding the request. A frame without it is
    /// refused with `INVALID_REQUEST`.
    pub data: ControlRequest,
}

/// A `/control` request: one key, naming the action, holding its body.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(untagged)]
pub enum ControlRequest {
    /// Create, cancel, replace or amend one order.
    Order(ObRequest),
    /// Cancel all orders, all orders of one market, or a list of orders.
    BulkCancel(BulkCancelRequest),
    /// A batch create, replace or amend, a clear-position or an intent signal.
    Account(AccountControlRequest),
}

/// Requests that aren't `ObRequest`/`BulkCancelRequest` variants, so they
/// carry their own external tag on the wire (`{"BatchCreateRequest": {...}}`,
/// `{"BatchReplaceRequest": {...}}`, `{"ClearPositionRequest": {...}}`) to match the
/// control-channel style.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub enum AccountControlRequest {
    /// Create up to 50 orders; acknowledged once, then answered per order.
    BatchCreateRequest(BatchCreateRequest),
    /// Replace up to 50 orders; acknowledged once, then answered per item.
    BatchReplaceRequest(BatchReplaceRequest),
    /// Amend up to 50 orders; acknowledged once, then answered per item.
    BatchAmendRequest(BatchAmendRequest),
    /// Clear one position through the clearing engine; its outcome arrives as an event.
    ClearPositionRequest(ClearPositionRequest),
    /// Report what the user is looking at; answered at once.
    IntentRequest(IntentReport),
    /// Arm, re-arm or disarm a sub-account's cancel-all countdown; answered at once.
    CancelAllAfterRequest(CancelAllAfterRequest),
}

/// The data of a `/control` event frame: an order response, or a clear-position outcome.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(untagged)]
pub enum ControlEvent {
    /// The response to an order request sent on this connection.
    Order(ObResponse),
    /// The outcome of a `ClearPositionRequest` sent on this connection.
    ClearPosition(ClearPositionEvent),
}

/// The outcome of a `ClearPositionRequest`. Under v1 a failed clear is an error frame instead.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub enum ClearPositionEvent {
    /// What the clearing engine answered.
    ClearPositionResponse {
        /// Whether the position was cleared.
        success: bool,
        /// Why the clear failed; null on success.
        failure_reason: Option<String>,
    },
}

/// The data of a `/control` ack frame: `{"request": {"status": "submitted"}}`. Under v0 a
/// request refused before it is sent gets an error ack in its place.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ControlAck {
    /// Whether the request was accepted.
    pub request: ControlAckStatus,
}

/// Whether `/control` accepted a request.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum ControlAckStatus {
    /// Accepted. Its outcome arrives as events, if the request has any.
    Submitted,
    /// v0 only: refused before it was sent. Under v1 the refusal is an error frame.
    Error {
        /// Why the request was refused.
        error: String,
    },
}

/// The v0 reply to an accepted `IntentRequest`, which names the status bare:
/// `{"request": "submitted"}`. Under v1 it is a `ControlAck`.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct IntentAckV0 {
    /// Always `submitted`.
    #[schema(example = "submitted")]
    pub request: String,
}

/// A v0 `/control` refusal that answers a request in place of its ack.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ControlRejectionV0 {
    /// `rate_limited`, `server_busy` or `managed_by_another_oms`, or why an `IntentRequest` is
    /// invalid.
    #[schema(example = "rate_limited")]
    pub error: String,
    /// Whether sending the same request again can succeed.
    pub retryable: bool,
    /// For `server_busy`, and for a `rate_limited` refusal that a retry can pass after waiting:
    /// how long to wait before retrying, in milliseconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(example = 250)]
    pub retry_after_ms: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::assert_schema_matches_wire;

    #[test]
    fn v0_refusal_schema_requires_exactly_the_written_keys() {
        assert_schema_matches_wire::<ControlRejectionV0>(
            serde_json::json!({"error": "rate_limited", "retryable": true}),
        );
    }
}
