use orderbook_messages::multisig::AdditionalSigner;
use orderbook_messages::user::UserPublicKey;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Nonce {
    pub value: String,
    pub expiry_ns: u64,
}

/// Bearer token from `POST /auth`.
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Hash, ToSchema)]
pub struct AuthToken {
    #[schema(example = "9f8e7d6c5b4a...")]
    pub token: String,
    #[schema(example = 1710086400000000000u64)]
    pub expiry_ns: u64,
}

/// Request body for `POST /auth`.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct AuthRequest {
    pub user_id: UserPublicKey,
    #[schema(example = "a1b2c3d4e5f6...")]
    pub nonce: String,
    pub signature: Vec<u8>,
    #[serde(default)]
    #[schema(default = Vec::<AdditionalSigner>::new)]
    pub additional_signers: Vec<AdditionalSigner>,
}

/// Nonce response from `GET /nonce/{user_id}`.
#[messages_common::response_schema_fields]
#[derive(Serialize, Deserialize, ToSchema)]
pub struct NonceResponse {
    #[schema(example = "a1b2c3d4e5f6...")]
    pub value: String,
    #[schema(example = 1710000300000000000u64)]
    pub expiry_ns: u64,
    #[schema(example = 2u64)]
    pub ce_nonce: u64,
}

/// Request body for `POST /logout`.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct LogoutRequest {
    pub user_id: UserPublicKey,
}

/// Response body of a successful `POST /logout`: `{"status":"success"}`.
#[messages_common::response_schema_fields]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct LogoutResponse {
    pub status: LogoutStatus,
}

/// The `status` of a [`LogoutResponse`]; a logout that fails answers with an error instead.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub enum LogoutStatus {
    /// Every bearer token of the user is revoked (or none was left to revoke).
    #[default]
    #[serde(rename = "success")]
    Success,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::assert_schema_matches_wire;
    use serde_json::json;

    #[test]
    fn the_logout_response_is_the_status_success_object() {
        let wire = json!({"status": "success"});
        let response: LogoutResponse = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(response, LogoutResponse::default());
        assert_eq!(serde_json::to_value(response).unwrap(), wire);
        assert_eq!(
            serde_json::to_string(&LogoutResponse::default()).unwrap(),
            r#"{"status":"success"}"#
        );
        assert!(serde_json::from_value::<LogoutResponse>(json!({"status": "failed"})).is_err());
        assert_schema_matches_wire::<LogoutResponse>(wire);
    }
}
