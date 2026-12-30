use crate::asset_registry::{
    DEFAULT_BUFFER_MULTIPLE, RISK_PARAM_RATE_SCALING_DENOMINATOR, RISK_PARAM_SCALING_DENOMINATOR,
};
use alloy_primitives::U256;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

const DEFAULT_MIN_REDEMPTION_DELAY_SECONDS: u32 = 0;

#[messages_common::user_facing_u256_fields]
/// Comprehensive risk configuration for a tradable asset.
///
/// These parameters control margin requirements, utilization caps, interest
/// rate curves, funding behavior, collateral limits, and cross-margin rules.
/// Hourly funding/borrow rates and their caps use a denominator of 100,000,000;
/// utilization kinks, margin factors, skew and premium fields retain 1,000,000.
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, ToSchema)]
pub struct RiskParameters {
    /// Maximum ratio of collateral value counted toward margin, as a u8
    /// percentage scaled by 100 (`80` = 80%).
    #[musli(name = 0)]
    #[schema(example = 80)]
    pub collateral_factor: u8,

    /// Maximum ratio of liability value allowed relative to collateral, as a
    /// u8 percentage scaled by 100 (`90` = 90%).
    #[musli(name = 1)]
    #[schema(example = 90)]
    pub liability_factor: u8,

    /// Maximum collateral the system allows for this asset, as a base-10 U256
    /// string in 1e18 units.
    #[musli(name = 2)]
    #[schema(value_type = String, example = "1000000000000000000000000")]
    pub max_collateral: U256,

    /// Maximum total open interest for this asset in quote notional, as a
    /// base-10 U256 string in 1e18 units.
    #[musli(name = 3)]
    #[schema(value_type = String, example = "5000000000000000000000000")]
    pub max_total_open_interest_notional: U256,

    /// Maximum spot open interest for this asset in asset quantity, as a
    /// base-10 U256 string in 1e18 units.
    #[musli(name = 4)]
    #[schema(value_type = String, example = "1000000000000000000000")]
    pub max_spot_open_interest: U256,

    /// Maximum utilization ratio before new borrows or positions halt, as a
    /// base-10 U256 string in 1e18 units.
    #[musli(name = 5)]
    #[schema(value_type = String, example = "900000000000000000")]
    pub max_utilization: U256,

    /// If true, this asset may only be used in isolated margin accounts.
    #[musli(name = 6)]
    #[schema(example = false)]
    pub isolated_only: bool,

    /// Initial-margin clamp skew points, each in ppm (scaled by 1,000,000).
    #[musli(name = 7)]
    #[schema(example = json!([0, 500000]))]
    pub initial_margin_clamps: Vec<u32>,

    /// Initial-margin factor at each clamp point, in ppm.
    #[musli(name = 8)]
    #[schema(example = json!([100000, 200000]))]
    pub initial_margin_factors: Vec<u32>,

    /// Hourly funding-rate cap, scaled by 100,000,000.
    #[musli(name = 9)]
    #[schema(example = 1000000)]
    pub max_funding_rate: u32,

    /// Hourly borrow rate cap, scaled by 100,000,000.
    #[musli(name = 10)]
    #[schema(example = 17123)]
    pub max_borrow_rate: u32,

    /// Utilization kink points in ppm, sorted ascending; must include `0` and
    /// `1000000`.
    #[musli(name = 11)]
    #[schema(example = json!([0, 400000, 700000, 850000, 950000, 1000000]))]
    pub utilization_kinks: Vec<u32>,

    /// Hourly borrow rate at each kink point, scaled by 100,000,000; same length as
    /// `utilization_kinks`. The first is the rate at utilization 0, the last at 1.0;
    /// 228 is approximately 2% simple annual interest.
    #[musli(name = 12)]
    #[schema(example = json!([0, 228, 571, 1142, 3425, 17123]))]
    pub rate_at_kinks: Vec<u32>,

    /// As `utilization_kinks`, but for quote rates. In ppm.
    #[musli(name = 13)]
    #[schema(example = json!([0, 1000000]))]
    pub quote_utilization_kinks: Vec<u32>,

    /// As `rate_at_kinks`, but for hourly quote rates, scaled by 100,000,000.
    #[musli(name = 14)]
    #[schema(example = json!([0, 1142]))]
    pub quote_rate_at_kinks: Vec<u32>,

