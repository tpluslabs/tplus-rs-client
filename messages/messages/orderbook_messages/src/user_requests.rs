use crate::account_index::{AccountIndex, TradingAccountIndex};
use crate::accounting_operation::TokenLiabilityRepayment;
use crate::approval::WithdrawalApproval;
use crate::multisig::{
    AdditionalSigner, MultisigConfig, MultisigPermission, MultisigPermissionLevel, SignerKey,
};
use crate::user::UserPublicKey;
use crate::{AssetAddress, AssetIdentifier, AssetIndex, TradingAccountKind};
use alloy_primitives::U256;
use derive_more::Display;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use shared_messages::CanonicalAmount;
use shared_messages::{ChainId, Nonce, TplusProtocolVersion};
use utoipa::ToSchema;

/// Signed settlement request sent to OMS settlement-init.
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq, Eq, ToSchema)]
pub struct TxSettlementRequest {
    /// Settlement action being signed and submitted.
    pub inner: InnerSettlementRequest,
    /// Ed25519 signature over the compact JSON serialization of `inner`.
    pub signature: Vec<u8>,
    /// Deprecated compatibility field. When present, it must match
    /// `inner.nonce`; the signed nonce in `inner` is authoritative.
    #[serde(default)]
    #[schema(value_type = Option<u64>)]
    pub nonce: Option<Nonce>,

    /// Optional multisig co-signatures.
    #[serde(default)]
    pub additional_signers: Vec<AdditionalSigner>,
}

impl TxSettlementRequest {
    pub fn signed_nonce(&self) -> Nonce {
        self.inner.nonce
    }

    pub fn legacy_nonce_matches(&self) -> bool {
        self.nonce.is_none_or(|nonce| nonce == self.inner.nonce)
    }
}

/// Settlement domain: spot vault balance settlement or margin sub-account settlement.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum SettlementMode {
    Margin,
    Spot,
}

pub mod hex_serde {
    use serde::de::Error as DeError;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S>(bytes: &[u8; 32], serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&alloy_primitives::hex::encode(bytes))
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<[u8; 32], D::Error>
    where
        D: Deserializer<'de>,
    {
        let string_value = String::deserialize(deserializer)?;
        let bytes = alloy_primitives::hex::decode(&string_value).map_err(D::Error::custom)?;
        bytes
            .try_into()
            .map_err(|_| D::Error::custom("expected 32 bytes"))
    }
}

