use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "UPPERCASE")]
pub enum SyncTimeInForce {
    #[serde(rename = "GTC")]
    GoodTilCancel,
    #[serde(rename = "GTD")]
    GoodTilDate { timestamp_ns: u64 },
}

impl Default for SyncTimeInForce {
    fn default() -> Self {
        Self::GoodTilCancel
    }
}
