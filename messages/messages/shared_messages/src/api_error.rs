use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;

/// Inner error body, also sent as the `error` of a WS v1 envelope.
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ApiErrorBody {
    /// Machine-readable error code (`SCREAMING_SNAKE`).
    pub code: String,
    /// Human-readable error description.
    pub message: String,
    /// Optional structured details (e.g. order_id, field names, CE error text, and the
    /// margin check's `rejection` breakdown for InsufficientMargin/InsufficientInventory).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
    /// Whether the client should retry the request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retryable: Option<bool>,
    /// Trace id of the request, for correlating with service logs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,
    /// Span id of the request, for correlating with service logs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub span_id: Option<String>,
}

// The codes and detail keys below are read by a client or the API gateway, so their
// spelling is defined once. The services own the full list of codes.

/// `error.code` of a 401 for a session token that is missing or not accepted.
pub const UNAUTHORIZED: &str = "UNAUTHORIZED";

/// `error.code` of the API gateway's 401 once it has found that another OMS manages the user.
pub const GATEWAY_ROUTE_CHANGED: &str = "GATEWAY_ROUTE_CHANGED";

/// `error.code` of an OMS's 421 for a user that another OMS manages.
pub const MANAGED_BY_ANOTHER_OMS: &str = "MANAGED_BY_ANOTHER_OMS";

/// `error.details` key of [`GATEWAY_ROUTE_CHANGED`]: `false`, the refused request was not run.
pub const DETAIL_REQUEST_EXECUTED: &str = "request_executed";

/// `error.details` key of [`MANAGED_BY_ANOTHER_OMS`]: the operator public key of that OMS.
pub const DETAIL_OWNER_OPERATOR_PUBKEY: &str = "owner_operator_pubkey";

#[cfg(test)]
mod tests {
    use super::*;

    /// These strings are on the wire: deployed clients and gateways match on them.
    #[test]
    fn wire_spelling() {
        assert_eq!(UNAUTHORIZED, "UNAUTHORIZED");
        assert_eq!(GATEWAY_ROUTE_CHANGED, "GATEWAY_ROUTE_CHANGED");
        assert_eq!(MANAGED_BY_ANOTHER_OMS, "MANAGED_BY_ANOTHER_OMS");
        assert_eq!(DETAIL_REQUEST_EXECUTED, "request_executed");
        assert_eq!(DETAIL_OWNER_OPERATOR_PUBKEY, "owner_operator_pubkey");
    }

    #[test]
    fn writes_unset_options_as_absent_keys() {
        let error = ApiErrorBody {
            code: "INTERNAL_ERROR".to_string(),
            message: "m".to_string(),
            details: None,
            retryable: None,
            trace_id: None,
            span_id: None,
        };
        assert_eq!(
            serde_json::to_string(&error).unwrap(),
            r#"{"code":"INTERNAL_ERROR","message":"m"}"#
        );
    }
}