#[messages_common::user_facing_u256_fields]
/// Settlement request body before the top-level signature is attached.
#[derive(Deserialize, Serialize, Debug, Display, Clone, PartialEq, Eq, ToSchema)]
#[display(
    "SettlementRequest(user={}, chain={}, asset_in={:?}, amount_in={}, asset_out={:?}, amount_out={})",
    tplus_user,
    chain_id,
    asset_in,
    amount_in,
    asset_out,
    amount_out
)]
pub struct InnerSettlementRequest {
    /// User whose inventory is being settled.
    pub tplus_user: UserPublicKey,
    /// Sub-account whose inventory is locked for settlement.
    pub sub_account_index: TradingAccountIndex,
    /// Optional settlement executor identity. Defaults to `tplus_user`.
    #[serde(default)]
    #[schema(required)]
    pub settler: Option<UserPublicKey>,
    /// Settlement balance domain.
    pub mode: SettlementMode,
    /// 32-byte token address entering the vault, hex encoded.
    #[serde(with = "hex::serde")]
    #[schema(value_type = String, example = "62622e77d1349face943c6e7d5c01c61465fe1dc000000000000000000000000")]
    pub asset_in: [u8; 32],
    /// Minimum amount entering the vault, as a base-10 integer string in canonical (1e18) units of
    /// `asset_in`. The CE converts it to the token's chain decimals, rounding up.
    #[schema(value_type = String, example = "1000000000000000000")]
    pub amount_in: U256,
    /// 32-byte token address leaving the vault, hex encoded.
    #[serde(with = "hex::serde")]
    #[schema(value_type = String, example = "62622e77d1349face943c6e7d5c01c61465fe1dc000000000000000000000000")]
    pub asset_out: [u8; 32],
    /// Amount leaving the vault, as a base-10 integer string in canonical (1e18) units of
    /// `asset_out`. The CE converts it to the token's chain decimals, rounding down.
    #[schema(value_type = String, example = "1000000000000000000")]
    pub amount_out: U256,
    /// 9-byte chain id as hex (`routing_id || vm_id`).
    pub chain_id: ChainId,
    /// Per-user/sub-account settlement nonce committed into the signed request.
    #[schema(value_type = u64)]
    pub nonce: Nonce,
    /// Optional expiry in unix nanoseconds: the CE refuses the request once its clock is past this
    /// time. It bounds only when the CE accepts the request, not how long the approval it signs
    /// stays valid (the approval's own `expiry`, in unix seconds). `null` sets no expiry.
    #[serde(default)]
    #[schema(required)]
    pub expires_at: Option<u64>,
    /// The most the settlement may reserve for the rebalancing fee of its outgoing leg, as a
    /// base-10 integer string in canonical (1e18) units of `asset_out`: a request whose fee is
    /// priced above it is refused before anything is locked. Omitted or `null`, the
    /// protocol-calculated reservation is accepted; `"0"` admits only a fee-free approval.
    /// Signed with the request from protocol version 3 on.
    #[schema(value_type = Option<String>, example = "2500000000000000", required)]
    pub max_fee: Option<U256>,
    /// Version of the signed payload. Absent on requests from clients that predate it, which
    /// signed the [`TplusProtocolVersion::InitialVersion`] layout (`"mm_pubkey":null` included);
    /// version 2 dropped that field, version 3 signs `max_fee`.
    #[serde(default = "legacy_settlement_request_version")]
    #[schema(value_type = u8, example = 3, required)]
    pub protocol_version: TplusProtocolVersion,
}

/// The payload layout new settlement requests sign.
pub const SETTLEMENT_REQUEST_VERSION: TplusProtocolVersion = TplusProtocolVersion::Version3;

fn legacy_settlement_request_version() -> TplusProtocolVersion {
    TplusProtocolVersion::InitialVersion
}

/// Serialize-only mirror of [`InnerSettlementRequest`], field order matching.
///
/// `InitialVersion` payloads end with the removed `"mm_pubkey":null` and carry no
/// `protocol_version`; `Version2` payloads drop the former and commit the latter; `Version3`
/// payloads sign `max_fee` too, `null` when the request sets none.
#[messages_common::user_facing_u256_fields]
#[derive(Serialize)]
struct InnerSettlementRequestSigningView<'a> {
    tplus_user: &'a UserPublicKey,
    sub_account_index: &'a TradingAccountIndex,
    settler: &'a Option<UserPublicKey>,
    mode: &'a SettlementMode,
    #[serde(with = "hex::serde")]
    asset_in: [u8; 32],
    amount_in: U256,
    #[serde(with = "hex::serde")]
    asset_out: [u8; 32],
    amount_out: U256,
    chain_id: ChainId,
    nonce: Nonce,
    expires_at: Option<u64>,
    /// The fee bound, signed from `Version3` on; absent from the layouts before it.
    #[serde(skip_serializing_if = "Option::is_none")]
    max_fee: Option<FeeBound<'a>>,
    /// `Some(())` serializes as `null`: the legacy field, always null for ordinary requests.
    #[serde(skip_serializing_if = "Option::is_none")]
    mm_pubkey: Option<()>,
    #[serde(skip_serializing_if = "Option::is_none")]
    protocol_version: Option<&'a TplusProtocolVersion>,
}

/// A request's `max_fee` as the signed payload renders it: `null`, or the decimal string.
struct FeeBound<'a>(&'a Option<U256>);

impl Serialize for FeeBound<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        crate::user_facing_u256::option::serialize(self.0, serializer)
    }
}

