//! Deposit sweeper API types.

use alloy_primitives::Address;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// A deposit address the deposit sweeper watches for a user.
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DepositAddress {
    #[musli(name = 0)]
    pub chain_id: u64,
    /// Which of the user's deposit addresses this is, counted from 0.
    #[musli(name = 1)]
    pub index: u32,
    #[musli(name = 2)]
    #[schema(value_type = String)]
    pub address: Address,
    /// The factory whose `addressOf(user, index)` it is, null if the sweeper does not sweep it.
    #[musli(name = 3, default, skip_encoding_if = Option::is_none)]
    #[schema(value_type = Option<String>)]
    pub factory: Option<Address>,
    /// No longer handed out, though deposits sent to it are still swept and credited.
    #[musli(name = 4)]
    pub retired: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloy_primitives::address;
    use serde_json::{json, Value};

    const FACTORY: Address = address!("0xab12cd34ef56ab12cd34ef56ab12cd34ef56ab12");

    fn build_deposit_address_json() -> Value {
        json!({
            "chain_id": 31_337,
            "index": 3,
            "address": "0x4444444444444444444444444444444444444444",
            "factory": "0xab12cd34ef56ab12cd34ef56ab12cd34ef56ab12",
            "retired": false,
        })
    }

    #[test]
    fn test_deposit_address_json_round_trip() {
        let deposit_address: DepositAddress =
            serde_json::from_value(build_deposit_address_json()).expect("sweeper JSON decodes");

        assert_eq!(deposit_address.factory, Some(FACTORY));
        assert_eq!(
            serde_json::to_value(&deposit_address).expect("encodes"),
            build_deposit_address_json()
        );
    }
}
