use crate::amend_order::AmendOrderResponse;
use crate::cancel_order::CancelOrderResponse;
use crate::create_order::CreateOrderResponse;
use crate::replace_order::ReplaceOrderResponse;
use orderbook_messages::actions::{
    AmendOrderRequest, CancelOrderRequest, CreateOrderRequest, ReplaceOrderRequest,
};
use orderbook_messages::AssetIdentifier;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub enum ObRequest {
    CreateOrderRequest(CreateOrderRequest),
    CancelOrderRequest(CancelOrderRequest),
    ReplaceOrderRequest(ReplaceOrderRequest),
    AmendOrderRequest(AmendOrderRequest),
}

#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub enum ObResponse {
    CreateOrderResponse {
        response: CreateOrderResponse,
        asset_id: AssetIdentifier,
        initial_receive_timestamp_ns: Option<u64>,
    },
    CancelOrderResponse {
        response: CancelOrderResponse,
        asset_id: AssetIdentifier,
        initial_receive_timestamp_ns: Option<u64>,
    },
    ReplaceOrderResponse {
        response: ReplaceOrderResponse,
        asset_id: AssetIdentifier,
        initial_receive_timestamp_ns: Option<u64>,
    },
    AmendOrderResponse {
        response: AmendOrderResponse,
        asset_id: AssetIdentifier,
        initial_receive_timestamp_ns: Option<u64>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::assert_schema_matches_wire;
    use serde::de::DeserializeOwned;
    use serde_json::{json, Value};

    fn assert_code_and_retryable_round_trip<T: Serialize + DeserializeOwned>(mut reply: Value) {
        let parsed: T = serde_json::from_value(reply.clone()).unwrap();
        assert_eq!(serde_json::to_value(&parsed).unwrap(), reply);

        reply["status"] = json!("Rejected");
        reply["reason"] = json!("InternalError");
        reply["code"] = json!("INTERNAL_ERROR");
        reply["retryable"] = json!(true);
        let parsed: T = serde_json::from_value(reply.clone()).unwrap();
        assert_eq!(serde_json::to_value(&parsed).unwrap(), reply);
    }

    #[test]
    fn test_order_responses_carry_code_and_retryable_only_when_set() {
        assert_code_and_retryable_round_trip::<CreateOrderResponse>(json!({
            "order_id": "a",
            "status": "Received",
            "reason": null,
            "processed_at_ns": 1,
        }));
        assert_code_and_retryable_round_trip::<ReplaceOrderResponse>(json!({
            "order_id": "a",
            "status": "Received",
            "reason": null,
        }));
        assert_code_and_retryable_round_trip::<CancelOrderResponse>(json!({
            "order_id": "a",
            "status": "Received",
            "reason": null,
        }));
        assert_code_and_retryable_round_trip::<AmendOrderResponse>(json!({
            "order_id": "a",
            "status": "Received",
            "reason": null,
        }));
    }

    #[test]
    fn test_order_response_schemas_require_written_keys_and_never_null_left_out_ones() {
        let unset = json!({"order_id": "a", "status": "Received", "reason": null});
        let mut unset_create = unset.clone();
        unset_create["processed_at_ns"] = json!(1);
        assert_schema_matches_wire::<CreateOrderResponse>(unset_create);
        assert_schema_matches_wire::<ReplaceOrderResponse>(unset.clone());
        assert_schema_matches_wire::<CancelOrderResponse>(unset.clone());
        assert_schema_matches_wire::<AmendOrderResponse>(unset);
    }
}