impl<'a> InnerSettlementRequestSigningView<'a> {
    fn versioned(inner: &'a InnerSettlementRequest) -> anyhow::Result<Self> {
        let (mm_pubkey, protocol_version, max_fee) = match inner.protocol_version {
            TplusProtocolVersion::InitialVersion => (Some(()), None, None),
            TplusProtocolVersion::Version2 => (None, Some(&inner.protocol_version), None),
            TplusProtocolVersion::Version3 => (
                None,
                Some(&inner.protocol_version),
                Some(FeeBound(&inner.max_fee)),
            ),
            TplusProtocolVersion::Unknown => {
                anyhow::bail!("unknown settlement request protocol version")
            }
        };
        // A bound the layout leaves out of the signature is not authenticated.
        if max_fee.is_none() && inner.max_fee.is_some() {
            anyhow::bail!(
                "a settlement request's maximum fee is signed from protocol version 3 on"
            );
        }
        let mut view = Self::from(inner);
        view.max_fee = max_fee;
        view.mm_pubkey = mm_pubkey;
        view.protocol_version = protocol_version;
        Ok(view)
    }
}

impl<'a> From<&'a InnerSettlementRequest> for InnerSettlementRequestSigningView<'a> {
    fn from(inner: &'a InnerSettlementRequest) -> Self {
        Self {
            tplus_user: &inner.tplus_user,
            sub_account_index: &inner.sub_account_index,
            settler: &inner.settler,
            mode: &inner.mode,
            asset_in: inner.asset_in,
            amount_in: inner.amount_in,
            asset_out: inner.asset_out,
            amount_out: inner.amount_out,
            chain_id: inner.chain_id,
            nonce: inner.nonce,
            expires_at: inner.expires_at,
            max_fee: None,
            mm_pubkey: None,
            protocol_version: None,
        }
    }
}

impl InnerSettlementRequest {
    /// Compact-JSON signing payload for the request's `protocol_version`; see
    /// [`InnerSettlementRequestSigningView`].
    pub fn to_bytes(&self) -> anyhow::Result<Vec<u8>> {
        let payload = serde_json::to_string(&InnerSettlementRequestSigningView::versioned(self)?)?;
        let payload = payload.replace([' ', '\r', '\n'], "");
        Ok(payload.into_bytes())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        tplus_user: UserPublicKey,
        sub_account_index: TradingAccountIndex,
        settler: Option<UserPublicKey>,
        mode: SettlementMode,
        asset_in: [u8; 32],
        amount_in: U256,
        asset_out: [u8; 32],
        amount_out: U256,
        chain_id: ChainId,
        nonce: Nonce,
        expires_at: Option<u64>,
    ) -> Self {
        Self {
            tplus_user,
            sub_account_index,
            settler,
            mode,
            asset_in,
            amount_in,
            asset_out,
            amount_out,
            chain_id,
            nonce,
            expires_at,
            max_fee: None,
            protocol_version: SETTLEMENT_REQUEST_VERSION,
        }
    }

    /// The request bounded to `max_fee` for the rebalancing fee of its outgoing leg.
    pub fn with_max_fee(mut self, max_fee: Option<U256>) -> Self {
        self.max_fee = max_fee;
        self
    }
}

/// The request when initializing a withdrawal.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, ToSchema)]
pub struct WithdrawalRequest {
    /// Withdrawal details being signed and submitted.
    pub inner: InnerWithdrawalRequest,
    /// Ed25519 signature over the compact JSON serialization of `inner`.
    pub signature: Vec<u8>,
    /// Optional multisig co-signatures.
    #[serde(default)]
    pub additional_signers: Vec<AdditionalSigner>,
}

#[messages_common::user_facing_u256_fields]
/// Withdrawal details before the top-level signature is attached.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, ToSchema)]
pub struct InnerWithdrawalRequest {
    pub tplus_user: UserPublicKey,
    /// Asset address as `"<32-byte hex address>@<9-byte hex chain>"`.
    #[schema(value_type = String, example = "3073f7aaa4db83f95e9fff17424f71d4751a3073000000000000000000000000@000000000000000001")]
    pub asset: AssetAddress,
    /// Amount to withdraw, as a base-10 integer string in CE-internal 1e18 units.
    #[schema(value_type = String, example = "1000000000000000000")]
    pub amount: U256,
    /// The withdrawal nonce. Defaults to the managed one (1+ last ingested).
    #[schema(required)]
    #[schema(value_type = Option<u64>)]
    pub nonce: Option<Nonce>,
    /// 32-byte target address, hex encoded.
    #[serde(with = "hex::serde")]
    #[schema(value_type = String, example = "0000000000000000000000000000000000000000000000000000000000000000")]
    pub target: [u8; 32],
    /// The most the withdrawal may reserve for its rebalancing fee, as a base-10 integer string
    /// in canonical (1e18) units of `asset`: a request quoted above it is refused with nothing
    /// locked, and an approval priced above it fails the withdrawal and returns what it holds.
    /// Omitted or `null`, the protocol-calculated reservation is accepted; `"0"` admits only a
    /// fee-free approval. Signed with the request, `null` included.
    #[schema(value_type = Option<String>, example = "2500000000000000", required)]
    pub max_fee: Option<U256>,
}

