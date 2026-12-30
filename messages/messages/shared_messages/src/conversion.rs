//! How a canonical ledger amount becomes the integer a chain transfers.

use crate::{ChainAmount, RepresentationAmount};
use alloy_primitives::{B256, U256};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// What a leg's canonical amount became under the rate its approval was signed at.
#[messages_common::user_facing_u256_fields]
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ConversionInfo {
    /// Canonical units per representation unit the approval was signed at, scaled by 1e18.
    #[musli(name = 0)]
    #[schema(value_type = String, example = "800000000000000000")]
    pub canonical_per_representation: U256,

    /// Digest of the rate state the clearing engine resolved against.
    #[musli(name = 1)]
    #[schema(value_type = String)]
    pub state_id: B256,

    /// Amount debited from the ledger, in 1e18 canonical units.
    #[musli(name = 2)]
    #[schema(value_type = String, example = "1010000000000000000")]
    pub canonical_amount: U256,

    /// Representation units the canonical amount bought before the token's decimals,
    /// scaled by 1e18.
    #[musli(name = 3)]
    #[schema(value_type = String, example = "1262500000000000000")]
    pub representation_amount: RepresentationAmount,

    /// Integer the chain transfers, in the token's own decimals.
    #[musli(name = 4)]
    pub chain_amount: ChainAmount,

    /// Representation units the token's decimals truncated away, scaled by 1e18.
    #[musli(name = 5)]
    #[schema(value_type = String, example = "2500000000000000")]
    pub representation_remainder: RepresentationAmount,
}

impl ConversionInfo {
    /// Describe a token withdrawal without representation valuation.
    ///
    /// The ledger and representation amounts are identical inventory units. A zero
    /// state id denotes that no rate state was used. Chain decimal truncation is
    /// supplied by the caller, including the representation remainder.
    pub fn one_to_one(
        representation_amount: RepresentationAmount,
        chain_amount: ChainAmount,
        representation_remainder: RepresentationAmount,
    ) -> Self {
        Self {
            canonical_per_representation: U256::from(1_000_000_000_000_000_000u64),
            state_id: B256::ZERO,
            canonical_amount: representation_amount.into_inner(),
            representation_amount,
            chain_amount,
            representation_remainder,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_conversion_preserves_chain_truncation_without_a_rate_state() {
        let tokens = RepresentationAmount::new(U256::from(1_250_000_000_000_000_000u64));
        let remainder = RepresentationAmount::new(U256::from(250_000_000_000_000_000u64));
        let conversion = ConversionInfo::one_to_one(tokens, ChainAmount::ONE, remainder);
        assert_eq!(
            conversion.canonical_per_representation,
            U256::from(1_000_000_000_000_000_000u64)
        );
        assert_eq!(conversion.state_id, B256::ZERO);
        assert_eq!(conversion.canonical_amount, tokens.into_inner());
        assert_eq!(conversion.representation_amount, tokens);
        assert_eq!(conversion.chain_amount, ChainAmount::ONE);
        assert_eq!(conversion.representation_remainder, remainder);
    }
}
