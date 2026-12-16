//! Verifies a deposit address from the deposit sweeper against the chain. Configure via env:
//!
//! ```sh
//! RPC_URL=http://localhost:8545 VAULT=0x.. TPLUS_USER=0x.. CHAIN_ID=31337 INDEX=0 \
//! DEPOSIT_ADDRESS=0x.. FACTORY=0x.. cargo run --example verify_deposit_address
//! ```

mod common;

use alloy::primitives::{Address, B256};
use alloy::providers::ProviderBuilder;
use chain_messages::api::deposit::DepositAddress;
use tplus_client_managers::DepositManager;

use common::env;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let provider = ProviderBuilder::new().connect_http(env("RPC_URL")?.parse()?);
    let user: B256 = env("TPLUS_USER")?.parse()?;
    let manager = DepositManager::new(provider, env("VAULT")?.parse()?, user);
    let deposit_address = DepositAddress {
        chain_id: env("CHAIN_ID")?.parse()?,
        index: env("INDEX")?.parse()?,
        address: env("DEPOSIT_ADDRESS")?.parse()?,
        factory: Some(env("FACTORY")?.parse::<Address>()?),
        retired: false,
    };
    manager
        .verify_deposit_address(&deposit_address, None)
        .await?;
    println!("{} is {user}'s deposit address", deposit_address.address);
    Ok(())
}
