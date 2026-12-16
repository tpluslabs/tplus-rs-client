use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// JSON returned by the market readiness handler; `reason` is always present,
/// and is null only when `ready` is true.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MarketReadinessResponse {
    /// Whether OMS and a serving book are ready for this market.
    pub ready: bool,
    /// Reason readiness failed, or null when ready.
    pub reason: Option<MarketNotReadyReason>,
}

/// Why a market is not ready: `oms_not_ready` while the OMS is still starting or is unhealthy,
/// `no_serving_book` when no orderbook serves the market, or `book_readiness_timeout` when
/// finding the serving book took longer than 2 seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MarketNotReadyReason {
    /// The OMS is still starting, or is unhealthy.
    OmsNotReady,
    /// No orderbook serves the market.
    NoServingBook,
    /// Finding the serving book took longer than 2 seconds.
    BookReadinessTimeout,
}
