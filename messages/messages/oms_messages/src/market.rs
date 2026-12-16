//! Public response models for `GET /asset/{id}`, and the `market_type` filter of
//! `GET /markets`.
//!
//! The OMS producer imports these types directly, keeping the Rust client and
//! server on one definition for the wire format and generated OpenAPI schema.

use orderbook_messages::asset_index::AssetIdentifier;
use orderbook_messages::market::MarketResponse;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use utoipa::ToSchema;

/// Asset configuration for a specific chain deployment.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
pub struct ChainAssetConfig {
    /// The onchain address (hex, 32 bytes)
    pub address: String,
    /// Total admission cap
    pub admission_cap: String,
    /// Admission cap per 1-hour window
    pub admission_cap_1hr: String,
}

/// Per-asset response with chain configurations and associated markets.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
pub struct AssetResponse {
    /// Asset identifier, as a stringified `AssetIdentifier`: index form like `"200"`,
    /// or `"<hex address>@<hex chain>"` for isolated, chain-specific assets.
    #[schema(example = "200", value_type = String)]
    pub asset_id: AssetIdentifier,

    /// Per-chain asset configurations (address, admission caps).
    /// Keyed by chain address in "hex_address@hex_chain" format.
    #[schema(value_type = HashMap<String, ChainAssetConfig>)]
    pub asset_configs: HashMap<String, ChainAssetConfig>,

    /// Markets that trade this asset.
    pub markets: Vec<MarketResponse>,
}

/// Which markets the `market_type` filter of `GET /markets` keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum MarketTypeFilter {
    /// Markets whose asset can be deposited and withdrawn (`is_spot_enabled`).
    Spot,
    /// Markets that can be traded on margin (`is_margin_enabled`).
    Margin,
}

impl MarketTypeFilter {
    /// The `market_type` query value; matches the serde name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Spot => "spot",
            Self::Margin => "margin",
        }
    }
}
