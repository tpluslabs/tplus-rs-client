use alloy_primitives::U256;
use alloy_primitives::hex;
use serde::de::{MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::array::TryFromSliceError;
use std::fmt;
use std::fmt::{Debug, Display};

#[derive(strum_macros::FromRepr, strum_macros::IntoStaticStr)]
#[strum(serialize_all = "kebab-case")]
#[repr(u8)]
pub enum ChainRoute {
    EVM = 0,
    SOLANA = 1,
    BITCOIN = 2,
}

#[derive(Debug, Clone, Copy, strum_macros::FromRepr, strum_macros::IntoStaticStr)]
#[strum(serialize_all = "kebab-case")]
#[repr(u64)]
pub enum EvmChain {
    EthereumMainnet = 1,
    MonadMainnet = 143,
    MonadTestnet = 10143,
    ArbitrumOne = 42161,
    ArbitrumSepolia = 421614,
    Unichain = 130,
    BaseMainnet = 8453,
    Optimism = 10,
    BSC = 56,
    RobinhoodMainnet = 4663,
    RobinhoodTestnet = 46630,
    AnvilLocal = 31337,
}

pub trait ChainIdentifiable {
    fn chain_id(&self) -> ChainId;

    fn matches_chain(&self, routing_id: ChainRoute, vm_id: u64) -> bool;
}

/// Chain ID type with the encoded chain ID.
#[derive(PartialEq, Eq, Clone, Copy, Hash)]
pub struct ChainId {
    /// The identifier routing to the chain-type, e.g. 0 means EVM, 1 Solana.
    /// The routing ID is controlled by tplus.
    pub routing_id: u8,

    /// The virtual machine chain ID; the ID of the VM executing the code e.g. Ethereum is 1
    /// and Arbitrum is 42161 (when routing is 0).
    pub vm_id: [u8; 8],
}

impl<M> ::messages_common::musli::Encode<M> for ChainId {
    type Encode = Self;
    const IS_BITWISE_ENCODE: bool = false;

    #[inline]
    fn encode<E>(&self, encoder: E) -> Result<(), E::Error>
    where
        E: ::messages_common::musli::Encoder<Mode = M>,
    {
        encoder.encode_array(&self.to_be_bytes())
    }

    #[inline]
    fn as_encode(&self) -> &Self::Encode {
        self
    }
}

impl<'de, M, A> ::messages_common::musli::Decode<'de, M, A> for ChainId
where
    A: ::messages_common::musli::Allocator,
{
    const IS_BITWISE_DECODE: bool = false;

    #[inline]
    fn decode<D>(decoder: D) -> Result<Self, D::Error>
    where
        D: ::messages_common::musli::Decoder<'de, Mode = M, Allocator = A>,
    {
        Ok(Self::from(decoder.decode_array::<9>()?))
    }
}

// Hand-written: a named-field struct takes no container `value_type`, and its JSON form is a string.
impl utoipa::PartialSchema for ChainId {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
        utoipa::openapi::schema::ObjectBuilder::new()
            .schema_type(utoipa::openapi::schema::SchemaType::new(
                utoipa::openapi::schema::Type::String,
            ))
            .description(Some(
                "9-byte chain id as 18 hex characters: the routing id byte, then the 8-byte big-endian VM chain id",
            ))
            .examples([serde_json::json!("00000000000000a4b1")])
            .into()
    }
}

impl utoipa::ToSchema for ChainId {
    fn name() -> std::borrow::Cow<'static, str> {
        std::borrow::Cow::Borrowed("ChainId")
    }
}

impl Ord for ChainId {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        match self.routing_id.cmp(&other.routing_id) {
            std::cmp::Ordering::Equal => self.vm_id.cmp(&other.vm_id),
            ord => ord,
        }
    }
}

impl PartialOrd for ChainId {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl ChainIdentifiable for ChainId {
    fn chain_id(&self) -> ChainId {
        *self
    }

