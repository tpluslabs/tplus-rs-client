use serde::{Deserialize, Serialize};
use std::fmt::Debug;
use utoipa::ToSchema;

/// Reason for rolling back an order when the clearing engine marks it at fault.
/// Only exposed to the user whose order was at fault (counterparty does not receive this).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
pub enum RollbackReason {
    /// The counterparty's order was at fault; your order was not.
    CounterpartyAtFault,
    /// Account fails its margin check after the fill.
    MarginCheckFailed,
    /// Oracle price missing, stale, or outside deviation bounds.
    PricingIssue,
    /// Operation would breach the venue-wide total open interest (notional) cap.
    BreachTotalOiCap,
    /// Operation would breach the spot-margin open interest cap (actual borrow-based exposure limit).
    BreachSpotMarginOiCap,
    /// Operation would breach the per-asset collateral cap.
    BreachCollateralCap,
    /// Invalid inventory state (e.g. missing sub-account).
    InvalidInventory,
    /// Wrong account type (e.g. an order on account 0, the funding account).
    WrongAccountType,
    /// The order signature failed CE re-validation.
    WrongSignature,
    /// Order conditions (e.g. TP/SL triggers, time-in-force) are invalid or inconsistent.
    InvalidOrderConditions,
    /// The fill quantity exceeds the remaining order quantity.
    Overfilled,
    /// The order's relative timestamp is invalid (e.g. future-dated or too far in the past).
    InvalidRelativeTime,
    /// A non-reduce-only order was submitted where only reduce-only is permitted (e.g. during liquidation or position close).
    NotReduceOnly,
    /// Liquidation-specific failure (e.g. not reduce-only, settlement lock active, wrong side of the position).
    InvalidLiquidation,
    /// Catch-all when processing failed without a more specific reason.
    ProcessingError,
    /// The clearing engine refused a sync fill before approving its settlement: it could not
    /// derive or lock the settlement, or the party at fault could not fund its trading fee.
    SyncFillFailed,
    /// The maker (settler) never executed the settlement of the approved sync fill before it expired.
    SyncSettlementExpired,
    /// The sub-account may not take on risk right now, whatever its surplus
    /// says. Reducing risk is still open to it.
    RiskIncreaseForbidden,
    /// The order would spend an asset a payout or settlement of the user is still awaiting
    /// a rate for: the balance shows what the chain already took, and nothing may spend it
    /// until that books.
    AssetAwaitingRate,
}
