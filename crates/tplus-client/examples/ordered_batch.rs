//! Sell QUANTITY at PRICE (whole units), clear the position and sweep the margin USD balance to funding.
//!
//! ```sh
//! TPLUS_API_URL=http://localhost:8000 OMS_KEY=0x.. ASSET=200 QUANTITY=5 PRICE=100 \
//! USD_TOKEN=a0b86991c6218b36c1d19d4a2e9eb0ce3606eb48000000000000000000000000@000000000000000001 \
//! cargo run -p tplus-client --example ordered_batch
//! ```

use alloy_primitives::B256;
use ed25519_dalek::SigningKey;
use orderbook_messages::account_index::{AccountIndex, TradingAccountIndex};
use orderbook_messages::actions::TradeTarget;
use orderbook_messages::asset_index::AssetIdentifier;
use orderbook_messages::order_side::OrderSide;
use orderbook_messages::time_in_force::TimeInForce;
use orderbook_messages::user::User;
use tplus_client::{
    OrderedBatchLimits, OrderedBatchStep, TplusClient, TplusWsClient, TradingAction,
    TransferAmount, UserOrderBuilder,
};

fn read_env(key: &str) -> anyhow::Result<String> {
    std::env::var(key).map_err(|_| anyhow::anyhow!("missing env var {key}"))
}

fn read_secret_key(key: &str) -> anyhow::Result<B256> {
    read_env(key)?
        .parse()
        .map_err(|error| anyhow::anyhow!("{key} is not a 32-byte hex key: {error}"))
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let user = User::new(SigningKey::from_bytes(&read_secret_key("OMS_KEY")?.0));
    let asset_index = read_env("ASSET")?.parse()?;
    let asset = AssetIdentifier::Index(asset_index);
    let usd_token: AssetIdentifier = read_env("USD_TOKEN")?.parse()?;
    let mut client = TplusWsClient::local(read_env("TPLUS_API_URL")?.parse()?);
    client.authenticate(&user).await?;
    let market = client.ensure_market(asset, &user).await?;

    let sell = UserOrderBuilder::for_market(user.inner, &market, OrderSide::Sell)
        .limit_decimal(
            read_env("PRICE")?.parse()?,
            read_env("QUANTITY")?.parse()?,
            TimeInForce::GoodTilCancel { post_only: false },
        )?
        .target(TradeTarget {
            account: TradingAccountIndex::DEFAULT,
            is_spot: false,
        })
        .build()?;
    let steps = OrderedBatchStep::allow_no_failures([
        TradingAction::create_order(sell),
        TradingAction::ClearPosition {
            account: TradingAccountIndex::DEFAULT,
            asset_index,
            nonce: None,
        },
        TradingAction::Transfer {
            source_index: AccountIndex::MARGIN,
            target_index: AccountIndex::MAIN,
            asset: usd_token,
            amount: TransferAmount::FullBalance,
            nonce: None,
        },
    ]);

    let report = client
        .execute_ordered_batch(&steps, &user, OrderedBatchLimits::default())
        .await?;
    for (index, result) in report.results.iter().enumerate() {
        println!("step {index}: {}", serde_json::to_string(result)?);
    }
    Ok(())
}
