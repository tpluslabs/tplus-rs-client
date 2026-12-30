use ruint::aliases::U256;
use serde::de::{self, Deserialize, Visitor};
use serde::{Deserializer, Serialize, Serializer};
use std::fmt;

/// `serde_json`'s marker key for an `arbitrary_precision` number.
const ARBITRARY_PRECISION_TOKEN: &str = "$serde_json::private::Number";

/// A max U256 is 78 digits, so bound what a rejection repeats into errors and logs.
const MAX_ERROR_VALUE_LEN: usize = 80;

fn truncate_for_error(value: &str) -> String {
    match value.char_indices().nth(MAX_ERROR_VALUE_LEN) {
        Some((end, _)) => format!("{:?}…", &value[..end]),
        None => format!("{value:?}"),
    }
}

/// Canonical base-10 form: `0` or a leading nonzero digit followed by digits.
fn parse_canonical_decimal(value: &str) -> Result<U256, String> {
    if value.is_empty() {
        return Err("expected a base-10 integer string, got an empty string".to_string());
    }

    if !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!(
            "expected only base-10 digits, got {}",
            truncate_for_error(value)
        ));
    }

    if value.len() > 1 && value.starts_with('0') {
        return Err(format!(
            "expected no leading zeros, got {}",
            truncate_for_error(value)
        ));
    }

    U256::from_str_radix(value, 10)
        .map_err(|err| format!("{} is out of range: {err}", truncate_for_error(value)))
}

pub fn serialize<S>(value: &U256, serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    if serializer.is_human_readable() {
        serializer.serialize_str(&value.to_string())
    } else {
        value.serialize(serializer)
    }
}

struct U256Visitor;

impl<'de> Visitor<'de> for U256Visitor {
    type Value = U256;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        write!(
            formatter,
            "a canonical base-10 integer string, or a non-negative integer, within the U256 range"
        )
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        parse_canonical_decimal(value).map_err(E::custom)
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Self::Value, E> {
        Ok(U256::from(value))
    }

    fn visit_u128<E: de::Error>(self, value: u128) -> Result<Self::Value, E> {
        Ok(U256::from(value))
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Self::Value, E> {
        u64::try_from(value)
            .map(U256::from)
            .map_err(|_| E::custom(format!("expected a non-negative integer, got {value}")))
    }

    fn visit_i128<E: de::Error>(self, value: i128) -> Result<Self::Value, E> {
        u128::try_from(value)
            .map(U256::from)
            .map_err(|_| E::custom(format!("expected a non-negative integer, got {value}")))
    }

    /// `arbitrary_precision` hands a wide number to `visit_any` as a one-entry map of digits.
    fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let key: String = map
            .next_key()?
            .ok_or_else(|| de::Error::custom("expected an integer, got an empty map"))?;
        let value: String = map.next_value()?;
        if map.next_key::<String>()?.is_some() || key != ARBITRARY_PRECISION_TOKEN {
            return Err(de::Error::custom("expected an integer, got a map"));
        }

        parse_canonical_decimal(&value).map_err(de::Error::custom)
    }
}

// Only the human-readable branch may use `deserialize_any`: binary formats reject it.
pub fn deserialize<'de, D>(deserializer: D) -> Result<U256, D::Error>
where
    D: Deserializer<'de>,
{
    if deserializer.is_human_readable() {
        deserializer.deserialize_any(U256Visitor)
    } else {
        U256::deserialize(deserializer)
    }
}

pub mod option {
    use super::{U256, U256Visitor};
    use serde::de::{Deserialize, Deserializer, Error, Visitor};
    use serde::{Serialize, Serializer};
    use std::fmt;

    pub fn serialize<S>(value: &Option<U256>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match value {
            Some(inner) if serializer.is_human_readable() => {
                serializer.serialize_some(&inner.to_string())
            }
            _ => value.serialize(serializer),
        }
    }

    struct OptionalU256Visitor;

    impl<'de> Visitor<'de> for OptionalU256Visitor {
        type Value = Option<U256>;

        fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
            write!(
                formatter,
                "null or a canonical base-10 integer string within the U256 range"
            )
        }

