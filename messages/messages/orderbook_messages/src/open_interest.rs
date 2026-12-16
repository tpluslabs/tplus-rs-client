use crate::AssetIdentifier;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// `GET /openinterest` and `GET /openinterest/{asset_id}` on the market-data service.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OpenInterestResponse {
    #[schema(example = "200", value_type = String)]
    pub asset_id: AssetIdentifier,
    /// Open interest held long, in asset quantity, `null` until the market first reports it.
    #[schema(value_type = Option<String>, example = "1234.5678")]
    pub long: Option<Decimal>,
    /// Open interest held short, in asset quantity, `null` until the market first reports it.
    #[schema(value_type = Option<String>, example = "1230.1234")]
    pub short: Option<Decimal>,
    /// When the reported open interest was measured, `null` alongside a `null` open interest.
    #[schema(example = 1750146943779456128u64)]
    pub timestamp_ns: Option<u64>,
}

impl OpenInterestResponse {
    pub fn new(
        asset_id: AssetIdentifier,
        long: Option<Decimal>,
        short: Option<Decimal>,
        timestamp_ns: Option<u64>,
    ) -> Self {
        Self {
            asset_id,
            long,
            short,
            timestamp_ns,
        }
    }

    /// A market that has not reported open interest yet.
    pub fn unreported(asset_id: AssetIdentifier) -> Self {
        Self::new(asset_id, None, None, None)
    }

    /// Takes the larger side rather than the sum, matching the engine's cap accounting.
    pub fn total_open_interest(&self) -> Option<Decimal> {
        self.long.max(self.short)
    }
}
