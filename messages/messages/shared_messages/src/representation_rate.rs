//! Representation-rate configuration as the registry stores it and the clearing engine applies it.
//!
//! A representation is a token whose unit is not the canonical index unit. Its rate is read from a
//! provider contract, never configured; what the registry configures is which provider answers for
//! which token.

use crate::asset_identifier::AssetAddress;
use crate::chainaddress::{Address32, opt_address32_hex};
use crate::units::RepresentationAmount;
use alloy_primitives::U256;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use utoipa::ToSchema;

/// Provider whose contracts a representation's rate is read from.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, strum_macros::FromRepr,
)]
#[repr(u8)]
pub enum RepresentationSourceKind {
    XStocksV2 = 1,
    OndoSharesOracle = 2,
}

impl RepresentationSourceKind {
    /// The registry `sourceKind` naming this kind.
    pub fn registry_kind(&self) -> u8 {
        *self as u8
    }

    /// Whether the rate lives somewhere other than the token the mapping keys it by.
    pub fn needs_provider_contract(&self) -> bool {
        match self {
            Self::XStocksV2 => false,
            Self::OndoSharesOracle => true,
        }
    }
}

#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RepresentationSource {
    /// Provider family the rate is read from.
    pub kind: RepresentationSourceKind,

    /// Contract the rate is read from, where the kind does not resolve it from the token. It sits
    /// on the same chain as the token the mapping keys it by.
    #[serde(default, with = "opt_address32_hex")]
    #[schema(value_type = Option<String>, example = "2222222222222222222222222222222222222222000000000000000000000000")]
    pub provider_contract: Option<Address32>,
}

impl RepresentationSource {
    /// Source of `kind` naming no provider contract.
    pub fn kind_no_provider(kind: RepresentationSourceKind) -> Self {
        Self {
            kind,
            provider_contract: None,
        }
    }
}

/// When an observed pending rate becomes the current one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub enum RateActivation {
    /// Time the CE activates the pending rate at, with no further read. xStocks schedules its
    /// next multiplier this way.
    AtSeconds(u64),

    /// Pending until a later read reports the rate as current. Ondo announces a share value it
    /// switches to itself, naming no time.
    ProviderApplied,
}

/// Whether the clearing engine is converting a token, and what stops it when it is not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub enum RepresentationRateHealth {
    /// Converting at the rate its last read reported.
    Converting,

    /// Named by the mapping with no read yet landed under it.
    Unread,

    /// Last read is older than the override's `stale_after_secs`.
    Stale,

    /// The provider refused the read (halted or unlisted the token), so nothing converts.
    Refused,

    /// A read strayed past `max_rate_jump_bps`, until reads hold within it for `stale_after_secs` or the config changes.
    Quarantined,

    /// Representation configs have not loaded yet; no token converts.
    AwaitingRegistry,

    /// The token's on-chain configuration is invalid; it does not convert.
    InvalidConfig,
}

impl RepresentationRateHealth {
    /// Whether an amount converts at this address right now.
    pub fn converts(&self) -> bool {
        matches!(self, Self::Converting)
    }
}

/// Why a preview names no representation amount.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PreviewUnavailable {
    /// Representation configs have not loaded yet.
    AwaitingRegistry,

    /// The clearing engine is not converting the token: stale, refused, quarantined, unread, or
    /// its on-chain configuration is invalid.
    RateUnhealthy,

    /// No decimals for the token have reached this OMS.
    DecimalsUnknown,

    /// The representation amount truncates to nothing at the token's decimals.
    RoundsToZero,
}

/// Rate a provider has announced but is not yet converting at.
#[messages_common::user_facing_u256_fields]
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PendingRateView {
    /// Canonical units per representation unit the pending rate converts at, scaled by 1e18.
    #[schema(value_type = String, example = "820000000000000000")]
    pub canonical_per_representation: U256,

    /// Whether a clock or the provider's own next read puts the pending rate into effect.
    pub activation: RateActivation,

    /// Clock the pending rate takes over at, `null` when the provider applies it itself.
    pub effective_at_secs: Option<u64>,
}

