//! `GET /protocol/values` and the `protocol-values` channel of the `/stream` WebSocket.

use orderbook_messages::risk_parameters::RiskParameters;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use utoipa::ToSchema;

/// `snapshot` replaces the client's baseline, `diff` changes the listed rows of it, and
/// `unavailable` discards it until the next snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProtocolValuesKind {
    Snapshot,
    Diff,
    Unavailable,
}

/// Totals of one asset index across every account. Quantities are base-10 strings at
/// 18 decimals, in the asset's base units unless a field says otherwise.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ProtocolAssetValues {
    /// Collateralized spot of every trading account, settlement locks included; held to
    /// the asset's collateral cap.
    pub total_collateralized: String,
    /// Spot of every trading account, collateralized or not.
    pub total_trading_spot: String,
    /// Signed net spot-margin exposure; spot OI is its absolute value.
    pub spot_margin_exposure: String,
    /// Absolute value of `spot_margin_exposure`.
    pub spot_oi: String,
    /// The greater of long and short OI, in base-asset quantity.
    pub total_oi: String,
    /// Base quantity held by every long margin position.
    pub long_oi: String,
    /// Base quantity owed by every short margin position.
    pub short_oi: String,
    /// USD that every margin position in this asset holds against its base, at 18 decimals.
    pub quote_credits: String,
    /// USD that every margin position in this asset owes against its base, at 18 decimals.
    pub quote_liabilities: String,
    /// Total OI valued at the more conservative valid mark or oracle price, in USD at 18
    /// decimals. Null when OI is not zero and neither price is valid.
    pub total_oi_notional: Option<String>,
    /// Effective reward haircut, in parts per million.
    pub reward_haircut: u32,
    /// Canonical spot balance available to pay rewards, shared by this asset's tokens.
    pub reward_balance: String,
}

/// One token. Token quantities are base-10 strings at 18 decimals in the token's own
/// (representation) units. A null field leaves a bot unable to compute an actionable
/// admission from this observation.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ProtocolTokenValues {
    /// Asset index the token is admitted in, as the clearing engine resolves it. Null when
    /// the token is no longer configured for admission.
    pub asset_index: Option<u64>,
    /// Vault address on the token's chain, as `<address>@<chain>`. Null when no vault is
    /// registered for the chain.
    pub vault: Option<String>,
    /// Admission cap under `asset_index`. Null when the token has no asset index.
    pub admission_cap: Option<String>,
    /// Admission cap per one-hour window under `asset_index`. Null when the token has no
    /// asset index.
    pub admission_cap_1hr: Option<String>,
    /// Usage of this token's one-hour admission cap. Redemptions and settlement payouts
    /// from admitted backing reduce usage to a minimum of zero.
    /// Null when the token has no asset index.
    pub one_hour_admissions: Option<String>,
    /// Minimum weight target of the token under `asset_index`; a weight, not a percentage.
    /// Null when the token has no asset index.
    pub min_weight: Option<String>,
    /// Vault balance an outgoing approval left the token to be brought back to: its
    /// rebalancing anchor. Null when no anchor is open.
    pub anchor: Option<String>,
    /// The token's admitted backing, locked included. Reward pricing uses it, outstanding
    /// approved outflows included. Null while the token cannot be priced.
    pub ingested: Option<String>,
    /// Canonical settlement payouts approved but not yet executed or released. Null while
    /// the token cannot be priced.
    pub approved_outflows: Option<String>,
    /// `ingested - approved_outflows`, floored at zero. Null while the token cannot be
    /// priced.
    pub available: Option<String>,
    /// The admitted backing no settlement lock reserves.
    pub admitted_balance: String,
    /// The admitted backing settlement locks reserve.
    pub locked_admitted_balance: String,
    /// Canonical units per representation unit, scaled by 1e18; null when conversion is
    /// unavailable.
    pub canonical_per_representation: Option<String>,
}

/// The asset row's new values; null removes the row.
#[derive(ToSchema)]
#[allow(dead_code)]
pub struct ProtocolAssetChange(Option<ProtocolAssetValues>);
/// The token row's new values; null removes the row.
#[derive(ToSchema)]
#[allow(dead_code)]
pub struct ProtocolTokenChange(Option<ProtocolTokenValues>);
/// The new amount; null removes the row.
#[derive(ToSchema)]
#[allow(dead_code)]
pub struct ProtocolAmountChange(Option<String>);
/// The asset's new risk parameters; null removes the row.
#[derive(ToSchema)]
#[allow(dead_code)]
pub struct ProtocolRiskParametersChange(Option<RiskParameters>);

/// A snapshot replaces the client's entire baseline. A diff replaces only listed rows;
/// null removes a row. Missing rows are unchanged. Unavailable discards the baseline.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ProtocolValuesFrame {
    /// Whether the frame replaces, changes or discards the client's baseline.
    pub kind: ProtocolValuesKind,
    /// Opaque OMS feed generation. A different id requires a new snapshot.
    pub stream_id: String,
    /// Position of the frame in its `stream_id`, one more on each published frame.
    pub sequence: u64,
    /// Null on a snapshot; a diff must match the client's last sequence.
    pub previous_sequence: Option<u64>,
    /// Clearing engine view the observation was taken in; null when unavailable. A new view
    /// starts a new `stream_id`.
    pub ce_view: Option<u64>,
    /// OMS publication time, Unix nanoseconds.
    pub timestamp_ns: u64,
    /// Latest clearing engine timestamp carried by inventory or protocol-input updates.
    pub state_timestamp_ns: u64,
    /// Bots must stop acting on this observation after this Unix timestamp. It bounds OMS
    /// delivery; `state_timestamp_ns` is how fresh the clearing engine state is.
    pub valid_until_ns: u64,
    /// Asset rows keyed by decimal asset index; null removes a row.
    #[schema(value_type = BTreeMap<String, ProtocolAssetChange>)]
    pub assets: BTreeMap<String, Option<ProtocolAssetValues>>,
    /// Token rows keyed by the full token address, including its chain; null removes a row.
    #[schema(value_type = BTreeMap<String, ProtocolTokenChange>)]
    pub tokens: BTreeMap<String, Option<ProtocolTokenValues>>,
    /// Offset quantity every account holds on each venue asset, keyed by venue asset, in
    /// base-asset quantity at 18 decimals; null removes a row.
    #[schema(value_type = BTreeMap<String, ProtocolAmountChange>)]
    pub netting_offset_usage: BTreeMap<String, Option<String>>,
    /// Risk parameters keyed by decimal asset index; null removes a row. Configuration is
    /// separate from changing totals so a trade does not repeat it.
    #[schema(value_type = BTreeMap<String, ProtocolRiskParametersChange>)]
    pub risk_parameters: BTreeMap<String, Option<RiskParameters>>,
    /// Divisor in the value of a deficit `D` below a rebalancing anchor `A`,
    /// `D² / (deficit_value_divisor × A)`. Rebalancing fees and rewards price the change in
    /// that value. 0 when unavailable.
    pub deficit_value_divisor: u64,
    /// Scale of `reward_haircut`: one million is a full haircut; 0 when unavailable.
    pub reward_haircut_scale: u32,
    /// The rebalancing fee account, which holds rebalancing fees and pays rebalancing
    /// rewards from its default trading account. Null when none is set or the feed is
    /// unavailable.
    pub rebalancing_fee_account: Option<String>,
}
