//! Deposit collateral into the vault on behalf of a T+ user.

use alloy::contract::Error as ContractError;
use alloy::primitives::{Address, B256, TxHash, U256};
use alloy::providers::Provider;
use chain_messages::api::deposit::DepositAddress;
use thiserror::Error;
use tplus_evm::{DepositForwarderFactory, DepositVault};

/// Arguments for [`DepositManager::deposit`].
#[derive(Debug, Clone)]
pub struct DepositArgs {
    /// EVM token address to deposit.
    pub token: Address,
    /// Amount in token base units.
    pub amount: U256,
    /// Override the user pubkey (bytes32). Defaults to the manager's default user.
    pub user: Option<B256>,
    /// Wait for the transaction receipt before returning.
    pub wait: bool,
}

/// Why a deposit address does not verify.
#[derive(Debug, Error)]
pub enum DepositAddressError {
    #[error("Manager is on chain {provider_chain_id}, not the deposit address's chain {chain_id}")]
    WrongChain {
        provider_chain_id: u64,
        chain_id: u64,
    },
    #[error("Deposit address {address} has no factory, so it cannot be verified")]
    NoFactory { address: Address },
    #[error(
        "DEPOSIT_FACTORY_NOT_APPROVED: Vault {vault} does not approve factory {factory} \
         as a depositor"
    )]
    FactoryNotApproved { vault: Address, factory: Address },
    #[error(
        "DEPOSIT_FACTORY_VAULT_MISMATCH: Factory {factory} deposits into vault {factory_vault}, \
         not {vault}"
    )]
    FactoryVaultMismatch {
        factory: Address,
        factory_vault: Address,
        vault: Address,
    },
    #[error(
        "DEPOSIT_ADDRESS_MISMATCH: Factory {factory} derives {derived_address} for user {user} \
         index {index}, not {address}"
    )]
    AddressMismatch {
        factory: Address,
        derived_address: Address,
        user: B256,
        index: u32,
        address: Address,
    },
    #[error(
        "DEPOSIT_BETA_GATE_BLOCKED: User {user} is not on factory {factory}'s beta allowlist, \
         so deposits sent to {address} will not be swept"
    )]
    BetaGateBlocked {
        factory: Address,
        user: B256,
        address: Address,
    },
    #[error("Could not read the chain: {0}")]
    Chain(#[from] ContractError),
}

impl DepositAddressError {
    /// The refusal code shared with the other clients, `None` when the chain did not refuse.
    pub fn code(&self) -> Option<&'static str> {
        match self {
            Self::FactoryNotApproved { .. } => Some("DEPOSIT_FACTORY_NOT_APPROVED"),
            Self::FactoryVaultMismatch { .. } => Some("DEPOSIT_FACTORY_VAULT_MISMATCH"),
            Self::AddressMismatch { .. } => Some("DEPOSIT_ADDRESS_MISMATCH"),
            Self::BetaGateBlocked { .. } => Some("DEPOSIT_BETA_GATE_BLOCKED"),
            Self::WrongChain { .. } | Self::NoFactory { .. } | Self::Chain(_) => None,
        }
    }
}

/// Deposits collateral into the vault on behalf of a T+ user.
#[derive(Debug, Clone)]
pub struct DepositManager<P> {
    provider: P,
    vault: Address,
    default_user: B256,
}

impl<P: Provider> DepositManager<P> {
    pub fn new(provider: P, vault: Address, default_user: B256) -> Self {
        Self {
            provider,
            vault,
            default_user,
        }
    }

    /// `DepositVault.deposit(user, token, amount)`. Returns the transaction hash.
    pub async fn deposit(&self, args: DepositArgs) -> anyhow::Result<TxHash> {
        let user = args.user.unwrap_or(self.default_user);
        let contract = DepositVault::new(self.vault, &self.provider);
        let pending = contract
            .deposit_1(user, args.token, args.amount)
            .send()
            .await?;
        let hash = *pending.tx_hash();
        if args.wait {
            let receipt = pending.get_receipt().await?;
            anyhow::ensure!(receipt.status(), "Deposit transaction {hash} reverted");
        }
        Ok(hash)
    }

