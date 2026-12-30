use crate::books_config::FeeTierConfig;
use crate::funding_fee_tier::FundingFeeTier;
use crate::AssetIdentifier;
use crate::PageMeta;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use shared_messages::chainid::ChainRoute;
use shared_messages::ChainAddress;
use utoipa::ToSchema;

#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Market {
    /// The asset index of the market.
    #[musli(name = 0)]
    #[schema(example = "200", value_type = String)]
    pub asset_id: AssetIdentifier,

    /// Number of decimals for market prices
    /// Example for `2` -> price can be 123.45 but not 123.456
    #[musli(name = 1)]
    #[schema(example = 2)]
    pub book_price_decimals: i8,

    /// Number of decimals for market quantities
    /// Example for `-3` -> a quantity of 1 is actually for 1000 tokens
    #[musli(name = 2)]
    #[schema(example = 2)]
    pub book_quantity_decimals: i8,
}

/// Fees of a market: the trading fee tiers of the active OB config and the funding fee tiers
/// of the clearing engine.
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
pub struct MarketFeeScheduleResponse {
    /// OB-wide volume tiers (aggregate across pairs).
    #[musli(name = 0)]
    pub global: Vec<FeeTierConfig>,
    /// Per-asset tier override for this market (empty if the OB does not define one).
    #[musli(name = 1)]
    pub per_asset: Vec<FeeTierConfig>,
    /// Funding fee tiers in threshold order, the same in every market. Empty when no funding
    /// discount is set; omitted until the OMS has received the schedule from the clearing
    /// engine.
    #[musli(name = 2, default, skip_encoding_if = Option::is_none)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub funding_fee_tiers: Option<Vec<FundingFeeTier>>,
}

#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
pub struct MarketResponse {
    /// Asset identifier, as a stringified `AssetIdentifier`: index form like `"200"`,
    /// or `"<hex address>@<hex chain>"` for isolated, chain-specific assets.
    #[musli(name = 0)]
    #[schema(example = "200", value_type = String)]
    pub asset_id: AssetIdentifier,

    /// Number of decimals for market prices
    /// Example for `2` -> price can be 123.45 but not 123.456
    #[musli(name = 1)]
    #[schema(example = 2)]
    pub book_price_decimals: i8,

    /// Number of decimals for market quantities
    /// Example for `-3` -> a quantity of 1 is actually for 1000 tokens
    #[musli(name = 2)]
    #[schema(example = 2)]
    pub book_quantity_decimals: i8,

    /// Static maximum leverage derived from CE risk params (additive IM haircut):
    /// `1 / (2 - max(cf, lf)/100 - initial_margin_factors[0]/1_000_000)`
    #[musli(name = 3, default, skip_encoding_if = Option::is_none)]
    #[schema(value_type = Option<String>, example = "3.77")]
    pub max_leverage: Option<String>,

    /// Current long-side max leverage from current long OI, the IM cliff curve,
    /// and the collateral factor.
    #[musli(name = 4, default, skip_encoding_if = Option::is_none)]
    #[schema(value_type = Option<String>, example = "2.67")]
    pub current_long_max_leverage: Option<String>,

    /// Current short-side max leverage from current short OI and the IM cliff
    /// curve: `1 / (2 - lf/100 - im_factor)`.
    #[musli(name = 5, default, skip_encoding_if = Option::is_none)]
    #[schema(value_type = Option<String>, example = "1.82")]
    pub current_short_max_leverage: Option<String>,

    /// Whether the market can be traded spot: its asset has a token listed on at
    /// least one chain, so it can be deposited and withdrawn.
    #[musli(name = 6, default)]
    #[serde(default)]
    #[schema(example = true)]
    pub is_spot_enabled: bool,

    /// Whether the market can be traded on margin: the asset's risk parameters set
    /// a collateral factor or a liability factor above zero.
    #[musli(name = 7, default)]
    #[serde(default)]
    #[schema(example = true)]
    pub is_margin_enabled: bool,

