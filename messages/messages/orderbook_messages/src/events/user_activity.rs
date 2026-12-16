//! Activity notifications for the authenticated account stream.
//!
//! Liquidation fills appear on the trade streams with `is_liquidation` set.

use crate::account_index::{AccountIndex, TradingAccountIndex};
use crate::asset_index::AssetIdentifier;
use crate::user::UserPublicKey;
use crate::user_requests::SettlementMode;
use crate::venue::VenueId;
use crate::{AssetAddress, AssetIndex};
use ruint::aliases::U256;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use shared_messages::conversion::ConversionInfo;
use shared_messages::{Address32, ChainId};
use shared_messages::{CanonicalAmount, Nonce, RepresentationAmount};
use std::collections::BTreeMap;
use utoipa::ToSchema;

#[messages_common::user_facing_u256_fields]
/// Emitted when an on-chain deposit has been ingested into a user's
/// inventory. `amount` is in `INVENTORY_DECIMALS` (1e18) — the FE should
/// format using the asset's display decimals from `/asset/{id}`.
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DepositLanded {
    /// User public key whose account was credited.
    pub user: UserPublicKey,
    /// Credited token as `"<32-byte hex address>@<9-byte hex chain>"`.
    #[serde(with = "shared_messages::asset_identifier::address_as_asset_identifier")]
    #[schema(value_type = String)]
    pub asset: AssetAddress,
    /// Amount credited, in `INVENTORY_DECIMALS` (1e18).
    #[schema(value_type = String)]
    pub amount: U256,
    /// Chain id where the deposit was observed.
    pub chain_id: ChainId,
    /// Per-user, per-chain deposit nonce (for client deduplication).
    pub deposit_nonce: u64,
    /// CE-side ingestion timestamp (ns since epoch).
    pub timestamp_ns: u64,
}

#[messages_common::user_facing_u256_fields]
/// Emitted when an on-chain withdrawal has been ingested.
/// `amount` is in `INVENTORY_DECIMALS` (1e18).
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct WithdrawalCompleted {
    /// User public key whose withdrawal completed.
    pub user: UserPublicKey,
    /// Withdrawn token as `"<32-byte hex address>@<9-byte hex chain>"`.
    #[serde(with = "shared_messages::asset_identifier::address_as_asset_identifier")]
    #[schema(value_type = String)]
    pub asset: AssetAddress,
    /// Amount debited, in `INVENTORY_DECIMALS` (1e18).
    #[schema(value_type = String)]
    pub amount: U256,
    /// Chain id where the withdrawal completed.
    pub chain_id: ChainId,
    /// Per-user, per-chain withdrawal nonce (for client deduplication).
    pub withdrawal_nonce: u64,
    /// CE-side ingestion timestamp (ns since epoch).
    pub timestamp_ns: u64,
}

#[messages_common::user_facing_u256_fields]
/// Emitted when an on-chain settlement has been ingested into the user's
/// sub-account: `amount_out` of `asset_out` left it and `amount_in` of
/// `asset_in` came in. Any settlement, whoever requested it. Amounts are in
/// `INVENTORY_DECIMALS` (1e18).
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SettlementCompleted {
    /// User public key whose sub-account settled.
    pub user: UserPublicKey,
    /// Sub-account the settlement bound.
    pub sub_account_index: AccountIndex,
    /// Settler that executed the settlement on chain.
    pub settler: UserPublicKey,
    /// Settlement mode of the swap.
    pub mode: SettlementMode,
    /// Credited asset as a stringified asset identifier.
    #[schema(value_type = String)]
    pub asset_in: AssetIdentifier,
    /// Amount credited, in `INVENTORY_DECIMALS` (1e18).
    #[schema(value_type = String)]
    pub amount_in: U256,
    /// Debited asset as a stringified asset identifier.
    #[schema(value_type = String)]
    pub asset_out: AssetIdentifier,
    /// Amount debited, in `INVENTORY_DECIMALS` (1e18).
    #[schema(value_type = String)]
    pub amount_out: U256,
    /// Chain id the settlement executed on.
    pub chain_id: ChainId,
    /// Per-sub-account, per-chain settlement nonce (the approval's nonce).
    pub settlement_nonce: u64,
    /// The rebalancing fee this ingestion collected for the fee account, in canonical units
    /// of `asset_out` at `INVENTORY_DECIMALS`: what the approval's hold gave up, or the
    /// whole fee of a settlement that held none. Zero when it moved nothing, which includes
    /// a fee left to a review.
    #[schema(value_type = String)]
    pub fee_collected: U256,
    /// What the approval's hold returned to the balance it was held off, in the same units.
    /// Zero when it moved nothing.
    #[schema(value_type = String)]
    pub fee_returned: U256,
    /// CE-side ingestion timestamp (ns since epoch).
    pub timestamp_ns: u64,
}

