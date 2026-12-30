//! Execute admin-approved withdrawals against the vault.

use alloy::eips::BlockId;
use alloy::primitives::{Address, B256, Bytes, TxHash, U256};
use alloy::providers::Provider;
use anyhow::Context;
use orderbook_messages::user_requests::{QueuedWithdrawalView, WithdrawalQueueStatusView};
use shared_messages::chainid::ChainRoute;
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

/// A queued withdrawal with the approvals of one signed payload; none while it awaits signatures.
#[derive(Debug, Clone)]
pub struct QueuedWithdrawal {
    pub info: WithdrawalInfo,
    pub approvals: Vec<WithdrawalApproval>,
}

/// Fails for a withdrawal that is not on an EVM chain.
impl TryFrom<QueuedWithdrawalView> for QueuedWithdrawal {
    type Error = anyhow::Error;

    fn try_from(row: QueuedWithdrawalView) -> anyhow::Result<Self> {
        let chain = row.asset.chain();
        anyhow::ensure!(
            chain.routing_id == ChainRoute::EVM as u8,
            "Withdrawal nonce {} is on {}, not an EVM chain",
            row.nonce,
            chain.readable_id()
        );
        let approvals = match row.status {
            WithdrawalQueueStatusView::AwaitingSignature => Vec::new(),
            WithdrawalQueueStatusView::Approved { approvals } => approvals
                .into_iter()
                .map(|approval| WithdrawalApproval {
                    signature: approval.inner.signature.into(),
                    expiry: approval.expiry,
                    epoch_hash: approval.epoch_hash.into(),
                    amount: approval.amount.into(),
                })
                .collect(),
        };
        Ok(Self {
            info: WithdrawalInfo {
                asset: row.asset.evm_address()?,
                nonce: row.nonce,
                target: row.target.into(),
                chain_id: chain.vm_id(),
            },
            approvals,
        })
    }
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
            let receipt = pending.get_receipt().await?;
            anyhow::ensure!(receipt.status(), "Withdrawal transaction {hash} reverted");
        }
        Ok(hash)
    }

    /// Executes the user's queued withdrawals on the provider's chain, lowest nonce first.
    ///
    /// The vault moves its count past any nonce it executes, so a higher nonce strands every
    /// lower one. Stops at the first withdrawal without a complete approval, and passes over
    /// the ones the chain's latest block has expired. Returns the withdrawals executed, in
    /// nonce order.
    ///
    /// `queued` holds the rows of `TplusWsClient::get_withdrawal_status`, each converted with
    /// [`QueuedWithdrawal::try_from`].
    pub async fn execute_approved_withdrawals(
        &self,
        queued: Vec<QueuedWithdrawal>,
        user: Option<B256>,
    ) -> anyhow::Result<Vec<WithdrawalInfo>> {
        let chain_id = self.provider.get_chain_id().await?;
        let lowest_nonce = self.get_withdrawal_count(user).await?;
        let quorum = self.get_withdrawal_quorum().await?;
        let chain_secs = self.get_latest_block_secs().await?;
        let approved =
            select_approved_withdrawals(queued, chain_id, lowest_nonce, quorum, chain_secs);

        let mut executed: Vec<WithdrawalInfo> = Vec::with_capacity(approved.len());
        for QueuedWithdrawal { info, approvals } in approved {
            // Wait for each receipt: a later nonce must not land before an earlier one.
            self.execute_withdrawal(ExecuteWithdrawalArgs {
                info: info.clone(),
                approvals,
                target: None,
                user,
                wait: true,
            })
            .await
            .with_context(|| {
                let executed_nonces: Vec<u64> = executed.iter().map(|done| done.nonce).collect();
                format!(
                    "Withdrawal nonce {} failed; already executed: {executed_nonces:?}",
                    info.nonce
                )
            })?;
            executed.push(info);
        }
        Ok(executed)
    }

    /// The latest block's timestamp; the vault expires approvals against block time.
    async fn get_latest_block_secs(&self) -> anyhow::Result<u64> {
        let block = self
            .provider
            .get_block(BlockId::latest())
            .await?
            .context("The chain returned no latest block")?;
        Ok(block.header.timestamp)
    }

    /// `DepositVault.withdrawalQuorum()`.
    pub async fn get_withdrawal_quorum(&self) -> anyhow::Result<U256> {
        let contract = DepositVault::new(self.vault, &self.provider);
        Ok(contract.withdrawalQuorum().call().await?)
    }

    /// `DepositVault.withdrawalCounts(user)`.
    pub async fn get_withdrawal_count(&self, user: Option<B256>) -> anyhow::Result<u64> {
        let user = user.unwrap_or(self.default_user);
        let contract = DepositVault::new(self.vault, &self.provider);
        Ok(contract.withdrawalCounts(user).call().await?)
    }
}

