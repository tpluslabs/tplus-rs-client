use orderbook_messages::asset_index::AssetIdentifier;
use orderbook_messages::market::Market;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct CreateMarketRequest {
    #[schema(example = "200", value_type = String)]
    pub asset_id: AssetIdentifier,
}

#[messages_common::response_schema_fields]
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct CreateMarketResponse {
    /// The asset index of the market, as requested.
    #[schema(example = "200", value_type = String)]
    pub asset_id: AssetIdentifier,
    /// Whether the OMS took the request.
    pub status: CreateMarketStatus,
    /// The market: the one created (201), or the one that already existed (200).
    pub market: Option<Market>,
}

/// The `status` of a [`CreateMarketResponse`]. The OMS answers `Received`; a market it cannot
/// create answers with an error instead.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub enum CreateMarketStatus {
    Received,
    Rejected,
}
