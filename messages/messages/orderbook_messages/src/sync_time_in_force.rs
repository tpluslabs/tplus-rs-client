use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[messages_common::wire_codec]
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "UPPERCASE")]
pub enum SyncTimeInForce {
    #[musli(name = 0)]
    #[serde(rename = "GTC")]
    GoodTilCancel,
    #[musli(name = 1)]
    #[serde(rename = "GTD")]
    GoodTilDate {
        #[musli(name = 0)]
        timestamp_ns: u64,
    },
}

impl Default for SyncTimeInForce {
    fn default() -> Self {
        Self::GoodTilCancel
    }
}
