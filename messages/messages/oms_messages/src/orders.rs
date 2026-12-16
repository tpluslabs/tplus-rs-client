//! Public request/response models for the REST batch order-mutation routes
//! (`POST /orders/batch-create`, `DELETE /orders/cancel-batch`).
//!
//! All four types here (`BatchCancelRequest`, `BatchCancelResponse`,
//! `BatchCreateResponse`, `BatchCreateOrderResult`) are the OMS's own wire
//! types for these routes; the OMS and the Rust client both use them, so they
//! share one definition and one OpenAPI schema, the same pattern as
//! [`crate::inventory::MarginPositionSideJson`].

use crate::bulk_cancel::CancelAllOrdersStatus;
use crate::create_order::CreateOrderStatus;
use orderbook_messages::events::OrderFailureReason;
use orderbook_messages::tplus_order_id::TplusOrderId;
use orderbook_messages::user_order_id::UserOrderId;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Maximum number of orders accepted in one `POST /orders/batch-create` call
/// or one control-WebSocket `BatchCreateRequest` frame.
pub const BATCH_CREATE_MAX_ORDERS: usize = 50;

/// Order IDs to cancel in one batch (`DELETE /orders/cancel-batch`).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BatchCancelRequest {
    /// Order IDs to cancel.
    #[schema(value_type = Vec<String>)]
    pub order_ids: Vec<UserOrderId>,
}

/// Batch-cancel dispatch outcome. The OMS omits `failures` when every
/// per-market dispatch succeeds and includes it on partial dispatch.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BatchCancelResponse {
    /// Dispatch status: `"accepted"` when all per-market dispatches were queued,
    /// or `"partial"` when at least one market dispatch failed.
    pub status: CancelAllOrdersStatus,
    /// Number of owned order IDs dispatched for cancellation.
    pub dispatched: usize,
    /// Asset ids whose per-market cancel dispatch failed. Omitted on success.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Vec<String>>)]
    pub failures: Option<Vec<String>>,
}

/// Per-order outcome within a `POST /orders/batch-create` response.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BatchCreateOrderResult {
    /// Client-supplied order id this result corresponds to.
    #[schema(value_type = String)]
    pub order_id: UserOrderId,
    /// Whether the orderbook accepted (`Received`) or rejected this order.
    pub status: CreateOrderStatus,
    /// Why the order was rejected; `null` unless `status` is `Rejected`.
    pub reason: Option<OrderFailureReason>,
    /// API error code for `reason`; set when `status` is `Rejected`.
    pub code: Option<String>,
    /// Whether the client should retry the order; set when `status` is `Rejected`.
    pub retryable: Option<bool>,
    /// On an accepted order, its T+ order id, `"0x"` and 32 lowercase hex digits; absent on a
    /// rejection.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>, example = "0x00000003000000020000011f71fb04cb")]
    pub tplus_order_id: Option<TplusOrderId>,
}

/// `POST /orders/batch-create` response: one result per submitted order, in submission order.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BatchCreateResponse {
    /// One result per submitted order, in submission order.
    pub results: Vec<BatchCreateOrderResult>,
}
