use rust_decimal::Decimal;
use serde::de::{SeqAccess, Visitor};
use serde::{Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::fmt;

pub fn map_as_vec<S, K, V>(map: &BTreeMap<K, V>, serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
    K: Serialize,
    V: Serialize,
{
    let mut vec = Vec::with_capacity(map.len());
    vec.extend(map.iter());
    vec.serialize(serializer)
}

pub fn map_as_vec_rev<S, K, V>(map: &BTreeMap<K, V>, serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
    K: Serialize,
    V: Serialize,
{
    let mut vec = Vec::with_capacity(map.len());
    vec.extend(map.iter().rev());
    vec.serialize(serializer)
}

pub fn map_from_vec<'de, D>(deserializer: D) -> Result<BTreeMap<Decimal, Decimal>, D::Error>
where
    D: Deserializer<'de>,
{
    struct LevelVisitor;

    impl<'de> Visitor<'de> for LevelVisitor {
        type Value = BTreeMap<Decimal, Decimal>;

        fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
            formatter.write_str("a sequence of [price, quantity] arrays")
        }

        fn visit_seq<A>(self, mut seq: A) -> Result<BTreeMap<Decimal, Decimal>, A::Error>
        where
            A: SeqAccess<'de>,
        {
            let mut levels = Vec::new();
            while let Some(inner) = seq.next_element::<[Decimal; 2]>()? {
                levels.push((inner[0], inner[1]));
            }
            Ok(levels.into_iter().collect())
        }
    }

    deserializer.deserialize_seq(LevelVisitor)
}