        fn visit_none<E: Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E: Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_some<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
        where
            D: Deserializer<'de>,
        {
            deserializer.deserialize_any(U256Visitor).map(Some)
        }
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Option<U256>, D::Error>
    where
        D: Deserializer<'de>,
    {
        if deserializer.is_human_readable() {
            deserializer.deserialize_option(OptionalU256Visitor)
        } else {
            Option::<U256>::deserialize(deserializer)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quote::ToTokens;
    use serde::{Deserialize, Serialize};
    use std::path::Path;
    use syn::{Fields, Item, Type};

    type Aliases = std::collections::HashSet<String>;

    /// Hex on purpose: the EVM value is JSON-RPC spec, the rest never cross a user-facing boundary.
    const HEX_EXEMPT: &[&str] = &[
        "EvmChainTransaction.value",
        "XvmAllocationContribution.spot_balances",
        "ProtocolValues.netting_offset_usage",
        "ProtocolValues.total_collateralized",
        "ProtocolValues.total_trading_spot",
        "SignedU256::Negative.0",
        "SignedU256::Positive.0",
        "SlidingWindowAverage.entries",
        "SlidingWindowSumHelper.buckets",
        "MarginState.netting_allocations",
        "MarginState.noncollateralized",
        "MarginState.spot",
        "TradingAccountPatch.netting_allocations",
    ];

    #[derive(Serialize, Deserialize, Debug, PartialEq)]
    struct Wrapper {
        #[serde(with = "super")]
        v: U256,
    }

    #[derive(Serialize, Deserialize, Debug, PartialEq)]
    struct OptionalWrapper {
        #[serde(with = "super::option")]
        v: Option<U256>,
    }

    #[crate::user_facing_u256_fields]
    #[derive(Serialize, Deserialize, Debug, PartialEq)]
    struct MacroOptionalWrapper {
        v: Option<U256>,
        other: u64,
    }

    #[test]
    fn test_u256_fields_keeps_an_absent_option_optional() {
        let parsed: MacroOptionalWrapper = serde_json::from_str(r#"{"other":1}"#).expect("decode");
        assert_eq!(parsed.v, None);
    }

    #[test]
    fn test_option_matches_the_inner_encoding() {
        let cases = [
            (None, r#"{"v":null}"#),
            (Some(U256::ZERO), r#"{"v":"0"}"#),
            (
                Some(U256::MAX),
                concat!(
                    r#"{"v":"1157920892373161954235709850086879078532"#,
                    r#"69984665640564039457584007913129639935"}"#
                ),
            ),
        ];
        for (value, expected) in cases {
            let encoded = serde_json::to_string(&OptionalWrapper { v: value }).expect("encode");
            assert_eq!(encoded, expected);
            assert_eq!(
                serde_json::from_str::<OptionalWrapper>(&encoded)
                    .expect("decode")
                    .v,
                value
            );
        }
    }

    #[test]
    fn roundtrips_through_bincode() {
        // The failure mode was `deserialize_any` on a non-self-describing format.
        let cases = [
            U256::ZERO,
            U256::from(1u64),
            U256::from(500_000u64),
            U256::MAX,
        ];
        for value in cases {
            let wrapper = Wrapper { v: value };
            let bytes = bincode::serialize(&wrapper).expect("encode");
            let back: Wrapper = bincode::deserialize(&bytes).expect("decode");
            assert_eq!(back, wrapper);
        }
    }

    #[test]
    fn test_serialize_emits_canonical_decimal() {
        let cases = [
            (U256::ZERO, "0"),
            (U256::from(1_000_000u64), "1000000"),
            (
                U256::MAX,
                "115792089237316195423570985008687907853269984665640564039457584007913129639935",
            ),
        ];
        for (value, expected) in cases {
            let encoded = serde_json::to_string(&Wrapper { v: value }).expect("encode");
            assert_eq!(encoded, format!("{{\"v\":\"{expected}\"}}"));

            let back: Wrapper = serde_json::from_str(&encoded).expect("decode");
            assert_eq!(back.v, value);
        }
    }

    /// Clients that predate the string encoding still send JSON numbers; output stays canonical.
    #[test]
    fn test_deserialize_accepts_plain_integers() {
        for (json, expected) in [
            (r#"{"v":0}"#, U256::ZERO),
            (r#"{"v":1000000}"#, U256::from(1_000_000u64)),
            (r#"{"v":18446744073709551615}"#, U256::from(u64::MAX)),
            (
                r#"{"v":340282366920938463463374607431768211455}"#,
                U256::from(u128::MAX),
            ),
        ] {
            assert_eq!(
                serde_json::from_str::<Wrapper>(json).expect("decode").v,
                expected,
                "failed to decode {json}"
            );
        }
    }

    #[test]
    fn test_deserialize_rejects_noncanonical_json() {
        let cases = [
            r#"{"v":"0x10"}"#,
            r#"{"v":"de0b6b3a7640000"}"#,
            r#"{"v":"010"}"#,
            r#"{"v":"1_0"}"#,
            r#"{"v":" 1"}"#,
            r#"{"v":"-1"}"#,
            r#"{"v":"+1"}"#,
            r#"{"v":""}"#,
            r#"{"v":"115792089237316195423570985008687907853269984665640564039457584007913129639936"}"#,
            r#"{"v":-1}"#,
            r#"{"v":1.5}"#,
        ];
        for case in cases {
            assert!(
                serde_json::from_str::<Wrapper>(case).is_err(),
                "expected {case} to be rejected"
            );
        }
    }

    // A serde `U256` that misses this module silently ships alloy hex, so the whole message
    // tree is scanned here rather than trusting each struct to remember the attribute.

    fn derives_serde(attrs: &[syn::Attribute]) -> bool {
        attrs.iter().any(|attr| {
            attr.path().is_ident("derive") && {
                let text = render_attribute(attr);
                text.contains("Serialize") || text.contains("Deserialize")
            }
        })
    }

    fn render_attribute(attr: &syn::Attribute) -> String {
        attr.to_token_stream().to_string()
    }

    /// A struct opted in wholesale via the macro.
    fn has_u256_macro(attrs: &[syn::Attribute]) -> bool {
        attrs
            .iter()
            .any(|attr| render_attribute(attr).contains("user_facing_u256_fields"))
    }

    /// A field named its own encoding explicitly, whatever module it points at.
    fn has_explicit_serde_with(attrs: &[syn::Attribute]) -> bool {
        attrs.iter().any(names_a_serde_codec)
    }

    /// Keys only: a substring test also fires on `rename = "withdrawal_amount"`.
    fn names_a_serde_codec(attr: &syn::Attribute) -> bool {
        if !attr.path().is_ident("serde") {
            return false;
        }

        let mut found = false;
        let _ = attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("with")
                || meta.path.is_ident("serialize_with")
                || meta.path.is_ident("deserialize_with")
            {
                found = true;
            }
            if meta.input.peek(syn::Token![=]) {
                meta.value()?.parse::<syn::Expr>()?;
            }

            Ok(())
        });

        found
    }

    fn last_ident(ty: &Type) -> Option<String> {
        match ty {
            Type::Reference(reference) => last_ident(&reference.elem),
            Type::Path(path) => path.path.segments.last().map(|seg| seg.ident.to_string()),
            _ => None,
        }
    }

    fn names_u256(ident: &str, aliases: &Aliases) -> bool {
        ident == "U256" || aliases.contains(ident)
    }

    /// `U256` anywhere in the type, however deeply nested.
    fn holds_u256(ty: &Type, aliases: &Aliases) -> bool {
        match ty {
            Type::Reference(reference) => holds_u256(&reference.elem, aliases),
            Type::Array(array) => holds_u256(&array.elem, aliases),
            Type::Slice(slice) => holds_u256(&slice.elem, aliases),
            Type::Tuple(tuple) => tuple.elems.iter().any(|elem| holds_u256(elem, aliases)),
            Type::Path(path) => {
                let Some(segment) = path.path.segments.last() else {
                    return false;
                };
                if names_u256(&segment.ident.to_string(), aliases) {
                    return true;
                }
                let syn::PathArguments::AngleBracketed(args) = &segment.arguments else {
                    return false;
                };
                args.args.iter().any(|arg| match arg {
                    syn::GenericArgument::Type(inner) => holds_u256(inner, aliases),
                    _ => false,
                })
            }
            _ => false,
        }
    }

    /// What the macro can actually annotate, mirroring `classify_u256` in the macro crate.
    /// A struct carrying the macro is only covered for the fields this accepts.
    fn macro_reaches(ty: &Type, aliases: &Aliases) -> bool {
        match ty {
            Type::Reference(reference) => macro_reaches(&reference.elem, aliases),
            Type::Path(path) => {
                let Some(segment) = path.path.segments.last() else {
                    return false;
                };
                let ident = segment.ident.to_string();
                if names_u256(&ident, aliases) {
                    return true;
                }
                if ident != "Option" {
                    return false;
                }
                let syn::PathArguments::AngleBracketed(args) = &segment.arguments else {
                    return false;
                };
                args.args.iter().any(|arg| match arg {
                    syn::GenericArgument::Type(inner) => macro_reaches(inner, aliases),
                    _ => false,
                })
            }
            _ => false,
        }
    }

    /// `type SpotBalance = U256;` renames the type without renaming the encoding problem.
    fn collect_aliases(items: &[Item], aliases: &mut Aliases) {
        for item in items {
            match item {
                Item::Type(item) => {
                    if last_ident(&item.ty).is_some_and(|ident| names_u256(&ident, aliases)) {
                        aliases.insert(item.ident.to_string());
                    }
                }
                Item::Mod(module) => {
                    if let Some((_, inner)) = &module.content {
                        collect_aliases(inner, aliases);
                    }
                }
                _ => {}
            }
        }
    }

    fn collect_uncovered_fields(
        attrs: &[syn::Attribute],
        owner: &str,
        fields: &Fields,
        file: &Path,
        aliases: &Aliases,
        offenders: &mut Vec<String>,
    ) {
        if !derives_serde(attrs) {
            return;
        }
        let macroed = has_u256_macro(attrs);
        for (index, field) in fields.iter().enumerate() {
            if !holds_u256(&field.ty, aliases) || has_explicit_serde_with(&field.attrs) {
                continue;
            }
            if macroed && macro_reaches(&field.ty, aliases) {
                continue;
            }
            let name = field
                .ident
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_else(|| index.to_string());
            let qualified = format!("{owner}.{name}");
            if HEX_EXEMPT.contains(&qualified.as_str()) {
                continue;
            }
            offenders.push(format!("{}: {qualified}", file.display()));
        }
    }

    fn walk_items(items: &[Item], file: &Path, aliases: &Aliases, offenders: &mut Vec<String>) {
        for item in items {
            match item {
                Item::Struct(item) => collect_uncovered_fields(
                    &item.attrs,
                    &item.ident.to_string(),
                    &item.fields,
                    file,
                    aliases,
                    offenders,
                ),
                Item::Enum(item) => {
                    for variant in &item.variants {
                        let owner = format!("{}::{}", item.ident, variant.ident);
                        collect_uncovered_fields(
                            &item.attrs,
                            &owner,
                            &variant.fields,
                            file,
                            aliases,
                            offenders,
                        );
                    }
                }
                Item::Mod(module) => {
                    if let Some((_, inner)) = &module.content {
                        walk_items(inner, file, aliases, offenders);
                    }
                }
                // Structs declared inside a function body are just as reachable by serde.
                Item::Fn(function) => walk_block(&function.block, file, aliases, offenders),
                Item::Impl(block) => {
                    for impl_item in &block.items {
                        if let syn::ImplItem::Fn(function) = impl_item {
                            walk_block(&function.block, file, aliases, offenders);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn walk_block(block: &syn::Block, file: &Path, aliases: &Aliases, offenders: &mut Vec<String>) {
        for stmt in &block.stmts {
            if let syn::Stmt::Item(item) = stmt {
                walk_items(std::slice::from_ref(item), file, aliases, offenders);
            }
        }
    }

    #[test]
    fn test_every_serde_u256_field_is_canonical_decimal() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();

        let mut sources = Vec::new();
        for entry in walkdir::WalkDir::new(root)
            .into_iter()
            .filter_map(Result::ok)
        {
            let path = entry.path();
            if path.extension().is_none_or(|ext| ext != "rs") {
                continue;
            }
            let Ok(source) = std::fs::read_to_string(path) else {
                continue;
            };
            let Ok(parsed) = syn::parse_file(&source) else {
                continue;
            };
            sources.push((path.to_path_buf(), parsed));
        }

        // Aliases can chain (`type A = U256; type B = A;`), so run to a fixpoint.
        let mut aliases = Aliases::default();
        loop {
            let known = aliases.len();
            for (_, file) in &sources {
                collect_aliases(&file.items, &mut aliases);
            }
            if aliases.len() == known {
                break;
            }
        }

        let mut offenders = Vec::new();
        for (path, file) in &sources {
            walk_items(&file.items, path, &aliases, &mut offenders);
        }
        offenders.sort();

        assert!(
            offenders.is_empty(),
            "these serde U256 fields would encode as hex; add \
             #[user_facing_u256_fields] to the struct, or list them in HEX_EXEMPT if they \
             are backend-only:\n  {}",
            offenders.join("\n  ")
        );
    }
}
