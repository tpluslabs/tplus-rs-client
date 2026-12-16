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
    #[schema(example = "200", value_type = String)]
    pub asset_id: AssetIdentifier,
    pub status: CreateMarketStatus,
    pub market: Option<Market>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub enum CreateMarketStatus {
    Received,
    Rejected,
}
