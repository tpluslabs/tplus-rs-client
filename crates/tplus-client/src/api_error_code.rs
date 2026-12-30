//! The OMS's REST and WebSocket error codes.
//!
//! The OMS serves this type itself, so its docs are its OpenAPI description. A REST
//! error body ([`crate::RestError`]) keeps its `code` as a string, since the MDS and
//! the api-gateway answer codes of their own. Compare it with a code's wire string, e.g.
//! `serde_json::to_value(&code)?`, or parse it into an [`ApiErrorCode`]: a code this
//! client does not know is [`ApiErrorCode::Unknown`], which keeps it as sent.

use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use utoipa::openapi::RefOr;
use utoipa::openapi::schema::{ObjectBuilder, Schema, Type};

/// Declares [`ApiErrorCode`] from its known codes, adding [`ApiErrorCode::Unknown`] and
/// [`ApiErrorCode::KNOWN`], the list its OpenAPI schema is built from.
macro_rules! api_error_codes {
    (
        $(#[doc = $doc:literal])*
        pub enum ApiErrorCode {
            $($(#[$variant_meta:meta])* $variant:ident,)*
        }
    ) => {
        $(#[doc = $doc])*
        #[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
        #[serde(rename_all = "SCREAMING_SNAKE_CASE")]
        pub enum ApiErrorCode {
            $($(#[$variant_meta])* $variant,)*
            /// A code this client does not know yet, from a newer server, kept as sent:
            /// it serializes back to that string. The server never sends it, and it is
            /// not part of the API's documented codes.
            #[serde(untagged)]
            Unknown(String),
        }

        impl ApiErrorCode {
            /// Every code but [`Self::Unknown`]: the API's documented codes.
            pub const KNOWN: &[ApiErrorCode] = &[$(Self::$variant),*];
            const DOC: &[&str] = &[$($doc),*];
        }
    };
}

api_error_codes! {
/// Machine-readable error codes for all OMS API errors.
///
/// Serialized as `SCREAMING_SNAKE_CASE` strings in JSON responses.
/// Mirrors the WS v1 error code pattern for cross-transport consistency.
pub enum ApiErrorCode {
    // -- Request validation --
    InvalidJson,
    InvalidQuery,
    InvalidRequest,
    InvalidUserId,
    OrderIdTooLong,
    BatchTooLarge,
    InvalidName,
    ReservedSubAccount,

    // -- Not found --
    OrderNotFound,
    MarketNotFound,
    UserNotFound,
    AssetNotFound,
    MultisigConfigNotFound,
    SubAccountNotFound,
    NotFound,

    // -- Order-specific rejections --
    InsufficientMargin,
    InsufficientInventory,
    InventoryNotFound,
    ReduceOnlyWouldIncrease,
    /// The sub-account may not take on risk right now; reducing risk is still open to it.
    RiskIncreaseForbidden,
    /// The user's withdrawals are suspended for a review; only orders that reduce a position are accepted.
    WithdrawalsSuspended,
    /// The margin buy would grow a long position beyond the room left under the asset's total open interest cap.
    TotalOiLongCapReached,
    /// The margin sell would grow a short position beyond the room left under the asset's total open interest cap.
    TotalOiShortCapReached,
    /// The resting order, or what a replace or amend would leave resting, is worth less than
    /// 5 units of the quote asset.
    OrderBelowMinimumSize,
    /// The sub-account already holds 200 open orders in this market.
    OpenOrderLimitReached,
    /// The parent order already has 5 dormant child orders.
    ChildOrderLimitReached,
    /// The margin buy would grow a long beyond the room under the asset's spot OI cap, or the
    /// spot buy is of an asset whose spot OI cap is 0 under a positive total OI cap.
    SpotOiLongCapReached,
    /// The margin sell would grow a short beyond the room under the asset's spot OI cap.
    SpotOiShortCapReached,
    /// The order's asset is in warm-up: only post-only orders are accepted.
    MarketWarmingUp,
    /// The order's asset is Degraded: a margin order must reduce a position, and an account
    /// with a liability may only sell spot it holds.
    MarketDegraded,
    /// The order's asset is in circuit breaker: no order is accepted.
    MarketCircuitBreaker,
    InvalidOrder,
    InvalidParentOrder,
    /// An attached TP/SL line (plus its same-kind siblings) exceeds the parent's declared size.
    AttachedQuantityExceedsParent,
    WouldCross,
    OrderExpired,
    CouldNotFill,
    CantReplaceMarketOrder,
    WrongAuthorization,
    /// An amendment lost the compare-and-swap on the order's authorization revision.
    StaleAuthorizationRevision,
    /// An amendment tried to raise the order's quantity; amendments may only reduce.
    AmendWouldIncreaseQuantity,
    InvalidTriggerCondition,
    MissingBookDecimals,
    RequestTooOld,
    InvalidBookConfiguration,
    AlreadyCancelled,
    InvalidSettlementRequest,
    /// The settlement would breach an open-interest or collateral cap.
    CapExceeded,
    /// The settlement's rebalancing fee exceeds the `max_fee` the request signed.
    FeeAboveMaximum,
    /// The named settler is not approved to execute this user's settlements.
    SettlerNotApproved,
    /// The order type must spend the spot balance (sync takers: spot only).
    SpotTradeRequired,
    /// The order type cannot carry a trigger (sync takers take liquidity immediately).
    TriggerNotAllowed,
    OrderIdAlreadyExists,
    /// The asset is isolated-only: it may be held only in spot or in its own isolated account.
    IsolatedOnlyAsset,

    // -- Auth --
    Unauthorized,
    /// The bearer token outlived its `expiry_ns`; authenticate again.
    TokenExpired,
    /// The bearer token was evicted by the per-user token cap; authenticate again.
    TokenEvicted,
    /// A key that signed the login was removed or lowered; authenticate again.
    TokenRevoked,
    NonceExpired,
    NonceNotFound,
    InvalidNonce,
    InvalidSignature,
    SignerNotAuthorized,
    SignerExpired,
    InsufficientSignatureWeight,

    // -- Routing --
    /// The user is permanently managed by another OMS; this instance refuses to act for them.
    ManagedByAnotherOms,

    // -- Rate limiting --
    RateLimited,

    // -- Upstream / infrastructure --
    /// OMS rejected the request before side effects while its load-shedding circuit was open.
    ServerBusy,
    /// OMS is still bootstrapping from CE/peers and accepts no work yet.
    WarmingUp,
    /// The WebSocket client fell behind its stream and is disconnected; re-fetch REST state and reconnect.
    ResyncRequired,
    Timeout,
    /// Overlay round-trip timed out; CE may still have applied the request (check its state before
    /// retrying, e.g. `GET /withdrawal/status/{user_id}` or `GET /account/transfer/queue/{user_id}`).
    TimeoutUnknownState,
    CeCommunicationError,
    CeRejected,
    /// The multisig config was updated, but the cancel-all for the markets in `details.failed_assets` was not sent.
    OrdersNotCancelled,
    RiskParamsUnavailable,
    FundingRateUnavailable,
    /// CE asset registry snapshot not received yet (no overlay snapshot / gossip).
    AssetConfigUnavailable,
    /// CE netting table not received yet. Distinct from a synced-but-empty
    /// table, which is a valid configuration (no offsetting) and returns 200.
    NettingParametersUnavailable,
    /// CE venue fade table not received yet. Distinct from a synced-but-empty
    /// table, which puts every venue on the default curve and returns 200.
    VenueFadeParametersUnavailable,
    /// CE representation-rate state not received yet (no overlay snapshot).
    RepresentationRatesUnavailable,
    /// CE rebalancing backing not received yet (no overlay snapshot).
    RebalancingBackingUnavailable,
    /// The public protocol observation is unavailable or expired.
    ProtocolValuesUnavailable,
    AssetDecimalsUnavailable,
    /// No mark or oracle price has arrived yet for an asset the request must price.
    PriceUnavailable,
    VaultsUnavailable,
    /// An asset the request touches is in its circuit-breaker state.
    CircuitBreaker,
    /// The clearing engine could not read the settlement chain's block time.
    ChainUnavailable,
    RegistrationFailed,

    // -- Generic --
    MethodNotAllowed,
    /// Plain HTTP request on a WebSocket-only route.
    UpgradeRequired,
    InternalError,
    /// A WebSocket message could not be serialized; a control request it answers may still have taken effect.
    SerializationError,
}
}

/// The schema `#[derive(ToSchema)]` would give a fieldless enum: a string enum of the
/// [`ApiErrorCode::KNOWN`] codes, without [`ApiErrorCode::Unknown`].
impl utoipa::PartialSchema for ApiErrorCode {
    fn schema() -> RefOr<Schema> {
        let description = Self::DOC
            .iter()
            .map(|line| line.trim())
            .collect::<Vec<_>>()
            .join("\n");
        let codes = Self::KNOWN
            .iter()
            .map(|code| serde_json::to_value(code).expect("a known code serializes"));
        ObjectBuilder::new()
            .schema_type(Type::String)
            .description(Some(description))
            .enum_values(Some(codes))
            .into()
    }
}

impl utoipa::ToSchema for ApiErrorCode {
    fn name() -> Cow<'static, str> {
        Cow::Borrowed("ApiErrorCode")
    }
}

impl ApiErrorCode {
    /// The HTTP status a REST error with this code is answered with.
    pub fn status(&self) -> StatusCode {
        match self {
            // 400
            Self::InvalidJson
            | Self::InvalidQuery
            | Self::InvalidRequest
            | Self::InvalidUserId
            | Self::OrderIdTooLong
            | Self::BatchTooLarge
            | Self::InvalidName
            | Self::ReservedSubAccount
            | Self::InsufficientMargin
            | Self::InsufficientInventory
            | Self::InventoryNotFound
            | Self::ReduceOnlyWouldIncrease
            | Self::RiskIncreaseForbidden
            | Self::WithdrawalsSuspended
            | Self::TotalOiLongCapReached
            | Self::TotalOiShortCapReached
            | Self::OrderBelowMinimumSize
            | Self::OpenOrderLimitReached
            | Self::ChildOrderLimitReached
            | Self::SpotOiLongCapReached
            | Self::SpotOiShortCapReached
            | Self::InvalidOrder
            | Self::InvalidParentOrder
            | Self::AttachedQuantityExceedsParent
            | Self::WouldCross
            | Self::OrderExpired
            | Self::CouldNotFill
            | Self::CantReplaceMarketOrder
            | Self::InvalidTriggerCondition
            | Self::MissingBookDecimals
            | Self::RequestTooOld
            | Self::InvalidBookConfiguration
            | Self::AlreadyCancelled
            | Self::InvalidSettlementRequest
            | Self::CapExceeded
            | Self::FeeAboveMaximum
            | Self::SettlerNotApproved
            | Self::SpotTradeRequired
            | Self::TriggerNotAllowed
            | Self::NonceExpired
            | Self::NonceNotFound
            | Self::InvalidNonce
            | Self::OrderIdAlreadyExists
            | Self::IsolatedOnlyAsset
            | Self::CeRejected => StatusCode::BAD_REQUEST,

            // 401
            Self::Unauthorized
            | Self::TokenExpired
            | Self::TokenEvicted
            | Self::TokenRevoked
            | Self::InvalidSignature
            | Self::SignerNotAuthorized
            | Self::SignerExpired
            | Self::InsufficientSignatureWeight => StatusCode::UNAUTHORIZED,

            // 403
            Self::WrongAuthorization => StatusCode::FORBIDDEN,

            // 409 — the caller's view of the order is stale; re-read and retry.
            Self::StaleAuthorizationRevision => StatusCode::CONFLICT,

            // 421 — the user belongs to another OMS instance; send the request there.
            Self::ManagedByAnotherOms => StatusCode::MISDIRECTED_REQUEST,

            // 400 — raising a quantity needs a signed replace, not an amend.
            Self::AmendWouldIncreaseQuantity => StatusCode::BAD_REQUEST,

            // 404
            Self::OrderNotFound
            | Self::MarketNotFound
            | Self::UserNotFound
            | Self::AssetNotFound
            | Self::MultisigConfigNotFound
            | Self::SubAccountNotFound
            | Self::NotFound => StatusCode::NOT_FOUND,

            // 405
            Self::MethodNotAllowed => StatusCode::METHOD_NOT_ALLOWED,

            // 426
            Self::UpgradeRequired => StatusCode::UPGRADE_REQUIRED,

            // 429
            Self::RateLimited => StatusCode::TOO_MANY_REQUESTS,

            // 500
            Self::Unknown(_)
            | Self::OrdersNotCancelled
            | Self::InternalError
            | Self::RegistrationFailed
            | Self::SerializationError => StatusCode::INTERNAL_SERVER_ERROR,

            // 502
            Self::CeCommunicationError => StatusCode::BAD_GATEWAY,

            // 503
            Self::ServerBusy
            | Self::WarmingUp
            | Self::ResyncRequired
            | Self::RiskParamsUnavailable
            | Self::FundingRateUnavailable
            | Self::AssetConfigUnavailable
            | Self::NettingParametersUnavailable
            | Self::VenueFadeParametersUnavailable
            | Self::RepresentationRatesUnavailable
            | Self::RebalancingBackingUnavailable
            | Self::ProtocolValuesUnavailable
            | Self::AssetDecimalsUnavailable
            | Self::PriceUnavailable
            | Self::VaultsUnavailable
            | Self::CircuitBreaker
            | Self::MarketWarmingUp
            | Self::MarketDegraded
            | Self::MarketCircuitBreaker
            | Self::ChainUnavailable => StatusCode::SERVICE_UNAVAILABLE,

            // 504
            Self::Timeout | Self::TimeoutUnknownState => StatusCode::GATEWAY_TIMEOUT,
        }
    }

    /// Whether the client should retry: transient infrastructure issues (timeouts, rate
    /// limits, CE unavailable) are retryable; client errors (bad input, auth, not-found)
    /// are not. An [`Self::Unknown`] code is not.
    pub fn is_retryable(&self) -> bool {
        matches!(
            self,
            Self::RateLimited
                | Self::ServerBusy
                | Self::WarmingUp
                | Self::ResyncRequired
                | Self::Timeout
                | Self::CeCommunicationError
                | Self::RiskParamsUnavailable
                | Self::FundingRateUnavailable
                | Self::AssetConfigUnavailable
                | Self::NettingParametersUnavailable
                | Self::VenueFadeParametersUnavailable
                | Self::RepresentationRatesUnavailable
                | Self::RebalancingBackingUnavailable
                | Self::ProtocolValuesUnavailable
                | Self::AssetDecimalsUnavailable
                | Self::PriceUnavailable
                | Self::VaultsUnavailable
                | Self::CircuitBreaker
                | Self::MarketWarmingUp
                | Self::MarketDegraded
                | Self::MarketCircuitBreaker
                | Self::ChainUnavailable
                | Self::RegistrationFailed
                | Self::InternalError
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_round_trips_as_its_screaming_snake_name() {
        let code: ApiErrorCode = serde_json::from_str("\"TIMEOUT_UNKNOWN_STATE\"").unwrap();
        assert_eq!(code, ApiErrorCode::TimeoutUnknownState);
        assert_eq!(
            serde_json::to_string(&code).unwrap(),
            "\"TIMEOUT_UNKNOWN_STATE\""
        );
        assert_eq!(code.status(), StatusCode::GATEWAY_TIMEOUT);
        assert!(!code.is_retryable());
    }

    #[test]
    fn a_code_from_a_newer_server_is_unknown_and_round_trips_as_sent() {
        let code: ApiErrorCode = serde_json::from_str("\"SOME_FUTURE_CODE\"").unwrap();
        assert_eq!(code, ApiErrorCode::Unknown("SOME_FUTURE_CODE".to_owned()));
        assert_eq!(code.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert!(!code.is_retryable());
        assert_eq!(
            serde_json::to_string(&code).unwrap(),
            "\"SOME_FUTURE_CODE\""
        );
    }

    #[test]
    fn the_schema_lists_every_known_code_and_not_unknown() {
        let RefOr::T(Schema::Object(schema)) = <ApiErrorCode as utoipa::PartialSchema>::schema()
        else {
            panic!("a string enum schema");
        };
        let codes = schema.enum_values.expect("an enum");
        assert_eq!(codes.len(), ApiErrorCode::KNOWN.len());
        assert!(codes.contains(&serde_json::json!("TIMEOUT_UNKNOWN_STATE")));
        assert!(!codes.contains(&serde_json::json!("UNKNOWN")));
        for code in ApiErrorCode::KNOWN {
            let wire = serde_json::to_value(code).unwrap();
            assert_eq!(&serde_json::from_value::<ApiErrorCode>(wire).unwrap(), code);
        }
    }
}
