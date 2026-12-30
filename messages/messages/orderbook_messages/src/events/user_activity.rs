//! User activity events — typed notifications for FE consumption.
//!
//! Each variant is its own tagged overlay message, dispatched through the
//! `UserActivityEvent` enum. These are emitted by the CE on chain-driven state
//! changes (deposit ingestion, withdrawal completion, settlement ingestion,
//! etc.) and forwarded by the OMS to subscribed WS clients.
//!
//! Distinct from `ClearingEngineUserEvent` (which reports request outcomes
//! like sub-account transfers and clear-position) — this family covers
//! chain/system-driven activity rather than user-request results.
//!
//! Note: liquidation fills are surfaced via the `is_liquidation` flag on
//! `UserTrade` / `Trade` (on the trades streams) — not as a dedicated event
//! here, to avoid double-counting.

use crate::account_index::{AccountIndex, TradingAccountIndex};
use crate::asset_index::AssetIdentifier;
use crate::multisig::MultisigConfig;
use crate::user::UserPublicKey;
use crate::user_inventory::TradingAccountKind;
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
#[messages_common::wire_codec]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DepositLanded {
    /// User public key whose account was credited.
    #[musli(name = 0)]
    pub user: UserPublicKey,
    /// Credited token as `"<32-byte hex address>@<9-byte hex chain>"`.
    #[musli(name = 1)]
    #[serde(with = "shared_messages::asset_identifier::address_as_asset_identifier")]
    #[schema(value_type = String)]
    pub asset: AssetAddress,
    /// Amount credited, in `INVENTORY_DECIMALS` (1e18).
    #[musli(name = 2)]
    #[schema(value_type = String)]
    pub amount: U256,
    /// Chain id where the deposit was observed.
    #[musli(name = 3)]
    pub chain_id: ChainId,
    /// Per-user, per-chain deposit nonce (for client deduplication).
    #[musli(name = 4)]
    pub deposit_nonce: u64,
    /// CE-side ingestion timestamp (ns since epoch).
    #[musli(name = 5)]
    pub timestamp_ns: u64,
}

#[messages_common::user_facing_u256_fields]
/// Emitted when an on-chain withdrawal has been ingested.
/// `amount` is in `INVENTORY_DECIMALS` (1e18).
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct WithdrawalCompleted {
    /// User public key whose withdrawal completed.
    #[musli(name = 0)]
    pub user: UserPublicKey,
    /// Withdrawn token as `"<32-byte hex address>@<9-byte hex chain>"`.
    #[musli(name = 1)]
    #[serde(with = "shared_messages::asset_identifier::address_as_asset_identifier")]
    #[schema(value_type = String)]
    pub asset: AssetAddress,
    /// Amount debited, in `INVENTORY_DECIMALS` (1e18).
    #[musli(name = 2)]
    #[schema(value_type = String)]
    pub amount: U256,
    /// Chain id where the withdrawal completed.
    #[musli(name = 3)]
    pub chain_id: ChainId,
    /// Per-user, per-chain withdrawal nonce (for client deduplication).
    #[musli(name = 4)]
    pub withdrawal_nonce: u64,
    /// CE-side ingestion timestamp (ns since epoch).
    #[musli(name = 5)]
    pub timestamp_ns: u64,
}

