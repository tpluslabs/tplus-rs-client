use std::collections::HashSet;

use proc_macro2::TokenStream;
use quote::{quote, ToTokens};
use syn::spanned::Spanned;

struct Options {
    root: syn::Path,
    transparent: bool,
    encode: bool,
    decode: bool,
}

impl Options {
    fn parse(attr: TokenStream, default_root: syn::Path) -> syn::Result<Self> {
        let mut opts = Self {
            root: default_root,
            transparent: false,
            encode: false,
            decode: false,
        };

        if !attr.is_empty() {
            let parser = syn::meta::parser(|meta| {
                if meta.path.is_ident("transparent") {
                    opts.transparent = true;
                    Ok(())
                } else if meta.path.is_ident("encode") {
                    opts.encode = true;
                    Ok(())
                } else if meta.path.is_ident("decode") {
                    opts.decode = true;
                    Ok(())
                } else if meta.path.is_ident("crate") {
                    opts.root = meta.value()?.parse()?;
                    Ok(())
                } else {
                    Err(meta.error(
                        "unknown wire_codec option (expected `transparent`, `encode`, `decode`, or `crate = ...`)",
                    ))
                }
            });
            syn::parse::Parser::parse2(parser, attr)?;
        }

        if !opts.encode && !opts.decode {
            opts.encode = true;
            opts.decode = true;
        }

        Ok(opts)
    }
}

