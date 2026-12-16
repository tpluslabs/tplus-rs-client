use crate::AssetIndex;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

pub const DEFAULT_CROSS_MARGIN: u64 = 1;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
pub enum TradingAccountKind {
    CrossMargin,
    Isolated {
        #[schema(value_type = u64)]
        asset: AssetIndex,
    },
}
