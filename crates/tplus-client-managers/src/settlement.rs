//! Execute atomic settlements against the vault.

use alloy::primitives::{Address, B256, Bytes, TxHash, U256};
use alloy::providers::Provider;
use orderbook_messages::user_requests::SettlementMode;
use tplus_evm::deposit_vault::DepositVault;
use tplus_evm::signing::settlement_mode_id;

/// On-chain settlement order details (the contract `Settlement` struct).
#[derive(Debug, Clone)]
pub struct SettlementInfo {
    pub token_in: Address,
    pub token_out: Address,
    pub mode: SettlementMode,
    pub nonce: u64,
    pub chain_id: u64,
    /// Optional settler bytes32. Defaults to `user` at execute time.
    pub settler: Option<B256>,
    /// The approval digest binds this index, so it must match the one the CE
    /// signed for.
    pub sub_account: u64,
}

/// CE approval for an atomic settlement.
#[derive(Debug, Clone)]
pub struct SettlementApproval {
    /// Must match [`SettlementInfo::nonce`].
    pub nonce: u64,
    /// CE signature bytes.
    pub signature: Bytes,
    /// Unix timestamp (seconds) the approval is valid until (`validUntil`).
    pub expiry: u64,
    /// Chain amount the approval signed for the vault to take in.
    pub amount_in: U256,
    /// Chain amount the approval signed for the vault to send out.
    pub amount_out: U256,
}

/// Arguments for [`SettlementManager::execute_atomic_settlement`].
#[derive(Debug, Clone)]
pub struct ExecuteSettlementArgs {
    pub info: SettlementInfo,
    pub approval: SettlementApproval,
    /// Override the user bytes32. Defaults to the manager's default user.
    pub user: Option<B256>,
    /// Override the settler bytes32. Defaults to `info.settler` then `user`.
    pub settler: Option<B256>,
    /// Bytes payload forwarded to the executor callback. Defaults to empty.
    pub data: Option<Bytes>,
    pub wait: bool,
}

/// Executes atomic settlements against the vault.
#[derive(Debug, Clone)]
pub struct SettlementManager<P> {
    provider: P,
    vault: Address,
    default_user: B256,
}

impl<P: Provider> SettlementManager<P> {
    pub fn new(provider: P, vault: Address, default_user: B256) -> Self {
        Self {
            provider,
            vault,
            default_user,
        }
    }

    /// `DepositVault.executeAtomicSettlement(...)`. Errors if the approval nonce
    /// does not match the order nonce. Returns the transaction hash.
    pub async fn execute_atomic_settlement(
        &self,
        args: ExecuteSettlementArgs,
    ) -> anyhow::Result<TxHash> {
        if args.approval.nonce != args.info.nonce {
            anyhow::bail!(
                "Approval nonce {} does not match expected nonce {}",
                args.approval.nonce,
                args.info.nonce
            );
        }

        let user = args.user.unwrap_or(self.default_user);
        let settler = args.settler.or(args.info.settler).unwrap_or(user);
        let data = args.data.unwrap_or_default();

        let order = DepositVault::Settlement {
            tokenOut: args.info.token_out,
            amountOut: args.approval.amount_out,
            tokenIn: args.info.token_in,
            amountIn: args.approval.amount_in,
            mode: settlement_mode_id(args.info.mode),
            user,
            account: args.info.sub_account,
            nonce: args.info.nonce,
            validUntil: U256::from(args.approval.expiry),
        };

        let contract = DepositVault::new(self.vault, &self.provider);
        let pending = contract
            .executeAtomicSettlement(order, settler, data, args.approval.signature.clone())
            .send()
            .await?;
        let hash = *pending.tx_hash();
        if args.wait {
            let receipt = pending.get_receipt().await?;
            anyhow::ensure!(receipt.status(), "Settlement transaction {hash} reverted");
        }
        Ok(hash)
    }

    /// `DepositVault.settlementCounts(user, sub_account)`.
    pub async fn get_settlement_count(
        &self,
        user: Option<B256>,
        sub_account: u64,
    ) -> anyhow::Result<u64> {
        let user = user.unwrap_or(self.default_user);
        let contract = DepositVault::new(self.vault, &self.provider);
        Ok(contract.settlementCounts(user, sub_account).call().await?)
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
    fn test_execute_atomic_settlement_selector() {
        assert_eq!(
            DepositVault::executeAtomicSettlementCall::SELECTOR,
            selector(
                "executeAtomicSettlement((address,uint256,address,uint256,uint8,bytes32,uint64,uint64,uint256),bytes32,bytes,bytes)"
            )
        );
    }

    #[test]
    fn test_settlement_counts_selector() {
        assert_eq!(
            DepositVault::settlementCountsCall::SELECTOR,
            selector("settlementCounts(bytes32,uint64)")
        );
    }
}
