use crate::user::UserPublicKey;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use utoipa::ToSchema;

/// Signer identity with multicurve support.
#[messages_common::wire_codec]
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Hash, ToSchema)]
pub enum SignerKey {
    #[musli(name = 0)]
    Ed25519([u8; 32]),
    /// secp256k1 pubkey (e.g EVM wallets).
    #[musli(name = 1)]
    Secp256k1(#[serde(with = "serde_33")] [u8; 33]),
    /// P-256/secp256r1 pubkey (raw payload).
    #[musli(name = 2)]
    P256(#[serde(with = "serde_33")] [u8; 33]),
    /// P-256/secp256r1 pubkey with WebAuthn ceremony.
    #[musli(name = 3)]
    WebAuthn(#[serde(with = "serde_33")] [u8; 33]),
}

#[messages_common::wire_codec]
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct WebAuthnAssertion {
    #[musli(name = 0)]
    pub authenticator_data: Vec<u8>,
    #[musli(name = 1)]
    pub client_data_json: Vec<u8>,
    #[musli(name = 2)]
    pub signature: Vec<u8>,
}

#[messages_common::wire_codec]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct WebAuthnConfig {
    #[musli(name = 0)]
    pub rp_id: String,
    #[musli(name = 1)]
    pub expected_origins: Vec<String>,
}

mod serde_33 {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8; 33], s: S) -> Result<S::Ok, S::Error> {
        bytes.as_slice().serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 33], D::Error> {
        let v = <Vec<u8>>::deserialize(d)?;
        v.try_into()
            .map_err(|_| serde::de::Error::custom("expected 33 bytes"))
    }
}

impl SignerKey {
    pub fn from_master(master: &UserPublicKey) -> Self {
        SignerKey::Ed25519(master.0)
    }
}

/// Permission level an action requires, ordered `read_only` < `low` < `medium` < `high`.
/// `read_only` lets a signer log in to read the account.
#[messages_common::wire_codec]
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MultisigPermissionLevel {
    #[musli(name = 0)]
    Low = 1,
    #[musli(name = 1)]
    Medium = 2,
    #[musli(name = 2)]
    High = 3,
    #[musli(name = 3)]
    ReadOnly = 0,
}

/// Thresholds an account sets for the `low`, `medium` and `high` permission levels.
#[messages_common::wire_codec]
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
pub struct MultisigThresholds {
    /// Cumulative signer weight required for low-impact actions (placing orders,
    /// clear-position, transfers, cancelling a queued transfer, token liability repayment,
    /// resuming withdrawals). Must be > 0; default 1.
    #[musli(name = 0)]
    pub low: u32,
    /// Cumulative signer weight required for medium-impact actions (settlements,
    /// cross-venue margin changes). Must be > 0; default 1.
    #[musli(name = 1)]
    pub medium: u32,
    /// Cumulative signer weight required for high-impact actions (chain withdrawals,
    /// multisig config changes, adding an uncapped signer or changing an existing one). Must
    /// be > 0 and at most the total weight of the signers able to act at this level; default 1.
    #[musli(name = 2)]
    pub high: u32,
}

impl Default for MultisigThresholds {
    fn default() -> Self {
        Self {
            low: 1,
            medium: 1,
            high: 1,
        }
    }
}

impl MultisigThresholds {
    /// `read_only` threshold of every account, met by any one signer with weight.
    pub const READ_ONLY: u32 = 1;

    pub fn threshold_for(&self, level: MultisigPermissionLevel) -> u32 {
        match level {
            MultisigPermissionLevel::ReadOnly => Self::READ_ONLY,
            MultisigPermissionLevel::Low => self.low,
            MultisigPermissionLevel::Medium => self.medium,
            MultisigPermissionLevel::High => self.high,
        }
    }
}

