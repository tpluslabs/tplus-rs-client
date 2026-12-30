use crate::AssetIndex;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

pub const DEFAULT_CROSS_MARGIN: u64 = 1;

/// Kind of a trading account: `CrossMargin`, margined across every market, or `Isolated`,
/// margined on one market's asset alone.
#[messages_common::wire_codec]
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
pub enum TradingAccountKind {
    #[musli(name = 0)]
    CrossMargin,
    #[musli(name = 1)]
    Isolated {
        #[musli(name = 0)]
        #[schema(value_type = u64)]
        asset: AssetIndex,
    },
}
