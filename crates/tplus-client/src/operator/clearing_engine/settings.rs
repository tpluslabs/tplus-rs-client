use super::ClearingEngineClient;
use orderbook_messages::AssetIndex;
use orderbook_messages::funding_fee_tier::FundingFeeTier;
use orderbook_messages::operator_settings::{
    ApprovalDurationChainMap, AssetNettingTable, BookDecimals, CheckpointTiming,
    GovernanceAuthorities, MaxImpactSpread, OracleCadence, OraclePauses, PriceRecoveryCounts,
    PriceValidity, PromotionTiming, RewardHaircuts, VenueFadeTable, WebAuthnSetting,
};
use orderbook_messages::user::UserPublicKey;
use serde_json::Value;

impl ClearingEngineClient {
    pub async fn get_approval_durations(&self) -> anyhow::Result<ApprovalDurationChainMap> {
        self.http.get_json("approval-durations").await
    }

    pub async fn get_backstop_target(&self) -> anyhow::Result<Option<UserPublicKey>> {
        self.http.get_json("backstop-target").await
    }

    pub async fn get_checkpoint_timing(&self) -> anyhow::Result<CheckpointTiming> {
        self.http.get_json("checkpoint-timing").await
    }

    pub async fn get_rebalancing_fee_account(&self) -> anyhow::Result<Option<UserPublicKey>> {
        self.http.get_json("rebalancing-fee-account").await
    }

    pub async fn get_trading_fee_account(&self) -> anyhow::Result<Option<UserPublicKey>> {
        self.http.get_json("trading-fee-account").await
    }

    pub async fn get_interest_fee_account(&self) -> anyhow::Result<Option<UserPublicKey>> {
        self.http.get_json("interest-fee-account").await
    }

    pub async fn get_funding_fee_tiers(&self) -> anyhow::Result<Vec<FundingFeeTier>> {
        self.http.get_json("funding-fee-tiers").await
    }

    pub async fn get_rebalancing_reward_haircuts(&self) -> anyhow::Result<RewardHaircuts> {
        self.http.get_json("rebalancing-reward-haircuts").await
    }

    pub async fn get_promotion_timing(&self) -> anyhow::Result<PromotionTiming> {
        self.http.get_json("promotion-timing").await
    }

    pub async fn get_price_validity(&self) -> anyhow::Result<PriceValidity> {
        self.http.get_json("price-validity").await
    }

    /// The impact spread cap in force on a market, in basis points.
    pub async fn get_max_impact_spread(&self, asset_index: AssetIndex) -> anyhow::Result<u32> {
        let response: MaxImpactSpread = self
            .http
            .get_json(&format!("max-impact-spread/{asset_index}"))
            .await?;
        Ok(response.max_spread_bps)
    }

    pub async fn get_price_recovery_counts(&self) -> anyhow::Result<PriceRecoveryCounts> {
        self.http.get_json("price-recovery-counts").await
    }

    pub async fn get_oracle_cadence(&self) -> anyhow::Result<OracleCadence> {
        self.http.get_json("oracle-cadence").await
    }

    /// The paused source identities, each `{asset_index, source, feed_id}`.
    pub async fn get_oracle_pauses(&self) -> anyhow::Result<OraclePauses<Value>> {
        self.http.get_json("oracle-pause").await
    }

    /// The WebAuthn policy in force, its `config` `None` when passkey signatures are rejected.
    pub async fn get_webauthn(&self) -> anyhow::Result<WebAuthnSetting> {
        self.http.get_json("webauthn").await
    }

    pub async fn get_governance_authorities(&self) -> anyhow::Result<GovernanceAuthorities> {
        self.http.get_json("governance-authorities").await
    }

    pub async fn get_book_decimals(&self) -> anyhow::Result<BookDecimals<Value>> {
        self.http.get_json("book-decimals").await
    }

    pub async fn get_netting_parameters(&self) -> anyhow::Result<AssetNettingTable> {
        self.http.get_json("netting-parameters").await
    }

    pub async fn get_venue_fade_parameters(&self) -> anyhow::Result<VenueFadeTable> {
        self.http.get_json("venue-fade-parameters").await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::tests::mock_public_get;
    use orderbook_messages::operator_settings::ApprovalDurations;
    use serde_json::json;
    use shared_messages::ChainId;
    use std::collections::BTreeMap;

    #[tokio::test]
    async fn test_get_approval_durations_path_and_value() {
        let chain = ChainId::evm(1);
        let durations = json!({"withdrawal_secs": 120, "settlement_secs": 15});
        let (_server, base) = mock_public_get(
            "/approval-durations",
            json!({"per_chain": {chain.to_string(): durations}}),
        )
        .await;
        let client = ClearingEngineClient::new(base).expect("a plain HTTP client builds");
        let durations_map = client
            .get_approval_durations()
            .await
            .expect("the mock answers the read");
        assert_eq!(
            durations_map.per_chain[&chain],
            ApprovalDurations {
                withdrawal_secs: 120,
                settlement_secs: 15,
            }
        );
    }

    #[tokio::test]
    async fn test_get_backstop_target_path_and_value() {
        let target = UserPublicKey([9; 32]);
        let (_server, base) = mock_public_get("/backstop-target", json!(target)).await;
        let client = ClearingEngineClient::new(base).expect("a plain HTTP client builds");
        assert_eq!(
            client
                .get_backstop_target()
                .await
                .expect("the mock answers the read"),
            Some(target)
        );
    }

    #[tokio::test]
    async fn test_get_checkpoint_timing_path_and_value() {
        let (_server, base) =
            mock_public_get("/checkpoint-timing", json!({"interval_secs": 60})).await;
        let client = ClearingEngineClient::new(base).expect("a plain HTTP client builds");
        assert_eq!(
            client
                .get_checkpoint_timing()
                .await
                .expect("the mock answers the read"),
            CheckpointTiming { interval_secs: 60 }
        );
    }

    #[tokio::test]
    async fn test_get_trading_fee_account_path_and_value() {
        let (_server, base) = mock_public_get("/trading-fee-account", Value::Null).await;
        let client = ClearingEngineClient::new(base).expect("a plain HTTP client builds");
        assert_eq!(
            client
                .get_trading_fee_account()
                .await
                .expect("the mock answers the read"),
            None
        );
    }

    #[tokio::test]
    async fn test_get_rebalancing_reward_haircuts_path_and_value() {
        let (_server, base) = mock_public_get(
            "/rebalancing-reward-haircuts",
            json!({"global": 100_000, "per_asset": {"3": 0}}),
        )
        .await;
        let client = ClearingEngineClient::new(base).expect("a plain HTTP client builds");
        assert_eq!(
            client
                .get_rebalancing_reward_haircuts()
                .await
                .expect("the mock answers the read"),
            RewardHaircuts {
                global: 100_000,
                per_asset: BTreeMap::from([(3, 0)]),
            }
        );
    }
}
