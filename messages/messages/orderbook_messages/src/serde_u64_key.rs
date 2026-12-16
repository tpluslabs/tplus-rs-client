use indexmap::IndexMap;
use serde::ser::SerializeMap;
use serde::{Deserialize, Serialize};

/// Serialize an `IndexMap<u64, V>` with stringified keys (required for JSON map keys).
pub fn serialize<S, V>(map: &IndexMap<u64, V>, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
    V: Serialize,
{
    let mut ser_map = serializer.serialize_map(Some(map.len()))?;
    let mut entries: Vec<_> = map.iter().collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));
    for (k, v) in entries {
        ser_map.serialize_entry(&k.to_string(), v)?;
    }
    ser_map.end()
}

/// Deserialize an `IndexMap<u64, V>` from stringified keys.
pub fn deserialize<'de, D, V>(deserializer: D) -> Result<IndexMap<u64, V>, D::Error>
where
    D: serde::Deserializer<'de>,
    V: Deserialize<'de>,
{
    let string_map: IndexMap<String, V> = IndexMap::deserialize(deserializer)?;
    string_map
        .into_iter()
        .map(|(k, v)| {
            k.parse::<u64>()
                .map(|idx| (idx, v))
                .map_err(serde::de::Error::custom)
        })
        .collect()
}