/// The request to cancel a queued transfer remainder.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
pub struct CancelTransferRequest {
    /// Transfer cancellation details being signed and submitted.
    pub inner: InnerCancelTransferRequest,
    /// Ed25519 signature over the compact JSON serialization of `inner`.
    pub signature: Vec<u8>,
    /// Optional multisig co-signatures.
    #[serde(default)]
    pub additional_signers: Vec<AdditionalSigner>,
}

/// Transfer cancellation details before signing.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
pub struct InnerCancelTransferRequest {
    pub user: UserPublicKey,
    /// Trading account the queued redemption debits.
    pub source: TradingAccountIndex,
    /// Token identifying the queue partition.
    #[schema(value_type = String)]
    pub token: AssetAddress,
    /// Nonce of the transfer whose unfilled remainder is cancelled.
    #[schema(value_type = u64)]
    pub nonce: Nonce,
}

/// The request to lift a user's withdrawal suspension. Any authenticated user
/// may issue it for any `target_user`; the CE honours it once every margin
/// sub-account of the target is solvent again.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
pub struct ResumeWithdrawalsRequest {
    /// Resumption details being signed and submitted.
    pub inner: InnerResumeWithdrawalsRequest,
    /// Ed25519 signature over the compact JSON serialization of `inner`.
    pub signature: Vec<u8>,
    /// Optional multisig co-signatures.
    #[serde(default)]
    pub additional_signers: Vec<AdditionalSigner>,
}

/// Resumption details before signing.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
pub struct InnerResumeWithdrawalsRequest {
    /// The signer, i.e. the authenticated user submitting the request.
    pub user: UserPublicKey,
    /// The user whose withdrawal suspension is to be lifted.
    pub target_user: UserPublicKey,
    /// Replay-protection nonce: must be greater than the last one `user` sent on a resume request.
    /// It counts separately from the withdrawal nonce and the nonces of other actions.
    #[schema(value_type = u64)]
    pub nonce: Nonce,
}

/// Repay the signer's funding token liability from their funding or trading token balance.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
pub struct TokenLiabilityRepaymentRequest {
    pub inner: InnerTokenLiabilityRepaymentRequest,
    /// Ed25519 signature over the compact JSON serialization of inner.
    pub signature: Vec<u8>,
    #[serde(default)]
    pub additional_signers: Vec<AdditionalSigner>,
}

/// Field order is part of the signed JSON preimage.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
pub struct InnerTokenLiabilityRepaymentRequest {
    /// Owner of both the source token balance and the liability.
    pub user: UserPublicKey,
    /// What to repay, and the token balance it is paid from.
    pub repayment: TokenLiabilityRepayment,
    /// Strictly increasing per-user repayment nonce, consumed even on refusal.
    #[schema(value_type = u64)]
    pub nonce: Nonce,
}

impl MultisigPermission for TokenLiabilityRepaymentRequest {
    fn permission_level(&self) -> MultisigPermissionLevel {
        MultisigPermissionLevel::Low
    }
}

