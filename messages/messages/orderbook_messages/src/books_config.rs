use serde::{Deserialize, Serialize};

#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Debug, Serialize, Deserialize, Clone, Eq, PartialEq, utoipa::ToSchema)]
pub struct FeeTierConfig {
    /// Exclusive lower bound for this tier's rolling volume in USD.
    #[musli(name = 0)]
    pub min_rolling_volume_usd: u64,
    /// Taker fee scaled by `RISK_PARAM_RATE_SCALING_DENOMINATOR`.
    #[musli(name = 1)]
    pub taker_fee_rate: u32,
    /// Maker fee scaled by `RISK_PARAM_RATE_SCALING_DENOMINATOR`.
    #[musli(name = 2)]
    pub maker_fee_rate: u32,
    /// Maker rebate share of taker fee scaled by `RISK_PARAM_RATE_SCALING_DENOMINATOR`.
    ///
    /// Example:
    /// - `None` => no rebate
    /// - `RISK_PARAM_RATE_SCALING_DENOMINATOR / 4` => 25% of taker fee
    /// - `RISK_PARAM_RATE_SCALING_DENOMINATOR / 2` => 50% of taker fee
    #[musli(name = 3, default, skip_encoding_if = Option::is_none)]
    pub maker_rebate_rate_of_taker_fee: Option<u32>,
}

impl FeeTierConfig {
    /// Tier that charges neither side, whatever rolling volume it is placed at.
    pub fn zero_fee(min_rolling_volume_usd: u64) -> Self {
        Self {
            min_rolling_volume_usd,
            taker_fee_rate: 0,
            maker_fee_rate: 0,
            maker_rebate_rate_of_taker_fee: None,
        }
    }
}

/// Upper bound for user `max_trading_fees_rate` (ppm).
pub const MAX_TRADING_FEES_RATE_PPM_BOUND: u64 = 1_000_000;
