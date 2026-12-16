mod amend_order;
mod cancel_order;
mod create_order;
mod order;
mod replace_order;

pub use amend_order::*;
pub use cancel_order::*;
pub use create_order::*;
pub use order::*;
pub use replace_order::*;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use utoipa::PartialSchema;

    fn documented_fields<T: PartialSchema>() -> Value {
        let schema = serde_json::to_value(T::schema()).expect("schema json");
        let mut properties: Vec<&String> = schema["properties"]
            .as_object()
            .expect("properties")
            .keys()
            .collect();
        properties.sort_unstable();
        let mut required: Vec<&str> = schema["required"]
            .as_array()
            .expect("required")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        required.sort_unstable();
        json!({ "properties": properties, "required": required })
    }

    #[test]
    fn request_bodies_document_server_set_fields_as_optional() {
        assert_eq!(
            documented_fields::<AmendOrderRequest>(),
            json!({
                "properties": ["oms_operator_pubkey", "receive_timestamp_ns", "request", "target", "user_id"],
                "required": ["request", "user_id"],
            })
        );
        assert_eq!(
            documented_fields::<CreateOrderRequest>(),
            json!({
                "properties": ["additional_signers", "order", "post_sign_timestamp", "receive_timestamp_ns", "signature"],
                "required": ["order", "post_sign_timestamp", "signature"],
            })
        );
        assert_eq!(
            documented_fields::<ReplaceOrderRequest>(),
            json!({
                "properties": ["additional_signers", "post_sign_timestamp", "receive_timestamp_ns", "request", "signature", "signer"],
                "required": ["post_sign_timestamp", "request", "signature", "signer"],
            })
        );
    }
}