#[messages_common::user_facing_u256_fields]
/// Emitted when an on-chain settlement has been ingested into the user's
/// sub-account: `amount_out` of `asset_out` left it and `amount_in` of
/// `asset_in` came in. Any settlement, whoever requested it. Amounts are in
/// `INVENTORY_DECIMALS` (1e18).
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SettlementCompleted {
    /// User public key whose sub-account settled.
    #[musli(name = 0)]
    pub user: UserPublicKey,
    /// Sub-account the settlement bound.
    #[musli(name = 1)]
    pub sub_account_index: AccountIndex,
    /// Settler that executed the settlement on chain.
    #[musli(name = 2)]
    pub settler: UserPublicKey,
    /// Settlement mode of the swap.
    #[musli(name = 3)]
    pub mode: SettlementMode,
    /// Credited asset as a stringified asset identifier.
    #[musli(name = 4)]
    #[schema(value_type = String)]
    pub asset_in: AssetIdentifier,
    /// Amount credited, in `INVENTORY_DECIMALS` (1e18).
    #[musli(name = 5)]
    #[schema(value_type = String)]
    pub amount_in: U256,
    /// Debited asset as a stringified asset identifier.
    #[musli(name = 6)]
    #[schema(value_type = String)]
    pub asset_out: AssetIdentifier,
    /// Amount debited, in `INVENTORY_DECIMALS` (1e18).
    #[musli(name = 7)]
    #[schema(value_type = String)]
    pub amount_out: U256,
    /// Chain id the settlement executed on.
    #[musli(name = 8)]
    pub chain_id: ChainId,
    /// Per-sub-account, per-chain settlement nonce (the approval's nonce).
    #[musli(name = 9)]
    pub settlement_nonce: u64,
    /// The rebalancing fee this ingestion collected for the fee account, in canonical units
    /// of `asset_out` at `INVENTORY_DECIMALS`: what the approval's hold gave up, or the
    /// whole fee of a settlement that held none. Zero when it moved nothing, which includes
    /// a fee left to a review.
    #[musli(name = 10)]
    #[schema(value_type = String)]
    pub fee_collected: U256,
    /// What the approval's hold returned to the balance it was held off, in the same units.
    /// Zero when it moved nothing.
    #[musli(name = 11)]
    #[schema(value_type = String)]
    pub fee_returned: U256,
    /// CE-side ingestion timestamp (ns since epoch).
    #[musli(name = 12)]
    pub timestamp_ns: u64,
}

#[messages_common::user_facing_u256_fields]
/// Refresh hint: the primary clearing engine holds a signature for this
/// withdrawal after a completed checkpoint. Metadata only. Fetch
/// `GET /withdrawal/status/{user_id}` for the current rows and collected replica
/// signatures; the event does not prove quorum, a still-open claim window, or
/// the withdrawal's current status. It may repeat for the same withdrawal, arrive late or
/// already expired, or follow the withdrawal's completion.
///
/// Read status on this hint, once after initialization and after each
/// acknowledged reconnect. Resynchronize after stream lag as well: delivery
/// is not guaranteed across publication failure, disconnect or primary
/// failover, and there is no replay. A read may precede another replica's
/// signature; later hints and resynchronization refresh the collected set.
/// `amount` is in `INVENTORY_DECIMALS` (1e18).
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct WithdrawalSignatureAvailable {
    /// User public key owning the withdrawal.
    #[musli(name = 0)]
    pub user: UserPublicKey,
    /// Withdrawn token address on `chain_id`, encoded as 64 hex characters.
    #[musli(name = 1, bytes)]
    #[serde(with = "crate::user_requests::hex_serde")]
    #[schema(value_type = String)]
    pub asset: Address32,
    /// Token amount requested, normalized to `INVENTORY_DECIMALS` (1e18);
    /// not canonical principal or the chain-decimal amount in the signed payload.
    #[musli(name = 2)]
    #[schema(value_type = String)]
    pub amount: U256,
    /// Chain id the withdrawal is authorized on.
    #[musli(name = 3)]
    pub chain_id: ChainId,
    /// Per-user, per-chain withdrawal nonce identifying the withdrawal.
    #[musli(name = 4)]
    pub withdrawal_nonce: u64,
    /// Expiry of the signature this replica holds (seconds since epoch). For a
    /// reused cached signature this is the cached expiry, not the newer
    /// checkpoint's.
    #[musli(name = 5)]
    pub valid_until_secs: u64,
    /// Local time on the emitting replica when the event was built (ns since
    /// epoch); not a replicated checkpoint timestamp.
    #[musli(name = 6)]
    pub timestamp_ns: u64,
}

