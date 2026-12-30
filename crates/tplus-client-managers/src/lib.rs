//! EVM `DepositVault` managers, ported from `@tplus/managers`.
//!
//! Each manager wraps an alloy [`Provider`](alloy::providers::Provider) and the
//! vault address. Write methods need the provider to carry a wallet; read
//! methods do not.

use alloy::primitives::{Address, B256};
use shared_messages::to_evm_address;

pub mod deposit;
pub mod settlement;
pub mod withdrawal;

pub use deposit::{DepositAddressError, DepositArgs, DepositManager};
pub use settlement::{
    ExecuteSettlementArgs, SettlementApproval, SettlementInfo, SettlementManager,
};
pub use withdrawal::{
    ExecuteWithdrawalArgs, QueuedWithdrawal, WithdrawalApproval, WithdrawalInfo, WithdrawalManager,
};

/// The EVM address left-aligned in a 32-byte value; errors when any later byte is set.
pub fn bytes32_to_address(value: &B256) -> anyhow::Result<Address> {
    to_evm_address(&value.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloy::hex;

    #[test]
    fn test_bytes32_to_address_left_aligned_evm() {
        for evm in [
            "62622e77d1349face943c6e7d5c01c61465fe1dc",
            "02c84e944f97f4a4f60221e6fb5d5dbae49c7aab",
            "00c84e944f97f4a4f60221e6fb5d5dbae49c7aab",
            "0000000000000000000000000000000000000001",
        ] {
            let mut raw = [0u8; 32];
            raw[..20].copy_from_slice(&hex::decode(evm).unwrap());
            let address = bytes32_to_address(&B256::from(raw)).unwrap();
            assert_eq!(address.0.as_slice(), &raw[..20], "{evm}");
        }
    }

    #[test]
    fn test_bytes32_to_address_rejects_solana() {
        for solana in [
            "ab".repeat(32),
            format!("00{}", "ab".repeat(31)),
            format!("02{}", "ab".repeat(31)),
        ] {
            let raw: [u8; 32] = hex::decode(&solana).unwrap().try_into().unwrap();
            assert!(bytes32_to_address(&B256::from(raw)).is_err(), "{solana}");
        }
    }
}
