use crate::account_index::AccountIndex;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// One sub-account's name as the user set it.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SubAccountNameEntry {
    /// Sub-account index the name belongs to.
    #[schema(value_type = u64, example = 2)]
    pub account_index: AccountIndex,
    /// Name the user gave it.
    #[schema(example = "Rekt Whale")]
    pub name: String,
}

/// `GET /sub-accounts/user/{user_id}` on the market-data service.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SubAccountNamesResponse {
    /// Named sub-accounts, lowest index first. A sub-account the user never named is absent.
    pub names: Vec<SubAccountNameEntry>,
}
