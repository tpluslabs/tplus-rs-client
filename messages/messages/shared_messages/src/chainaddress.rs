use crate::chainid::{ChainId, ChainIdentifiable, ChainRoute};
use alloy_primitives::hex;
use alloy_primitives::{Address, ChainId as AlloyChainId};
use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use std::any::type_name;
use std::fmt;
use std::fmt::Display;
use std::str::FromStr;
use utoipa::ToSchema;

/// A raw on-chain address as a 32-byte array.
pub type Address32 = [u8; 32];

#[messages_common::wire_codec]
#[derive(Debug, Copy, Clone, Ord, Eq, Hash, PartialEq, PartialOrd, ToSchema)]
pub struct ChainAddress {
    #[schema(value_type = [u8; 32])]
    #[musli(name = 0, bytes)]
    pub address: Address32,
    #[musli(name = 1)]
    pub chain: [u8; 9],
}

impl ChainAddress {
    pub const ZERO: Self = ChainAddress {
        address: [0u8; 32],
        chain: [0u8; 9],
    };

    pub fn new(address: [u8; 32], chain: ChainId) -> ChainAddress {
        Self {
            address,
            chain: chain.to_be_bytes(),
        }
    }

    pub fn from_evm(address: Address, chain: AlloyChainId) -> ChainAddress {
        let mut addr_bytes32 = [0u8; 32];
        let addr_bytes20: &[u8; 20] = address.as_ref();
        addr_bytes32[..20].copy_from_slice(addr_bytes20);

        ChainAddress {
            address: addr_bytes32,
            chain: ChainId::evm(chain).to_be_bytes(),
        }
    }

    pub fn chain(&self) -> ChainId {
        self.chain.into()
    }

    pub fn evm_address(&self) -> anyhow::Result<Address> {
        to_evm_address(&self.address)
    }

    /// couples the chain and address into a single vector to uniquely identify both characteristics.
    pub fn as_full_payload(&self) -> Vec<u8> {
        [self.chain.as_slice(), self.address.as_slice()].concat()
    }
}

/// An optional [`Address32`] as hex for humans, and as its raw bytes on the wire and in bincode.
pub mod opt_address32_hex {
    use super::Address32;
    use alloy_primitives::hex;
    use serde::de::Error as DeError;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S>(address: &Option<Address32>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        if !serializer.is_human_readable() {
            return address.serialize(serializer);
        }

        match address {
            Some(address) => serializer.serialize_some(&hex::encode(address)),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Option<Address32>, D::Error>
    where
        D: Deserializer<'de>,
    {
        if !deserializer.is_human_readable() {
            return Option::deserialize(deserializer);
        }

        Option::<String>::deserialize(deserializer)?
            .map(|encoded| {
                hex::decode(&encoded)
                    .map_err(D::Error::custom)?
                    .try_into()
                    .map_err(|_| D::Error::custom("expected 32 bytes"))
            })
            .transpose()
    }
}

pub fn to_evm_address(address: &Address32) -> anyhow::Result<Address> {
    if !address[20..].iter().all(|b| *b == 0) {
        anyhow::bail!("Invalid address: upper 12 bytes must be zero");
    }

    Ok(Address::from_slice(&address[..20]))
}

impl Default for ChainAddress {
    fn default() -> Self {
        Self::ZERO
    }
}

impl ChainIdentifiable for ChainAddress {
    fn chain_id(&self) -> ChainId {
        self.chain()
    }

    fn matches_chain(&self, routing_id: ChainRoute, vm_id: u64) -> bool {
        self.chain().matches_chain(routing_id, vm_id)
    }
}

impl<'de> Deserialize<'de> for ChainAddress {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct ChainAddressVisitor;

        impl<'de> Visitor<'de> for ChainAddressVisitor {
            type Value = ChainAddress;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a string or enum variant for ChainAddress")
            }

            fn visit_str<E>(self, s: &str) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                ChainAddress::from_str(s).map_err(E::custom)
            }

            fn visit_map<M>(self, map: M) -> Result<Self::Value, M::Error>
            where
                M: MapAccess<'de>,
            {
                let repr =
                    ChainAddressRepr::deserialize(de::value::MapAccessDeserializer::new(map))?;
                repr.try_into().map_err(serde::de::Error::custom)
            }
        }

        let is_json = type_name::<D>().contains("serde_json::");

        if is_json {
            deserializer.deserialize_any(ChainAddressVisitor)
        } else {
            let repr = ChainAddressRepr::deserialize(deserializer)?;
            Ok(repr.try_into().map_err(serde::de::Error::custom)?)
        }
    }
}

