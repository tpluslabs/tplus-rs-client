use orderbook_messages::account_index::AccountIndex;
use orderbook_messages::asset_index::AssetIdentifier;
use orderbook_messages::user_order_id::UserOrderId;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[allow(clippy::enum_variant_names)]
pub enum BulkCancelRequest {
    CancelAllOrdersRequest {
        #[serde(default)]
        max_ts: Option<u64>,
        /// Cancel only this sub-account's orders. Absent cancels every
        /// sub-account's; 0, the Funding account, is refused.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schema(value_type = Option<u64>)]
        sub_account: Option<AccountIndex>,
    },
    CancelAllOrdersForAssetRequest {
        asset_id: AssetIdentifier,
        #[serde(default)]
        max_ts: Option<u64>,
        /// Cancel only this sub-account's orders. Absent cancels every
        /// sub-account's; 0, the Funding account, is refused.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schema(value_type = Option<u64>)]
        sub_account: Option<AccountIndex>,
    },
    BatchCancelRequest {
        #[schema(value_type = Vec<String>)]
        order_ids: Vec<UserOrderId>,
    },
}

/// The `DELETE /orders/cancel-all` and `DELETE /orders/cancel-all/{asset_id}` reply: the
/// cancels were queued, not yet applied.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CancelAllOrdersResponse {
    /// Whether every per-market cancel-all was queued.
    pub status: CancelAllOrdersStatus,
    /// Asset ids whose per-market cancel-all dispatch failed. Omitted on success.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failures: Option<Vec<String>>,
}

/// Dispatch status of a cancel-all: `accepted` once every per-market cancel-all was queued, or
/// `partial` when at least one market's dispatch failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum CancelAllOrdersStatus {
    /// Every per-market cancel-all was queued.
    Accepted,
    /// At least one market's dispatch failed; `failures` names those markets.
    Partial,
}