#[messages_common::user_facing_u256_fields]
/// Emitted when a withdrawal's approval expired unused: the chain shows no
/// payout for it, so the CE released the lock and returned `amount` to the
/// user's funding balance. The withdrawal is over and its signatures no longer
/// pay out; withdrawing takes a new request. `amount` is in
/// `INVENTORY_DECIMALS` (1e18).
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct WithdrawalExpired {
    /// User public key whose withdrawal expired.
    #[musli(name = 0)]
    pub user: UserPublicKey,
    /// Token returned to the user, as `"<32-byte hex address>@<9-byte hex chain>"`.
    #[musli(name = 1)]
    #[serde(with = "shared_messages::asset_identifier::address_as_asset_identifier")]
    #[schema(value_type = String)]
    pub asset: AssetAddress,
    /// Amount returned, in `INVENTORY_DECIMALS` (1e18).
    #[musli(name = 2)]
    #[schema(value_type = String)]
    pub amount: U256,
    /// Chain id the withdrawal was approved on.
    #[musli(name = 3)]
    pub chain_id: ChainId,
    /// Per-user, per-chain withdrawal nonce identifying the withdrawal.
    #[musli(name = 4)]
    pub withdrawal_nonce: u64,
    /// CE-side release timestamp (ns since epoch).
    #[musli(name = 5)]
    pub timestamp_ns: u64,
}

/// Emitted when a margin position is cleared via the clear-position flow
/// — realized PnL is moved to/from the spot balance and the position is
/// removed from the sub-account. Distinct from "closing a position" by
/// trading the base back to zero exposure.
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PositionCleared {
    /// User public key whose position was cleared: a flat position is removed, a long keeps its
    /// base after its quote profit moved to spot USD.
    #[musli(name = 0)]
    pub user: UserPublicKey,
    /// Sub-account index containing the cleared position.
    #[musli(name = 1)]
    pub sub_account_index: AccountIndex,
    /// Cleared position asset as a stringified asset identifier.
    #[musli(name = 2)]
    #[schema(value_type = String)]
    pub asset: AssetIdentifier,
    /// Event timestamp, in nanoseconds since the Unix epoch.
    #[musli(name = 3)]
    pub timestamp_ns: u64,
}

/// Actual quantity committed on one ledger, with its unit domain preserved.
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub enum TransferredAmount {
    #[musli(name = 0)]
    Token {
        #[musli(name = 0)]
        #[schema(value_type = String)]
        asset: AssetAddress,
        #[musli(name = 1)]
        #[schema(value_type = String)]
        amount: RepresentationAmount,
    },
    #[musli(name = 1)]
    Canonical(CanonicalTransferAmount),
}

#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CanonicalTransferAmount {
    #[musli(name = 0)]
    #[schema(value_type = u64)]
    pub asset: AssetIndex,
    #[musli(name = 1)]
    pub amount: CanonicalAmount,
}

#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RedemptionProgress {
    /// Cumulative canonical principal committed by prior fills.
    #[musli(name = 0)]
    pub filled_principal: CanonicalAmount,
    /// Unfilled canonical principal; it is not reserved or debited.
    #[musli(name = 1)]
    pub remaining_principal: CanonicalAmount,
}

/// Emitted from the committed receipt for an immediate transfer or a redemption fill.
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SubAccountAssetTransferred {
    /// Owner of the committed transfer fill.
    #[musli(name = 0)]
    pub user: UserPublicKey,
    /// Debited account; 0 is the Funding account.
    #[musli(name = 1)]
    pub source_sub_account_index: AccountIndex,
    /// Credited account; 0 is the Funding account.
    #[musli(name = 2)]
    pub target_sub_account_index: AccountIndex,
    /// Signed transfer nonce; all fills of a queued intent share it.
    #[musli(name = 3)]
    #[schema(value_type = u64)]
    pub nonce: Nonce,
    /// Actual debit, with its canonical or token unit domain.
    #[musli(name = 4)]
    pub debited: TransferredAmount,
    /// Actual credit, with its canonical or token unit domain.
    #[musli(name = 5)]
    pub credited: TransferredAmount,
    /// Conversion rate retained for this committed fill, when applicable.
    #[musli(name = 6, default, skip_encoding_if = Option::is_none)]
    pub conversion: Option<ConversionInfo>,
    /// Canonical fee charged on this fill, when applicable.
    #[musli(name = 7, default, skip_encoding_if = Option::is_none)]
    pub fee: Option<CanonicalTransferAmount>,
    /// Canonical admission reward credited by this fill, when applicable.
    #[musli(name = 8, default, skip_encoding_if = Option::is_none)]
    pub reward: Option<CanonicalTransferAmount>,
    /// Cumulative filled and remaining canonical principal of the queued intent.
    #[musli(name = 9, default, skip_encoding_if = Option::is_none)]
    pub redemption: Option<RedemptionProgress>,
    /// CE apply timestamp in nanoseconds.
    #[musli(name = 10)]
    pub timestamp_ns: u64,
}