/// A redemption into the funding token balance. The destination is always account zero.
#[messages_common::response_schema_fields]
#[derive(Serialize, Deserialize, Debug, Clone, ToSchema)]
#[schema(as = QueuedTransfer)]
pub struct QueuedTransferView {
    /// Owner of the queued outflow.
    pub user: UserPublicKey,
    /// Nonzero source trading account.
    pub source_index: TradingAccountIndex,
    /// Concrete destination token as address@chain.
    #[schema(value_type = String)]
    pub token: AssetAddress,
    /// Nonce of the transfer request that queued this outflow, counted per user and source
    /// account. A cancel names the row by its `token`, source account and this nonce.
    #[schema(value_type = u64)]
    pub nonce: Nonce,
    /// Total requested gross canonical debit, including fees.
    pub requested_principal: CanonicalAmount,
    /// Canonical principal already filled.
    pub filled_principal: CanonicalAmount,
    /// Maturity delay or fillable retry state.
    #[schema(value_type = TransferQueueStatusJson)]
    pub status: TransferQueueStatusView,
}

impl QueuedTransferView {
    /// Returns None for an inconsistent row whose fills exceed its requested principal.
    pub fn remaining_principal(&self) -> Option<CanonicalAmount> {
        self.requested_principal.checked_sub(self.filled_principal)
    }
}

/// JSON uses a type discriminator; binary uses positional enum variants.
/// Neither state expires. Append future binary variants to preserve their indices.
#[derive(Debug, Clone)]
pub enum TransferQueueStatusView {
    Delayed { execution_time_ns: u64 },
    Filling { fillable_since_ns: u64 },
}

#[derive(Serialize, Deserialize)]
enum TransferQueueStatusWire {
    Delayed { execution_time_ns: u64 },
    Filling { fillable_since_ns: u64 },
}

/// Delayed until maturity, then fillable until filled or the remainder ends.
#[messages_common::response_schema_fields]
#[derive(Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
#[schema(as = TransferQueueStatus)]
enum TransferQueueStatusJson {
    Delayed { execution_time_ns: u64 },
    Filling { fillable_since_ns: u64 },
}

impl Serialize for TransferQueueStatusView {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if serializer.is_human_readable() {
            match *self {
                Self::Delayed { execution_time_ns } => {
                    TransferQueueStatusJson::Delayed { execution_time_ns }
                }
                Self::Filling { fillable_since_ns } => {
                    TransferQueueStatusJson::Filling { fillable_since_ns }
                }
            }
            .serialize(serializer)
        } else {
            match self {
                Self::Delayed { execution_time_ns } => TransferQueueStatusWire::Delayed {
                    execution_time_ns: *execution_time_ns,
                },
                Self::Filling { fillable_since_ns } => TransferQueueStatusWire::Filling {
                    fillable_since_ns: *fillable_since_ns,
                },
            }
            .serialize(serializer)
        }
    }
}

impl<'de> Deserialize<'de> for TransferQueueStatusView {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        if deserializer.is_human_readable() {
            Ok(match TransferQueueStatusJson::deserialize(deserializer)? {
                TransferQueueStatusJson::Delayed { execution_time_ns } => {
                    Self::Delayed { execution_time_ns }
                }
                TransferQueueStatusJson::Filling { fillable_since_ns } => {
                    Self::Filling { fillable_since_ns }
                }
            })
        } else {
            Ok(match TransferQueueStatusWire::deserialize(deserializer)? {
                TransferQueueStatusWire::Delayed { execution_time_ns } => {
                    Self::Delayed { execution_time_ns }
                }
                TransferQueueStatusWire::Filling { fillable_since_ns } => {
                    Self::Filling { fillable_since_ns }
                }
            })
        }
    }
}

#[messages_common::user_facing_u256_fields]
#[messages_common::response_schema_fields]
#[derive(Serialize, Deserialize, Debug, Clone, ToSchema)]
#[schema(as = Withdrawal)]
pub struct QueuedWithdrawalView {
    /// The request's `tplus_user`, whose funds the withdrawal locks.
    pub user: UserPublicKey,
    /// Asset address as `"<32-byte hex address>@<9-byte hex chain>"`.
    #[schema(value_type = String)]
    pub asset: AssetAddress,
    /// Withdrawal amount, encoded as a decimal string.
    #[schema(value_type = String)]
    pub amount: U256,
    /// Withdrawal nonce, counted per user and chain; with the chain of `asset` it identifies the
    /// withdrawal. The CE assigns the next one unless the request set it.
    #[schema(value_type = u64)]
    pub nonce: Nonce,
    /// 32-byte target address, hex encoded.
    #[serde(with = "hex::serde")]
    #[schema(value_type = String)]
    pub target: [u8; 32],
    /// Withdrawal status: awaiting_signature or approved.
    #[schema(value_type = WithdrawalQueueStatusJson)]
    pub status: WithdrawalQueueStatusView,
}