    /// Funding-rate sensitivity to skew imbalance (K), in ppm.
    #[musli(name = 15)]
    #[schema(example = 500000)]
    pub skew_factor: u32,

    /// Base hourly funding rate, signed, scaled by 100,000,000.
    #[musli(name = 16)]
    #[schema(example = 125000)]
    pub base_funding_rate: i32,

    /// Skew deadzone in ppm: skew below this has no funding effect.
    #[musli(name = 17)]
    #[schema(example = 100000)]
    pub skew_cliff: u32,

    /// Funding premium clamp bounds in ppm.
    #[musli(name = 18)]
    #[schema(example = 50000)]
    pub premium_clamp: u32,

    /// Vault rebalancing buffer multiple, scaled by 1,000,000.
    #[musli(name = 19)]
    #[schema(example = 1200000)]
    pub buffer_multiplier: u32,

    /// Minimum sub-account equity in USD, as a base-10 U256 string in 1e18
    /// units. `"0"` disables the check.
    #[musli(name = 20, default)]
    #[serde(default)]
    #[serde(alias = "min_sub_account_balance")]
    #[schema(value_type = String, example = "10000000000000000000")]
    pub min_sub_account_balance_usd: U256,

    /// Maximum notional auto-deleverage may close for this asset in a single
    /// pass, in USD as a base-10 U256 string in 1e18 units. `"0"` DISABLES
    /// auto-deleverage for this asset: no ADL is executed until a cap is set.
    #[musli(name = 21)]
    #[serde(default)]
    #[schema(value_type = String, example = "0")]
    pub max_adl_usd: U256,
}

#[messages_common::wire_codec]
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct RedemptionDelayParameters {
    /// Minimum delay for zero cumulative, in seconds.
    #[musli(name = 0)]
    min_delay: u32,

    /// Maximum delay cap, in seconds.
    #[musli(name = 1)]
    max_delay: u32,

    /// Cumulative capacity thresholds - scaled by [`RISK_PARAM_RATE_SCALING_DENOMINATOR`].
    /// Parameterized over the normalized [0, 1] range.
    #[musli(name = 2)]
    delay_clamps: Vec<u32>,

    /// Delay duration at each clamp, in seconds.
    #[musli(name = 3)]
    delay_values: Vec<u32>,

    /// Floor for the potential-function denominator `max(1 - u, cap_floor)`.
    /// Also serves as the normalization divisor: `normalized = cum_cap_delta * cap_floor / SCALING`.
    /// Scaled by [`RISK_PARAM_RATE_SCALING_DENOMINATOR`].
    #[musli(name = 4)]
    cap_floor: u32,
}

/// Default cap_floor: 0.05 (5%) scaled by RISK_PARAM_RATE_SCALING_DENOMINATOR.
const DEFAULT_CAP_FLOOR: u32 = 50_000;

impl RedemptionDelayParameters {
    pub fn new(
        min_delay: u32,
        max_delay: u32,
        delay_clamps: Vec<u32>,
        delay_values: Vec<u32>,
        cap_floor: u32,
    ) -> anyhow::Result<Self> {
        if max_delay < min_delay {
            anyhow::bail!("Maximum delay is less than minimum delay");
        }
        if delay_clamps.len() != delay_values.len() {
            anyhow::bail!("Delay clamps and delay values must have the same length");
        }
        if !Self::validate_start_at_zero_is_always_below_one_and_increases(&delay_clamps) {
            anyhow::bail!("Invalid delay clamps");
        }
        if !Self::validate_increases(&delay_values) {
            anyhow::bail!("Invalid delay values");
        }
        for &val in &delay_values {
            if val < min_delay || val > max_delay {
                anyhow::bail!("Delay value {val} out of bounds ({min_delay}-{max_delay})");
            }
        }
        if cap_floor == 0 {
            anyhow::bail!("cap_floor must be > 0");
        }

        Ok(Self {
            min_delay,
            max_delay,
            delay_clamps,
            delay_values,
            cap_floor,
        })
    }

    fn validate_start_at_zero_is_always_below_one_and_increases(clamps: &[u32]) -> bool {
        if clamps.is_empty() || clamps[0] != 0 {
            return false;
        }
        for pair in clamps.windows(2) {
            if pair[0] >= pair[1] {
                return false;
            }
        }
        true
    }