/// The unfilled remainder was cancelled, or a fill attempt failed a check (`Unsafe`, with the
/// reason in `error`); prior fills remain committed.
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub enum TransferRemainderEndReason {
    #[musli(name = 0)]
    Cancelled,
    #[musli(name = 1)]
    Unsafe {
        #[musli(name = 0)]
        error: String,
    },
}

/// Ends only the unfilled remainder; completed fills remain committed. Queues never expire.
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct TransferRemainderEnded {
    /// Owner of the queued intent.
    #[musli(name = 0)]
    pub user: UserPublicKey,
    /// Nonzero trading account debited by committed fills.
    #[musli(name = 1)]
    pub source_sub_account_index: TradingAccountIndex,
    /// Concrete destination token as address@chain.
    #[musli(name = 2)]
    #[schema(value_type = String)]
    pub token: AssetAddress,
    /// Nonce of the transfer request that queued the intent; the same `nonce` as its queue row.
    #[musli(name = 3)]
    #[schema(value_type = u64)]
    pub nonce: Nonce,
    /// Final filled and remaining canonical principal.
    #[musli(name = 4)]
    pub progress: RedemptionProgress,
    /// Cancelled by the user or unsafe at fill time. Transfers never expire.
    #[musli(name = 5)]
    pub reason: TransferRemainderEndReason,
    /// CE apply timestamp in nanoseconds.
    #[musli(name = 6)]
    pub timestamp_ns: u64,
}

/// A committed funding token-liability repayment. Refused requests emit no activity.
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct TokenLiabilityRepaid {
    /// User whose funding token liability was repaid.
    #[musli(name = 0)]
    pub user: UserPublicKey,
    /// Account the repayment was debited from: 0 for funding, otherwise a trading account.
    #[musli(name = 1)]
    pub source: AccountIndex,
    /// Repaid token as address@chain.
    #[musli(name = 2)]
    #[schema(value_type = String)]
    pub token: AssetAddress,
    /// Nonce of the repayment request.
    #[musli(name = 3)]
    #[schema(value_type = u64)]
    pub nonce: Nonce,
    /// Equals the successful request amount.
    #[musli(name = 4)]
    #[schema(value_type = String)]
    pub repaid: RepresentationAmount,
    /// Funding liability in `token` left after the repayment, in tokens at inventory decimals (1e18).
    #[musli(name = 5)]
    #[schema(value_type = String)]
    pub remaining_liability: RepresentationAmount,
    /// CE apply timestamp in nanoseconds.
    #[musli(name = 6)]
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
#[messages_common::wire_codec]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CalledVenue {
    /// Venue whose XVM allocation backs the sub-account; the same id as `venue` in the netting rows
    /// that set the deadline.
    #[musli(name = 0)]
    pub venue: VenueId,
    /// When this venue stops granting offsets (ns).
    #[musli(name = 1)]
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
#[messages_common::wire_codec]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MarginCallUpdated {
    /// User public key whose sub-account was called.
    #[musli(name = 0)]
    pub user: UserPublicKey,
    /// Sub-account the call is against.
    #[musli(name = 1)]
    pub sub_account_index: TradingAccountIndex,
    /// Called venues, each with its own deadline. Empty when the call cleared.
    ///
    /// NB: there is deliberately no single account-level deadline. The venues
    /// on one account can lapse at different times, so any one number here
    /// would have to pick one — and the earliest, the safe pick, jumps forward
    /// the moment that venue clears, which reads to a consumer as a deadline
    /// moving for no reason. A consumer that wants "act by" takes the minimum
    /// itself, and one that wants per-venue detail still has it.
    #[musli(name = 2)]
    pub called_venues: Vec<CalledVenue>,
    /// Event timestamp, in nanoseconds since the Unix epoch.
    #[musli(name = 3)]
    pub timestamp_ns: u64,
}

