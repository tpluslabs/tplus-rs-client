use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "UPPERCASE")]
pub enum TimeInForce {
    #[serde(rename = "GTC")]
    GoodTilCancel {
        #[serde(default)]
        #[schema(required)]
        post_only: bool,
    },
    #[serde(rename = "GTD")]
    GoodTilDate {
        #[serde(default)]
        #[schema(required)]
        post_only: bool,
        timestamp_ns: u64,
    },
    #[serde(rename = "IOC")]
    ImmediateOrCancel {
        #[serde(default)]
        #[schema(required)]
        fill_or_kill: bool,
    },
}

impl Default for TimeInForce {
    fn default() -> Self {
        Self::GoodTilCancel { post_only: false }
    }
}
