use crate::AssetAddress;
use crate::AssetIndex;
use alloy_primitives::hex;
use alloy_primitives::U256;
use indexmap::IndexMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::any::type_name;
use std::collections::BTreeMap;
use utoipa::ToSchema;

#[messages_common::user_facing_u256_fields]
#[messages_common::wire_codec]
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct AssetConfig {
    /// Admission cap
    /// Limitation: we can't enforce it at the vault level,
    /// but if depositing more, the excess will not be fungible
    /// example: Excess will be counted as USDC_Solana instead of USDC
    #[musli(name = 0)]
    pub admission_cap: U256,

    #[musli(name = 1)]
    pub address: AssetAddress,

    /// Admission cap per one-hour period
    /// Same limitation as `admission_cap`
    #[musli(name = 2)]
    pub admission_cap_1hr: U256,

    /// Minimum amount of weight target for the balancing system. **NOT** a percentage value.
    /// The minimum percentage is calculated via `weight / (sum(all_weights) * buffer_multiple)`.
    #[musli(name = 3)]
    pub min_weight: U256,
}

impl AssetConfig {
    /// `address` with no admission cap of either kind and no minimum weight.
    pub fn max(address: AssetAddress) -> Self {
        Self {
            admission_cap: U256::MAX,
            address,
            admission_cap_1hr: U256::MAX,
            min_weight: U256::ZERO,
        }
    }
}

/// A mapping of asset index to different configuration per each chain.
#[derive(Debug, Clone, Default, PartialEq, Eq, ToSchema)]
#[schema(value_type = BTreeMap<String, BTreeMap<String, AssetConfigJSON>>)]
pub struct AssetConfigMap(pub IndexMap<AssetIndex, IndexMap<AssetAddress, AssetConfig>>);

impl<M> ::messages_common::musli::Encode<M> for AssetConfigMap
where
    AssetAddress: ::messages_common::musli::Encode<M>,
    AssetConfig: ::messages_common::musli::Encode<M>,
{
    type Encode = Self;
    const IS_BITWISE_ENCODE: bool = false;

    fn encode<E>(&self, encoder: E) -> Result<(), E::Error>
    where
        E: ::messages_common::musli::Encoder<Mode = M>,
    {
        use ::messages_common::musli::en::{EntryEncoder, MapEncoder};
        encoder.encode_map_fn(self.0.len(), |map| {
            for (idx, inner) in &self.0 {
                let mut entry = map.encode_entry()?;
                idx.encode(entry.encode_key()?)?;
                ::messages_common::musli_wire::index_map::encode(inner, entry.encode_value()?)?;
                entry.finish_entry()?;
            }
            Ok(())
        })
    }

    #[inline]
    fn as_encode(&self) -> &Self::Encode {
        self
    }
}

impl<'de, M, A> ::messages_common::musli::Decode<'de, M, A> for AssetConfigMap
where
    A: ::messages_common::musli::Allocator,
    AssetAddress: ::messages_common::musli::Decode<'de, M, A>,
    AssetConfig: ::messages_common::musli::Decode<'de, M, A>,
{
    const IS_BITWISE_DECODE: bool = false;

    fn decode<D>(decoder: D) -> Result<Self, D::Error>
    where
        D: ::messages_common::musli::Decoder<'de, Mode = M, Allocator = A>,
    {
        use ::messages_common::musli::de::EntriesDecoder;
        decoder.decode_map_entries(|entries| {
            let mut out =
                IndexMap::with_capacity(::messages_common::musli_wire::cautious_capacity::<(
                    AssetIndex,
                    IndexMap<AssetAddress, AssetConfig>,
                )>(entries.size_hint()));
            loop {
                let idx = match entries.decode_entry_key()? {
                    Some(k) => AssetIndex::decode(k)?,
                    None => break,
                };
                let inner = ::messages_common::musli_wire::index_map::decode(
                    entries.decode_entry_value()?,
                )?;
                out.insert(idx, inner);
            }
            Ok(Self(out))
        })
    }
}

impl AssetConfigMap {
    pub fn new() -> Self {
        Self(IndexMap::new())
    }