/// Borrow interest in USD for one market and sub-account in one epoch.
/// Borrowing and lending can offset each other. Funding on a position is one-sided.
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct GrossInterestPayment {
    /// Interest charged for borrowing the base asset.
    #[musli(name = 2, default, skip_encoding_if = Decimal::is_zero)]
    #[schema(value_type = String, example = "1.25")]
    pub borrow_interest_paid: Decimal,
    /// Interest credited for lending the base asset.
    #[musli(name = 3, default, skip_encoding_if = Decimal::is_zero)]
    #[schema(value_type = String, example = "1.25")]
    pub borrow_interest_received: Decimal,
    /// Interest charged for borrowing the quote asset.
    #[musli(name = 4, default, skip_encoding_if = Decimal::is_zero)]
    #[schema(value_type = String, example = "1")]
    pub quote_borrow_interest_paid: Decimal,
    /// Interest credited for lending the quote asset.
    #[musli(name = 5, default, skip_encoding_if = Decimal::is_zero)]
    #[schema(value_type = String, example = "0.25")]
    pub quote_borrow_interest_received: Decimal,
    /// Undistributed funding credited to the protocol fee account, already included
    /// in `funding_amount`. Omitted when zero. Subtract it to recover position funding.
    #[serde(default, skip_serializing_if = "Decimal::is_zero")]
    #[musli(name = 6, default, skip_encoding_if = Decimal::is_zero)]
    #[schema(value_type = String, example = "2.5")]
    pub protocol_funding_credit: Decimal,
}

/// One market's interest flows on one sub-account for an epoch. Amounts are
/// quote (USD) decimals, net for the epoch: negative when the account paid,
/// positive when it earned. Rates are the market's rates for the epoch as
/// fractions (`0.0001` is 0.01%).
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct InterestPaymentOccurred {
    /// Signed funding including any protocol credit. Negative means paid.
    #[musli(name = 0)]
    #[schema(value_type = String, example = "-12.5")]
    pub funding_amount: Decimal,
    /// Net base borrow fee: borrowing or lending the market asset.
    #[musli(name = 1)]
    #[schema(value_type = String, example = "0")]
    pub borrow_interest_amount: Decimal,
    /// Net quote borrow fee: borrowing or lending USD against the market.
    #[musli(name = 2)]
    #[schema(value_type = String, example = "-0.75")]
    pub quote_borrow_interest_amount: Decimal,
    /// The market's funding rate for the epoch, the one `funding_amount` comes
    /// from: positive when longs pay shorts, negative when shorts pay longs.
    #[musli(name = 3)]
    #[schema(value_type = String, example = "0.0001")]
    pub funding_rate: Decimal,
    /// The market's base borrow rate for the epoch, the one
    /// `borrow_interest_amount` comes from.
    #[musli(name = 4)]
    #[schema(value_type = String, example = "0.00002")]
    pub borrow_rate: Decimal,
    /// The market's quote borrow rate for the epoch, the one
    /// `quote_borrow_interest_amount` comes from.
    #[musli(name = 5)]
    #[schema(value_type = String, example = "0.00003")]
    pub quote_borrow_rate: Decimal,
    /// Borrow interest paid and received before netting, plus any protocol funding
    /// credit. Absent on older receipts where the breakdown is unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[musli(name = 6, default, skip_encoding_if = Option::is_none)]
    pub gross: Option<GrossInterestPayment>,
}

/// Indicates that an interest epoch has occurred
///
/// Specifies all interest payments impacting the given user account
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct InterestEpochOccurred {
    /// User public key whose sub-accounts were charged or credited.
    #[musli(name = 0)]
    pub user: UserPublicKey,
    /// Payments keyed by canonical asset index, then by sub-account index as decimal strings
    /// (JSON object keys are strings). Only sub-accounts the epoch touched appear.
    #[musli(name = 1)]
    #[schema(value_type = std::collections::BTreeMap<String, std::collections::BTreeMap<String, InterestPaymentOccurred>>)]
    pub payments: BTreeMap<AssetIndex, BTreeMap<AccountIndex, InterestPaymentOccurred>>,
    /// CE apply time of the epoch, in nanoseconds since the Unix epoch.
    #[musli(name = 2)]
    pub timestamp_ns: u64,
}

/// Emitted to a market maker when a sync book is made for them on a market,
/// whether they asked for it or an operator did. Not emitted when the MM
/// already had a sync book there.
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SyncBookCreated {
    /// The market maker the sync book belongs to.
    #[musli(name = 0)]
    pub user: UserPublicKey,
    /// Market of the sync book as a stringified asset identifier.
    #[musli(name = 1)]
    #[schema(value_type = String)]
    pub asset: AssetIdentifier,
    /// When the OMS learned of the new book (ns since epoch).
    #[musli(name = 2)]
    pub timestamp_ns: u64,
}

