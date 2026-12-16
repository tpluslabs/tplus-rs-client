use orderbook_messages::approval::SettlementApproval;
use orderbook_messages::events::{SyncFillFailure, SyncSettlementApproved};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// The `POST /settlement/init` reply: the approval the clearing engine signed.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SettlementInitResponse {
    /// Always `true`; a rejection is an `ApiErrorResponse`.
    pub success: bool,
    /// Never set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
    /// Signed settlement approval returned on success, forwarded onchain.
    pub approval: SettlementApproval,
}

/// One frame on the sync fill stream. The two are bare payloads, told apart
/// by `reason`, which only a failure carries; there is no external tag.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(untagged)]
pub enum SyncFillEvent {
    /// Sent to the settler (the maker) alone.
    Approved(SyncSettlementApproved),
    /// Sent to both parties, each getting its own view.
    Failure(SyncFillFailure),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::assert_schema_matches_wire;
    use serde_json::{json, Value};

    fn sample_approval() -> Value {
        json!({
            "inner": {"signature": "0123456789abcdef", "nonce": 7},
            "expiry": 1893456000u64,
            "chain_id": "000000000000000001",
            "amount_in": "6000000",
            "amount_out": "2000000000000000000",
            "conversion": {
                "canonical_per_representation": "1000000000000000000",
                "state_id": "0x0000000000000000000000000000000000000000000000000000000000000000",
                "canonical_amount": "2000000000000000000",
                "representation_amount": "2000000000000000000",
                "chain_amount": "2000000000000000000",
                "representation_remainder": "0"
            },
            "reserved_fee": "50000000000000000",
            "tplus_user": "5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a",
            "sub_account_index": 1,
            "settler": "c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3",
            "mode": "spot",
            "asset_in": "a0b86991c6218b36c1d19d4a2e9eb0ce3606eb48000000000000000000000000",
            "asset_out": "c02aaa39b223fe8d0a0e5c4f27ead9083c756cc2000000000000000000000000",
            "vault": "4f3e2d1c0b9a8f7e6d5c4b3a29180f7e6d5c4b3a000000000000000000000000"
        })
    }

    #[test]
    fn settlement_init_reply_schema_requires_exactly_the_written_keys() {
        assert_schema_matches_wire::<SettlementInitResponse>(
            json!({"success": true, "approval": sample_approval()}),
        );
    }
}