    fn matches_chain(&self, routing_id: ChainRoute, vm_id: u64) -> bool {
        self.routing_id == routing_id as u8 && self.vm_id() == vm_id
    }
}

impl ChainId {
    pub const ETH: ChainId = Self::evm(EvmChain::EthereumMainnet as u64);

    pub fn new(routing_id: u8, vm_id: [u8; 8]) -> Self {
        Self { routing_id, vm_id }
    }

    pub const fn evm(identifier: u64) -> Self {
        Self {
            routing_id: 0,
            vm_id: identifier.to_be_bytes(),
        }
    }

    pub fn to_be_bytes(&self) -> [u8; 9] {
        let mut out = [0u8; 9];
        out[0] = self.routing_id;
        out[1..].copy_from_slice(&self.vm_id);
        out
    }

    pub fn vm_id(&self) -> u64 {
        u64::from_be_bytes(self.vm_id)
    }

    /// `"<route>:<vm id>"`, e.g. `evm:42161`; the numeric routing id when the route is unknown.
    pub fn readable_id(&self) -> String {
        match ChainRoute::from_repr(self.routing_id) {
            Some(route) => format!("{}:{}", <&str>::from(route), self.vm_id()),
            None => format!("{}:{}", self.routing_id, self.vm_id()),
        }
    }

    /// Name of a known EVM chain, e.g. `arbitrum-one`.
    pub fn name(&self) -> Option<&'static str> {
        if self.routing_id != ChainRoute::EVM as u8 {
            return None;
        }
        EvmChain::from_repr(self.vm_id()).map(Into::into)
    }
}

impl Debug for ChainId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.routing_id, u64::from_be_bytes(self.vm_id))
    }
}

impl Display for ChainId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let bytes = self.to_be_bytes();
        write!(f, "{}", hex::encode(bytes))
    }
}

impl From<(u8, u64)> for ChainId {
    fn from(value: (u8, u64)) -> Self {
        Self::new(value.0, value.1.to_be_bytes())
    }
}

impl From<[u8; 9]> for ChainId {
    fn from(value: [u8; 9]) -> Self {
        let routing_id = value[0];
        let mut vm_id = [0u8; 8];
        vm_id.copy_from_slice(&value[1..]);
        ChainId::new(routing_id, vm_id)
    }
}
impl From<(u8, U256)> for ChainId {
    fn from(value: (u8, U256)) -> Self {
        let bytes: [u8; 32] = value.1.to_be_bytes();
        let mut buf = [0u8; 8];
        buf.copy_from_slice(&bytes[24..]);
        Self::new(value.0, buf)
    }
}

impl TryFrom<String> for ChainId {
    type Error = anyhow::Error;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        let val = value.strip_prefix("0x").unwrap_or(&value);
        let bytes = hex::decode(val)?;

        if bytes.len() != 9 {
            anyhow::bail!("Invalid length")
        }

        Ok(Self {
            routing_id: bytes[0],
            vm_id: bytes[1..].try_into()?,
        })
    }
}

impl TryFrom<Vec<u8>> for ChainId {
    type Error = TryFromSliceError;

    fn try_from(value: Vec<u8>) -> Result<Self, Self::Error> {
        let slice: &[u8; 9] = value.as_slice().try_into()?;

        let routing_id = slice[0];
        let mut vm_id = [0u8; 8];
        vm_id.copy_from_slice(&slice[1..]);

        Ok(ChainId::new(routing_id, vm_id))
    }
}

impl<'de> Deserialize<'de> for ChainId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        if !deserializer.is_human_readable() {
            let (routing_id, vm_id): (u8, [u8; 8]) = Deserialize::deserialize(deserializer)?;

