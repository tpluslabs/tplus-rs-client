//! Request and response models of `GET /registry/rebalancing-backing` and
//! `POST /registry/rebalancing-fee-quote`.

use orderbook_messages::asset_index::AssetAddress;
use serde::{Deserialize, Serialize};
use shared_messages::{CanonicalAmount, RepresentationAmount};
use utoipa::ToSchema;

/// One token of `GET /registry/rebalancing-backing`, in the token's own units at 18 decimals.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RebalancingBackingEntry {
    /// Token representation, as `<32-byte hex address>@<9-byte hex chain>`.
    #[schema(
        value_type = String,
        example = "62622e77d1349face943c6e7d5c01c61465fe1dc000000000000000000000000@00000000000000a4b1"
    )]
    pub token: AssetAddress,
    /// Vault balance an outgoing approval left the token to be brought back to; `null` when none is open.
    #[schema(value_type = Option<String>, example = "1000000000000000000000")]
    pub anchor: Option<RepresentationAmount>,
    /// The token's admitted backing, locked included.
    #[schema(value_type = Option<String>, example = "900000000000000000000")]
    pub ingested: Option<RepresentationAmount>,
    /// Canonical settlement payouts approved but not yet executed or released. Funding token balance
    /// withdrawals are not counted.
    #[schema(value_type = Option<String>, example = "50000000000000000000")]
    pub approved_outflows: Option<RepresentationAmount>,
    /// `ingested - approved_outflows`, floored at zero: what stays once every settlement executes.
    #[schema(value_type = Option<String>, example = "850000000000000000000")]
    pub available: Option<RepresentationAmount>,
    /// The admitted backing no settlement lock reserves.
    #[schema(value_type = String, example = "850000000000000000000")]
    pub admitted_balance: RepresentationAmount,
    /// The admitted backing settlement locks reserve.
    #[schema(value_type = String, example = "50000000000000000000")]
    pub locked_admitted_balance: RepresentationAmount,
}

/// Body of `POST /registry/rebalancing-fee-quote`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RebalancingFeeQuoteRequest {
    /// Token representation, as `<32-byte hex address>@<9-byte hex chain>`.
    #[schema(
        value_type = String,
        example = "62622e77d1349face943c6e7d5c01c61465fe1dc000000000000000000000000@00000000000000a4b1"
    )]
    pub token: AssetAddress,
    /// Amount of the token to quote, in its own units at 18 decimals.
    #[schema(value_type = String, example = "100000000000000000000")]
    pub amount: RepresentationAmount,
}

/// Reply of `POST /registry/rebalancing-fee-quote`: every amount but `amount` is in canonical
/// credits of the token's asset index at 18 decimals.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RebalancingFeeQuoteResponse {
    /// Token representation quoted, as `<32-byte hex address>@<9-byte hex chain>`.
    #[schema(
        value_type = String,
        example = "62622e77d1349face943c6e7d5c01c61465fe1dc000000000000000000000000@00000000000000a4b1"
    )]
    pub token: AssetAddress,
    /// Amount quoted, in the token's own units at 18 decimals.
    #[schema(value_type = String, example = "100000000000000000000")]
    pub amount: RepresentationAmount,
    /// Rebalancing fee of paying `amount` out.
    #[schema(value_type = String, example = "2500000000000000000")]
    pub fee: CanonicalAmount,
    /// Rebalancing reward of admitting `amount`, before the reward haircut and the rebalancing
    /// fee account's balance cap it.
    #[schema(value_type = String, example = "0")]
    pub reward: CanonicalAmount,
    /// Canonical amount a Funding account transfer in credits to the trading account for
    /// `amount`: the value of `amount`, rounded down, plus `reward`. It counts `reward` before
    /// the reward haircut and the rebalancing fee account's balance cap it, so the transfer can
    /// credit less.
    #[schema(value_type = String, example = "100000000000000000000")]
    pub canonical_amount_in: CanonicalAmount,
    /// Canonical amount a Funding account transfer out debits from the trading account to pay
    /// `amount` out: the value of `amount`, rounded up, plus the rebalancing fee of the tokens
    /// that value pays out. Rounding up can make those more than `amount`, so the fee counted
    /// here can be higher than `fee`.
    #[schema(value_type = String, example = "102500000000000000000")]
    pub canonical_amount_out: CanonicalAmount,
}