#[messages_common::user_facing_u256_fields]
/// Check `GET /withdrawal/status/{user_id}` for the latest withdrawal status
/// and signatures. This event can arrive more than once, after expiry or
/// after completion. The available signatures may still be below quorum.
///
/// Refresh status after initialization, every reconnect and any stream lag.
/// Missed notifications are not replayed. Amounts use 18 decimal places.
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct WithdrawalSignatureAvailable {
    /// User public key owning the withdrawal.
    pub user: UserPublicKey,
    /// Withdrawn token address on `chain_id`, encoded as 64 hex characters.
    #[serde(with = "crate::user_requests::hex_serde")]
    #[schema(value_type = String)]
    pub asset: Address32,
    /// Token amount requested, normalized to `INVENTORY_DECIMALS` (1e18);
    /// not canonical principal or the chain-decimal amount in the signed payload.
    #[schema(value_type = String)]
    pub amount: U256,
    /// Chain id the withdrawal is authorized on.
    pub chain_id: ChainId,
    /// Per-user, per-chain withdrawal nonce identifying the withdrawal.
    pub withdrawal_nonce: u64,
    /// Signature expiry in seconds since the Unix epoch.
    pub valid_until_secs: u64,
    /// Event creation time in nanoseconds since the Unix epoch.
    pub timestamp_ns: u64,
}

#[messages_common::user_facing_u256_fields]
/// Emitted when a withdrawal's approval expired unused: the chain shows no
/// payout for it, so the CE released the lock and returned `amount` to the
/// user's funding balance. The withdrawal is over and its signatures no longer
/// pay out; withdrawing takes a new request. `amount` is in
/// `INVENTORY_DECIMALS` (1e18).
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct WithdrawalExpired {
    /// User public key whose withdrawal expired.
    pub user: UserPublicKey,
    /// Token returned to the user, as `"<32-byte hex address>@<9-byte hex chain>"`.
    #[serde(with = "shared_messages::asset_identifier::address_as_asset_identifier")]
    #[schema(value_type = String)]
    pub asset: AssetAddress,
    /// Amount returned, in `INVENTORY_DECIMALS` (1e18).
    #[schema(value_type = String)]
    pub amount: U256,
    /// Chain id the withdrawal was approved on.
    pub chain_id: ChainId,
    /// Per-user, per-chain withdrawal nonce identifying the withdrawal.
    pub withdrawal_nonce: u64,
    /// CE-side release timestamp (ns since epoch).
    pub timestamp_ns: u64,
}

/// Emitted when a margin position is cleared via the clear-position flow
/// — realized PnL is moved to/from the spot balance and the position is
/// removed from the sub-account. Distinct from "closing a position" by
/// trading the base back to zero exposure.
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PositionCleared {
    /// User public key whose position was cleared: a flat position is removed, a long keeps its
    /// base after its quote profit moved to spot USD.
    pub user: UserPublicKey,
    /// Sub-account index containing the cleared position.
    pub sub_account_index: AccountIndex,
    /// Cleared position asset as a stringified asset identifier.
    #[schema(value_type = String)]
    pub asset: AssetIdentifier,
    /// Event timestamp, in nanoseconds since the Unix epoch.
    pub timestamp_ns: u64,
}

/// Actual quantity committed on one ledger, with its unit domain preserved.
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub enum TransferredAmount {
    Token {
        #[schema(value_type = String)]
        asset: AssetAddress,
        #[schema(value_type = String)]
        amount: RepresentationAmount,
    },
    Canonical(CanonicalTransferAmount),
}

#[messages_common::response_schema_fields]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CanonicalTransferAmount {
    #[schema(value_type = u64)]
    pub asset: AssetIndex,
    pub amount: CanonicalAmount,
}

#[messages_common::response_schema_fields]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RedemptionProgress {
    /// Cumulative canonical principal committed by prior fills.
    pub filled_principal: CanonicalAmount,
    /// Unfilled canonical principal; it is not reserved or debited.
    pub remaining_principal: CanonicalAmount,
}

