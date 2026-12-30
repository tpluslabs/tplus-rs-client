//! Amounts typed by the unit they count in.

use crate::bytes32::ToBytes32;
use alloy_primitives::U256;
use std::cmp::Ordering;
use std::ops::{Div, Mul};

/// Tokens normalized to inventory decimals, before representation valuation.
#[messages_common::wire_codec(transparent)]
#[derive(
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Debug,
    Clone,
    Copy,
    Default,
    serde::Serialize,
    serde::Deserialize,
    derive_more::Display,
)]
#[serde(transparent)]
pub struct RepresentationAmount(#[serde(with = "messages_common::user_facing_u256")] U256);

impl RepresentationAmount {
    pub const ZERO: Self = Self(U256::ZERO);

    pub const fn new(value: U256) -> Self {
        Self(value)
    }

    pub const fn into_inner(self) -> U256 {
        self.0
    }

    pub fn is_zero(&self) -> bool {
        self.0.is_zero()
    }

    pub fn checked_add(self, rhs: Self) -> Option<Self> {
        self.0.checked_add(rhs.0).map(Self)
    }

    pub fn checked_sub(self, rhs: Self) -> Option<Self> {
        self.0.checked_sub(rhs.0).map(Self)
    }

    pub fn saturating_sub(self, rhs: Self) -> Self {
        Self(self.0.saturating_sub(rhs.0))
    }

    pub fn saturating_add(self, rhs: Self) -> Self {
        Self(self.0.saturating_add(rhs.0))
    }
}

/// Canonical asset units at inventory decimals. Construct after validating an
/// indexed amount or converting representation tokens at the applicable rate.
#[messages_common::wire_codec(transparent)]
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
    derive_more::Display,
    utoipa::ToSchema,
)]
#[serde(transparent)]
#[schema(
    value_type = String,
    description = "Canonical asset amount at inventory decimals (1e18), as a base-10 integer string.",
    example = "1000000000000000000"
)]
pub struct CanonicalAmount(#[serde(with = "messages_common::user_facing_u256")] U256);

impl CanonicalAmount {
    pub const ZERO: Self = Self(U256::ZERO);

    pub const fn new(value: U256) -> Self {
        Self(value)
    }

    pub const fn into_inner(self) -> U256 {
        self.0
    }

    pub fn is_zero(self) -> bool {
        self.0.is_zero()
    }

    pub fn checked_add(self, rhs: Self) -> Option<Self> {
        self.0.checked_add(rhs.0).map(Self)
    }

    pub fn checked_sub(self, rhs: Self) -> Option<Self> {
        self.0.checked_sub(rhs.0).map(Self)
    }
}

/// U256 value in its chain decimals. It is its own type to avoid passing ChainU256 for inventory
/// values.
#[messages_common::wire_codec(transparent)]
#[derive(
    PartialEq,
    Eq,
    Debug,
    Clone,
    Copy,
    serde::Serialize,
    serde::Deserialize,
    derive_more::From,
    derive_more::Into,
    derive_more::LowerHex,
    utoipa::ToSchema,
)]
#[serde(transparent)]
#[schema(
    value_type = String,
    description = "Token amount in the chain token's own decimals, as a base-10 integer string.",
    example = "1000000"
)]
pub struct ChainAmount(#[serde(with = "messages_common::user_facing_u256")] U256);

impl ToBytes32 for ChainAmount {
    fn to_bytes32(&self, right_pad: bool) -> [u8; 32] {
        self.0.to_bytes32(right_pad)
    }
}

impl ChainAmount {
    pub const ZERO: ChainAmount = ChainAmount(U256::ZERO);
    pub const ONE: ChainAmount = ChainAmount(U256::ONE);
}

impl From<u64> for ChainAmount {
    fn from(value: u64) -> Self {
        Self(U256::from(value))
    }
}

impl From<u128> for ChainAmount {
    fn from(value: u128) -> Self {
        Self(U256::from(value))
    }
}

impl PartialEq<U256> for ChainAmount {
    fn eq(&self, other: &U256) -> bool {
        self.0 == *other
    }
}

impl PartialOrd<U256> for ChainAmount {
    fn partial_cmp(&self, other: &U256) -> Option<Ordering> {
        self.0.partial_cmp(other)
    }
}

impl Mul<U256> for ChainAmount {
    type Output = ChainAmount;

    fn mul(self, rhs: U256) -> Self::Output {
        ChainAmount(self.0 * rhs)
    }
}

impl Div<U256> for ChainAmount {
    type Output = ChainAmount;

    fn div(self, rhs: U256) -> Self::Output {
        ChainAmount(self.0 / rhs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_chain_amount_serializes_canonical_decimal() {
        let amount = ChainAmount::from(U256::from(100));
        assert_eq!(serde_json::to_string(&amount).unwrap(), "\"100\"");
        assert_eq!(
            serde_json::from_str::<ChainAmount>("\"100\"").unwrap(),
            amount
        );
        assert_eq!(serde_json::from_str::<ChainAmount>("100").unwrap(), amount);
        assert!(serde_json::from_str::<ChainAmount>("\"0x64\"").is_err());
    }
}