impl Serialize for ChainAddress {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let is_json = type_name::<S>().contains("serde_json::");
        if is_json {
            serializer.serialize_str(&self.to_string())
        } else {
            ChainAddressRepr {
                address: hex::encode(self.address),
                chain: hex::encode(self.chain),
            }
            .serialize(serializer)
        }
    }
}

impl FromStr for ChainAddress {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let parts: Vec<&str> = s.split('@').collect();
        if parts.len() != 2 {
            return Err(anyhow::anyhow!("Invalid chain address: {}", s));
        }

        // Decode address (can be shorter than 32 bytes, right-pad)
        let addr_bytes =
            hex::decode(parts[0]).map_err(|e| anyhow::anyhow!("Invalid address hex: {}", e))?;

        if addr_bytes.len() > 32 {
            return Err(anyhow::anyhow!(
                "Address too long: {} bytes",
                addr_bytes.len()
            ));
        }

        let mut address = [0u8; 32];
        address[..addr_bytes.len()].copy_from_slice(&addr_bytes);

        // Decode chain (must be exactly 9 bytes)
        let chain_bytes =
            hex::decode(parts[1]).map_err(|e| anyhow::anyhow!("Invalid chain hex: {}", e))?;
        if chain_bytes.len() != 9 {
            return Err(anyhow::anyhow!(
                "Chain must be exactly 9 bytes (1 tag + 8 id), got {}",
                chain_bytes.len()
            ));
        }

        let routing_id = chain_bytes[0];
        let mut vm_id = [0u8; 8];
        vm_id.copy_from_slice(&chain_bytes[1..]);

        Ok(ChainAddress::new(address, ChainId::new(routing_id, vm_id)))
    }
}

impl Display for ChainAddress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let str = format!("{}@{}", hex::encode(self.address), hex::encode(self.chain));
        write!(f, "{}", str)
    }
}

#[derive(Serialize, Deserialize)]
struct ChainAddressRepr {
    pub address: String,
    pub chain: String,
}

impl TryFrom<ChainAddressRepr> for ChainAddress {
    type Error = anyhow::Error;

    fn try_from(repr: ChainAddressRepr) -> anyhow::Result<Self> {
        // Decode address.
        let addr_bytes = hex::decode(repr.address)?;
        if addr_bytes.len() != 32 {
            anyhow::bail!("Expected 32 bytes for address, got {}", addr_bytes.len());
        }
        let mut address = [0u8; 32];
        address.copy_from_slice(&addr_bytes);

        // Decode chain as 9-byte hex string.
        let chain_bytes = hex::decode(repr.chain)?;
        if chain_bytes.len() != 9 {
            anyhow::bail!(
                "Expected 9 bytes for chain (tag + id), got {}",
                chain_bytes.len()
            );
        }

        let chain_id = ChainId::from(<[u8; 9]>::try_from(chain_bytes.as_slice())?);
        Ok(Self {
            address,
            chain: chain_id.to_be_bytes(),
        })
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use alloy_primitives::address;

    #[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
    struct Holder {
        #[serde(default, with = "opt_address32_hex")]
        provider: Option<Address32>,
    }

    #[test]
    fn test_evm_address() {
        let address = address!("000000000000000000000000000000000000dead");
        let chain_address = ChainAddress::from_evm(address, 31337);
        let actual = chain_address.evm_address().unwrap();
        assert_eq!(actual, address);
    }

    #[test]
    fn test_opt_address32_hex_round_trips_json_and_leaves_bincode_alone() {
        let holder = Holder {
            provider: Some([0xEE; 32]),
        };

        assert_eq!(
            serde_json::to_string(&holder).unwrap(),
            format!(r#"{{"provider":"{}"}}"#, "ee".repeat(32))
        );
        assert_eq!(
            serde_json::from_str::<Holder>(&serde_json::to_string(&holder).unwrap()).unwrap(),
            holder
        );
        assert_eq!(
            bincode::serialize(&holder).unwrap(),
            [vec![1], vec![0xEE; 32]].concat()
        );
    }

    #[test]
    fn test_opt_address32_hex_rejects_hex_that_is_not_an_address() {
        let empty = Holder { provider: None };

        assert_eq!(
            serde_json::to_string(&empty).unwrap(),
            r#"{"provider":null}"#
        );
        assert_eq!(serde_json::from_str::<Holder>(r#"{}"#).unwrap(), empty);
        assert!(serde_json::from_str::<Holder>(r#"{"provider":"eeee"}"#).is_err());
        assert!(serde_json::from_str::<Holder>(r#"{"provider":"zz"}"#).is_err());
    }
}
