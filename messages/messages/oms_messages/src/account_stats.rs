//! Public wire model for the OMS `/account/stats/{user_id}` stream.
//!
//! The OMS producer imports these types directly, keeping the Rust client and
//! server on one definition even as new account-stats fields are added.
//!
//! Each update carries the full state of every sub-account. An absent trading
//! map (`spot_canonical_balances`, `margin_positions`) is empty;
//! `noncollateralized_balances` is `{}` on a trading account with none.

use crate::inventory::{
    MarginPositionJson, SettlementLockJson, TokenBalancesJson, UserInventoryJson,
};
use crate::position::PositionSide;
use orderbook_messages::VenueId;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use utoipa::ToSchema;

/// Account stats update carrying the full state of every sub-account of the user.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct AccountStatsUpdate {
    /// User identifier (hex-encoded public key)
    pub user_id: String,
    /// Every sub-account of the user, keyed by account index as string
    #[schema(value_type = HashMap<String, SubAccountUpdate>)]
    pub updated_accounts: HashMap<String, SubAccountUpdate>,
    /// Event timestamp (nanoseconds since Unix epoch)
    pub timestamp_ns: u64,
}

/// Full state of a single sub-account.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct SubAccountUpdate {
    /// Human-readable sub-account name
    pub name: String,
    /// Sub-account type (funding, cross_margin, isolated:{asset})
    pub kind: String,
    /// Spot token balances keyed by chain-qualified token address.
    pub spot_token_balances: TokenBalancesJson,
    /// Token liabilities (address-denominated recovery debts), reported only for funding.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token_liabilities: Option<TokenBalancesJson>,
    /// Spot canonical balances keyed by asset index; absent when empty. A balance is
    /// `null` when the raw inventory amount cannot be represented as a decimal.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<HashMap<String, Option<String>>>)]
    pub spot_canonical_balances: Option<HashMap<String, Option<Decimal>>>,
    /// The part of each spot canonical balance over the asset's collateral cap: held and
    /// tradable, but no margin value. Only assets with such a part, as in the account's
    /// `noncollateralized_balances` from REST; `{}` on a trading account with none, so an
    /// update clears what an earlier one reported. Absent on the Funding account.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "crate::inventory::string_decimal_option_map::option"
    )]
    #[schema(value_type = Option<BTreeMap<String, Option<String>>>)]
    pub noncollateralized_balances: Option<BTreeMap<String, Option<Decimal>>>,
    /// Margin positions keyed by asset index; absent when empty.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<HashMap<String, MarginPositionJson>>)]
    pub margin_positions: Option<HashMap<String, MarginPositionJson>>,
    /// Every settlement lock of the account, in ascending order of chain id, then nonce;
    /// `[]` when it has none. Absent on the Funding account.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settlement_locks: Option<Vec<SettlementLockJson>>,
    /// Computed margin metrics (equity, available margin, leverage, etc.); absent
    /// on the Funding account and when the computation fails.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub margin_info: Option<AccountMarginInfo>,
}

impl AccountStatsUpdate {
    /// Create a new update with current timestamp.
    pub fn new(user_id: String, updated_accounts: HashMap<String, SubAccountUpdate>) -> Self {
        let timestamp_ns = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);

        Self {
            user_id,
            updated_accounts,
            timestamp_ns,
        }
    }

    /// Builds an update of every account in `inventory`; the OMS's `broadcast_account_stats_full` calls it on a CE shared-snapshot ingest.
    pub fn from_full_inventory(user_id: String, inventory: &UserInventoryJson) -> Self {
        let updated_accounts = inventory
            .accounts
            .iter()
            .map(|(account_index, sub_account)| {
                let update = SubAccountUpdate {
                    name: sub_account.name.clone(),
                    kind: sub_account.kind.clone(),
                    spot_token_balances: sub_account.spot_token_balances.clone(),
                    token_liabilities: sub_account.token_liabilities.clone(),
                    spot_canonical_balances: sub_account
                        .spot_canonical_balances
                        .as_ref()
                        .filter(|balances| !balances.is_empty())
                        .map(|balances| balances.clone().into_iter().collect()),
                    noncollateralized_balances: sub_account.noncollateralized_balances.clone(),
                    margin_positions: sub_account
                        .margin_positions
                        .as_ref()
                        .filter(|positions| !positions.is_empty())
                        .map(|positions| positions.clone().into_iter().collect()),
                    settlement_locks: sub_account.settlement_locks.clone(),
                    margin_info: None,
                };
                (account_index.clone(), update)
            })
            .collect();

        Self::new(user_id, updated_accounts)
    }
}

impl SubAccountUpdate {
    /// Create a new sub-account update.
    ///
    /// Empty HashMaps are converted to None to minimize payload size.
    pub fn new(
        name: String,
        kind: String,
        spot_canonical_balances: HashMap<String, Option<Decimal>>,
        margin_positions: HashMap<String, MarginPositionJson>,
    ) -> Self {
        Self {
            name,
            kind,
            spot_token_balances: TokenBalancesJson::default(),
            token_liabilities: None,
            spot_canonical_balances: if spot_canonical_balances.is_empty() {
                None
            } else {
                Some(spot_canonical_balances)
            },
            noncollateralized_balances: None,
            margin_positions: if margin_positions.is_empty() {
                None
            } else {
                Some(margin_positions)
            },
            settlement_locks: None,
            margin_info: None,
        }
    }
}

/// An open margin call on one venue's offsets.
///
/// The sub-account is below maintenance margin with nothing it can close —
/// every position is paired against a venue — so it has until `deadline_ns` to
/// post collateral. Past that the venue stops granting offsets and ordinary
/// liquidation applies.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MarginCallInfo {
    /// Venue whose offsets are called.
    #[schema(value_type = u64, example = 7)]
    pub venue: VenueId,
    /// When the call was first recorded (ns).
    pub started_at_ns: u64,
    /// When the venue's offsets lapse (ns).
    pub deadline_ns: u64,
}