/// Rate one representation token converts at, as the clearing engine applies it.
#[messages_common::user_facing_u256_fields]
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RepresentationRateView {
    /// Whether the clearing engine is converting the token, and why not when it is not.
    pub health: RepresentationRateHealth,

    /// Why the token is not converting, `null` while it is.
    pub unhealthy_reason: Option<String>,

    /// Canonical units per representation unit, `null` where nothing converts.
    #[schema(value_type = Option<String>, example = "800000000000000000")]
    pub canonical_per_representation: Option<U256>,

    /// Provider the rate is read from, `null` where the mapping names no provider.
    pub source: Option<RepresentationSource>,

    /// Clock the last read landed at, `null` until one does.
    pub observed_at_secs: Option<u64>,

    /// Age of the last read against this OMS's clock, `null` until a read lands.
    pub age_secs: Option<u64>,

    /// Rate the provider has announced but the clearing engine is not converting at yet.
    pub pending: Option<PendingRateView>,
}

#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RepresentationRatesResponse {
    /// Digest of the published rates; it moves whenever any rate, health or pending value moves.
    #[schema(example = "0x8f1c...")]
    pub state_id: String,

    /// Digest of the mapping these rates came from, `null` until representation configs have loaded.
    #[schema(example = "0x2b7a...")]
    pub mapping_id: Option<String>,

    /// State of every token the mapping does not name.
    pub default_state: RepresentationRateView,

    /// State of every token the mapping names, keyed by its chain address.
    #[schema(value_type = BTreeMap<String, RepresentationRateView>)]
    pub representations: BTreeMap<AssetAddress, RepresentationRateView>,
}

#[messages_common::user_facing_u256_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RepresentationPreviewRequest {
    /// Representation to pay out in, as `"<32-byte hex address>@<9-byte hex chain>"`.
    #[schema(
        value_type = String,
        example = "3073f7aaa4db83f95e9fff17424f71d4751a3073000000000000000000000000@000000000000000001"
    )]
    pub asset: AssetAddress,

    /// Canonical amount to convert, as a base-10 U256 string in 1e18 units.
    #[schema(value_type = String, example = "1010000000000000000")]
    pub canonical_amount: U256,
}

#[messages_common::user_facing_u256_fields]
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RepresentationPreviewResponse {
    /// Representation the preview pays out in.
    #[schema(
        value_type = String,
        example = "3073f7aaa4db83f95e9fff17424f71d4751a3073000000000000000000000000@000000000000000001"
    )]
    pub asset: AssetAddress,

    /// Published state this preview read.
    #[schema(example = "0x8f1c...")]
    pub state_id: String,

    /// Whether the clearing engine is converting the token, and why not when it is not.
    pub health: RepresentationRateHealth,

    /// Whether the clearing engine had a rate to approve against in this state.
    pub approval_available: bool,

    /// Why no representation amount is named, `null` when one is.
    pub unavailable_reason: Option<PreviewUnavailable>,

    /// Decimals the token transfers in, `null` where none have reached this OMS.
    #[schema(example = 2)]
    pub token_decimals: Option<i8>,

    /// Amount asked for, in the 1e18 canonical units the ledger counts in.
    #[schema(value_type = String, example = "1010000000000000000")]
    pub canonical_amount: U256,

    /// Canonical units per representation unit, scaled by 1e18.
    #[schema(value_type = Option<String>, example = "800000000000000000")]
    pub canonical_per_representation: Option<U256>,

    /// Representation units the canonical amount buys before the token's decimals, scaled by 1e18.
    #[schema(value_type = Option<String>, example = "1262500000000000000")]
    pub representation_amount: Option<RepresentationAmount>,

    /// Integer the chain would transfer, in the token's own decimals.
    #[schema(value_type = Option<String>, example = "126")]
    pub chain_amount: Option<crate::ChainAmount>,

    /// Representation units the token's decimals truncate away, scaled by 1e18.
    #[schema(value_type = Option<String>, example = "2500000000000000")]
    pub representation_remainder: Option<RepresentationAmount>,

    /// Those truncated units valued back in canonical units, scaled by 1e18.
    #[schema(value_type = Option<String>, example = "2000000000000000")]
    pub canonical_remainder: Option<U256>,
}

impl RepresentationPreviewResponse {
    /// Answers `request` with why nothing priced, naming no amounts.
    pub fn unavailable(
        request: &RepresentationPreviewRequest,
        health: RepresentationRateHealth,
        state_id: String,
        token_decimals: Option<i8>,
        reason: PreviewUnavailable,
    ) -> Self {
        Self {
            asset: request.asset,
            state_id,
            health,
            approval_available: false,
            unavailable_reason: Some(reason),
            token_decimals,
            canonical_amount: request.canonical_amount,
            canonical_per_representation: None,
            representation_amount: None,
            chain_amount: None,
            representation_remainder: None,
            canonical_remainder: None,
        }
    }
}
