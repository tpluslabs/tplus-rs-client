//! Token accounts and explicit token-debt repayment.
use crate::account_index::TradingAccountIndex;
use crate::AssetAddress;
use serde::{Deserialize, Serialize};
use shared_messages::RepresentationAmount;
use utoipa::ToSchema;

#[derive(
    Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash, ToSchema,
)]
pub enum TokenAccount {
    Funding,
    Trading(TradingAccountIndex),
}

/// Repay the user's token liability in one token from a token balance of the same token, held in
/// the Funding account or a trading account. An amount above the liability or above that balance
/// is refused, never clamped.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
pub struct TokenLiabilityRepayment {
    /// Where the repaid tokens are debited: `"Funding"` for the Funding account, or
    /// `{"Trading": n}` for nonzero trading account `n`.
    pub source: TokenAccount,
    /// Token whose token liability is repaid, as `"<32-byte hex address>@<9-byte hex chain>"`.
    #[schema(value_type = String)]
    pub asset: AssetAddress,
    /// Amount to repay, as a base-10 integer string of tokens normalized to 18 decimals.
    #[schema(value_type = String)]
    pub amount: RepresentationAmount,
}