    fn validate_increases(values: &[u32]) -> bool {
        for pair in values.windows(2) {
            if pair[0] > pair[1] {
                return false;
            }
        }
        true
    }

    pub fn min_delay(&self) -> u32 {
        self.min_delay
    }
    pub fn max_delay(&self) -> u32 {
        self.max_delay
    }
    pub fn delay_clamps(&self) -> &[u32] {
        &self.delay_clamps
    }
    pub fn delay_values(&self) -> &[u32] {
        &self.delay_values
    }
    pub fn cap_floor(&self) -> u32 {
        self.cap_floor
    }
}

impl Default for RedemptionDelayParameters {
    fn default() -> Self {
        Self {
            min_delay: DEFAULT_MIN_REDEMPTION_DELAY_SECONDS,
            max_delay: u32::MAX,
            delay_clamps: vec![0, RISK_PARAM_RATE_SCALING_DENOMINATOR],
            delay_values: vec![0, u32::MAX],
            cap_floor: DEFAULT_CAP_FLOOR,
        }
    }
}

impl Default for RiskParameters {
    fn default() -> Self {
        Self {
            collateral_factor: 0,
            liability_factor: 0,
            max_collateral: U256::ZERO,
            max_total_open_interest_notional: U256::ZERO,
            max_spot_open_interest: U256::ZERO,
            max_utilization: U256::ZERO,
            isolated_only: false,
            initial_margin_clamps: vec![],
            initial_margin_factors: vec![],
            max_funding_rate: 0,
            max_borrow_rate: 0,
            utilization_kinks: vec![0, 1_000_000],
            rate_at_kinks: vec![0, 1_000_000], // base=0, max=1% hourly
            quote_utilization_kinks: vec![0, 1_000_000],
            quote_rate_at_kinks: vec![0, 1_000_000], // base=0, max=1% hourly
            skew_factor: 0,
            base_funding_rate: 0,
            skew_cliff: 0,
            premium_clamp: 0,
            buffer_multiplier: DEFAULT_BUFFER_MULTIPLE,
            min_sub_account_balance_usd: U256::ZERO,
            max_adl_usd: U256::ZERO,
        }
    }
}

impl RiskParameters {
    pub fn validate_factor_bounds(&self) -> anyhow::Result<()> {
        self.validate_collateral_factor_bounds()?;
        self.validate_liability_factor_bounds()?;
        Ok(())
    }

    pub fn validate_collateral_factor_bounds(&self) -> anyhow::Result<()> {
        if self.collateral_factor > RISK_PARAM_SCALING_DENOMINATOR {
            anyhow::bail!(
                "collateral_factor {} exceeds {}",
                self.collateral_factor,
                RISK_PARAM_SCALING_DENOMINATOR
            );
        }
        Ok(())
    }