    /// Enforce the one-to-one AssetAddress -> AssetIndex invariant. An address
    /// must not appear under more than one outer asset index. The inner key
    /// must match the inner config's address.
    pub fn validate(&self) -> Result<(), String> {
        let mut seen = BTreeMap::<AssetAddress, AssetIndex>::new();
        for (idx, chains) in &self.0 {
            for (address, config) in chains {
                if config.address != *address {
                    return Err(format!(
                        "asset config key {address} does not match config address {}",
                        config.address
                    ));
                }
                if let Some(existing_idx) = seen.insert(*address, *idx) {
                    if existing_idx != *idx {
                        return Err(format!(
                            "asset address {address} appears under both asset indexes {existing_idx} and {idx}"
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}

impl<'de> Deserialize<'de> for AssetConfigMap {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let map =
            IndexMap::<AssetIndex, IndexMap<AssetAddress, AssetConfig>>::deserialize(deserializer)?;
        Ok(Self(map))
    }
}

impl AssetConfigMap {
    /// This form is usable in serde::json.
    pub fn json_object(&self) -> IndexMap<String, IndexMap<String, AssetConfigJSON>> {
        self.0
            .iter()
            .map(|(idx, chains)| {
                let json_chains = chains
                    .iter()
                    .map(|(chain_id, cfg)| {
                        let chain_num: String = chain_id.to_string();
                        let json_cfg = AssetConfigJSON {
                            address: hex::encode(cfg.address.address),
                            admission_cap: format!("{}", cfg.admission_cap),
                            admission_cap_1hr: format!("{}", cfg.admission_cap_1hr),
                        };
                        (chain_num, json_cfg)
                    })
                    .collect::<IndexMap<_, _>>();

                (idx.to_string(), json_chains)
            })
            .collect()
    }
}

impl Serialize for AssetConfigMap {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let is_json = type_name::<S>().contains("serde_json::");
        if is_json {
            let outer_map = self.json_object();
            outer_map.serialize(serializer)
        } else {
            let sorted: BTreeMap<_, BTreeMap<_, _>> = self
                .0
                .iter()
                .map(|(idx, chains)| {
                    let sorted_chains = chains
                        .iter()
                        .map(|(address, config)| (*address, config))
                        .collect();
                    (*idx, sorted_chains)
                })
                .collect();
            sorted.serialize(serializer)
        }
    }
}

/// JSON form of one per-chain-asset `AssetConfig` entry of an `AssetConfigMap`.
#[messages_common::response_schema_fields]
#[derive(Serialize, Deserialize, Debug, ToSchema)]
#[schema(as = AssetConfig)]
pub struct AssetConfigJSON {
    /// Raw 32-byte address, hex encoded. The chain is part of the enclosing map key.
    #[schema(example = "62622e77d1349face943c6e7d5c01c61465fe1dc000000000000000000000000")]
    pub address: String,
    /// Admission cap as a base-10 U256 string, in token units at 18 decimals.
    /// Deposits always credit a token balance in the Funding account; an admission exceeding
    /// this cap is refused whole.
    #[schema(example = "1000000000000")]
    pub admission_cap: String,
    /// Admission cap per one-hour window, in token units at 18 decimals.
    /// An over-cap admission is refused whole, as with `admission_cap`.
    #[schema(example = "100000000000")]
    pub admission_cap_1hr: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloy_primitives::address;
    use shared_messages::ChainId;

    /// The address used across JSON deserialization tests:
    /// 0x62622e77d1349face943c6e7d5c01c61465fe1dc on EVM chain 11155111 (Sepolia).
    const TEST_ADDR_JSON: &str =
        "62622e77d1349face943c6e7d5c01c61465fe1dc000000000000000000000000@000000000100aa36a7";

    #[test]
    fn test_asset_config_to_json() {
        let json = serde_json::json!({
            "admission_cap": "1500000",
            "address": TEST_ADDR_JSON,
            "admission_cap_1hr": "2500000",
            "min_weight": "2"
        });
        let cfg: AssetConfig = serde_json::from_value(json).unwrap();
        let cfg_str = serde_json::to_string(&cfg).unwrap();
        assert!(cfg_str.contains("1500000"));
        assert!(cfg_str.contains("2500000"));

        let cfg_after_roundtrip: AssetConfig = serde_json::from_str(&cfg_str).unwrap();
        assert_eq!(cfg, cfg_after_roundtrip);
    }

    #[test]
    fn test_asset_config_from_json_decimal_u256() {
        let json = serde_json::json!({
            "admission_cap": "10000",
            "address": TEST_ADDR_JSON,
            "admission_cap_1hr": "100",
            "min_weight": "1"
        });
        let cfg: AssetConfig = serde_json::from_value(json).unwrap();
        assert_eq!(cfg.admission_cap, U256::from(10000));
        assert_eq!(cfg.admission_cap_1hr, U256::from(100));
        assert_eq!(cfg.min_weight, U256::from(1));
    }

    #[test]
    fn test_asset_config_map_binary_roundtrip() {
        let mut inner_map = IndexMap::new();
        let chain_id = ChainId::evm(11155111u64);
        let addr = address!("62622e77d1349face943c6e7d5c01c61465fe1dc");
        let asset_address = AssetAddress::from_evm(addr, chain_id.vm_id());

        let asset = AssetConfig {
            admission_cap: U256::from(10),
            address: asset_address,
            admission_cap_1hr: U256::from(2),
            min_weight: U256::from(123456789),
        };

        inner_map.insert(asset_address, asset);

        let mut inner = IndexMap::new();
        inner.insert(0u64, inner_map);

        let original = AssetConfigMap(inner);

        let binary = bincode::serialize(&original).expect("Binary serialization should succeed");
        let deserialized: AssetConfigMap =
            bincode::deserialize(&binary).expect("Binary deserialization should succeed");

        assert_eq!(original, deserialized);
    }

    #[test]
    fn asset_config_map_binary_deserialize_defers_validation_to_apply() {
        let chain_id = ChainId::evm(11155111u64);
        let addr = address!("62622e77d1349face943c6e7d5c01c61465fe1dc");
        let asset_address = AssetAddress::from_evm(addr, chain_id.vm_id());
        let asset = AssetConfig {
            admission_cap: U256::from(10),
            address: asset_address,
            admission_cap_1hr: U256::from(2),
            min_weight: U256::ZERO,
        };
        let mut first = IndexMap::new();
        first.insert(asset_address, asset.clone());
        let mut second = IndexMap::new();
        second.insert(asset_address, asset);
        let mut inner = IndexMap::new();
        inner.insert(0u64, first);
        inner.insert(1u64, second);
        let original = AssetConfigMap(inner);

        let binary = bincode::serialize(&original).expect("serialize invalid legacy map");
        let deserialized: AssetConfigMap =
            bincode::deserialize(&binary).expect("deserialize invalid legacy map");

        assert_eq!(original, deserialized);
        assert!(deserialized.validate().is_err());
    }
}