/// Signer entry with expiration constraints.
#[messages_common::wire_codec]
#[derive(Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
pub struct SignerEntry {
    /// The signer's public key and scheme: Ed25519, secp256k1, P-256, or WebAuthn (a P-256 key
    /// used through a WebAuthn ceremony).
    #[musli(name = 0)]
    pub key: SignerKey,
    /// Weight this signer adds toward the action's threshold when it co-signs, unless the action
    /// is above its `max_multisig_permission_level`.
    #[musli(name = 1)]
    pub weight: u32,
    /// When the signer was first added, in nanoseconds since the Unix epoch. The CE sets it; a
    /// value sent in a config update is ignored.
    #[musli(name = 2)]
    pub created_at_ns: u64,
    /// Date after which the signer signs nothing, in nanoseconds since the Unix epoch: every action
    /// it co-signs is checked against the current time, and once past it the request is refused.
    /// `null` means no expiry. `/multisig/add-signer` never sets it; a deposit's signer config
    /// turns `0` into `null`.
    #[musli(name = 3, default, skip_encoding_if = Option::is_none)]
    #[schema(required)]
    pub expires_at_ns: Option<u64>,
    /// How long after `created_at_ns` the signer may sign orders, in nanoseconds. Only orders are
    /// checked: one is admitted when its book timestamp is at most `created_at_ns` plus this
    /// window, so an order placed inside the window still fills after it. `null` means unlimited;
    /// `0` admits only orders whose book timestamp is at or before `created_at_ns`.
    /// `/multisig/add-signer` always sets a number (its `session_duration_ns`); a deposit's signer
    /// config turns `0` into `null`.
    #[musli(name = 4, default, skip_encoding_if = Option::is_none)]
    #[schema(required)]
    pub max_signing_window_ns: Option<u64>,
    /// Highest permission level this signer may act at. On an action above it, its signature adds
    /// no weight, and an expired or out-of-window signer still rejects the request. Absent means `high`.
    #[musli(name = 5, default, skip_encoding_if = Option::is_none)]
    // serde(default) so entries serialized before this field existed still decode.
    #[serde(default)]
    #[schema(nullable = false)]
    pub max_multisig_permission_level: Option<MultisigPermissionLevel>,
}

/// Human-readable formats omit an unset `max_multisig_permission_level`, so the JSON signing payload of
/// a config with no capped signers is unchanged. Binary formats are positional and always carry
/// every field; skipping there would desync them.
impl Serialize for SignerEntry {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;

        let skip_cap =
            serializer.is_human_readable() && self.max_multisig_permission_level.is_none();
        let mut entry = serializer.serialize_struct("SignerEntry", if skip_cap { 5 } else { 6 })?;
        entry.serialize_field("key", &self.key)?;
        entry.serialize_field("weight", &self.weight)?;
        entry.serialize_field("created_at_ns", &self.created_at_ns)?;
        entry.serialize_field("expires_at_ns", &self.expires_at_ns)?;
        entry.serialize_field("max_signing_window_ns", &self.max_signing_window_ns)?;
        if !skip_cap {
            entry.serialize_field(
                "max_multisig_permission_level",
                &self.max_multisig_permission_level,
            )?;
        }
        entry.end()
    }
}

impl SignerEntry {
    /// The signer's maximum permission level, high when none is explicitly set.
    pub fn effective_max_multisig_permission_level(&self) -> MultisigPermissionLevel {
        self.max_multisig_permission_level
            .unwrap_or(MultisigPermissionLevel::High)
    }

    /// A capped signer's maximum permission level is strictly below high.
    pub fn is_capped(&self) -> bool {
        self.effective_max_multisig_permission_level() < MultisigPermissionLevel::High
    }

    pub fn is_expired(&self, now_ns: u64) -> bool {
        if let Some(exp) = self.expires_at_ns {
            if now_ns > exp {
                return true;
            }
        }
        false
    }

    pub fn is_within_signing_window(&self, order_creation_ns: u64) -> bool {
        match self.max_signing_window_ns {
            Some(window) => order_creation_ns.saturating_sub(self.created_at_ns) <= window,
            None => true,
        }
    }
}

/// Per-user multisig configuration.
#[messages_common::wire_codec]
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
pub struct MultisigConfig {
    /// Weight the account's master Ed25519 key contributes toward the action threshold when
    /// it signs.
    #[musli(name = 0)]
    pub master_weight: u32,
    /// Additional registered signers; each contributes its `weight` toward the threshold when
    /// it co-signs. Expired signers and signers outside their signing window contribute nothing.
    #[musli(name = 1)]
    pub signers: Vec<SignerEntry>,
    /// Required cumulative signer weight per permission level.
    #[musli(name = 2)]
    pub thresholds: MultisigThresholds,
}