    pub fn validate_liability_factor_bounds(&self) -> anyhow::Result<()> {
        if self.liability_factor > RISK_PARAM_SCALING_DENOMINATOR {
            anyhow::bail!(
                "liability_factor {} exceeds {}",
                self.liability_factor,
                RISK_PARAM_SCALING_DENOMINATOR
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_allows_cross_margin_without_collateral_value() {
        let params = RiskParameters::default();
        assert!(!params.isolated_only);
        assert_eq!(params.collateral_factor, 0);
        assert_eq!(params.liability_factor, 0);
        assert_eq!(params.max_collateral, U256::ZERO);
        assert_eq!(params.max_total_open_interest_notional, U256::ZERO);
        assert_eq!(params.max_spot_open_interest, U256::ZERO);
        assert_eq!(params.max_utilization, U256::ZERO);
    }

    #[test]
    fn factor_bounds_allow_zero_and_denominator() {
        let mut params = RiskParameters {
            collateral_factor: 0,
            liability_factor: 0,
            ..Default::default()
        };
        assert!(params.validate_factor_bounds().is_ok());

        params.collateral_factor = RISK_PARAM_SCALING_DENOMINATOR;
        params.liability_factor = RISK_PARAM_SCALING_DENOMINATOR;
        assert!(params.validate_factor_bounds().is_ok());
    }

    #[test]
    fn collateral_factor_bounds_reject_above_denominator() {
        let params = RiskParameters {
            collateral_factor: RISK_PARAM_SCALING_DENOMINATOR + 1,
            ..Default::default()
        };
        assert!(params.validate_collateral_factor_bounds().is_err());
        assert!(params.validate_factor_bounds().is_err());
    }

    #[test]
    fn liability_factor_bounds_reject_above_denominator() {
        let params = RiskParameters {
            liability_factor: RISK_PARAM_SCALING_DENOMINATOR + 1,
            ..Default::default()
        };
        assert!(params.validate_liability_factor_bounds().is_err());
        assert!(params.validate_factor_bounds().is_err());
    }

    #[test]
    fn collateral_factor_bounds_allow_zero_below_boundary_and_denominator() {
        let mut params = RiskParameters {
            collateral_factor: 0,
            ..Default::default()
        };
        assert!(params.validate_collateral_factor_bounds().is_ok());

        params.collateral_factor = RISK_PARAM_SCALING_DENOMINATOR - 1;
        assert!(params.validate_collateral_factor_bounds().is_ok());

        params.collateral_factor = RISK_PARAM_SCALING_DENOMINATOR;
        assert!(params.validate_collateral_factor_bounds().is_ok());
    }

    #[test]
    fn liability_factor_bounds_allow_zero_below_boundary_and_denominator() {
        let mut params = RiskParameters {
            liability_factor: 0,
            ..Default::default()
        };
        assert!(params.validate_liability_factor_bounds().is_ok());

        params.liability_factor = RISK_PARAM_SCALING_DENOMINATOR - 1;
        assert!(params.validate_liability_factor_bounds().is_ok());

        params.liability_factor = RISK_PARAM_SCALING_DENOMINATOR;
        assert!(params.validate_liability_factor_bounds().is_ok());
    }

    #[test]
    fn liability_factor_denominator_is_two_minus_lf_identity_multiplier() {
        let denominator = u16::from(RISK_PARAM_SCALING_DENOMINATOR);
        let liability_factor = u16::from(RISK_PARAM_SCALING_DENOMINATOR);

        let multiplier_numerator = 2 * denominator - liability_factor;

        assert_eq!(multiplier_numerator, denominator);
    }

    #[test]
    fn min_sub_account_balance_defaults_to_zero_when_missing() {
        let json = r#"{
            "collateral_factor": 50,
            "liability_factor": 50,
            "max_collateral": "1000000",
            "max_total_open_interest_notional": "0",
            "max_spot_open_interest": "0",
            "max_utilization": "0",
            "isolated_only": false,
            "initial_margin_clamps": [],
            "initial_margin_factors": [],
            "max_funding_rate": 0,
            "max_borrow_rate": 0,
            "utilization_kinks": [0, 1000000],
            "rate_at_kinks": [0, 1000000],
            "quote_utilization_kinks": [0, 1000000],
            "quote_rate_at_kinks": [0, 1000000],
            "skew_factor": 0,
            "base_funding_rate": 0,
            "skew_cliff": 0,
            "premium_clamp": 0,
            "buffer_multiplier": 1200000
        }"#;

        let params: RiskParameters = serde_json::from_str(json).unwrap();

        assert_eq!(params.min_sub_account_balance_usd, U256::ZERO);
    }

    #[test]
    fn min_sub_account_balance_accepts_legacy_alias() {
        let json = r#"{
            "collateral_factor": 50,
            "liability_factor": 50,
            "max_collateral": "1000000",
            "max_total_open_interest_notional": "0",
            "max_spot_open_interest": "0",
            "max_utilization": "0",
            "isolated_only": false,
            "initial_margin_clamps": [],
            "initial_margin_factors": [],
            "max_funding_rate": 0,
            "max_borrow_rate": 0,
            "utilization_kinks": [0, 1000000],
            "rate_at_kinks": [0, 1000000],
            "quote_utilization_kinks": [0, 1000000],
            "quote_rate_at_kinks": [0, 1000000],
            "skew_factor": 0,
            "base_funding_rate": 0,
            "skew_cliff": 0,
            "premium_clamp": 0,
            "buffer_multiplier": 1200000,
            "min_sub_account_balance": "42"
        }"#;

        let params: RiskParameters = serde_json::from_str(json).unwrap();

        assert_eq!(params.min_sub_account_balance_usd, U256::from(42_u64));
    }
}
