//! Minimal settler, modeled on demo-algos `settler/service.py`.
//!
//! Two calls: `init_settlement` asks the OMS to authorize the swap and returns
//! the clearing-engine approval; `execute_atomic_settlement` submits the swap
//! on-chain with that approval. Assumes a live OMS and a funded settler vault,
//! so it is not run in CI. Configure via env:
//!
//! ```sh
//! TPLUS_API_URL=http://localhost:8000 \
//! RPC_URL=http://localhost:8545 \
//! VAULT=0x.. EOA_KEY=0x.. OMS_KEY=0x.. \
//! ASSET_IN=0x.. ASSET_OUT=0x.. AMOUNT_IN=1000000 AMOUNT_OUT=2000000 \
//! CHAIN_ID=42161 SETTLEMENT_NONCE=0 cargo run --example settler
//! ```

mod common;

use alloy::network::EthereumWallet;
use alloy::primitives::{Address, B256, Bytes, U256};
use alloy::providers::ProviderBuilder;
use alloy::signers::local::PrivateKeySigner;
use ed25519_dalek::SigningKey;
use orderbook_messages::account_index::TradingAccountIndex;
use orderbook_messages::user::User;
use orderbook_messages::user_requests::{InnerSettlementRequest, SettlementMode};
use shared_messages::{ChainId, ToBytes32};
use tplus_client::{TplusClient, TplusWsClient, sign_settlement_request};
use tplus_client_managers::{
    ExecuteSettlementArgs, SettlementApproval, SettlementInfo, SettlementManager,
};
use url::Url;

use common::env;

fn env_secret(key: &str) -> anyhow::Result<[u8; 32]> {
    let s = env(key)?;
    let s = s.strip_prefix("0x").unwrap_or(&s);
    hex::decode(s)?
        .try_into()
        .map_err(|_| anyhow::anyhow!("{key} must be 32 bytes"))
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let api_url = env("TPLUS_API_URL")?;
    let rpc_url: Url = env("RPC_URL")?.parse()?;
    let vault: Address = env("VAULT")?.parse()?;
    let chain_id: u64 = env("CHAIN_ID")?.parse()?;
    let token_in: Address = env("ASSET_IN")?.parse()?;
    let token_out: Address = env("ASSET_OUT")?.parse()?;
    let amount_in: U256 = env("AMOUNT_IN")?.parse()?;
    let amount_out: U256 = env("AMOUNT_OUT")?.parse()?;
    let settlement_nonce: u64 = env("SETTLEMENT_NONCE")?.parse()?;

    // OMS identity (ed25519) authorizes the settlement; its public key is also
    // the on-chain T+ user (bytes32).
    let oms_user = User::new(SigningKey::from_bytes(&env_secret("OMS_KEY")?));
    let tplus_user = B256::from(oms_user.inner.0);

    // EOA that submits the on-chain settlement tx.
    let eoa = PrivateKeySigner::from_bytes(&B256::from(env_secret("EOA_KEY")?))?;
    let provider = ProviderBuilder::new()
        .wallet(EthereumWallet::from(eoa))
        .connect_http(rpc_url);

    // 1. Authorize the swap with the OMS and receive the CE approval.
    //
    // Build the `TxSettlementRequest` from the tplus-messages types (which carry
    // their own serde encoding) and sign it with the user's ed25519 key.
    let mut client = TplusWsClient::local(api_url.parse()?);
    client.authenticate(&oms_user).await?;
    let inner = InnerSettlementRequest::new(
        oms_user.inner,
        TradingAccountIndex::DEFAULT,
        Some(oms_user.inner), // settler == self
        SettlementMode::Spot,
        token_in.to_bytes32(true),
        amount_in,
        token_out.to_bytes32(true),
        amount_out,
        ChainId::evm(chain_id),
        settlement_nonce,
        None, // expires_at
    );
    let request = sign_settlement_request(inner, None, &oms_user)?;
    // `init_settlement` returns the CE approval, which carries the chain amounts it signed.
    let ce_approval = client.init_settlement(&request, &oms_user).await?;
    let approval = SettlementApproval {
        nonce: ce_approval.inner.nonce,
        signature: Bytes::from(ce_approval.inner.signature),
        expiry: ce_approval.expiry,
        amount_in: ce_approval.amount_in.into(),
        amount_out: ce_approval.amount_out.into(),
    };
    println!("OMS approved settlement nonce {}", approval.nonce);

    // 2. Execute the atomic settlement on-chain via the settler contract.
    let manager = SettlementManager::new(provider, vault, tplus_user);
    // `mode` must match the mode signed into the OMS request above.
    let info = SettlementInfo {
        token_in,
        token_out,
        mode: SettlementMode::Spot,
        nonce: approval.nonce,
        chain_id,
        settler: None,
        sub_account: 1,
    };
    let tx = manager
        .execute_atomic_settlement(ExecuteSettlementArgs {
            info,
            approval,
            user: Some(tplus_user),
            settler: None,
            data: None,
            wait: true,
        })
        .await?;
    println!("settled on-chain: {tx}");
    Ok(())
}