/// Emitted when the CE accepts a withdrawal request: `amount` is locked and the withdrawal
/// waits for its approval at a checkpoint. Refused requests emit no activity. `amount` is in
/// `INVENTORY_DECIMALS` (1e18).
#[messages_common::user_facing_u256_fields]
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct WithdrawalRequested {
    /// User public key whose withdrawal was requested.
    #[musli(name = 0)]
    pub user: UserPublicKey,
    /// Withdrawn token as `"<32-byte hex address>@<9-byte hex chain>"`.
    #[musli(name = 1)]
    #[serde(with = "shared_messages::asset_identifier::address_as_asset_identifier")]
    #[schema(value_type = String)]
    pub asset: AssetAddress,
    /// Amount requested, in `INVENTORY_DECIMALS` (1e18).
    #[musli(name = 2)]
    #[schema(value_type = String)]
    pub amount: U256,
    /// Chain id the withdrawal pays out on.
    #[musli(name = 3)]
    pub chain_id: ChainId,
    /// Per-user, per-chain withdrawal nonce, the one the CE resolved when the request
    /// omitted it. Shared by the withdrawal's later events.
    #[musli(name = 4)]
    pub withdrawal_nonce: u64,
    /// CE apply timestamp in nanoseconds.
    #[musli(name = 5)]
    pub timestamp_ns: u64,
}

/// Emitted once a checkpoint approved a withdrawal and the CE leader signed that approval.
/// Collect the replica signatures from `GET /withdrawal/status/{user_id}`; each carries the
/// expiry it can be executed on chain until. A withdrawal executed on chain before this
/// event is recorded emits none. `amount` is in `INVENTORY_DECIMALS` (1e18).
#[messages_common::user_facing_u256_fields]
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct WithdrawalApproved {
    /// User public key owning the withdrawal.
    #[musli(name = 0)]
    pub user: UserPublicKey,
    /// Withdrawn token as `"<32-byte hex address>@<9-byte hex chain>"`.
    #[musli(name = 1)]
    #[serde(with = "shared_messages::asset_identifier::address_as_asset_identifier")]
    #[schema(value_type = String)]
    pub asset: AssetAddress,
    /// Amount requested, in `INVENTORY_DECIMALS` (1e18).
    #[musli(name = 2)]
    #[schema(value_type = String)]
    pub amount: U256,
    /// Chain id the withdrawal is approved on.
    #[musli(name = 3)]
    pub chain_id: ChainId,
    /// Per-user, per-chain withdrawal nonce identifying the withdrawal.
    #[musli(name = 4)]
    pub withdrawal_nonce: u64,
    /// CE apply timestamp in nanoseconds.
    #[musli(name = 5)]
    pub timestamp_ns: u64,
}

/// Emitted when the CE queues a transfer request instead of filling it at once. The
/// queued intent's fills (`SubAccountAssetTransferred`) and its end
/// (`TransferRemainderEnded`) carry the same `nonce`.
#[messages_common::user_facing_u256_fields]
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct TransferIntentQueued {
    /// Owner of the queued intent.
    #[musli(name = 0)]
    pub user: UserPublicKey,
    /// Account to debit; 0 is the Funding account.
    #[musli(name = 1)]
    pub source_sub_account_index: AccountIndex,
    /// Account to credit; 0 is the Funding account.
    #[musli(name = 2)]
    pub target_sub_account_index: AccountIndex,
    /// Requested asset as a stringified asset identifier: a token address for a Funding
    /// account transfer, otherwise an asset index.
    #[musli(name = 3)]
    #[schema(value_type = String)]
    pub asset: AssetIdentifier,
    /// Requested amount, in the debited balance's units as signed in the request.
    #[musli(name = 4)]
    #[schema(value_type = String)]
    pub amount: U256,
    /// Signed transfer nonce, counted per user and source account.
    #[musli(name = 5)]
    #[schema(value_type = u64)]
    pub nonce: Nonce,
    /// Filled and remaining canonical principal when the intent was queued.
    #[musli(name = 6)]
    pub progress: RedemptionProgress,
    /// When the intent matures and becomes eligible to fill (ns since epoch).
    #[musli(name = 7)]
    pub matures_at_ns: u64,
    /// CE apply timestamp in nanoseconds.
    #[musli(name = 8)]
    pub timestamp_ns: u64,
}