/// Chain-withdrawal signature status. JSON uses a type discriminator; binary
/// uses positional enum variants. Append future binary variants to preserve indices.
#[derive(Debug, Clone)]
pub enum WithdrawalQueueStatusView {
    AwaitingSignature,
    Approved { approvals: Vec<WithdrawalApproval> },
}

#[derive(Serialize, Deserialize)]
enum WithdrawalQueueStatusWire {
    AwaitingSignature,
    Approved { approvals: Vec<WithdrawalApproval> },
}

/// Current processing state for a withdrawal.
#[messages_common::response_schema_fields]
#[derive(Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
#[schema(as = WithdrawalStatus)]
enum WithdrawalQueueStatusJson {
    /// The funding tokens are already locked.
    AwaitingSignature,
    /// Approval signatures are available for the onchain withdrawal.
    Approved {
        /// Withdrawal approval signatures over one signed payload (amount, expiry and epoch hash),
        /// each made by one clearing engine with its own key. A clearing engine reports only its
        /// own; the OMS `GET /withdrawal/status` merges those of the clearing engines that answer
        /// within its collection window, so the list can hold fewer than the withdrawal quorum
        /// the deposit contract requires.
        approvals: Vec<WithdrawalApproval>,
    },
}

impl Serialize for WithdrawalQueueStatusView {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if serializer.is_human_readable() {
            match self {
                Self::AwaitingSignature => WithdrawalQueueStatusJson::AwaitingSignature,
                Self::Approved { approvals } => WithdrawalQueueStatusJson::Approved {
                    approvals: approvals.clone(),
                },
            }
            .serialize(serializer)
        } else {
            match self {
                Self::AwaitingSignature => WithdrawalQueueStatusWire::AwaitingSignature,
                Self::Approved { approvals } => WithdrawalQueueStatusWire::Approved {
                    approvals: approvals.clone(),
                },
            }
            .serialize(serializer)
        }
    }
}

impl<'de> Deserialize<'de> for WithdrawalQueueStatusView {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        if deserializer.is_human_readable() {
            Ok(
                match WithdrawalQueueStatusJson::deserialize(deserializer)? {
                    WithdrawalQueueStatusJson::AwaitingSignature => Self::AwaitingSignature,
                    WithdrawalQueueStatusJson::Approved { approvals } => {
                        Self::Approved { approvals }
                    }
                },
            )
        } else {
            Ok(
                match WithdrawalQueueStatusWire::deserialize(deserializer)? {
                    WithdrawalQueueStatusWire::AwaitingSignature => Self::AwaitingSignature,
                    WithdrawalQueueStatusWire::Approved { approvals } => {
                        Self::Approved { approvals }
                    }
                },
            )
        }
    }
}

impl WithdrawalRequest {
    pub fn new(
        user: UserPublicKey,
        asset_id: AssetAddress,
        amount: U256,
        nonce: Option<Nonce>,
        target: [u8; 32],
    ) -> Self {
        Self {
            inner: InnerWithdrawalRequest {
                tplus_user: user,
                asset: asset_id,
                amount,
                nonce,
                target,
                max_fee: None,
            },
            signature: vec![],
            additional_signers: vec![],
        }
    }
}

/// Signed request to clear one margin position: remove what remains of it without a trade.
///
/// Spot of the asset is first netted against the position's base liabilities
/// (for any asset, not only USD). Once the base leg is flat, spot USD repays a
/// quote loss and a quote profit is moved to spot USD.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
pub struct ClearPositionRequest {
    /// Position to clear.
    pub inner: ClearPositionRequestInner,
    /// Ed25519 signature over the compact JSON serialization of `inner`.
    pub signature: Vec<u8>,
    /// Optional multisig co-signatures.
    #[serde(default)]
    pub additional_signers: Vec<AdditionalSigner>,
}

