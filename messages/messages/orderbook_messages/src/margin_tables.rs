//! Wire rows of the council-set margin tables the CE holds. Validation lives
//! in the margin engine, which rebuilds its tables from these rows.

use crate::{AssetIndex, VenueId};
use ruint::aliases::U256;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[messages_common::user_facing_u256_fields]
/// One asset-netting row: how a venue asset offsets its canonical T+ asset.
#[messages_common::wire_codec]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AssetNettingRow {
    /// Canonical asset index this row nets into.
    #[musli(name = 0)]
    #[schema(value_type = u64)]
    pub asset: AssetIndex,
    /// `0` is the native T+ book; any other id is an external venue.
    #[musli(name = 1)]
    pub venue: VenueId,
    /// Venue-side asset paired with `asset`, as a canonical asset index. Equal to `asset` for a
    /// plain same-asset row.
    #[musli(name = 2)]
    #[schema(value_type = u64)]
    pub venue_asset: AssetIndex,
    /// `c`: per-leg closeout cost rate in ppm (scaled by 1,000,000). Both legs pay it.
    #[musli(name = 3)]
    #[schema(example = 2000)]
    pub cost: u32,
    /// Un-offset fraction in ppm: the offset applied is
    /// `floor(min(long, short) * (1 - residual))`, so `0` offsets fully and `1000000` offsets
    /// nothing. Must be at most `1_000_000`.
    #[musli(name = 4)]
    #[schema(maximum = 1000000, example = 50000)]
    pub residual: u32,
    /// Margin-call grace period for this pair in ns; `0` grants none.
    #[musli(name = 5, default)]
    #[serde(default)]
    #[schema(required = true, example = 0)]
    pub margin_call_timeout_ns: u64,
    /// Shared offset allowance across every account, in the venue asset's base units; a decimal
    /// string on the wire, `0` when absent. Venue rows only; `"0"` grants no new offset.
    #[musli(name = 6, default)]
    #[serde(default)]
    #[schema(value_type = String, required = true, example = "0", pattern = "^[0-9]+$")]
    pub allowance: U256,
}

/// One venue's fade curve: how fast it stops backing an account once locked.
#[messages_common::wire_codec]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct VenueFadeRow {
    /// External venue the curve applies to; never `0` (the native book).
    #[musli(name = 0)]
    pub venue: VenueId,
    /// `T`, seconds: the venue backs nothing from this lock age on.
    #[musli(name = 1)]
    #[schema(minimum = 1, example = 2700)]
    pub horizon_secs: u64,
    /// `Δ`, seconds: the weight steps on multiples of this. `<= horizon_secs`.
    #[musli(name = 2)]
    #[schema(minimum = 1, example = 300)]
    pub step_secs: u64,
    /// `k`, `>= 1`: the weight is `1 - x^k`. Higher keeps more credit early.
    #[musli(name = 3)]
    #[schema(minimum = 1, example = 3)]
    pub exponent: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn netting_row_carries_the_allowance_as_a_decimal_and_defaults_it() {
        let row = AssetNettingRow {
            asset: 1,
            venue: VenueId::new(7),
            venue_asset: 2,
            cost: 3,
            residual: 4,
            margin_call_timeout_ns: 5,
            allowance: U256::from(100u64),
        };
        let json = serde_json::to_value(row).unwrap();
        assert_eq!(json["allowance"], serde_json::json!("100"));
        assert_eq!(
            serde_json::from_value::<AssetNettingRow>(json).unwrap(),
            row
        );

        let legacy = serde_json::json!({
            "asset": 1, "venue": 7, "venue_asset": 2, "cost": 3, "residual": 4,
        });
        let loaded = serde_json::from_value::<AssetNettingRow>(legacy).unwrap();
        assert_eq!(loaded.allowance, U256::ZERO);
        assert_eq!(loaded.margin_call_timeout_ns, 0);
    }
}