/// Emitted from the committed receipt for an immediate transfer or a redemption fill.
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SubAccountAssetTransferred {
    /// Owner of the committed transfer fill.
    pub user: UserPublicKey,
    /// Debited account; 0 is the Funding account.
    pub source_sub_account_index: AccountIndex,
    /// Credited account; 0 is the Funding account.
    pub target_sub_account_index: AccountIndex,
    /// Signed transfer nonce; all fills of a queued intent share it.
    #[schema(value_type = u64)]
    pub nonce: Nonce,
    /// Actual debit, with its canonical or token unit domain.
    pub debited: TransferredAmount,
    /// Actual credit, with its canonical or token unit domain.
    pub credited: TransferredAmount,
    /// Conversion rate retained for this committed fill, when applicable.
    pub conversion: Option<ConversionInfo>,
    /// Canonical fee charged on this fill, when applicable.
    pub fee: Option<CanonicalTransferAmount>,
    /// Canonical admission reward credited by this fill, when applicable.
    pub reward: Option<CanonicalTransferAmount>,
    /// Cumulative filled and remaining canonical principal of the queued intent.
    pub redemption: Option<RedemptionProgress>,
    /// CE apply timestamp in nanoseconds.
    pub timestamp_ns: u64,
}

/// The unfilled remainder was cancelled, or a fill attempt failed a check (`Unsafe`, with the
/// reason in `error`); prior fills remain committed.
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub enum TransferRemainderEndReason {
    Cancelled,
    Unsafe { error: String },
}

/// Ends only the unfilled remainder; completed fills remain committed. Queues never expire.
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct TransferRemainderEnded {
    /// Owner of the queued intent.
    pub user: UserPublicKey,
    /// Nonzero trading account debited by committed fills.
    pub source_sub_account_index: TradingAccountIndex,
    /// Concrete destination token as address@chain.
    #[schema(value_type = String)]
    pub token: AssetAddress,
    /// Nonce of the transfer request that queued the intent; the same `nonce` as its queue row.
    #[schema(value_type = u64)]
    pub nonce: Nonce,
    /// Final filled and remaining canonical principal.
    pub progress: RedemptionProgress,
    /// Cancelled by the user or unsafe at fill time. Transfers never expire.
    pub reason: TransferRemainderEndReason,
    /// CE apply timestamp in nanoseconds.
    pub timestamp_ns: u64,
}

/// A committed funding token-liability repayment. Refused requests emit no activity.
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct TokenLiabilityRepaid {
    /// User whose funding token liability was repaid.
    pub user: UserPublicKey,
    /// Account the repayment was debited from: 0 for funding, otherwise a trading account.
    pub source: AccountIndex,
    /// Repaid token as address@chain.
    #[schema(value_type = String)]
    pub token: AssetAddress,
    /// Nonce of the repayment request.
    #[schema(value_type = u64)]
    pub nonce: Nonce,
    /// Equals the successful request amount.
    #[schema(value_type = String)]
    pub repaid: RepresentationAmount,
    /// Funding liability in `token` left after the repayment, in tokens at inventory decimals (1e18).
    #[schema(value_type = String)]
    pub remaining_liability: RepresentationAmount,
    /// CE apply timestamp in nanoseconds.
    pub timestamp_ns: u64,
}

/// One called venue and the moment its own offsets lapse.
///
/// Deadlines are per venue, not per call: each venue's grace period comes from
/// its own `margin_call_timeout_ns` in the netting table, and a venue called
/// later than another keeps its own later deadline while the first keeps its
/// original. Carrying the pair is what lets a consumer say which venue lapses
/// when rather than only when the first one does.
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CalledVenue {
    /// Venue whose XVM allocation backs the sub-account; the same id as `venue` in the netting rows
    /// that set the deadline.
    pub venue: VenueId,
    /// When this venue stops granting offsets (ns).
    pub deadline_ns: u64,
}