/// A live quorum per nonce on `chain_id` from `lowest_nonce` up, lowest nonce first, stopping
/// at the first nonce still awaiting one; a nonce with only expired approvals is passed over.
fn select_approved_withdrawals(
    mut queued: Vec<QueuedWithdrawal>,
    chain_id: u64,
    lowest_nonce: u64,
    quorum: U256,
    chain_secs: u64,
) -> Vec<QueuedWithdrawal> {
    queued.retain(|row| {
        // The vault only refuses once its block time is past the expiry.
        let is_expired =
            !row.approvals.is_empty() && row.approvals.iter().all(|a| a.expiry < chain_secs);
        row.info.chain_id == chain_id && row.info.nonce >= lowest_nonce && !is_expired
    });
    queued.sort_by_key(|row| row.info.nonce);

    let mut approved = Vec::new();
    for nonce_rows in queued.chunk_by(|a, b| a.info.nonce == b.info.nonce) {
        let Some(row) = nonce_rows
            .iter()
            .find(|row| is_complete_approval(&row.approvals, quorum))
        else {
            break;
        };
        approved.push(row.clone());
    }
    approved
}

/// At least `quorum` approvals, all signing one amount, expiry and epoch hash.
fn is_complete_approval(approvals: &[WithdrawalApproval], quorum: U256) -> bool {
    let Some(first) = approvals.first() else {
        return false;
    };
    U256::from(approvals.len()) >= quorum
        && approvals.iter().all(|a| {
            (a.amount, a.expiry, a.epoch_hash) == (first.amount, first.expiry, first.epoch_hash)
        })
}

#[cfg(test)]
mod tests {
    use alloy::primitives::{Address, B256, Bytes, U256, keccak256};
    use alloy::sol_types::SolCall;
    use orderbook_messages::user_requests::QueuedWithdrawalView;
    use serde_json::json;
    use tplus_evm::deposit_vault::DepositVault;

    use super::{
        QueuedWithdrawal, WithdrawalApproval, WithdrawalInfo, select_approved_withdrawals,
    };

    const CHAIN_ID: u64 = 11_155_111;
    const CHAIN_SECS: u64 = 1_000;

    fn build_row(nonce: u64, chain_id: u64, expiries: &[u64]) -> QueuedWithdrawal {
        QueuedWithdrawal {
            info: WithdrawalInfo {
                asset: Address::repeat_byte(0x22),
                nonce,
                target: B256::repeat_byte(0x33),
                chain_id,
            },
            approvals: expiries
                .iter()
                .map(|&expiry| WithdrawalApproval {
                    signature: Bytes::from_static(&[1]),
                    expiry,
                    epoch_hash: B256::repeat_byte(0x11),
                    amount: U256::from(7),
                })
                .collect(),
        }
    }

    fn build_approved_row(nonce: u64) -> QueuedWithdrawal {
        build_row(nonce, CHAIN_ID, &[CHAIN_SECS + 1])
    }

    fn build_awaiting_row(nonce: u64) -> QueuedWithdrawal {
        build_row(nonce, CHAIN_ID, &[])
    }

    fn select_nonces(queued: Vec<QueuedWithdrawal>, quorum: u64) -> Vec<u64> {
        select_approved_withdrawals(queued, CHAIN_ID, 4, U256::from(quorum), CHAIN_SECS)
            .iter()
            .map(|row| row.info.nonce)
            .collect()
    }

    #[test]
    fn test_select_orders_by_nonce_and_stops_at_first_unapproved() {
        let queued = vec![
            build_approved_row(7),
            build_approved_row(3), // below the vault's count
            build_awaiting_row(6),
            build_row(6, 1, &[CHAIN_SECS + 1]), // approved on another chain
            build_approved_row(5),
            build_approved_row(4),
        ];
        assert_eq!(select_nonces(queued, 1), vec![4, 5]);
    }

    #[test]
    fn test_select_skips_missing_nonces() {
        let queued = vec![build_approved_row(8), build_approved_row(5)];
        assert_eq!(select_nonces(queued, 1), vec![5, 8]);
    }

    #[test]
    fn test_select_takes_the_complete_payload_of_a_nonce() {
        let queued = vec![build_awaiting_row(4), build_approved_row(4)];
        assert_eq!(select_nonces(queued, 1), vec![4]);
    }

    #[test]
    fn test_select_stops_below_quorum() {
        let two_signatures = build_row(5, CHAIN_ID, &[CHAIN_SECS + 1, CHAIN_SECS + 1]);
        let queued = vec![build_approved_row(4), two_signatures.clone()];
        assert_eq!(select_nonces(queued, 2), Vec::<u64>::new());
        assert_eq!(select_nonces(vec![two_signatures], 2), vec![5]);
    }