    /// Checks on chain that `deposit_address` is `user`'s deposit address into this vault.
    /// `user` defaults to the manager's default user.
    ///
    /// # Errors
    ///
    /// The [`DepositAddressError`] for the first check the address fails.
    pub async fn verify_deposit_address(
        &self,
        deposit_address: &DepositAddress,
        user: Option<B256>,
    ) -> Result<(), DepositAddressError> {
        let user = user.unwrap_or(self.default_user);
        let DepositAddress {
            chain_id,
            index,
            address,
            factory,
            ..
        } = *deposit_address;

        let provider_chain_id = self
            .provider
            .get_chain_id()
            .await
            .map_err(ContractError::from)?;
        if provider_chain_id != chain_id {
            return Err(DepositAddressError::WrongChain {
                provider_chain_id,
                chain_id,
            });
        }

        let factory_address = factory.ok_or(DepositAddressError::NoFactory { address })?;
        let factory = DepositForwarderFactory::new(factory_address, &self.provider);

        let vault = DepositVault::new(self.vault, &self.provider);
        if !vault.canDeposit(factory_address).call().await? {
            return Err(DepositAddressError::FactoryNotApproved {
                vault: self.vault,
                factory: factory_address,
            });
        }

        let factory_vault = factory.vault().call().await?;
        if factory_vault != self.vault {
            return Err(DepositAddressError::FactoryVaultMismatch {
                factory: factory_address,
                factory_vault,
                vault: self.vault,
            });
        }

        let derived_address = factory.addressOf(user, index).call().await?;
        if derived_address != address {
            return Err(DepositAddressError::AddressMismatch {
                factory: factory_address,
                derived_address,
                user,
                index,
                address,
            });
        }

        let beta_gate_admits_user =
            !factory.betaGateEnabled().call().await? || factory.betaAllowed(user).call().await?;
        if !beta_gate_admits_user {
            return Err(DepositAddressError::BetaGateBlocked {
                factory: factory_address,
                user,
                address,
            });
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloy::primitives::keccak256;
    use alloy::sol_types::SolCall;

    #[test]
    fn test_deposit_address_error_code() {
        let cases = [
            (
                DepositAddressError::FactoryNotApproved {
                    vault: Address::ZERO,
                    factory: Address::ZERO,
                },
                Some("DEPOSIT_FACTORY_NOT_APPROVED"),
            ),
            (
                DepositAddressError::FactoryVaultMismatch {
                    factory: Address::ZERO,
                    factory_vault: Address::ZERO,
                    vault: Address::ZERO,
                },
                Some("DEPOSIT_FACTORY_VAULT_MISMATCH"),
            ),
            (
                DepositAddressError::AddressMismatch {
                    factory: Address::ZERO,
                    derived_address: Address::ZERO,
                    user: B256::ZERO,
                    index: 0,
                    address: Address::ZERO,
                },
                Some("DEPOSIT_ADDRESS_MISMATCH"),
            ),
            (
                DepositAddressError::BetaGateBlocked {
                    factory: Address::ZERO,
                    user: B256::ZERO,
                    address: Address::ZERO,
                },
                Some("DEPOSIT_BETA_GATE_BLOCKED"),
            ),
            (
                DepositAddressError::WrongChain {
                    provider_chain_id: 1,
                    chain_id: 2,
                },
                None,
            ),
            (
                DepositAddressError::NoFactory {
                    address: Address::ZERO,
                },
                None,
            ),
            (
                DepositAddressError::Chain(ContractError::UnknownFunction("vault".into())),
                None,
            ),
        ];
        for (error, code) in cases {
            assert_eq!(error.code(), code, "{error:?}");
        }
    }

    /// 4-byte selector for a Solidity function signature.
    fn selector(sig: &str) -> [u8; 4] {
        let mut out = [0u8; 4];
        out.copy_from_slice(&keccak256(sig.as_bytes())[..4]);
        out
    }

    // Locks the generated ABI against the on-chain `DepositVault` signature; a
    // field reorder or type change in the binding would flip the selector.
    #[test]
    fn test_deposit_selector() {
        assert_eq!(
            DepositVault::deposit_1Call::SELECTOR,
            selector("deposit(bytes32,address,uint256)")
        );
    }

    #[test]
    fn test_deposit_calldata_roundtrips() {
        let call = DepositVault::deposit_1Call {
            user: B256::repeat_byte(0xab),
            tokenAddress: Address::repeat_byte(0x11),
            amount: U256::from(1234u64),
        };
        let encoded = call.abi_encode();
        let decoded = DepositVault::deposit_1Call::abi_decode(&encoded).unwrap();
        assert_eq!(decoded.user, call.user);
        assert_eq!(decoded.tokenAddress, call.tokenAddress);
        assert_eq!(decoded.amount, call.amount);
    }
}