impl MultisigConfig {
    pub fn default_for(_master: &UserPublicKey) -> Self {
        Self {
            master_weight: 1,
            signers: vec![],
            thresholds: MultisigThresholds::default(),
        }
    }

    pub fn master_weight(&self) -> u32 {
        self.master_weight
    }

    pub fn signer_entry(&self, key: &SignerKey) -> Option<&SignerEntry> {
        self.signers.iter().find(|e| &e.key == key)
    }

    pub fn signer_weight(&self, key: &SignerKey) -> Option<u32> {
        self.signer_entry(key).map(|e| e.weight)
    }

    /// Total weight of all signers (master + additional).
    pub fn total_weight(&self) -> u32 {
        self.signers
            .iter()
            .map(|e| e.weight)
            .fold(self.master_weight, u32::saturating_add)
    }

    /// Total weight of the signers able to act at the high level (master + uncapped
    /// additional signers).
    pub fn uncapped_weight(&self) -> u32 {
        self.signers
            .iter()
            .filter(|e| !e.is_capped())
            .map(|e| e.weight)
            .fold(self.master_weight, u32::saturating_add)
    }

    /// Validate the config:
    /// - No duplicate additional signers
    /// - Master key must not appear in the additional signers list
    /// - Total weight of uncapped signers >= high threshold
    /// - All thresholds > 0
    ///
    /// NB: this is an extra proection for making sure that users never
    /// end up in a state where even if all signers work together they get locked
    /// out of their account. Still, it doesn't prevent them from locking themselves
    /// out if they misconfigure weights for keys they hold or not, this is still an
    /// action that requires careful evaluation.
    ///
    /// TODO: we may want to allow users to lock themselves out completely from an account?
    /// can't think of a good use case for tplus specifically but worth thinking about.
    pub fn validate(&self, master: &UserPublicKey) -> anyhow::Result<()> {
        let master_key = SignerKey::from_master(master);

        let mut seen = HashSet::new();
        for entry in &self.signers {
            if entry.key == master_key {
                anyhow::bail!("Master key must not appear in additional signers list");
            }
            if !seen.insert(&entry.key) {
                anyhow::bail!("Duplicate signer in config");
            }
        }

        if self.thresholds.low == 0 || self.thresholds.medium == 0 || self.thresholds.high == 0 {
            anyhow::bail!("All thresholds must be greater than 0");
        }

        let total: u32 = self.uncapped_weight();
        if total < self.thresholds.high {
            anyhow::bail!(
                "Total weight of uncapped signers ({}) must be >= high threshold ({})",
                total,
                self.thresholds.high
            );
        }

        Ok(())
    }
}

#[messages_common::wire_codec]
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
pub struct AdditionalSigner {
    #[musli(name = 0)]
    pub signer: SignerKey,
    #[musli(name = 1)]
    pub signature: Vec<u8>,
}

/// Implemented by request types to declare the multisig permission level they require.
pub trait MultisigPermission {
    fn permission_level(&self) -> MultisigPermissionLevel;
}

#[cfg(test)]
mod tests {
    use super::*;
    use MultisigPermissionLevel::{High, Low, Medium, ReadOnly};

    #[test]
    fn test_multisig_permission_level_orders_read_only_lowest() {
        assert!(ReadOnly < Low && Low < Medium && Medium < High);
    }

    #[test]
    fn test_multisig_permission_level_keeps_wire_names_and_indexes() {
        for (index, (level, name)) in [
            (Low, "low"),
            (Medium, "medium"),
            (High, "high"),
            (ReadOnly, "read_only"),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(serde_json::json!(level), name);
            let level_bytes = bincode::serialize(&level).expect("a level encodes");
            assert_eq!(level_bytes, (index as u32).to_le_bytes(), "{name}");
        }
    }

    #[test]
    fn test_threshold_for_returns_each_level_threshold() {
        let thresholds = MultisigThresholds {
            low: 2,
            medium: 3,
            high: 4,
        };
        let weights = [ReadOnly, Low, Medium, High].map(|level| thresholds.threshold_for(level));
        assert_eq!(weights, [1, 2, 3, 4]);
    }
}