    #[test]
    fn test_select_stops_at_approvals_signing_different_payloads() {
        let queued = vec![
            build_row(4, CHAIN_ID, &[CHAIN_SECS + 1, CHAIN_SECS + 2]),
            build_approved_row(5),
        ];
        assert_eq!(select_nonces(queued, 1), Vec::<u64>::new());
    }

    #[test]
    fn test_select_passes_over_expired_but_not_at_the_expiry_second() {
        let queued = vec![
            build_row(4, CHAIN_ID, &[CHAIN_SECS - 1]),
            build_row(5, CHAIN_ID, &[CHAIN_SECS]),
        ];
        assert_eq!(select_nonces(queued, 1), vec![5]);
    }

    #[test]
    fn test_select_takes_a_live_approval_after_an_expired_one_of_the_same_nonce() {
        let queued = vec![
            build_row(4, CHAIN_ID, &[CHAIN_SECS - 1]),
            build_approved_row(4),
            build_approved_row(5),
        ];
        assert_eq!(select_nonces(queued, 1), vec![4, 5]);
    }

    #[test]
    fn test_select_passes_over_an_expired_approval_below_quorum() {
        let queued = vec![
            build_row(4, CHAIN_ID, &[CHAIN_SECS - 1]),
            build_approved_row(5),
        ];
        assert_eq!(select_nonces(queued, 2), Vec::<u64>::new());
        let queued = vec![
            build_row(4, CHAIN_ID, &[CHAIN_SECS - 1]),
            build_row(5, CHAIN_ID, &[CHAIN_SECS + 1, CHAIN_SECS + 1]),
        ];
        assert_eq!(select_nonces(queued, 2), vec![5]);
    }

    #[test]
    fn test_select_stops_at_an_expired_approval_with_another_still_awaited() {
        let queued = vec![
            build_row(4, CHAIN_ID, &[CHAIN_SECS - 1]),
            build_awaiting_row(4),
            build_approved_row(5),
        ];
        assert_eq!(select_nonces(queued, 1), Vec::<u64>::new());
    }

    /// A `/withdrawal/status` row for nonce 7 on `chain`, the 9-byte hex chain id.
    fn build_status_row(chain: &str, status: serde_json::Value) -> QueuedWithdrawalView {
        serde_json::from_value(json!({
            "user": "aa".repeat(32),
            "asset": format!("{}{}@{chain}", "22".repeat(20), "00".repeat(12)),
            "amount": "7000000000000000000",
            "nonce": 7,
            "target": "33".repeat(32),
            "status": status,
        }))
        .unwrap()
    }

    #[test]
    fn test_queued_withdrawal_from_a_status_row() {
        let approved = json!({
            "type": "approved",
            "approvals": [{
                "inner": { "signature": "0102", "nonce": 7 },
                "expiry": 1_001,
                "chain_id": "000000000000aa36a7",
                "epoch_hash": vec![0x11; 32],
                "amount": "7000000",
                "conversion": {
                    "canonical_per_representation": "1000000000000000000",
                    "state_id": B256::ZERO,
                    "canonical_amount": "7000000000000000000",
                    "representation_amount": "7000000000000000000",
                    "chain_amount": "7000000",
                    "representation_remainder": "0",
                },
            }],
        });
        let row =
            QueuedWithdrawal::try_from(build_status_row("000000000000aa36a7", approved)).unwrap();
        assert_eq!(row.info.asset, Address::repeat_byte(0x22));
        assert_eq!(row.info.nonce, 7);
        assert_eq!(row.info.target, B256::repeat_byte(0x33));
        assert_eq!(row.info.chain_id, CHAIN_ID);
        let [approval] = row.approvals.as_slice() else {
            panic!("expected one approval, got {:?}", row.approvals);
        };
        assert_eq!(approval.signature, Bytes::from_static(&[1, 2]));
        assert_eq!(approval.expiry, 1_001);
        assert_eq!(approval.epoch_hash, B256::repeat_byte(0x11));
        // The chain amount the approval signed, not the row's canonical amount.
        assert_eq!(approval.amount, U256::from(7_000_000));
    }

    #[test]
    fn test_queued_withdrawal_awaiting_signature_has_no_approvals() {
        let status = json!({ "type": "awaiting_signature" });
        let row =
            QueuedWithdrawal::try_from(build_status_row("000000000000aa36a7", status)).unwrap();
        assert!(row.approvals.is_empty());
    }

    #[test]
    fn test_queued_withdrawal_refuses_a_chain_that_is_not_evm() {
        // Solana's route with the vm id of an EVM chain.
        let status = json!({ "type": "awaiting_signature" });
        let error =
            QueuedWithdrawal::try_from(build_status_row("010000000000aa36a7", status)).unwrap_err();
        assert!(error.to_string().contains("not an EVM chain"), "{error}");
    }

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
