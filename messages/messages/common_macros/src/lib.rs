mod wire_codec;

use proc_macro::TokenStream;
use quote::{quote, ToTokens};
use syn::parse_macro_input;

/// Derives `musli::Encode` and `musli::Decode` with explicit integer field/variant tags,
/// `crate = ::messages_common::musli`, and automatic `::messages_common::musli_wire::*` / `bytes`
/// field adapters selected by field type.
///
/// Options: `#[wire_codec(transparent)]`, `#[wire_codec(encode)]`, `#[wire_codec(decode)]`,
/// `#[wire_codec(crate = path::to::root)]`.
#[proc_macro_attribute]
pub fn wire_codec(attr: TokenStream, item: TokenStream) -> TokenStream {
    wire_codec::expand(
        attr.into(),
        item.into(),
        syn::parse_quote!(::messages_common),
    )
    .unwrap_or_else(syn::Error::into_compile_error)
    .into()
}

/// Same as [`wire_codec`], defaulting its crate root to `::internal_messages_common` for
/// re-export by `internal-messages-common`.
#[proc_macro_attribute]
pub fn internal_wire_codec(attr: TokenStream, item: TokenStream) -> TokenStream {
    wire_codec::expand(
        attr.into(),
        item.into(),
        syn::parse_quote!(::internal_messages_common),
    )
    .unwrap_or_else(syn::Error::into_compile_error)
    .into()
}

const SERDE_CODEC_KEYS: &[&str] = &["with", "serialize_with", "deserialize_with"];
const SERDE_DEFAULT_KEYS: &[&str] = &["default"];
const SERDE_SKIP_IF_KEYS: &[&str] = &["skip_serializing_if"];

/// Routes every `U256` and `Option<U256>` field through the canonical-decimal serde module.
///
/// Must sit above the derives, which is enforced. Defaults to `::messages_common::user_facing_u256`, which resolves from any crate.
#[proc_macro_attribute]
pub fn user_facing_u256_fields(attr: TokenStream, item: TokenStream) -> TokenStream {
    let base = if attr.is_empty() {
        syn::parse_quote!(::messages_common::user_facing_u256)
    } else {
        parse_macro_input!(attr as syn::Path)
    };
    rewrite_fields(
        item,
        "user_facing_u256_fields must sit above #[derive(Serialize, Deserialize)]",
        |field, _| annotate(field, &base),
    )
}

/// Sets each field's OpenAPI `required` and `nullable` from what serde writes, for types the server sends.
///
/// A `skip_serializing_if` `Option` is optional and not nullable; any other `Option`, or a field
/// without `skip_serializing_if` that is `#[serde(default)]` or in a `#[serde(default)]` struct, is
/// required. Must sit above the derives, which is enforced.
#[proc_macro_attribute]
pub fn response_schema_fields(_attr: TokenStream, item: TokenStream) -> TokenStream {
    rewrite_fields(
        item,
        "response_schema_fields must sit above #[derive(Serialize, ToSchema)]",
        mark_written_fields,
    )
}