/// Position to clear by squashing spot into margin liabilities and settling the quote.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
pub struct ClearPositionRequestInner {
    pub user: UserPublicKey,
    pub account: TradingAccountIndex,
    /// Indexed asset whose position is cleared.
    #[schema(value_type = u64)]
    pub asset: AssetIndex,
    /// Strictly increasing per-user nonce for the clear-position action domain.
    #[schema(value_type = u64)]
    pub nonce: Nonce,
}

/// Signed request to close ALL positions of a sub-account in one step.
///
/// Fail-safe: the CE closes whatever it can and reports per-asset success /
/// failure.
#[derive(Serialize, Deserialize, Debug, Clone, ToSchema)]
pub struct ClearAllPositionsRequest {
    pub inner: ClearAllPositionsRequestInner,
    /// Ed25519 signature over the compact JSON serialization of `inner`. Empty
    /// for the backstop (system-initiated); the CE only accepts it for that account.
    #[serde(default)]
    pub signature: Vec<u8>,
    /// Optional multisig co-signatures.
    #[serde(default)]
    pub additional_signers: Vec<AdditionalSigner>,
}

/// Sub-account whose positions should all be closed.
#[derive(Serialize, Deserialize, Debug, Clone, ToSchema)]
pub struct ClearAllPositionsRequestInner {
    pub user: UserPublicKey,
    pub account: TradingAccountIndex,
    /// Strictly increasing per-user nonce for the clear-all-positions action domain.
    #[schema(value_type = u64)]
    pub nonce: Nonce,
}

/// Transfer request body before the top-level signature is attached.
#[messages_common::user_facing_u256_fields]
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
pub struct InnerTransferRequest {
    /// User whose balances are moved.
    pub user: UserPublicKey,
    /// Source account index; 0 is the Funding account.
    pub source_index: AccountIndex,
    /// Destination account index; 0 is the Funding account.
    pub target_index: AccountIndex,
    /// Asset index for a canonical balance, or token address for a token balance and for
    /// Funding account transfers.
    pub transfer_asset: AssetIdentifier,
    /// Amount in the debited balance's units: tokens from funding, canonical
    /// principal for a canonical outflow, and the asset's units between trading accounts.
    #[schema(value_type = String)]
    pub transfer_amount: U256,
    /// Kind for a trading destination that does not exist yet.
    #[serde(default)]
    #[schema(required)]
    pub target_account_type: Option<TradingAccountKind>,
    /// Strictly increasing per-user nonce for the transfer action domain.
    #[schema(value_type = u64)]
    pub nonce: Nonce,
}

/// Signed transfer request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct TransferRequest {
    /// Transfer details being signed and submitted.
    pub inner: InnerTransferRequest,
    /// Ed25519 signature over the compact JSON serialization of `inner`.
    pub signature: Vec<u8>,
    /// Optional multisig co-signatures.
    #[serde(default)]
    pub additional_signers: Vec<AdditionalSigner>,
}

/// Signed multisig configuration replacement request.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
pub struct UpdateMultisigConfigRequest {
    /// Multisig config replacement being signed and submitted.
    pub inner: InnerUpdateMultisigConfigRequest,
    /// Ed25519 signature over the compact JSON serialization of `inner`.
    pub signature: Vec<u8>,
    /// Optional multisig co-signatures.
    #[serde(default)]
    pub additional_signers: Vec<AdditionalSigner>,
}

/// Multisig config replacement before the top-level signature is attached.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
pub struct InnerUpdateMultisigConfigRequest {
    pub user: UserPublicKey,
    pub new_config: MultisigConfig,
    /// CE multisig config nonce from `GET /nonce/{user_id}` (`ce_nonce`).
    #[schema(value_type = u64)]
    pub nonce: Nonce,
}

impl MultisigPermission for TxSettlementRequest {
    fn permission_level(&self) -> MultisigPermissionLevel {
        MultisigPermissionLevel::Medium
    }
}

impl MultisigPermission for WithdrawalRequest {
    fn permission_level(&self) -> MultisigPermissionLevel {
        MultisigPermissionLevel::High
    }
}

