//! Optional query parameters of OMS reads and bulk cancels.

use orderbook_messages::AssetIdentifier;
use serde::Serialize;

/// What `DELETE /orders/cancel-all[/{asset_id}]` cancels. The default cancels every
/// open order of the user, in every market and sub-account, created up to now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CancelAllOrdersOptions {
    /// Only this market's orders.
    pub asset_id: Option<AssetIdentifier>,
    /// Only this sub-account's orders. The OMS refuses account 0, the Funding account,
    /// and a sub-account the user does not have with the error code
    /// `SUB_ACCOUNT_NOT_FOUND` (a `404` over REST, an error reply on `/stream`).
    pub sub_account: Option<u64>,
    /// Only orders created before this instant (nanoseconds since the Unix epoch);
    /// the OMS defaults it to now.
    pub max_ts: Option<u64>,
}

impl CancelAllOrdersOptions {
    /// The query of `DELETE /orders/cancel-all[/{asset_id}]`: `asset_id` goes in the path.
    pub(crate) fn rest_query(&self) -> CancelAllQuery {
        CancelAllQuery {
            sub_account: self.sub_account,
            max_ts: self.max_ts,
        }
    }
}

/// The query parameters of `DELETE /orders/cancel-all[/{asset_id}]`; unset ones are left out.
#[derive(Serialize)]
pub(crate) struct CancelAllQuery {
    #[serde(skip_serializing_if = "Option::is_none")]
    sub_account: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_ts: Option<u64>,
}

/// Query of the OMS's order reads, `GET /orders/user/{user_id}` and
/// `GET /orders/user/{user_id}/{asset_id}`. Unset fields are left to the server: every
/// sub-account, page 0, its default page size, all orders.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct OrdersQuery {
    /// Only this sub-account's orders.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sub_account: Option<u64>,
    /// Only open orders when `true`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_only: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
}