/// Emitted when a transfer creates the trading account it credits. The transfer's
/// `SubAccountAssetTransferred` follows with the same `nonce`.
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SubAccountCreated {
    /// Owner of the new account.
    #[musli(name = 0)]
    pub user: UserPublicKey,
    /// Index of the new trading account.
    #[musli(name = 1)]
    pub sub_account_index: TradingAccountIndex,
    /// Kind of the new account.
    #[musli(name = 2)]
    pub kind: TradingAccountKind,
    /// Nonce of the transfer that created it.
    #[musli(name = 3)]
    #[schema(value_type = u64)]
    pub nonce: Nonce,
    /// CE apply timestamp in nanoseconds.
    #[musli(name = 4)]
    pub timestamp_ns: u64,
}

/// How an account multisig config changed.
#[messages_common::wire_codec]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MultisigConfigChange {
    /// One signer was added, or an existing signer's entry was replaced, through
    /// `POST /multisig/add-signer`.
    #[musli(name = 0)]
    SignerAdded,
    /// The whole config was replaced through `POST /multisig/config`.
    #[musli(name = 1)]
    ConfigReplaced,
}

/// Emitted when a request changes a user's account multisig config. `config` is the whole
/// config after the change; compare two events to see what changed. The initial config a
/// deposit installs emits none; read it from `GET /multisig/config/{user_id}`.
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MultisigConfigChanged {
    /// User whose account multisig config changed.
    #[musli(name = 0)]
    pub user: UserPublicKey,
    /// The kind of request that changed it.
    #[musli(name = 1)]
    pub change: MultisigConfigChange,
    /// The config nonce after the change. Every change advances it.
    #[musli(name = 2)]
    pub config_nonce: u64,
    /// The config after the change.
    #[musli(name = 3)]
    pub config: MultisigConfig,
    /// CE apply timestamp in nanoseconds.
    #[musli(name = 4)]
    pub timestamp_ns: u64,
}

