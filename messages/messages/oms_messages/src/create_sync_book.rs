use orderbook_messages::asset_index::AssetIdentifier;
use orderbook_messages::user::UserPublicKey;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct CreateSyncBookRequest {
    #[schema(example = "200", value_type = String)]
    pub asset_id: AssetIdentifier,
}

#[messages_common::response_schema_fields]
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct CreateSyncBookResponse {
    #[schema(example = "200", value_type = String)]
    pub asset_id: AssetIdentifier,
    #[schema(value_type = String)]
    pub mm_pubkey: UserPublicKey,
    pub status: CreateSyncBookStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub enum CreateSyncBookStatus {
    /// This request made the sync book.
    Created,
    /// The MM already had a sync book on this market; it is left as it was.
    AlreadyExisted,
}