pub(crate) fn expand(
    attr: TokenStream,
    item: TokenStream,
    default_root: syn::Path,
) -> syn::Result<TokenStream> {
    let opts = Options::parse(attr, default_root)?;
    let mut item: syn::Item = syn::parse2(item)?;

    match &mut item {
        syn::Item::Struct(s) => expand_struct(s, &opts)?,
        syn::Item::Enum(e) => expand_enum(e, &opts)?,
        other => {
            return Err(syn::Error::new_spanned(
                other,
                "wire_codec can only be applied to structs and enums",
            ));
        }
    }

    Ok(quote!(#item))
}

fn expand_struct(item: &mut syn::ItemStruct, opts: &Options) -> syn::Result<()> {
    reject_existing_musli_derives(&item.attrs)?;

    if opts.transparent {
        if item.fields.len() != 1 {
            return Err(syn::Error::new_spanned(
                &item.ident,
                "wire_codec(transparent) requires a struct with exactly one field",
            ));
        }
        for field in item.fields.iter_mut() {
            annotate_field_adapter(field, &opts.root)?;
        }
    } else {
        match &mut item.fields {
            syn::Fields::Named(fields) => {
                validate_named_fields(fields.named.iter())?;
                for field in fields.named.iter_mut() {
                    annotate_field_adapter(field, &opts.root)?;
                }
            }
            syn::Fields::Unnamed(fields) => {
                for field in fields.unnamed.iter_mut() {
                    annotate_field_adapter(field, &opts.root)?;
                }
            }
            syn::Fields::Unit => {}
        }
    }

    let root = &opts.root;
    let needs_name_type = !opts.transparent && matches!(item.fields, syn::Fields::Named(_));
    let mut injected = build_item_attrs(root, opts, needs_name_type);
    injected.append(&mut item.attrs);
    item.attrs = injected;
    Ok(())
}

fn expand_enum(item: &mut syn::ItemEnum, opts: &Options) -> syn::Result<()> {
    reject_existing_musli_derives(&item.attrs)?;

    if opts.transparent {
        return Err(syn::Error::new_spanned(
            &item.ident,
            "wire_codec(transparent) cannot be applied to enums",
        ));
    }

    let mut seen_variants = HashSet::new();
    for variant in item.variants.iter_mut() {
        let info = inspect_musli_attrs(&variant.attrs)?;
        let Some(tag) = info.name else {
            return Err(syn::Error::new_spanned(
                &variant.ident,
                "wire_codec requires an explicit integer #[musli(name = N)] on every enum variant",
            ));
        };
        if !seen_variants.insert(tag) {
            return Err(syn::Error::new_spanned(
                &variant.ident,
                format!("duplicate #[musli(name = {tag})] on enum variant"),
            ));
        }

        match &mut variant.fields {
            syn::Fields::Named(fields) => {
                validate_named_fields(fields.named.iter())?;
                if !info.has_name_type {
                    variant
                        .attrs
                        .push(syn::parse_quote!(#[musli(name(type = usize))]));
                }
                for field in fields.named.iter_mut() {
                    annotate_field_adapter(field, &opts.root)?;
                }
            }
            syn::Fields::Unnamed(fields) => {
                for field in fields.unnamed.iter_mut() {
                    annotate_field_adapter(field, &opts.root)?;
                }
            }
            syn::Fields::Unit => {}
        }
    }

    let root = &opts.root;
    let mut injected = build_item_attrs(root, opts, true);
    injected.append(&mut item.attrs);
    item.attrs = injected;
    Ok(())
}

fn build_item_attrs(
    root: &syn::Path,
    opts: &Options,
    needs_name_type: bool,
) -> Vec<syn::Attribute> {
    let derive_attr: syn::Attribute = match (opts.encode, opts.decode) {
        (true, true) => syn::parse_quote!(#[derive(#root::musli::Encode, #root::musli::Decode)]),
        (true, false) => syn::parse_quote!(#[derive(#root::musli::Encode)]),
        (false, true) => syn::parse_quote!(#[derive(#root::musli::Decode)]),
        (false, false) => unreachable!(),
    };
    let musli_attr: syn::Attribute = if opts.transparent {
        syn::parse_quote!(#[musli(crate = #root::musli, transparent)])
    } else if needs_name_type {
        syn::parse_quote!(#[musli(crate = #root::musli, name(type = usize))])
    } else {
        syn::parse_quote!(#[musli(crate = #root::musli)])
    };
    vec![derive_attr, musli_attr]
}

fn reject_existing_musli_derives(attrs: &[syn::Attribute]) -> syn::Result<()> {
    for attr in attrs {
        if attr.path().is_ident("derive") {
            let mut found = false;
            let _ = attr.parse_nested_meta(|meta| {
                if let Some(last) = meta.path.segments.last() {
                    if last.ident == "Encode" || last.ident == "Decode" {
                        let rendered = meta.path.to_token_stream().to_string();
                        if rendered.contains("musli") || meta.path.segments.len() == 1 {
                            found = true;
                        }
                    }
                }
                Ok(())
            });
            if found {
                return Err(syn::Error::new_spanned(
                    attr,
                    "wire_codec adds musli::Encode/Decode derives itself; remove the manual musli derive",
                ));
            }
        } else if attr.path().is_ident("musli") {
            let mut has_crate = false;
            let _ = attr.parse_nested_meta(|meta| {
                if meta.path.is_ident("crate") {
                    has_crate = true;
                }
                consume_meta_value(&meta)
            });
            if has_crate {
                return Err(syn::Error::new_spanned(
                    attr,
                    "wire_codec adds #[musli(crate = ...)] itself; remove the manual container #[musli(...)]",
                ));
            }
        }
    }
    Ok(())
}

fn validate_named_fields<'a>(fields: impl Iterator<Item = &'a syn::Field>) -> syn::Result<()> {
    let mut seen = HashSet::new();
    for field in fields {
        let info = inspect_musli_attrs(&field.attrs)?;
        if info.skip {
            continue;
        }
        let Some(tag) = info.name else {
            return Err(syn::Error::new(
                field.ident.span(),
                "wire_codec requires an explicit integer #[musli(name = N)] on every non-skipped field",
            ));
        };
        if !seen.insert(tag) {
            return Err(syn::Error::new(
                field.ident.span(),
                format!("duplicate #[musli(name = {tag})] on field"),
            ));
        }
    }
    Ok(())
}

#[derive(Default)]
struct MusliAttrInfo {
    name: Option<usize>,
    has_name_type: bool,
    has_codec: bool,
    skip: bool,
}

fn inspect_musli_attrs(attrs: &[syn::Attribute]) -> syn::Result<MusliAttrInfo> {
    let mut info = MusliAttrInfo::default();
    for attr in attrs {
        if !attr.path().is_ident("musli") {
            continue;
        }
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("name") {
                if meta.input.peek(syn::Token![=]) {
                    let lit: syn::LitInt = meta.value()?.parse()?;
                    info.name = Some(lit.base10_parse::<usize>()?);
                    return Ok(());
                }
                if meta.input.peek(syn::token::Paren) {
                    let _group: proc_macro2::Group = meta.input.parse()?;
                    info.has_name_type = true;
                    return Ok(());
                }
                return Ok(());
            }
            if meta.path.is_ident("with") || meta.path.is_ident("bytes") {
                info.has_codec = true;
            } else if meta.path.is_ident("skip") {
                info.skip = true;
            }
            consume_meta_value(&meta)
        })?;
    }
    Ok(info)
}

fn consume_meta_value(meta: &syn::meta::ParseNestedMeta<'_>) -> syn::Result<()> {
    if meta.input.peek(syn::Token![=]) {
        let _: syn::Expr = meta.value()?.parse()?;
    } else if meta.input.peek(syn::token::Paren) {
        let _: proc_macro2::Group = meta.input.parse()?;
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
enum FieldAdapter {
    Bytes,
    With(&'static str),
}

fn annotate_field_adapter(field: &mut syn::Field, root: &syn::Path) -> syn::Result<()> {
    let info = inspect_musli_attrs(&field.attrs)?;
    if info.has_codec || info.skip {
        return Ok(());
    }
    let Some(adapter) = classify_adapter(&field.ty) else {
        return Ok(());
    };
    let attr: syn::Attribute = match adapter {
        FieldAdapter::Bytes => syn::parse_quote!(#[musli(bytes)]),
        FieldAdapter::With(name) => {
            let ident = syn::Ident::new(name, proc_macro2::Span::call_site());
            syn::parse_quote!(#[musli(with = #root::musli_wire::#ident)])
        }
    };
    field.attrs.push(attr);
    Ok(())
}

fn classify_adapter(ty: &syn::Type) -> Option<FieldAdapter> {
    let ty = unwrap_group(ty);

    // Borrowed references (e.g. Encode-only structs): `&[u8]`, `&[Vec<u8>]`, `&[(u64, &[u8])]`, `&U256`.
    if let syn::Type::Reference(r) = ty {
        let elem = unwrap_group(&r.elem);
        if let syn::Type::Slice(slice) = elem {
            return classify_slice_elem(&slice.elem);
        }
        return classify_adapter(elem);
    }

    // Fixed-size byte array `[u8; N]`
    if is_u8_array(ty) {
        return Some(FieldAdapter::Bytes);
    }

    let syn::Type::Path(tp) = ty else {
        return None;
    };
    if tp.qself.is_some() {
        return None;
    }
    let seg = tp.path.segments.last()?;
    let ident = seg.ident.to_string();

    match ident.as_str() {
        "U256" => Some(FieldAdapter::With("u256")),
        "Uint" if is_ruint_u256(seg) => Some(FieldAdapter::With("u256")),
        "Decimal" => Some(FieldAdapter::With("decimal")),
        "Address" => Some(FieldAdapter::With("address")),
        "FixedBytes" | "B256" | "B160" => Some(FieldAdapter::With("fixed_bytes")),
        "Bytes" if !is_bytes_crate_path(&tp.path) => Some(FieldAdapter::With("alloy_bytes")),
        "CompactString" => Some(FieldAdapter::With("compact_str")),
        "IndexMap" => Some(FieldAdapter::With("index_map")),
        "IndexSet" => Some(FieldAdapter::With("index_set")),
        "Option" => {
            let inner = single_type_arg(seg)?;
            classify_option_inner(inner)
        }
        "Vec" => {
            let inner = single_type_arg(seg)?;
            classify_slice_elem(inner)
        }
        "BTreeMap" => {
            let (k, v) = two_type_args(seg)?;
            if is_ident_path(k, "Decimal") && is_ident_path(v, "Decimal") {
                Some(FieldAdapter::With("btree_decimal_map"))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn classify_option_inner(ty: &syn::Type) -> Option<FieldAdapter> {
    let ty = unwrap_group(ty);
    if is_u8_array(ty) {
        return Some(FieldAdapter::With("opt_byte_array"));
    }
    if is_byte_buf(ty) {
        return Some(FieldAdapter::With("opt_bytes"));
    }
    if let syn::Type::Reference(r) = ty {
        let elem = unwrap_group(&r.elem);
        if is_u8_slice(elem) {
            return Some(FieldAdapter::With("opt_bytes"));
        }
        return classify_option_inner(elem);
    }
    let syn::Type::Path(tp) = ty else {
        return None;
    };
    if tp.qself.is_some() {
        return None;
    }
    let seg = tp.path.segments.last()?;
    match seg.ident.to_string().as_str() {
        "U256" => Some(FieldAdapter::With("opt_u256")),
        "Uint" if is_ruint_u256(seg) => Some(FieldAdapter::With("opt_u256")),
        "Decimal" => Some(FieldAdapter::With("opt_decimal")),
        "Address" => Some(FieldAdapter::With("opt_address")),
        "FixedBytes" | "B256" | "B160" => Some(FieldAdapter::With("opt_fixed_bytes")),
        "Bytes" if !is_bytes_crate_path(&tp.path) => Some(FieldAdapter::With("opt_alloy_bytes")),
        _ => None,
    }
}

fn classify_slice_elem(ty: &syn::Type) -> Option<FieldAdapter> {
    let ty = unwrap_group(ty);
    if is_ident_path(ty, "u8") {
        return Some(FieldAdapter::Bytes);
    }
    if is_u8_array(ty) {
        return Some(FieldAdapter::With("vec_byte_array"));
    }
    if is_byte_buf(ty) {
        return Some(FieldAdapter::With("vec_bytes"));
    }
    if is_fixed_bytes_type(ty) {
        return Some(FieldAdapter::With("vec_fixed_bytes"));
    }
    if let syn::Type::Tuple(tuple) = ty {
        if tuple.elems.len() == 2 {
            let first = unwrap_group(&tuple.elems[0]);
            let second = unwrap_group(&tuple.elems[1]);
            if is_ident_path(first, "u64") && is_byte_buf(second) {
                return Some(FieldAdapter::With("vec_u64_bytes"));
            }
            if is_u256_type(second) {
                return Some(FieldAdapter::With("vec_pair_u256"));
            }
        }
    }
    None
}

fn unwrap_group(mut ty: &syn::Type) -> &syn::Type {
    loop {
        match ty {
            syn::Type::Group(g) => ty = &g.elem,
            syn::Type::Paren(p) => ty = &p.elem,
            _ => return ty,
        }
    }
}

fn is_ident_path(ty: &syn::Type, name: &str) -> bool {
    let syn::Type::Path(tp) = unwrap_group(ty) else {
        return false;
    };
    tp.qself.is_none()
        && tp
            .path
            .segments
            .last()
            .is_some_and(|seg| seg.ident == name && seg.arguments.is_none())
}

fn is_u8_array(ty: &syn::Type) -> bool {
    let syn::Type::Array(arr) = unwrap_group(ty) else {
        return false;
    };
    is_ident_path(&arr.elem, "u8")
}

fn is_u8_slice(ty: &syn::Type) -> bool {
    let syn::Type::Slice(slice) = unwrap_group(ty) else {
        return false;
    };
    is_ident_path(&slice.elem, "u8")
}

fn is_byte_buf(ty: &syn::Type) -> bool {
    let ty = unwrap_group(ty);
    if let syn::Type::Reference(r) = ty {
        return is_u8_slice(&r.elem);
    }
    let syn::Type::Path(tp) = ty else {
        return false;
    };
    if tp.qself.is_some() {
        return false;
    }
    let Some(seg) = tp.path.segments.last() else {
        return false;
    };
    seg.ident == "Vec" && single_type_arg(seg).is_some_and(|inner| is_ident_path(inner, "u8"))
}

fn is_u256_type(ty: &syn::Type) -> bool {
    let syn::Type::Path(tp) = unwrap_group(ty) else {
        return false;
    };
    if tp.qself.is_some() {
        return false;
    }
    let Some(seg) = tp.path.segments.last() else {
        return false;
    };
    seg.ident == "U256" || (seg.ident == "Uint" && is_ruint_u256(seg))
}

fn is_fixed_bytes_type(ty: &syn::Type) -> bool {
    let syn::Type::Path(tp) = unwrap_group(ty) else {
        return false;
    };
    if tp.qself.is_some() {
        return false;
    }
    let Some(seg) = tp.path.segments.last() else {
        return false;
    };
    matches!(
        seg.ident.to_string().as_str(),
        "FixedBytes" | "B256" | "B160"
    )
}

fn is_ruint_u256(seg: &syn::PathSegment) -> bool {
    let syn::PathArguments::AngleBracketed(args) = &seg.arguments else {
        return false;
    };
    let rendered = args.to_token_stream().to_string().replace(' ', "");
    rendered == "<256,4>"
}

fn is_bytes_crate_path(path: &syn::Path) -> bool {
    path.segments.len() >= 2 && path.segments[path.segments.len() - 2].ident == "bytes"
}

fn single_type_arg(seg: &syn::PathSegment) -> Option<&syn::Type> {
    let syn::PathArguments::AngleBracketed(args) = &seg.arguments else {
        return None;
    };
    if args.args.len() != 1 {
        return None;
    }
    match args.args.first()? {
        syn::GenericArgument::Type(ty) => Some(ty),
        _ => None,
    }
}

fn two_type_args(seg: &syn::PathSegment) -> Option<(&syn::Type, &syn::Type)> {
    let syn::PathArguments::AngleBracketed(args) = &seg.arguments else {
        return None;
    };
    if args.args.len() != 2 {
        return None;
    }
    match (&args.args[0], &args.args[1]) {
        (syn::GenericArgument::Type(a), syn::GenericArgument::Type(b)) => Some((a, b)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_root() -> syn::Path {
        syn::parse_quote!(::messages_common)
    }

    #[test]
    fn expands_struct_with_type_based_adapters() {
        let out = expand(
            quote!(),
            quote! {
                pub struct Sample {
                    #[musli(name = 0)]
                    pub id: u64,
                    #[musli(name = 1)]
                    pub amount: U256,
                    #[musli(name = 2, default)]
                    pub price: Option<Decimal>,
                    #[musli(name = 3)]
                    pub maker: Address,
                    #[musli(name = 4)]
                    pub sig: Vec<u8>,
                    #[musli(name = 5)]
                    pub hash: [u8; 32],
                    #[musli(name = 6)]
                    pub custom: Vec<u8>,
                    #[musli(name = 7, with = my_mod)]
                    pub overridden: U256,
                }
            },
            default_root(),
        )
        .unwrap()
        .to_string();

        assert!(out.contains("derive (:: messages_common :: musli :: Encode , :: messages_common :: musli :: Decode)"));
        assert!(out.contains("musli (crate = :: messages_common :: musli , name (type = usize))"));
        assert!(out.contains("with = :: messages_common :: musli_wire :: u256"));
        assert!(out.contains("with = :: messages_common :: musli_wire :: opt_decimal"));
        assert!(out.contains("with = :: messages_common :: musli_wire :: address"));
        assert!(out.contains("musli (bytes)"));
        assert!(out.contains("with = my_mod"));
        // Overridden field did not get a second u256 adapter.
        assert_eq!(out.matches("musli_wire :: u256").count(), 1);
    }

    #[test]
    fn expands_enum_and_adds_variant_name_type() {
        let out = expand(
            quote!(),
            quote! {
                pub enum Ev {
                    #[musli(name = 0)]
                    Unit,
                    #[musli(name = 1)]
                    Tuple([u8; 33]),
                    #[musli(name = 2)]
                    Struct {
                        #[musli(name = 0)]
                        maker: Address,
                    },
                }
            },
            default_root(),
        )
        .unwrap()
        .to_string();

        assert!(out.contains("musli (name (type = usize))"));
        assert!(out.contains("musli (bytes)"));
        assert!(out.contains("with = :: messages_common :: musli_wire :: address"));
    }

    #[test]
    fn rejects_missing_and_duplicate_tags() {
        let missing = expand(
            quote!(),
            quote! {
                pub struct Bad {
                    pub x: u64,
                }
            },
            default_root(),
        );
        assert!(missing.is_err());

        let dup = expand(
            quote!(),
            quote! {
                pub struct Dup {
                    #[musli(name = 0)]
                    pub x: u64,
                    #[musli(name = 0)]
                    pub y: u64,
                }
            },
            default_root(),
        );
        assert!(dup.is_err());
    }

    #[test]
    fn supports_transparent_encode_only_and_unit_structs() {
        let tr = expand(
            quote!(encode, transparent),
            quote! { pub struct Salt(pub [u8; 32]); },
            default_root(),
        )
        .unwrap()
        .to_string();
        assert!(tr.contains("musli :: Encode)"));
        assert!(!tr.contains("musli :: Decode"));
        assert!(tr.contains("transparent"));
        assert!(tr.contains("musli (bytes)"));

        let unit = expand(quote!(), quote! { pub struct Ping; }, default_root())
            .unwrap()
            .to_string();
        assert!(!unit.contains("name (type = usize)"));
    }

    #[test]
    fn bytes_crate_path_does_not_trigger_alloy_bytes() {
        let ty: syn::Type = syn::parse_quote!(bytes::Bytes);
        assert_eq!(classify_adapter(&ty), None);
        let ty: syn::Type = syn::parse_quote!(Bytes);
        assert_eq!(
            classify_adapter(&ty),
            Some(FieldAdapter::With("alloy_bytes"))
        );
    }
}