/// Account activity event emitted on the authenticated account-events stream.
/// Each variant wraps a tagged struct; `OverlayDecode` derives transparent
/// dispatch by inner tag.
#[messages_common::wire_codec]
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub enum UserActivityEvent {
    #[musli(name = 0)]
    DepositLanded(DepositLanded),
    #[musli(name = 1)]
    WithdrawalCompleted(WithdrawalCompleted),
    #[musli(name = 2)]
    PositionCleared(PositionCleared),
    #[musli(name = 3)]
    SubAccountAssetTransferred(SubAccountAssetTransferred),
    #[musli(name = 4)]
    TransferRemainderEnded(TransferRemainderEnded),
    #[musli(name = 5)]
    MarginCallUpdated(MarginCallUpdated),
    #[musli(name = 6)]
    SettlementCompleted(SettlementCompleted),
    #[musli(name = 7)]
    InterestEpochOccurred(InterestEpochOccurred),
    #[musli(name = 8)]
    WithdrawalSignatureAvailable(WithdrawalSignatureAvailable),
    #[musli(name = 9)]
    SyncBookCreated(SyncBookCreated),
    #[musli(name = 10)]
    TokenLiabilityRepaid(TokenLiabilityRepaid),
    #[musli(name = 11)]
    WithdrawalExpired(WithdrawalExpired),
    // Binary journals index variants by position: append new ones here.
    #[musli(name = 12)]
    WithdrawalRequested(WithdrawalRequested),
    #[musli(name = 13)]
    WithdrawalApproved(WithdrawalApproved),
    #[musli(name = 14)]
    TransferIntentQueued(TransferIntentQueued),
    #[musli(name = 15)]
    SubAccountCreated(SubAccountCreated),
    #[musli(name = 16)]
    MultisigConfigChanged(MultisigConfigChanged),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multisig::{MultisigThresholds, SignerEntry, SignerKey};

    #[test]
    fn legacy_interest_receipts_do_not_gain_zero_gross_amounts() {
        let old = serde_json::json!({
            "funding_amount": "-12.5",
            "borrow_interest_amount": "0",
            "quote_borrow_interest_amount": "-0.75",
            "funding_rate": "0.0001",
            "borrow_rate": "0.00002",
            "quote_borrow_rate": "0.00003",
        });
        let mut receipt: InterestPaymentOccurred = serde_json::from_value(old.clone()).unwrap();
        assert!(receipt.gross.is_none());
        assert_eq!(serde_json::to_value(&receipt).unwrap(), old);

        receipt.gross = Some(GrossInterestPayment {
            borrow_interest_paid: Decimal::new(1, 18),
            borrow_interest_received: Decimal::new(1, 18),
            quote_borrow_interest_paid: Decimal::ONE,
            quote_borrow_interest_received: Decimal::new(25, 2),
            ..Default::default()
        });
        let json = serde_json::to_value(&receipt).unwrap();
        assert_eq!(json["funding_amount"], "-12.5");
        assert_eq!(json["gross"].as_object().unwrap().len(), 4);
        assert!(json["gross"].get("protocol_funding_credit").is_none());
        assert_eq!(
            json["gross"]["borrow_interest_paid"],
            "0.000000000000000001"
        );
        assert_eq!(
            json["gross"]["borrow_interest_received"],
            "0.000000000000000001"
        );
        assert_eq!(json["borrow_interest_amount"], "0");
        assert_eq!(
            serde_json::from_value::<InterestPaymentOccurred>(json).unwrap(),
            receipt
        );
    }

    /// Each account history event a client can rebuild a timeline from keeps its variant
    /// name and every field through JSON.
    #[test]
    fn history_events_round_trip_through_json() {
        let user = UserPublicKey::new([7; 32]);
        let asset = AssetAddress::default();
        let events = [
            UserActivityEvent::WithdrawalRequested(WithdrawalRequested {
                user,
                asset,
                amount: U256::from(5),
                chain_id: asset.chain(),
                withdrawal_nonce: 3,
                timestamp_ns: 10,
            }),
            UserActivityEvent::WithdrawalApproved(WithdrawalApproved {
                user,
                asset,
                amount: U256::from(5),
                chain_id: asset.chain(),
                withdrawal_nonce: 3,
                timestamp_ns: 11,
            }),
            UserActivityEvent::TransferIntentQueued(TransferIntentQueued {
                user,
                source_sub_account_index: AccountIndex::new(1),
                target_sub_account_index: AccountIndex::MAIN,
                asset: AssetIdentifier::Address(asset),
                amount: U256::from(8),
                nonce: 4,
                progress: RedemptionProgress {
                    filled_principal: CanonicalAmount::ZERO,
                    remaining_principal: CanonicalAmount::new(U256::from(8)),
                },
                matures_at_ns: 50,
                timestamp_ns: 12,
            }),
            UserActivityEvent::SubAccountCreated(SubAccountCreated {
                user,
                sub_account_index: TradingAccountIndex::new(2).unwrap(),
                kind: TradingAccountKind::Isolated { asset: 9 },
                nonce: 6,
                timestamp_ns: 13,
            }),
            UserActivityEvent::MultisigConfigChanged(MultisigConfigChanged {
                user,
                change: MultisigConfigChange::SignerAdded,
                config_nonce: 2,
                config: MultisigConfig {
                    master_weight: 1,
                    signers: vec![SignerEntry {
                        key: SignerKey::WebAuthn([2; 33]),
                        weight: 1,
                        created_at_ns: 14,
                        expires_at_ns: None,
                        max_signing_window_ns: Some(100),
                        max_multisig_permission_level: None,
                    }],
                    thresholds: MultisigThresholds::default(),
                },
                timestamp_ns: 14,
            }),
        ];
        let names = [
            "WithdrawalRequested",
            "WithdrawalApproved",
            "TransferIntentQueued",
            "SubAccountCreated",
            "MultisigConfigChanged",
        ];
        for (event, name) in events.into_iter().zip(names) {
            let json = serde_json::to_value(&event).unwrap();
            assert!(json.get(name).is_some(), "{json}");
            let back: UserActivityEvent = serde_json::from_value(json.clone()).unwrap();
            assert_eq!(serde_json::to_value(&back).unwrap(), json);
        }
    }
}