/// Emitted when the margin calls on a sub-account change: opened against one
/// or more venues, extended to another venue, or cleared once the account is
/// back above maintenance margin.
///
/// A margin call is what an account gets when liquidation cannot help it —
/// every position it holds is paired against a venue, and closing a paired leg
/// would only lower its surplus. Posting collateral before a venue's deadline
/// clears it; past that the venue stops granting offsets and ordinary
/// liquidation applies.
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MarginCallUpdated {
    /// User public key whose sub-account was called.
    pub user: UserPublicKey,
    /// Sub-account the call is against.
    pub sub_account_index: TradingAccountIndex,
    /// Called venues, each with its own deadline. Empty when the call cleared.
    ///
    /// NB: there is deliberately no single account-level deadline. The venues
    /// on one account can lapse at different times, so any one number here
    /// would have to pick one — and the earliest, the safe pick, jumps forward
    /// the moment that venue clears, which reads to a consumer as a deadline
    /// moving for no reason. A consumer that wants "act by" takes the minimum
    /// itself, and one that wants per-venue detail still has it.
    pub called_venues: Vec<CalledVenue>,
    /// Event timestamp, in nanoseconds since the Unix epoch.
    pub timestamp_ns: u64,
}

/// One market's interest flows on one sub-account for an epoch. Amounts are
/// quote (USD) decimals, net for the epoch: negative when the account paid,
/// positive when it earned. Rates are the market's rates for the epoch as
/// fractions (`0.0001` is 0.01%).
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct InterestPaymentOccurred {
    /// Net funding paid or earned on the market's position.
    #[schema(value_type = String, example = "-12.5")]
    pub funding_amount: Decimal,
    /// Net base borrow fee: borrowing or lending the market asset.
    #[schema(value_type = String, example = "0")]
    pub borrow_interest_amount: Decimal,
    /// Net quote borrow fee: borrowing or lending USD against the market.
    #[schema(value_type = String, example = "-0.75")]
    pub quote_borrow_interest_amount: Decimal,
    /// The market's funding rate for the epoch, the one `funding_amount` comes
    /// from: positive when longs pay shorts, negative when shorts pay longs.
    #[schema(value_type = String, example = "0.0001")]
    pub funding_rate: Decimal,
    /// The market's base borrow rate for the epoch, the one
    /// `borrow_interest_amount` comes from.
    #[schema(value_type = String, example = "0.00002")]
    pub borrow_rate: Decimal,
    /// The market's quote borrow rate for the epoch, the one
    /// `quote_borrow_interest_amount` comes from.
    #[schema(value_type = String, example = "0.00003")]
    pub quote_borrow_rate: Decimal,
}

/// Indicates that an interest epoch has occurred
///
/// Specifies all interest payments impacting the given user account
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct InterestEpochOccurred {
    /// User public key whose sub-accounts were charged or credited.
    pub user: UserPublicKey,
    /// Payments keyed by canonical asset index, then by sub-account index as decimal strings
    /// (JSON object keys are strings). Only sub-accounts the epoch touched appear.
    #[schema(value_type = std::collections::BTreeMap<String, std::collections::BTreeMap<String, InterestPaymentOccurred>>)]
    pub payments: BTreeMap<AssetIndex, BTreeMap<AccountIndex, InterestPaymentOccurred>>,
    /// CE apply time of the epoch, in nanoseconds since the Unix epoch.
    pub timestamp_ns: u64,
}

/// Emitted to a market maker when a sync book is made for them on a market,
/// whether they asked for it or an operator did. Not emitted when the MM
/// already had a sync book there.
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SyncBookCreated {
    /// The market maker the sync book belongs to.
    pub user: UserPublicKey,
    /// Market of the sync book as a stringified asset identifier.
    #[schema(value_type = String)]
    pub asset: AssetIdentifier,
    /// When the OMS learned of the new book (ns since epoch).
    pub timestamp_ns: u64,
}

/// Account activity event emitted on the authenticated account-events stream.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub enum UserActivityEvent {
    DepositLanded(DepositLanded),
    WithdrawalCompleted(WithdrawalCompleted),
    PositionCleared(PositionCleared),
    SubAccountAssetTransferred(SubAccountAssetTransferred),
    TransferRemainderEnded(TransferRemainderEnded),
    MarginCallUpdated(MarginCallUpdated),
    SettlementCompleted(SettlementCompleted),
    InterestEpochOccurred(InterestEpochOccurred),
    WithdrawalSignatureAvailable(WithdrawalSignatureAvailable),
    SyncBookCreated(SyncBookCreated),
    TokenLiabilityRepaid(TokenLiabilityRepaid),
    WithdrawalExpired(WithdrawalExpired),
}
