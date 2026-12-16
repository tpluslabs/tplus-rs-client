//! Execute admin-approved withdrawals against the vault.

use alloy::primitives::{Address, B256, Bytes, TxHash, U256};
use alloy::providers::Provider;
use tplus_evm::deposit_vault::DepositVault;

use crate::bytes32_to_address;

/// On-chain withdrawal details (the contract `Withdrawal` struct plus routing).
#[derive(Debug, Clone)]
pub struct WithdrawalInfo {
    /// EVM token address.
    pub asset: Address,
    pub nonce: u64,
    /// 32-byte target; the on-chain target defaults to its leading 20 bytes.
    pub target: B256,
    pub chain_id: u64,
}

/// A single admin approval for a withdrawal.
#[derive(Debug, Clone)]
pub struct WithdrawalApproval {
    /// Admin signature bytes.
    pub signature: Bytes,
    /// Unix timestamp (seconds) at which this approval expires (`validUntil`).
    pub expiry: u64,
    /// State-root hash proving signing-node consensus. Required by the contract.
    pub epoch_hash: B256,
    /// Chain amount the approval signed for the vault to pay out.
    pub amount: U256,
}

/// Arguments for [`WithdrawalManager::execute_withdrawal`].
#[derive(Debug, Clone)]
pub struct ExecuteWithdrawalArgs {
    pub info: WithdrawalInfo,
    pub approvals: Vec<WithdrawalApproval>,
    /// Override the on-chain target. Defaults to `info.target` as an EVM address.
    pub target: Option<Address>,
    /// Override the user pubkey (bytes32). Defaults to the manager's default user.
    pub user: Option<B256>,
    pub wait: bool,
}

/// Executes admin-approved withdrawals against the vault.
#[derive(Debug, Clone)]
pub struct WithdrawalManager<P> {
    provider: P,
    vault: Address,
    default_user: B256,
}

impl<P: Provider> WithdrawalManager<P> {
    pub fn new(provider: P, vault: Address, default_user: B256) -> Self {
        Self {
            provider,
            vault,
            default_user,
        }
    }

    /// `DepositVault.withdraw(...)` with every approval's signature and the first one's amount, expiry and epoch hash.
    pub async fn execute_withdrawal(&self, args: ExecuteWithdrawalArgs) -> anyhow::Result<TxHash> {
        let first = args
            .approvals
            .first()
            .ok_or_else(|| anyhow::anyhow!("At least one approval is required"))?;

        let target = match args.target {
            Some(target) => target,
            None => bytes32_to_address(&args.info.target)?,
        };
        let user = args.user.unwrap_or(self.default_user);
        let valid_until = U256::from(first.expiry);
        let epoch_hash = first.epoch_hash;
        let signatures: Vec<Bytes> = args.approvals.iter().map(|a| a.signature.clone()).collect();

        let withdrawal = DepositVault::Withdrawal {
            tokenAddress: args.info.asset,
            amount: first.amount,
            nonce: args.info.nonce,
        };

        let contract = DepositVault::new(self.vault, &self.provider);
        let pending = contract
            .withdraw(
                withdrawal,
                user,
                target,
                valid_until,
                epoch_hash,
                signatures,
            )
            .send()
            .await?;
        let hash = *pending.tx_hash();
        if args.wait {
            pending.get_receipt().await?;
        }
        Ok(hash)
    }

    /// `DepositVault.withdrawalCounts(user)`.
    pub async fn get_withdrawal_count(&self, user: Option<B256>) -> anyhow::Result<u64> {
        let user = user.unwrap_or(self.default_user);
        let contract = DepositVault::new(self.vault, &self.provider);
        Ok(contract.withdrawalCounts(user).call().await?)
    }
}

#[cfg(test)]
mod tests {
    use alloy::primitives::keccak256;
    use alloy::sol_types::SolCall;
    use tplus_evm::deposit_vault::DepositVault;

    /// 4-byte selector for a Solidity function signature.
    fn selector(sig: &str) -> [u8; 4] {
        let mut out = [0u8; 4];
        out.copy_from_slice(&keccak256(sig.as_bytes())[..4]);
        out
    }

    #[test]
    fn test_withdraw_selector() {
        assert_eq!(
            DepositVault::withdrawCall::SELECTOR,
            selector("withdraw((address,uint256,uint64),bytes32,address,uint256,bytes32,bytes[])")
        );
    }

    #[test]
    fn test_withdrawal_counts_selector() {
        assert_eq!(
            DepositVault::withdrawalCountsCall::SELECTOR,
            selector("withdrawalCounts(bytes32)")
        );
    }
}
