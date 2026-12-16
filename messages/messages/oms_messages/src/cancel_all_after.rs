//! The cancel-all countdown: a sub-account's orders are cancelled unless the
//! countdown is armed again before it runs out.

use orderbook_messages::account_index::AccountIndex;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Arm, re-arm or disarm the cancel-all countdown of one sub-account.
///
/// Sending it again before the countdown runs out starts it over; when it
/// runs out, the OMS cancels every open order of the sub-account. A
/// `timeout_ms` of 0 disarms it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct CancelAllAfterRequest {
    /// The sub-account whose orders are cancelled; 0, the Funding account, is refused.
    #[schema(value_type = u64, example = 1)]
    pub sub_account: AccountIndex,
    /// The countdown, from 5,000 to 600,000 milliseconds; 0 disarms it.
    #[schema(example = 30000)]
    pub timeout_ms: u64,
}

/// The reply to a [`CancelAllAfterRequest`].
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct CancelAllAfterResponse {
    /// When the countdown runs out, in milliseconds since the Unix epoch;
    /// `null` once disarmed.
    pub deadline_ms: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::assert_schema_matches_wire;

    #[test]
    fn countdown_reply_schema_requires_exactly_the_written_keys() {
        assert_schema_matches_wire::<CancelAllAfterResponse>(
            serde_json::json!({"deadline_ms": null}),
        );
    }
}
