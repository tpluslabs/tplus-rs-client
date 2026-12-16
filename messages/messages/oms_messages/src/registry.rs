use orderbook_messages::AssetAddress;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use utoipa::ToSchema;

/// Request body of `POST /registry/decimals`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AssetDecimalsRequest {
    /// Asset addresses as stringified `ChainAddress` values:
    /// `"<32-byte hex address>@<9-byte hex chain>"`.
    #[schema(
        value_type = Vec<String>,
        example = json!(["3073f7aaa4db83f95e9fff17424f71d4751a3073000000000000000000000000@000000000000000001"])
    )]
    pub assets: Vec<AssetAddress>,
}

/// Cached decimals of the requested asset addresses, keyed by stringified `ChainAddress`
/// (`"<32-byte hex address>@<9-byte hex chain>"`). An address without cached decimals is left out.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(transparent)]
#[schema(value_type = BTreeMap<String, i8>)]
pub struct AssetDecimals(pub BTreeMap<AssetAddress, i8>);
