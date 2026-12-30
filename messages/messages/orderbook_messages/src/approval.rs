use crate::account_index::TradingAccountIndex;
use crate::user::UserPublicKey;
use crate::user_requests::SettlementMode;
use ruint::aliases::U256;
use serde::{Deserialize, Serialize};
use shared_messages::conversion::ConversionInfo;
use shared_messages::{Address32, ChainAmount, ChainId, Nonce};
use utoipa::ToSchema;

/// A withdrawal approval and the chain amount it pays out.
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct WithdrawalApproval {
    /// Approval signature and nonce.
    #[musli(name = 0)]
    pub inner: InnerOneTimeSignature,

    /// Signature expiry, in unix seconds (**not** the expiry of the locked inventory).
    #[musli(name = 1)]
    pub expiry: u64,

    /// The chain this signature is for.
    #[musli(name = 2)]
    pub chain_id: ChainId,

    /// The epoch hash this signature is tied to, as 32 raw bytes.
    #[musli(name = 3)]
    pub epoch_hash: [u8; 32],

    /// The chain amount the deposit contract pays out.
    #[musli(name = 4)]
    pub amount: ChainAmount,

    /// What the debited canonical amount became under the rate this approval was signed at.
    #[musli(name = 5)]
    pub conversion: ConversionInfo,
}

/// A settlement approval and the chain amounts it moves.
#[messages_common::user_facing_u256_fields]
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SettlementApproval {
    /// Approval signature and nonce.
    #[musli(name = 0)]
    pub inner: InnerOneTimeSignature,

    /// Signature expiry, in unix seconds (**not** the expiry of the locked inventory).
    #[musli(name = 1)]
    pub expiry: u64,

    /// The chain this signature is for.
    #[musli(name = 2)]
    pub chain_id: ChainId,

    /// The chain amount the deposit contract takes in.
    #[musli(name = 3)]
    pub amount_in: ChainAmount,

    /// The chain amount the deposit contract sends out.
    #[musli(name = 4)]
    pub amount_out: ChainAmount,

    /// What the token-out leg's canonical amount became under the rate this approval was
    /// signed at. The token-in leg rounds the other way and is not reported.
    #[musli(name = 5)]
    pub conversion: ConversionInfo,

    /// The rebalancing fee the settlement holds off the lock owner's balance until its
    /// payout, as a base-10 integer string in canonical units of the outgoing asset at
    /// `INVENTORY_DECIMALS`; the payout collects at most this and returns the rest. `null` when
    /// it reserved nothing.
    #[musli(name = 6, default, skip_encoding_if = Option::is_none)]
    #[schema(value_type = Option<String>, example = "2500000000000000")]
    pub reserved_fee: Option<U256>,

    /// User whose tokens the settlement moves.
    #[musli(name = 7)]
    pub tplus_user: UserPublicKey,

    /// Sub-account the approval binds.
    #[musli(name = 8)]
    pub sub_account_index: TradingAccountIndex,

    /// Settler bound by the approval: the request's settler, or `tplus_user` when it named none.
    #[musli(name = 9)]
    pub settler: UserPublicKey,

    /// Settlement mode the approval binds.
    #[musli(name = 10)]
    pub mode: SettlementMode,

    /// 32-byte token address entering the deposit contract, hex encoded.
    #[musli(name = 11, bytes)]
    #[serde(with = "crate::user_requests::hex_serde")]
    #[schema(value_type = String)]
    pub asset_in: Address32,

    /// 32-byte token address leaving the deposit contract, hex encoded.
    #[musli(name = 12, bytes)]
    #[serde(with = "crate::user_requests::hex_serde")]
    #[schema(value_type = String)]
    pub asset_out: Address32,

    /// 32-byte address of the deposit contract on `chain_id` that checks this approval, hex encoded.
    #[musli(name = 13, bytes)]
    #[serde(with = "crate::user_requests::hex_serde")]
    #[schema(value_type = String)]
    pub vault: Address32,
}

#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct InnerOneTimeSignature {
    /// The approval signature to use on-chain, hex encoded.
    #[musli(name = 0)]
    #[serde(with = "hex::serde")]
    #[schema(value_type = String)]
    pub signature: Vec<u8>,

    /// The corresponding nonce (such as settlement nonce).
    #[musli(name = 1)]
    #[schema(value_type = u64)]
    pub nonce: Nonce,
}

impl WithdrawalApproval {
    pub fn new(
        signature: Vec<u8>,
        nonce: Nonce,
        expiry: u64,
        chain_id: ChainId,
        epoch_hash: [u8; 32],
        amount: ChainAmount,
        conversion: ConversionInfo,
    ) -> Self {
        Self {
            inner: InnerOneTimeSignature { signature, nonce },
            expiry,
            chain_id,
            epoch_hash,
            amount,
            conversion,
        }
    }
}