    /// Whether the asset is isolated-margin only.
    #[musli(name = 8)]
    #[schema(example = false)]
    pub isolated_only: bool,

    /// Minimum order size in base units, derived from quantity decimals.
    #[musli(name = 9, default, skip_encoding_if = Option::is_none)]
    #[schema(value_type = Option<String>, example = "0.0001")]
    pub min_order_size: Option<String>,

    /// Minimum value (price × quantity, in quote-asset units) of a resting order: an
    /// untriggered GTC or GTD limit order, post-only or not, or a sync quote. A replace or
    /// amend must leave at least this value resting, counting only the unfilled quantity.
    /// Exempt: any order carrying a trigger (also once it fires), IOC and FOK limit orders,
    /// market orders, sync takers, and a replace or amend that leaves nothing resting.
    /// Distinct from `min_order_size`, the quantity step.
    #[musli(name = 10, default)]
    #[serde(default)]
    #[schema(value_type = String, example = "5")]
    pub min_order_value: Decimal,

    /// Minimum price increment, derived from price decimals.
    #[musli(name = 11, default, skip_encoding_if = Option::is_none)]
    #[schema(value_type = Option<String>, example = "0.01")]
    pub tick_size: Option<String>,

    /// Fee schedule from the active orderbook for this asset (when known).
    #[musli(name = 12, default, skip_encoding_if = Option::is_none)]
    pub fee_schedule: Option<MarketFeeScheduleResponse>,

    /// Taker speed bump of the active orderbook for this asset, in ns (when known): how
    /// long it holds a taker order before it can match. Set by that orderbook's operator,
    /// so it can change when another orderbook takes the market over.
    #[musli(name = 13, default, skip_encoding_if = Option::is_none)]
    #[schema(example = 50_000_000)]
    pub taker_speed_bump_ns: Option<u64>,

    /// Identity of the traded asset; fields are null when the OMS does not know them.
    #[musli(name = 14, default)]
    #[serde(default)]
    pub asset: MarketAsset,
}

/// A market's asset: its symbol-map entry plus the tokens it resolves to on each chain.
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
pub struct MarketAsset {
    /// Canonical symbol from the symbol map.
    #[musli(name = 0, default, skip_encoding_if = Option::is_none)]
    #[schema(example = "ETH")]
    pub symbol: Option<String>,

    /// Display name from the symbol map.
    #[musli(name = 1, default, skip_encoding_if = Option::is_none)]
    #[schema(example = "Ethereum")]
    pub name: Option<String>,

    /// Asset class from the symbol map.
    #[musli(name = 2, default, skip_encoding_if = Option::is_none)]
    #[schema(example = "ETH")]
    pub asset_class: Option<String>,

    /// Token symbols that credit this asset, from the symbol map.
    #[musli(name = 3, default, skip_encoding_if = Option::is_none)]
    pub representations: Option<Vec<String>>,

    /// Token deployments the asset resolves to, one per chain.
    #[musli(name = 4, default, skip_encoding_if = Option::is_none)]
    pub chain_assets: Option<Vec<ChainAsset>>,
}

/// One token deployment of an asset.
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
pub struct ChainAsset {
    /// Chain name, e.g. `arbitrum-one`; equal to `chain_id` for a chain without a name.
    #[musli(name = 0)]
    #[schema(example = "arbitrum-one")]
    pub chain: String,

    /// Chain as `"<vm>:<chain id>"`, e.g. `evm:42161`.
    #[musli(name = 1)]
    #[schema(example = "evm:42161")]
    pub chain_id: String,

    /// Token address: a checksummed `0x` address on EVM chains, `0x`-prefixed 32-byte hex otherwise.
    #[musli(name = 2)]
    #[schema(example = "0xaf88d065e77c8cC2239327C5EDb3A432268e5831")]
    pub address: String,
}

