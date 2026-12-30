use crate::account_index::TradingAccountIndex;
use crate::approval::SettlementApproval;
use crate::asset_index::AssetIdentifier;
use crate::trade_id::TradeId;
use crate::user::UserPublicKey;
use crate::user_order_id::UserOrderId;
use crate::user_requests::SettlementMode;
use alloy_primitives::U256;
use serde::{Deserialize, Serialize};
use shared_messages::{Address32, ChainId};
use utoipa::ToSchema;

/// The CE approved the settlement derived from a sync taker fill. Delivered to
/// the settler (the maker), who executes it on chain through its registered
/// executor. Amounts are in the tokens' native on-chain decimals, exactly as
/// covered by `approval`.
#[messages_common::user_facing_u256_fields]
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct SyncSettlementApproved {
    /// Market whose fill is being settled.
    #[musli(name = 0)]
    #[schema(value_type = String, example = "200")]
    pub asset: AssetIdentifier,
    /// The settler's orders the fill crossed, one per price level of its sync book, each
    /// with the trade id of the fill against it. The taker is identified only by
    /// `tplus_user`.
    #[musli(name = 1)]
    pub maker_quotes: Vec<SyncFillQuote>,
    /// User whose vault inventory settles (the taker).
    #[musli(name = 2)]
    #[schema(value_type = String)]
    pub tplus_user: UserPublicKey,
    /// Sub-account the approval binds.
    #[musli(name = 3)]
    pub sub_account_index: TradingAccountIndex,
    /// Settler bound by the approval (the maker).
    #[musli(name = 4)]
    #[schema(value_type = String)]
    pub settler: UserPublicKey,
    /// Settlement mode of the swap; a sync fill always settles spot.
    #[musli(name = 5)]
    pub mode: SettlementMode,
    /// Token entering the vault, hex encoded.
    #[musli(name = 6, bytes)]
    #[serde(with = "crate::user_requests::hex_serde")]
    #[schema(value_type = String)]
    pub asset_in: Address32,
    /// Minimum amount of `asset_in` the executor must deliver, in token decimals.
    #[musli(name = 7)]
    #[schema(value_type = String, example = "1000000")]
    pub amount_in: U256,
    /// Token leaving the vault, hex encoded.
    #[musli(name = 8, bytes)]
    #[serde(with = "crate::user_requests::hex_serde")]
    #[schema(value_type = String)]
    pub asset_out: Address32,
    /// Amount of `asset_out` the vault releases, in token decimals.
    #[musli(name = 9)]
    #[schema(value_type = String, example = "1000000")]
    pub amount_out: U256,
    /// 9-byte chain id as hex (`routing_id || vm_id`).
    #[musli(name = 10)]
    pub chain_id: ChainId,
    /// CE approval signature, settlement nonce and expiry (`valid_until`, unix seconds).
    #[musli(name = 11)]
    pub approval: SettlementApproval,
    /// Fill timestamp (ns).
    #[musli(name = 12)]
    pub timestamp_ns: u64,
}

/// A sync fill the recipient is a party to will not settle, as that party sees it:
/// only its own orders, and `details` only when it is at fault.
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct SyncFillFailure {
    /// Market whose fill will not settle.
    #[musli(name = 0)]
    #[schema(value_type = String, example = "200")]
    pub asset: AssetIdentifier,
    /// The caller's taker order, when the caller took the fill.
    #[musli(name = 1, default, skip_encoding_if = Option::is_none)]
    #[schema(value_type = Option<String>)]
    pub taker_order_id: Option<UserOrderId>,
    /// The caller's own quotes the fill crossed, when the caller made it.
    #[musli(name = 2)]
    pub maker_quotes: Vec<SyncFillQuote>,
    /// Snake-case reason code, as for settlement errors elsewhere;
    /// `counterparty_at_fault` when the other party is at fault.
    #[musli(name = 3)]
    #[schema(example = "sync_settlement_expired")]
    pub reason: String,
    /// Why, only when the caller is at fault.
    #[musli(name = 4, default, skip_encoding_if = Option::is_none)]
    pub details: Option<String>,
    /// Fill timestamp (ns).
    #[musli(name = 5)]
    pub timestamp_ns: u64,
}

/// One of the caller's quotes a sync fill crossed, paired with the trade id of the
/// fill against it. `None` when the match carried none.
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct SyncFillQuote {
    /// The quote's order id.
    #[musli(name = 0)]
    #[schema(value_type = String)]
    pub order_id: UserOrderId,
    /// Trade id of the fill against that quote, when the match carried one.
    #[musli(name = 1, default, skip_encoding_if = Option::is_none)]
    #[schema(value_type = Option<u64>)]
    pub trade_id: Option<TradeId>,
}
