use serde::{Deserialize, Serialize};
use std::fmt::Debug;
use utoipa::ToSchema;

/// Reason for rolling back an order when the clearing engine marks it at fault.
/// Only exposed to the user whose order was at fault (counterparty does not receive this).
#[messages_common::wire_codec]
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
pub enum RollbackReason {
    /// The counterparty's order was at fault; your order was not.
    #[musli(name = 0)]
    CounterpartyAtFault,
    /// Account fails its margin check after the fill.
    #[musli(name = 1)]
    MarginCheckFailed,
    /// Oracle price missing, stale, or outside deviation bounds.
    #[musli(name = 2)]
    PricingIssue,
    /// Operation would breach the venue-wide total open interest (notional) cap.
    #[musli(name = 3)]
    BreachTotalOiCap,
    /// Operation would breach the spot-margin open interest cap (actual borrow-based exposure limit).
    #[musli(name = 4)]
    BreachSpotMarginOiCap,
    /// Operation would breach the per-asset collateral cap.
    #[musli(name = 5)]
    BreachCollateralCap,
    /// Invalid inventory state (e.g. missing sub-account).
    #[musli(name = 6)]
    InvalidInventory,
    /// Wrong account type (e.g. an order on account 0, the funding account).
    #[musli(name = 7)]
    WrongAccountType,
    /// The order signature failed CE re-validation.
    #[musli(name = 8)]
    WrongSignature,
    /// Order conditions (e.g. TP/SL triggers, time-in-force) are invalid or inconsistent.
    #[musli(name = 9)]
    InvalidOrderConditions,
    /// The fill quantity exceeds the remaining order quantity.
    #[musli(name = 10)]
    Overfilled,
    /// The order's relative timestamp is invalid (e.g. future-dated or too far in the past).
    #[musli(name = 11)]
    InvalidRelativeTime,
    /// A non-reduce-only order was submitted where only reduce-only is permitted (e.g. during liquidation or position close).
    #[musli(name = 12)]
    NotReduceOnly,
    /// Liquidation-specific failure (e.g. not reduce-only, settlement lock active, wrong side of the position).
    #[musli(name = 13)]
    InvalidLiquidation,
    /// Catch-all when processing failed without a more specific reason.
    #[musli(name = 14)]
    ProcessingError,
    /// The clearing engine refused a sync fill before approving its settlement: it could not
    /// derive or lock the settlement, or the party at fault could not fund its trading fee.
    #[musli(name = 15)]
    SyncFillFailed,
    /// The maker (settler) never executed the settlement of the approved sync fill before it expired.
    #[musli(name = 16)]
    SyncSettlementExpired,
    /// The sub-account may not take on risk right now, whatever its surplus
    /// says. Reducing risk is still open to it.
    #[musli(name = 17)]
    RiskIncreaseForbidden,
    /// The order would spend an asset a payout or settlement of the user is still awaiting
    /// a rate for: the balance shows what the chain already took, and nothing may spend it
    /// until that books.
    #[musli(name = 18)]
    AssetAwaitingRate,
}