impl From<ChainAddress> for ChainAsset {
    fn from(token: ChainAddress) -> Self {
        let chain = token.chain();
        let chain_id = chain.readable_id();
        let address = match token.evm_address() {
            Ok(address) if chain.routing_id == ChainRoute::EVM as u8 => address.to_string(),
            _ => format!("0x{}", hex::encode(token.address)),
        };
        Self {
            chain: chain
                .name()
                .map_or_else(|| chain_id.clone(), str::to_string),
            chain_id,
            address,
        }
    }
}

/// One page of markets.
#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct MarketsPage {
    /// Active markets for this page, ordered by `asset_id`.
    #[musli(name = 0)]
    pub markets: Vec<MarketResponse>,

    /// Total number of markets across all pages.
    #[musli(name = 1)]
    #[schema(example = 12)]
    pub total_markets: usize,

    #[musli(name = 2)]
    #[serde(flatten)]
    pub meta: PageMeta,
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared_messages::ChainId;

    #[test]
    fn chain_asset_falls_back_to_chain_id_and_raw_hex() {
        let unnamed_evm = ChainAsset::from(ChainAddress::from_evm(
            alloy_primitives::Address::repeat_byte(0x11),
            999_999,
        ));
        assert_eq!(unnamed_evm.chain, "evm:999999");
        assert_eq!(unnamed_evm.chain_id, "evm:999999");
        assert_eq!(
            unnamed_evm.address,
            "0x1111111111111111111111111111111111111111"
        );

        let solana = ChainAsset::from(ChainAddress::new([0x22; 32], ChainId::from((1, 101))));
        assert_eq!(solana.chain, "solana:101");
        assert_eq!(solana.address, format!("0x{}", "22".repeat(32)));
    }

    #[test]
    fn a_fee_schedule_without_funding_fee_tiers_is_read_as_not_knowing_them() {
        let schedule: MarketFeeScheduleResponse =
            serde_json::from_value(serde_json::json!({"global": [], "per_asset": []})).unwrap();
        assert_eq!(schedule.funding_fee_tiers, None);
    }

    fn market_response() -> MarketResponse {
        MarketResponse {
            asset_id: AssetIdentifier::Index(200),
            book_price_decimals: 2,
            book_quantity_decimals: 4,
            max_leverage: None,
            current_long_max_leverage: None,
            current_short_max_leverage: None,
            is_spot_enabled: true,
            is_margin_enabled: false,
            isolated_only: false,
            min_order_size: Some("0.0001".to_string()),
            min_order_value: Decimal::from(5),
            tick_size: Some("0.01".to_string()),
            fee_schedule: None,
            taker_speed_bump_ns: None,
            asset: MarketAsset::default(),
        }
    }

    #[test]
    fn min_order_value_is_a_decimal_string() {
        let json = serde_json::to_value(market_response()).unwrap();

        assert_eq!(json["min_order_value"], serde_json::json!("5"));
        assert_eq!(
            serde_json::from_value::<MarketResponse>(json).unwrap(),
            market_response()
        );
    }

    #[test]
    fn a_market_without_min_order_value_is_read_as_zero() {
        let mut json = serde_json::to_value(market_response()).unwrap();
        json.as_object_mut().unwrap().remove("min_order_value");

        let market: MarketResponse = serde_json::from_value(json).unwrap();
        assert_eq!(market.min_order_value, Decimal::ZERO);
    }

    fn page() -> MarketsPage {
        MarketsPage {
            markets: vec![],
            total_markets: 0,
            meta: PageMeta::new(0, 0, 100, 0),
        }
    }

    #[test]
    fn test_markets_page_flattens_meta() {
        let json = serde_json::to_value(page()).unwrap();

        assert_eq!(json["page"], 0, "meta is flattened, not nested");
        assert_eq!(json["limit"], 100);
        assert!(json.get("meta").is_none());
    }

    #[test]
    fn test_markets_page_round_trips() {
        let original = page();
        let json = serde_json::to_string(&original).unwrap();

        assert_eq!(
            serde_json::from_str::<MarketsPage>(&json).unwrap(),
            original
        );
    }
}
