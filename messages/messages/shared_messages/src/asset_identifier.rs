use crate::chainaddress::ChainAddress;
use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use std::any::type_name;
use std::fmt;
use std::fmt::Display;
use std::hash::{Hash, Hasher};
use std::str::FromStr;

#[messages_common::wire_codec]
#[derive(Debug, Copy, Clone, Ord, Eq, PartialEq, PartialOrd)]
pub enum AssetIdentifier {
    #[musli(name = 0)]
    Index(u64),
    #[musli(name = 1)]
    Address(AssetAddress),
}

// Tag bytes written first by the `Hash` impl below; `AssetIdentifierHasher`
// dispatches on them, so the two must stay in sync.
const INDEX_HASH_TAG: u8 = 0;
const ADDRESS_HASH_TAG: u8 = 1;

impl Hash for AssetIdentifier {
    fn hash<H: Hasher>(&self, state: &mut H) {
        match self {
            AssetIdentifier::Index(idx) => {
                state.write_u8(INDEX_HASH_TAG);
                state.write_u64(*idx);
            }
            AssetIdentifier::Address(addr) => {
                state.write_u8(ADDRESS_HASH_TAG);
                addr.hash(state);
            }
        }
    }
}

impl utoipa::PartialSchema for AssetIdentifier {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
        utoipa::openapi::schema::ObjectBuilder::new()
            .schema_type(utoipa::openapi::schema::SchemaType::new(
                utoipa::openapi::schema::Type::String,
            ))
            .description(Some(
                "Asset identifier — either a numeric index (e.g. \"200\") or a hex address@chain pair",
            ))
            .examples([serde_json::json!("200")])
            .into()
    }
}

impl utoipa::ToSchema for AssetIdentifier {
    fn name() -> std::borrow::Cow<'static, str> {
        std::borrow::Cow::Borrowed("AssetIdentifier")
    }
}

impl AssetIdentifier {
    pub const USD_INDEX: AssetIndex = 0;
    pub const USD: Self = Self::Index(Self::USD_INDEX);
}

pub type AssetIndex = u64;
pub type AssetAddress = ChainAddress;

#[derive(Serialize, Deserialize)]
enum AssetIdentifierRepr {
    Index(u64),
    Address(AssetAddress),
}

impl From<AssetIdentifierRepr> for AssetIdentifier {
    fn from(r: AssetIdentifierRepr) -> Self {
        match r {
            AssetIdentifierRepr::Index(i) => AssetIdentifier::Index(i),
            AssetIdentifierRepr::Address(a) => AssetIdentifier::Address(a),
        }
    }
}

impl<'de> Deserialize<'de> for AssetIdentifier {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct AssetIdentifierVisitor;

        impl<'de> Visitor<'de> for AssetIdentifierVisitor {
            type Value = AssetIdentifier;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a string or enum variant for AssetIdentifier")
            }

            fn visit_str<E>(self, s: &str) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                AssetIdentifier::from_str(s).map_err(E::custom)
            }

            fn visit_map<M>(self, map: M) -> Result<Self::Value, M::Error>
            where
                M: MapAccess<'de>,
            {
                let repr =
                    AssetIdentifierRepr::deserialize(de::value::MapAccessDeserializer::new(map))?;
                Ok(repr.into())
            }
        }

        let is_json = type_name::<D>().contains("serde_json::");

        if is_json {
            deserializer.deserialize_any(AssetIdentifierVisitor)
        } else {
            let repr = AssetIdentifierRepr::deserialize(deserializer)?;
            Ok(repr.into())
        }
    }
}

impl Serialize for AssetIdentifier {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let is_json = type_name::<S>().contains("serde_json::");
        if is_json {
            serializer.serialize_str(&self.to_string())
        } else {
            match self {
                AssetIdentifier::Index(i) => AssetIdentifierRepr::Index(*i),
                AssetIdentifier::Address(a) => AssetIdentifierRepr::Address(*a),
            }
            .serialize(serializer)
        }
    }
}

impl FromStr for AssetIdentifier {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if let Ok(idx) = u64::from_str(s) {
            return Ok(AssetIdentifier::Index(idx));
        }

        AssetAddress::from_str(s).map(AssetIdentifier::Address)
    }
}

impl From<u64> for AssetIdentifier {
    fn from(idx: u64) -> Self {
        AssetIdentifier::Index(idx)
    }
}

impl Display for AssetIdentifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let str = match self {
            AssetIdentifier::Index(idx) => idx.to_string(),
            AssetIdentifier::Address(addr) => {
                format!("{}@{}", hex::encode(addr.address), hex::encode(addr.chain))
            }
        };
        write!(f, "{}", str)
    }
}

/// Serde for an `AssetAddress` field in the `AssetIdentifier::Address` encoding.
pub mod address_as_asset_identifier {
    use super::{AssetAddress, AssetIdentifier};
    use serde::de::Error as DeError;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S>(address: &AssetAddress, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        AssetIdentifier::Address(*address).serialize(serializer)
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<AssetAddress, D::Error>
    where
        D: Deserializer<'de>,
    {
        match AssetIdentifier::deserialize(deserializer)? {
            AssetIdentifier::Address(address) => Ok(address),
            AssetIdentifier::Index(index) => Err(D::Error::custom(format!(
                "expected an asset address, got asset index {index}"
            ))),
        }
    }
}
