use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[messages_common::wire_codec]
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "UPPERCASE")]
pub enum TimeInForce {
    #[musli(name = 0)]
    #[serde(rename = "GTC")]
    GoodTilCancel {
        #[musli(name = 0, default)]
        #[serde(default)]
        #[schema(required)]
        post_only: bool,
    },
    #[musli(name = 1)]
    #[serde(rename = "GTD")]
    GoodTilDate {
        #[musli(name = 0, default)]
        #[serde(default)]
        #[schema(required)]
        post_only: bool,
        #[musli(name = 1)]
        timestamp_ns: u64,
    },
    #[musli(name = 2)]
    #[serde(rename = "IOC")]
    ImmediateOrCancel {
        #[musli(name = 0, default)]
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
