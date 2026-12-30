//! The values the clearing engine's unsigned settings `GET` routes return.

use crate::margin_tables::{AssetNettingRow, VenueFadeRow};
use crate::multisig::WebAuthnConfig;
use crate::AssetIndex;
use ruint::aliases::U256;
use serde::{Deserialize, Serialize};
use shared_messages::ChainId;
use std::collections::BTreeMap;

/// One chain's withdrawal and settlement approval durations, in seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalDurations {
    pub withdrawal_secs: u64,
    pub settlement_secs: u64,
}

/// The approval durations in force, per chain.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalDurationChainMap {
    pub per_chain: BTreeMap<ChainId, ApprovalDurations>,
}

/// The seconds between checkpoints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckpointTiming {
    pub interval_secs: u64,
}

/// Rebalancing reward haircuts in parts per million. `per_asset` overrides `global`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RewardHaircuts {
    pub global: u32,
    pub per_asset: BTreeMap<AssetIndex, u32>,
}

/// How long the CE and orderbook wait before promoting a new leader.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromotionTiming {
    pub ce_promotion_delta_ms: u64,
    pub ob_promotion_delta_ms: u64,
}

/// How long the mark and last-trade prices, and the impact price, stay valid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PriceValidity {
    pub mark_last_ttl_secs: u64,
    pub impact_ttl_secs: u64,
}

/// A market's cap on the impact spread, in basis points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaxImpactSpread {
    pub asset_index: AssetIndex,
    pub max_spread_bps: u32,
}

/// Updates in a row a stale oracle or impact price needs before it is used again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PriceRecoveryCounts {
    pub oracle_recovery_count: u8,
    pub impact_recovery_count: u8,
}

/// The oracle poll interval and report skew cap in force.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OracleCadence {
    pub poll_interval_ms: u64,
    pub skew_cap_secs: u64,
}

#[messages_common::user_facing_u256_fields]
/// The cross-margin limit a (user, venue) pair is on, in 1e18 units.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VenueLimit {
    pub limit: U256,
}

/// Whether a venue's cross-margin allowlist admits a user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct XmAllowlistMembership {
    pub allowed: bool,
}

/// One authority's signers, compressed hex keys for the committee, `0x` addresses for the council.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GovernanceAuthorityMembers {
    pub members: Vec<String>,
    pub threshold: usize,
}

/// The governance authorities a replica holds, each `None` until read from chain.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GovernanceAuthorities {
    pub operator_committee: Option<GovernanceAuthorityMembers>,
    pub risk_council: Option<GovernanceAuthorityMembers>,
}

/// The oracle sources paused, by asset and feed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OraclePauses<Source> {
    pub paused_sources: Vec<Source>,
}

/// The netting rows in force, one per asset and venue pair.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetNettingTable {
    pub asset_pairs: Vec<AssetNettingRow>,
}

/// The fade curves in force, one per venue.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VenueFadeTable {
    pub venues: Vec<VenueFadeRow>,
}

/// The book price and size decimals in force, by asset identifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookDecimals<Config> {
    pub assets: BTreeMap<String, Config>,
}

/// The WebAuthn relying party in force, `None` until set.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebAuthnSetting {
    pub config: Option<WebAuthnConfig>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::de::DeserializeOwned;
    use serde_json::{json, Value};
    use std::fmt::Debug;

    fn assert_round_trip<T: Serialize + DeserializeOwned + PartialEq + Debug>(
        value: T,
        expected: Value,
    ) {
        assert_eq!(
            serde_json::to_value(&value).expect("a settings value serializes"),
            expected
        );
        assert_eq!(
            serde_json::from_value::<T>(expected).expect("its JSON deserializes"),
            value
        );
    }

    #[test]
    fn test_serde_json_settings_decimal_and_map_keys() {
        let durations = ApprovalDurations {
            withdrawal_secs: 120,
            settlement_secs: 15,
        };
        let chain = ChainId::evm(1).to_string();
        assert_round_trip(
            ApprovalDurationChainMap {
                per_chain: BTreeMap::from([(ChainId::evm(1), durations)]),
            },
            json!({"per_chain": {chain: {"withdrawal_secs": 120, "settlement_secs": 15}}}),
        );
        assert_round_trip(
            RewardHaircuts {
                global: 100_000,
                per_asset: BTreeMap::from([(3, 0)]),
            },
            json!({"global": 100_000, "per_asset": {"3": 0}}),
        );
        assert_round_trip(
            VenueLimit {
                limit: U256::from(250_000_000_000_000_000_000u128),
            },
            json!({"limit": "250000000000000000000"}),
        );
        assert_round_trip(WebAuthnSetting { config: None }, json!({"config": null}));
    }
}
