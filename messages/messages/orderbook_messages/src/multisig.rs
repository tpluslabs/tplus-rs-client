use crate::user::UserPublicKey;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use utoipa::ToSchema;

/// Signer identity with multicurve support.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Hash, ToSchema)]
pub enum SignerKey {
    Ed25519([u8; 32]),
    /// secp256k1 pubkey (e.g EVM wallets).
    Secp256k1(#[serde(with = "serde_33")] [u8; 33]),
    /// P-256/secp256r1 pubkey (raw payload).
    P256(#[serde(with = "serde_33")] [u8; 33]),
    /// P-256/secp256r1 pubkey with WebAuthn ceremony.
    WebAuthn(#[serde(with = "serde_33")] [u8; 33]),
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct WebAuthnAssertion {
    pub authenticator_data: Vec<u8>,
    pub client_data_json: Vec<u8>,
    pub signature: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct WebAuthnConfig {
    pub rp_id: String,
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

/// Permission level an action requires, for threshold lookup. Totally ordered: low < medium < high.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum MultisigPermissionLevel {
    Low,
    Medium,
    High,
}

/// Threshold required for each permission level.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
pub struct MultisigThresholds {
    pub low: u32,
    pub medium: u32,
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
    pub fn threshold_for(&self, level: MultisigPermissionLevel) -> u32 {
        match level {
            MultisigPermissionLevel::Low => self.low,
            MultisigPermissionLevel::Medium => self.medium,
            MultisigPermissionLevel::High => self.high,
        }
    }
}

/// Signer entry with expiration constraints.
#[derive(Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
pub struct SignerEntry {
    /// The signer's public key and scheme: Ed25519, secp256k1, P-256, or WebAuthn (a P-256 key
    /// used through a WebAuthn ceremony).
    pub key: SignerKey,
    /// Weight this signer adds toward the action's threshold when it co-signs, unless the action
    /// is above its `max_multisig_permission_level`.
    pub weight: u32,
    /// When the signer was first added, in nanoseconds since the Unix epoch. The CE sets it; a
    /// value sent in a config update is ignored.
    pub created_at_ns: u64,
    /// Date after which the signer signs nothing, in nanoseconds since the Unix epoch: every action
    /// it co-signs is checked against the current time, and once past it the request is refused.
    /// `null` means no expiry. `/multisig/add-signer` never sets it; a deposit's signer config
    /// turns `0` into `null`.
    #[schema(required)]
    pub expires_at_ns: Option<u64>,
    /// How long after `created_at_ns` the signer may sign orders, in nanoseconds. Only orders are
    /// checked: one is admitted when its book timestamp is at most `created_at_ns` plus this
    /// window, so an order placed inside the window still fills after it. `null` means unlimited;
    /// `0` admits only orders whose book timestamp is at or before `created_at_ns`.
    /// `/multisig/add-signer` always sets a number (its `session_duration_ns`); a deposit's signer
    /// config turns `0` into `null`.
    #[schema(required)]
    pub max_signing_window_ns: Option<u64>,
    /// Highest permission level this signer may act at. On an action above it, its signature is
    /// ignored and adds no weight; the other signatures decide. Absent means `high` (uncapped).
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
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
pub struct MultisigConfig {
    pub master_weight: u32,
    pub signers: Vec<SignerEntry>,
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

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
pub struct AdditionalSigner {
    pub signer: SignerKey,
    pub signature: Vec<u8>,
}

/// Implemented by request types to declare the multisig permission level they require.
pub trait MultisigPermission {
    fn permission_level(&self) -> MultisigPermissionLevel;
}