impl MultisigPermission for CancelTransferRequest {
    fn permission_level(&self) -> MultisigPermissionLevel {
        MultisigPermissionLevel::Low
    }
}

impl MultisigPermission for ResumeWithdrawalsRequest {
    fn permission_level(&self) -> MultisigPermissionLevel {
        MultisigPermissionLevel::Low
    }
}

impl MultisigPermission for ClearPositionRequest {
    fn permission_level(&self) -> MultisigPermissionLevel {
        MultisigPermissionLevel::Low
    }
}

impl MultisigPermission for ClearAllPositionsRequest {
    fn permission_level(&self) -> MultisigPermissionLevel {
        MultisigPermissionLevel::Low
    }
}

impl MultisigPermission for TransferRequest {
    fn permission_level(&self) -> MultisigPermissionLevel {
        MultisigPermissionLevel::Low
    }
}

impl MultisigPermission for UpdateMultisigConfigRequest {
    fn permission_level(&self) -> MultisigPermissionLevel {
        MultisigPermissionLevel::High
    }
}

/// Signed request to add one temporary or persistent signer.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
pub struct AddSingleSignerRequest {
    /// Add-signer payload being signed and submitted.
    pub inner: AddSingleSignerRequestPayload,
    /// Ed25519 signature over the compact JSON serialization of `inner`.
    pub signature: Vec<u8>,
    /// Optional multisig co-signatures.
    #[serde(default)]
    pub additional_signers: Vec<AdditionalSigner>,
}

/// Add-signer payload before signing.
#[derive(Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
pub struct AddSingleSignerRequestPayload {
    pub user: UserPublicKey,
    /// OMS nonce from `GET /nonce/{user_id}`.
    pub oms_nonce: String,
    /// CE multisig config nonce from `GET /nonce/{user_id}` (`ce_nonce`).
    #[schema(value_type = u64)]
    pub ce_nonce: Nonce,
    pub signer: SignerKey,
    pub weight: u32,
    /// How long after the signer was first added it may sign orders, in nanoseconds; stored as its
    /// `max_signing_window_ns`. `0` admits only orders whose book timestamp is at or before the
    /// signer's `created_at_ns`. Only orders are checked against it, and this request sets no
    /// expiry, so the signer can still sign other actions. It cannot be `null`;
    /// `POST /multisig/config` can set a `null` (unlimited) window.
    pub session_duration_ns: u64,
    /// Maximum permission level requested for the new signer. Absent means high (uncapped).
    #[serde(default)]
    #[schema(nullable = false)]
    pub max_multisig_permission_level: Option<MultisigPermissionLevel>,
}

/// Human-readable formats omit an unset `max_multisig_permission_level`, so the compact-JSON signing
/// payload of a request that sets none is unchanged and existing clients keep working. Binary
/// formats are positional and always carry every field; skipping there would desync them.
impl Serialize for AddSingleSignerRequestPayload {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;

        let skip_cap =
            serializer.is_human_readable() && self.max_multisig_permission_level.is_none();
        let mut payload = serializer.serialize_struct(
            "AddSingleSignerRequestPayload",
            if skip_cap { 6 } else { 7 },
        )?;
        payload.serialize_field("user", &self.user)?;
        payload.serialize_field("oms_nonce", &self.oms_nonce)?;
        payload.serialize_field("ce_nonce", &self.ce_nonce)?;
        payload.serialize_field("signer", &self.signer)?;
        payload.serialize_field("weight", &self.weight)?;
        payload.serialize_field("session_duration_ns", &self.session_duration_ns)?;
        if !skip_cap {
            payload.serialize_field(
                "max_multisig_permission_level",
                &self.max_multisig_permission_level,
            )?;
        }
        payload.end()
    }
}

/// Adding a signer requires the permission level requested for it, so a signer can add
/// signers as capable as itself or less, and never more.
impl MultisigPermission for AddSingleSignerRequest {
    fn permission_level(&self) -> MultisigPermissionLevel {
        self.inner
            .max_multisig_permission_level
            .unwrap_or(MultisigPermissionLevel::High)
    }
}
