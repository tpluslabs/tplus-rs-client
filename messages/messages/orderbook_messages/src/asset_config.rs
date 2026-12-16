use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// A token configuration from `GET /registry/assets`.
#[messages_common::response_schema_fields]
#[derive(Serialize, Deserialize, Debug, ToSchema)]
#[schema(as = AssetConfig)]
pub struct AssetConfigJSON {
    /// Raw 32-byte address, hex encoded. The chain is part of the enclosing map key.
    #[schema(example = "62622e77d1349face943c6e7d5c01c61465fe1dc000000000000000000000000")]
    pub address: String,
    /// Admission cap as a base-10 U256 string, in token units at 18 decimals.
    /// Deposits always credit a token balance in the Funding account; an admission exceeding
    /// this cap is refused whole.
    #[schema(example = "1000000000000")]
    pub admission_cap: String,
    /// Admission cap per one-hour window, in token units at 18 decimals.
    /// An over-cap admission is refused whole, as with `admission_cap`.
    #[schema(example = "100000000000")]
    pub admission_cap_1hr: String,
}
