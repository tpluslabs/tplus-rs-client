use rust_decimal::Decimal;
use serde::de::{SeqAccess, Visitor};
use serde::ser::SerializeSeq;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::cmp::Ordering;
use std::fmt;
use utoipa::ToSchema;

#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct JsonPriceLevelUpdated {
    #[musli(name = 0)]
    #[serde(
        serialize_with = "serialize_bid_levels",
        deserialize_with = "deserialize_levels"
    )]
    #[schema(value_type = [(String, String)], example = "[[\"0.00400000\",\"0.00100000\"], [\"0.00300000\",\"0.00200000\"]]")]
    /// Changed bid levels as `[price, quantity]` decimal-string pairs, highest price first. A zero
    /// quantity removes the level. Empty when `reset` is true.
    pub bids: Vec<JsonLevel>,

    #[musli(name = 1)]
    #[serde(
        serialize_with = "serialize_ask_levels",
        deserialize_with = "deserialize_levels"
    )]
    #[schema(value_type = [(String, String)], example = "[[\"0.00500000\",\"0.00100000\"]]")]
    /// Changed ask levels as `[price, quantity]` decimal-string pairs, lowest price first. A zero
    /// quantity removes the level. Empty when `reset` is true.
    pub asks: Vec<JsonLevel>,

    #[musli(name = 2)]
    pub sequence_number: u64,

    /// The book was replaced: drop every level held for the market and fetch
    /// the full depth again. A reset carries no levels.
    #[musli(name = 3, default)]
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reset: bool,

    /// The depth this update builds may not reflect the book: present when
    /// true, omitted otherwise, as `reset` is. A reset replaces the depth whole
    /// and clears this; until then, treat the depth as unreliable.
    #[musli(name = 4, default)]
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stale: bool,

    /// When the orderbook last changed a level of the book that this depth
    /// describes, on the orderbook's clock, in nanoseconds since the Unix
    /// epoch: the orderbook's time of the last update applied. It moves
    /// without a level in the frame when a level changed and changed back.
    /// Null while no book is held.
    #[musli(name = 5, default, skip_encoding_if = Option::is_none)]
    #[serde(default)]
    #[schema(example = 1750146943123456789u64)]
    pub timestamp_ns: Option<u64>,

    /// `timestamp_ns` in milliseconds.
    #[musli(name = 6, default, skip_encoding_if = Option::is_none)]
    #[serde(default)]
    #[schema(example = 1750146943123u64)]
    pub timestamp_ms: Option<u64>,
}

#[messages_common::wire_codec]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonLevel {
    #[musli(name = 0)]
    pub price: Decimal,
    #[musli(name = 1)]
    pub quantity: Decimal,
}

pub fn serialize_bid_levels<S>(levels: &Vec<JsonLevel>, serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    serialize_sorted_levels(levels, serializer, |a, b| b.price.cmp(&a.price))
}

pub fn serialize_ask_levels<S>(levels: &Vec<JsonLevel>, serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    serialize_sorted_levels(levels, serializer, |a, b| a.price.cmp(&b.price))
}

fn serialize_sorted_levels<S, F>(
    levels: &Vec<JsonLevel>,
    serializer: S,
    compare: F,
) -> Result<S::Ok, S::Error>
where
    S: Serializer,
    F: Fn(&JsonLevel, &JsonLevel) -> Ordering,
{
    let mut sorted = levels.clone();
    sorted.sort_by(compare);
    let mut seq = serializer.serialize_seq(Some(sorted.len()))?;
    for level in &sorted {
        seq.serialize_element(&[level.price, level.quantity])?;
    }
    seq.end()
}

pub fn deserialize_levels<'de, D>(deserializer: D) -> Result<Vec<JsonLevel>, D::Error>
where
    D: Deserializer<'de>,
{
    struct LevelVisitor;

    impl<'de> Visitor<'de> for LevelVisitor {
        type Value = Vec<JsonLevel>;

        fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
            formatter.write_str("a sequence of [price, quantity] arrays")
        }

        fn visit_seq<A>(self, mut seq: A) -> Result<Vec<JsonLevel>, A::Error>
        where
            A: SeqAccess<'de>,
        {
            let mut levels = Vec::new();
            while let Some(inner) = seq.next_element::<[Decimal; 2]>()? {
                levels.push(JsonLevel {
                    price: inner[0],
                    quantity: inner[1],
                });
            }
            Ok(levels)
        }
    }

    deserializer.deserialize_seq(LevelVisitor)
}