fn rewrite_fields(
    item: TokenStream,
    misplaced: &str,
    rewrite: impl FnMut(&mut syn::Field, bool),
) -> TokenStream {
    let mut item = parse_macro_input!(item as syn::Item);
    let placed_correctly = match &item {
        syn::Item::Struct(item) => derives_serde(&item.attrs),
        syn::Item::Enum(item) => derives_serde(&item.attrs),
        _ => true,
    };
    if !placed_correctly {
        return syn::Error::new_spanned(&item, misplaced)
            .to_compile_error()
            .into();
    }

    for_each_field(&mut item, rewrite);
    quote!(#item).into()
}

/// Hands every field of the struct, or of each enum variant, to `rewrite`, with whether the struct
/// is `#[serde(default)]`.
fn for_each_field(item: &mut syn::Item, mut rewrite: impl FnMut(&mut syn::Field, bool)) {
    match item {
        syn::Item::Struct(item) => {
            let in_default_struct = has_serde_default(&item.attrs);
            item.fields
                .iter_mut()
                .for_each(|field| rewrite(field, in_default_struct));
        }
        syn::Item::Enum(item) => item
            .variants
            .iter_mut()
            .flat_map(|variant| variant.fields.iter_mut())
            .for_each(|field| rewrite(field, false)),
        _ => {}
    }
}

fn annotate(field: &mut syn::Field, base: &syn::Path) {
    let Some(is_option) = classify_u256(&field.ty) else {
        return;
    };
    if has_serde_with(&field.attrs) {
        return;
    }
    let path = if is_option {
        quote!(#base::option).to_string()
    } else {
        quote!(#base).to_string()
    };
    let path = path.replace(' ', "");
    field.attrs.push(syn::parse_quote!(#[serde(with = #path)]));
    // `with` suppresses serde's implicit `None` for an absent Option field.
    if is_option && !has_serde_default(&field.attrs) {
        field.attrs.push(syn::parse_quote!(#[serde(default)]));
    }
}

/// Adds only what utoipa does not infer: it makes every `Option` nullable and every `Option` or defaulted field optional.
fn mark_written_fields(field: &mut syn::Field, in_default_struct: bool) {
    let is_option = option_inner(&field.ty).is_some();
    let skipped_when_unset = field
        .attrs
        .iter()
        .any(|attr| names_a_serde_key(attr, SERDE_SKIP_IF_KEYS));
    if skipped_when_unset {
        if is_option {
            field
                .attrs
                .push(syn::parse_quote!(#[schema(nullable = false)]));
        }
    } else if is_option || in_default_struct || has_serde_default(&field.attrs) {
        field
            .attrs
            .push(syn::parse_quote!(#[schema(required = true)]));
    }
}

/// `Some(false)` for `U256`, `Some(true)` for `Option<U256>`, `None` for anything else.
fn classify_u256(ty: &syn::Type) -> Option<bool> {
    if let syn::Type::Reference(reference) = ty {
        return classify_u256(&reference.elem);
    }
    let syn::Type::Path(type_path) = ty else {
        return None;
    };
    let segment = type_path.path.segments.last()?;

    if segment.ident == "U256" {
        return Some(false);
    }

    let inner = option_inner(ty)?;
    matches!(classify_u256(inner), Some(false)).then_some(true)
}

/// `T` for `Option<T>`, `None` for anything else.
fn option_inner(ty: &syn::Type) -> Option<&syn::Type> {
    let syn::Type::Path(type_path) = ty else {
        return None;
    };
    let segment = type_path.path.segments.last()?;
    if segment.ident != "Option" {
        return None;
    }
    let syn::PathArguments::AngleBracketed(args) = &segment.arguments else {
        return None;
    };
    let syn::GenericArgument::Type(inner) = args.args.first()? else {
        return None;
    };
    Some(inner)
}

fn derives_serde(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        if !attr.path().is_ident("derive") {
            return false;
        }
        let derives = attr.to_token_stream().to_string();
        derives.contains("Serialize") || derives.contains("Deserialize")
    })
}

fn has_serde_with(attrs: &[syn::Attribute]) -> bool {
    attrs
        .iter()
        .any(|attr| names_a_serde_key(attr, SERDE_CODEC_KEYS))
}

fn has_serde_default(attrs: &[syn::Attribute]) -> bool {
    attrs
        .iter()
        .any(|attr| names_a_serde_key(attr, SERDE_DEFAULT_KEYS))
}

/// Keys only: a substring test also fires on `rename = "withdrawal_amount"`.
fn names_a_serde_key(attr: &syn::Attribute, keys: &[&str]) -> bool {
    if !attr.path().is_ident("serde") {
        return false;
    }

    let mut found = false;
    let _ = attr.parse_nested_meta(|meta| {
        if keys.iter().any(|key| meta.path.is_ident(key)) {
            found = true;
        }
        if meta.input.peek(syn::Token![=]) {
            meta.value()?.parse::<syn::Expr>()?;
        } else if meta.input.peek(syn::token::Paren) {
            meta.input.parse::<proc_macro2::Group>()?;
        }

        Ok(())
    });

    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_after_a_parenthesised_value_is_found() {
        let attr: syn::Attribute = syn::parse_quote!(
            #[serde(rename(serialize = "a"), skip_serializing_if = "Option::is_none")]
        );
        assert!(names_a_serde_key(&attr, SERDE_SKIP_IF_KEYS));
    }

    #[test]
    fn response_schema_fields_marks_each_field_shape() {
        const REQUIRED: &str = "#[schema(required = true)]";
        const NOT_NULLABLE: &str = "#[schema(nullable = false)]";
        const NONE: &str = "";
        let field_attrs = [
            "",
            "#[serde(default)]",
            r#"#[serde(skip_serializing_if = "is_unset")]"#,
            r#"#[serde(default, skip_serializing_if = "is_unset")]"#,
        ];
        // What a field of each type gets, for each of `field_attrs` in order.
        let shapes = [
            (
                "Option<u8>",
                [REQUIRED, REQUIRED, NOT_NULLABLE, NOT_NULLABLE],
            ),
            ("Vec<u8>", [NONE, REQUIRED, NONE, NONE]),
            ("bool", [NONE, REQUIRED, NONE, NONE]),
        ];
        let mut rows: Vec<(String, Vec<&str>)> = shapes
            .iter()
            .flat_map(|(ty, added)| {
                field_attrs.iter().zip(added).map(move |(attrs, added)| {
                    (format!("struct S {{ {attrs} f: {ty} }}"), vec![*added])
                })
            })
            .collect();
        rows.push((
            r#"#[serde(default)] struct S { f: u8, #[serde(skip_serializing_if = "is_unset")] g: Option<u8> }"#.to_string(),
            vec![REQUIRED, NOT_NULLABLE],
        ));

        for (source, expected) in rows {
            let row: syn::ItemStruct = syn::parse_str(&source).unwrap();
            let attrs_before: Vec<usize> =
                row.fields.iter().map(|field| field.attrs.len()).collect();
            let mut item = syn::Item::Struct(row);
            for_each_field(&mut item, mark_written_fields);
            let syn::Item::Struct(row) = item else {
                unreachable!()
            };
            let added: Vec<String> = row
                .fields
                .iter()
                .zip(attrs_before)
                .map(|(field, attrs_before)| {
                    field.attrs[attrs_before..]
                        .iter()
                        .map(|attr| attr.to_token_stream().to_string())
                        .collect()
                })
                .collect();
            let expected: Vec<String> = expected
                .iter()
                .map(|attr| {
                    attr.parse::<proc_macro2::TokenStream>()
                        .unwrap()
                        .to_string()
                })
                .collect();
            assert_eq!(added, expected, "{source}");
        }
    }
}