            let res = ChainId::new(routing_id, vm_id);
            return Ok(res);
        }

        // Human-readable formats (JSON, etc.)
        struct ChainIdVisitor;

        impl<'de> Visitor<'de> for ChainIdVisitor {
            type Value = ChainId;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("ChainId as string, array, or object")
            }

            fn visit_str<E>(self, s: &str) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                let bytes = hex::decode(s.strip_prefix("0x").unwrap_or(s)).map_err(E::custom)?;

                if bytes.len() > 9 {
                    return Err(E::custom("chain ID too long"));
                }

                let mut padded = [0u8; 9];
                padded[9 - bytes.len()..].copy_from_slice(&bytes);

                Ok(ChainId::new(padded[0], padded[1..].try_into().unwrap()))
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                let mut buf = [0u8; 9];
                let mut len = 0;

                while let Some(b) = seq.next_element::<u8>()? {
                    if len == 9 {
                        return Err(serde::de::Error::invalid_length(
                            len + 1,
                            &"at most 9 bytes",
                        ));
                    }
                    buf[len] = b;
                    len += 1;
                }

                let mut padded = [0u8; 9];
                padded[9 - len..].copy_from_slice(&buf[..len]);

                Ok(ChainId::new(padded[0], padded[1..].try_into().unwrap()))
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut routing_id = None;
                let mut vm_id = None;

                while let Some(key) = map.next_key::<&str>()? {
                    match key {
                        "routing_id" => routing_id = Some(map.next_value()?),
                        "vm_id" => {
                            let v: u64 = map.next_value()?;
                            vm_id = Some(v.to_be_bytes());
                        }
                        _ => {
                            let _: serde::de::IgnoredAny = map.next_value()?;
                        }
                    }
                }

                Ok(ChainId::new(
                    routing_id.ok_or_else(|| serde::de::Error::missing_field("routing_id"))?,
                    vm_id.ok_or_else(|| serde::de::Error::missing_field("vm_id"))?,
                ))
            }
        }

        deserializer.deserialize_any(ChainIdVisitor)
    }
}

impl Serialize for ChainId {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        if serializer.is_human_readable() {
            let hex = hex::encode(self.to_be_bytes()).to_string();
            serializer.serialize_str(&hex)
        } else {
            (self.routing_id, self.vm_id).serialize(serializer)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Serialize;

    #[messages_common::wire_codec]
    #[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
    struct Test {
        #[musli(name = 0)]
        chain: ChainId,
    }

    #[test]
    fn test_json() {
        let expected = Test {
            chain: ChainId::new(0, 1_u64.to_be_bytes()),
        };
        assert_eq!(
            serde_json::from_str::<Test>(r#"{"chain": {"vm_id": 1, "routing_id": 0}}"#).unwrap(),
            expected
        );
        assert_eq!(
            serde_json::from_str::<Test>(r#"{"chain": "0x000000000000000001"}"#).unwrap(),
            expected
        );
        assert_eq!(
            serde_json::from_str::<Test>(r#"{"chain": "000000000000000001"}"#).unwrap(),
            expected
        );
        assert_eq!(
            serde_json::from_str::<Test>(r#"{"chain": [0, 0, 0, 0, 0, 0, 0, 0, 1]}"#).unwrap(),
            expected
        );

        let to_json = serde_json::to_string(&expected).unwrap();
        let expected = r#"{"chain":"000000000000000001"}"#;
        assert_eq!(to_json, expected);
    }

    #[test]
    fn test_name_of_robinhood_chains() {
        assert_eq!(ChainId::evm(4663).name(), Some("robinhood-mainnet"));
        assert_eq!(ChainId::evm(46630).name(), Some("robinhood-testnet"));
        assert_eq!(ChainId::evm(4663).to_string(), "000000000000001237");
        assert_eq!(ChainId::evm(46630).to_string(), "00000000000000b626");
    }

    #[test]
    fn test_musli_wire() {
        let expected = Test {
            chain: (0, 11155111_u64).into(),
        };
        assert_eq!(
            messages_common::musli_wire::from_slice::<Test>(
                &messages_common::musli_wire::to_vec(&expected).unwrap()
            )
            .unwrap(),
            expected
        );
    }

    #[test]
    fn test_messagepack() {
        let expected = Test {
            chain: (0, 11155111_u64).into(),
        };
        assert_eq!(
            rmp_serde::from_slice::<Test>(&rmp_serde::to_vec_named(&expected).unwrap()).unwrap(),
            expected
        );
    }
}
