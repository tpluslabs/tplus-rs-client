use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Value};

/// Parses `unset` (every optional field left out) as a `T` and checks that what `T` writes back is
/// exactly its schema's `required` keys, and that no key outside them is nullable.
pub(crate) fn assert_schema_matches_wire<
    T: Serialize + DeserializeOwned + utoipa::PartialSchema,
>(
    unset: Value,
) {
    let name = std::any::type_name::<T>();
    let parsed: T = serde_json::from_value(unset).unwrap();
    let mut written: Vec<String> = serde_json::to_value(&parsed)
        .unwrap()
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    let schema = serde_json::to_value(T::schema()).unwrap();
    let mut required: Vec<String> = serde_json::from_value(schema["required"].clone()).unwrap();
    written.sort();
    required.sort();
    assert_eq!(written, required, "{name}");

    for (field, property) in schema["properties"].as_object().unwrap() {
        let allows_null = property["type"]
            .as_array()
            .is_some_and(|types| types.contains(&json!("null")))
            || property["oneOf"]
                .as_array()
                .is_some_and(|variants| variants.contains(&json!({"type": "null"})));
        assert!(required.contains(field) || !allows_null, "{name}.{field}");
    }
}