/// Margin breakdown for a single sub-account.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct AccountMarginInfo {
    /// Total account equity (sum of all assets at mark price, no haircuts applied).
    #[schema(value_type = String, example = "250000.0")]
    pub account_equity: Decimal,
    /// Trading capacity available for new exposure under IM rules.
    /// This is IM-based available margin after open-order pressure adjustments.
    #[schema(value_type = String, example = "200000.0")]
    pub available_margin: Decimal,
    /// Total margin consumed by positions (adjusted liabilities with LF and IM pricing).
    /// Zero when the account has no positions.
    #[schema(value_type = String, example = "50000.0")]
    pub utilized_margin: Decimal,
    /// Distance from liquidation (MM surplus).
    /// How much equity can drop before liquidation begins.
    #[schema(value_type = String, example = "225000.0")]
    pub maintenance_margin_surplus: Decimal,
    /// Total maintenance-margin requirement for open positions, summed from the
    /// core engine's per-asset liquidation decomposition. Null with no positions.
    #[schema(value_type = Option<String>, example = "25000.0")]
    pub mm_requirement: Option<Decimal>,
    /// total_notional / equity. None if equity is zero.
    #[schema(value_type = Option<String>, example = "2.0")]
    pub account_leverage: Option<Decimal>,
    /// Whether the account passes the IM solvency check.
    pub above_im_requirement: bool,
    /// Whether the account can be liquidated.
    pub is_liquidatable: bool,
    /// On the margin REST endpoint, the sum of available unrealized PnLs for margin positions.
    /// Each excluded row has an UNREALIZED_PNL_UNAVAILABLE warning. The account-stats stream
    /// leaves this field at zero.
    #[schema(value_type = String, example = "1250.0")]
    pub total_upnl: Decimal,
    /// Raw IM surplus without open-order pressure.
    /// Null in v1 until full ProtocolValues plumbing is guaranteed everywhere.
    #[schema(value_type = Option<String>, example = json!(null))]
    pub im_surplus: Option<Decimal>,
    /// Null in v1 until IE funding-rate subscription is wired into OMS responses.
    #[schema(value_type = Option<String>, example = json!(null))]
    pub net_apy: Option<Decimal>,
    /// Open margin calls, one per called venue. Empty for a healthy account.
    #[serde(default)]
    pub margin_calls: Vec<MarginCallInfo>,
    /// Shared-allowance offset the account holds on each venue asset. Absent
    /// when it holds none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub netting_allocations: Vec<NettingAllocationInfo>,
    /// Per-asset netting picture; absent when nothing on the account nets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub netting: Option<Vec<AssetNettingInfo>>,
    /// Per-position breakdown (only if include_positions=true).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub positions: Option<Vec<PositionMarginInfo>>,
}

/// Offset held on one venue asset out of its shared allowance.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct NettingAllocationInfo {
    /// Venue the asset is held on.
    #[schema(value_type = u64, example = 7)]
    pub venue: VenueId,
    /// Venue asset (stringified `AssetIdentifier`).
    pub asset_id: String,
    /// Offset quantity granted, in asset units.
    #[schema(value_type = String, example = "60.0")]
    pub allocated: Decimal,
}

/// Per-position details.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct PositionMarginInfo {
    /// Asset identifier of the position (stringified `AssetIdentifier`).
    pub asset_id: String,
    /// Whether the position is long or short.
    pub side: PositionSide,
    /// Position size as a decimal (converted from inventory decimals).
    #[schema(value_type = String, example = "100.0")]
    pub size: Decimal,
    /// size * mark_price.
    #[schema(value_type = String, example = "250000.0")]
    pub notional_value: Decimal,
    /// Maintenance-margin requirement derived from the core engine's liquidation
    /// decomposition: the gap between raw and CF/LF-adjusted base value at the
    /// engine-selected liquidation price.
    #[schema(value_type = String, example = "50000.0")]
    pub margin: Decimal,
}

/// Per-asset netting picture from the engine's liquidation decomposition.
/// Present only for assets with a netting row in effect or an offset consumed;
/// quantities are decimals in asset units, `closeout` is the quote value
/// charged, and the rates are ppm as configured on the native row.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct AssetNettingInfo {
    /// Asset identifier (stringified `AssetIdentifier`).
    pub asset_id: String,
    /// Pre-netting long quantity: residual plus offset.
    #[schema(value_type = String, example = "1.0")]
    pub gross_long: Decimal,
    /// Pre-netting short quantity.
    #[schema(value_type = String, example = "1.0")]
    pub gross_short: Decimal,
    /// Long quantity the offset consumed.
    #[schema(value_type = String, example = "0.95")]
    pub offset_long: Decimal,
    /// Short quantity the offset consumed.
    #[schema(value_type = String, example = "0.95")]
    pub offset_short: Decimal,
    /// Long quantity the offset left behind -- what the surplus prices, and
    /// what liquidation-price estimates are computed on.
    #[schema(value_type = String, example = "0.05")]
    pub residual_long: Decimal,
    /// Short quantity the offset left behind.
    #[schema(value_type = String, example = "0.05")]
    pub residual_short: Decimal,
    /// Closeout charged on this asset's consumed legs, in quote value.
    #[schema(value_type = String, example = "7.6")]
    pub closeout: Decimal,
    /// The native row's residual `r` in effect (ppm), `null` without a row.
    pub residual_ppm: Option<u32>,
    /// The native row's closeout cost `c` in effect (ppm).
    pub cost_ppm: Option<u32>,
}
