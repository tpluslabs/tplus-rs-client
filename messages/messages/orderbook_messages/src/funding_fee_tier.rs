use ruint::aliases::U256;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[messages_common::user_facing_u256_fields]
/// Users whose 14-day average gross OI is at least `min_oi_usd` get `discount` applied.
#[messages_common::wire_codec]
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
pub struct FundingFeeTier {
    /// Inclusive account-wide 14-day average gross OI threshold, USD at 18 decimals, the same
    /// precision as TWA OI values.
    #[musli(name = 0)]
    #[schema(value_type = String, example = "50000000000000000000000000")]
    pub min_oi_usd: U256,
    /// Funding discount, 1_000_000-scaled (`50_000` is 5%). Must be below 1_000_000.
    #[musli(name = 1)]
    pub discount: u32,
}
