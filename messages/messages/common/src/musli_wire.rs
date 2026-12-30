//! Shared `musli::wire` adapters for third-party leaf types (`U256`, `FixedBytes`,
//! `Address`, `Decimal`, `CompactString`, `IndexMap`/`IndexSet`, and raw byte
//! containers inside `Option`/`Vec`).
//!
//! Every adapter encodes compact, fixed-width binary representations (no UTF-8 hex
//! strings or 32-element byte tuples) so all wire messages across `tplus-messages`,
//! `tplus-core`, and `tplus-services` share one fast, schema-evolving format.

use musli::de::{DecodeBytes, Decoder, SequenceDecoder, SizeHint};
use musli::en::{Encoder, SequenceEncoder};

/// Caps initial container preallocation from an untrusted wire `SizeHint` to 1 MiB,
/// matching `musli-core`'s own `size_hint::cautious` bound so malformed frames with
/// huge declared lengths fail cleanly during decoding instead of aborting on OOM.
#[inline]
pub fn cautious_capacity<T>(hint: SizeHint) -> usize {
    const MAX_PREALLOC_BYTES: usize = 1024 * 1024;
    let elem_size = core::mem::size_of::<T>();
    if elem_size == 0 {
        return 0;
    }
    hint.or_default().min(MAX_PREALLOC_BYTES / elem_size)
}

#[inline]
fn encode_opt<E, T>(
    value: &Option<T>,
    encoder: E,
    f: impl FnOnce(&T, E::EncodeSome) -> Result<(), E::Error>,
) -> Result<(), E::Error>
where
    E: Encoder,
{
    match value {
        Some(v) => f(v, encoder.encode_some()?),
        None => encoder.encode_none(),
    }
}

#[inline]
fn decode_opt<'de, D, T>(
    decoder: D,
    f: impl FnOnce(D::DecodeSome) -> Result<T, D::Error>,
) -> Result<Option<T>, D::Error>
where
    D: Decoder<'de>,
{
    match decoder.decode_option()? {
        Some(d) => Ok(Some(f(d)?)),
        None => Ok(None),
    }
}

#[inline]
fn encode_seq<E, T>(
    values: &[T],
    encoder: E,
    mut f: impl FnMut(
        &T,
        <E::EncodeSequence as SequenceEncoder>::EncodeNext<'_>,
    ) -> Result<(), E::Error>,
) -> Result<(), E::Error>
where
    E: Encoder,
{
    encoder.encode_sequence_fn(values.len(), |seq| {
        for v in values {
            f(v, seq.encode_next()?)?;
        }
        Ok(())
    })
}

#[inline]
fn decode_seq<'de, D, T>(
    decoder: D,
    mut f: impl FnMut(
        <D::DecodeSequence as SequenceDecoder<'de>>::DecodeNext<'_>,
    ) -> Result<T, D::Error>,
) -> Result<Vec<T>, D::Error>
where
    D: Decoder<'de>,
{
    decoder.decode_sequence(|seq| {
        let mut out = Vec::with_capacity(cautious_capacity::<T>(seq.size_hint()));
        while let Some(elem) = seq.try_decode_next()? {
            out.push(f(elem)?);
        }
        Ok(out)
    })
}

macro_rules! optional_adapter {
    ($(#[$meta:meta])* $mod_name:ident, $ty:ty, $inner:ident) => {
        $(#[$meta])*
        pub mod $mod_name {
            use super::*;

            #[inline]
            pub fn encode<E, B>(value: &Option<B>, encoder: E) -> Result<(), E::Error>
            where
                E: Encoder,
                B: core::borrow::Borrow<$ty>,
            {
                encode_opt(value, encoder, |v, e| $inner::encode(v.borrow(), e))
            }

            #[inline]
            pub fn decode<'de, D>(decoder: D) -> Result<Option<$ty>, D::Error>
            where
                D: Decoder<'de>,
            {
                decode_opt(decoder, $inner::decode)
            }
        }
    };
}

/// Encodes `ruint::Uint<256, 4>` (`alloy_primitives::U256`) as 32 big-endian bytes.
pub mod u256 {
    use super::*;
    use ruint::Uint;

    #[inline]
    pub fn encode<E>(value: &Uint<256, 4>, encoder: E) -> Result<(), E::Error>
    where
        E: Encoder,
    {
        encoder.encode_array(&value.to_be_bytes::<32>())
    }

    #[inline]
    pub fn decode<'de, D>(decoder: D) -> Result<Uint<256, 4>, D::Error>
    where
        D: Decoder<'de>,
    {
        Ok(Uint::from_be_bytes(decoder.decode_array::<32>()?))
    }
}

optional_adapter!(
    /// Encodes `Option<Uint<256, 4>>` as `None` or 32 big-endian bytes.
    opt_u256,
    ruint::Uint<256, 4>,
    u256
);

/// Encodes `Vec<(K, Uint<256, 4>)>` compactly using 32-byte big-endian `U256`.
pub mod vec_pair_u256 {
    use super::*;
    use musli::{Decode, Encode};
    use ruint::Uint;

    #[inline]
    pub fn encode<E, K>(values: &[(K, Uint<256, 4>)], encoder: E) -> Result<(), E::Error>
    where
        E: Encoder,
        K: Encode<E::Mode>,
    {
        encode_seq(values, encoder, |(k, v), elem| {
            elem.encode_sequence_fn(2, |pair| {
                k.encode(pair.encode_next()?)?;
                u256::encode(v, pair.encode_next()?)?;
                Ok(())
            })
        })
    }

    #[inline]
    pub fn decode<'de, D, K>(decoder: D) -> Result<Vec<(K, Uint<256, 4>)>, D::Error>
    where
        D: Decoder<'de>,
        K: Decode<'de, D::Mode, D::Allocator>,
    {
        decode_seq(decoder, |elem| {
            elem.decode_sequence(|pair| {
                let k = K::decode(pair.decode_next()?)?;
                let v = u256::decode(pair.decode_next()?)?;
                Ok((k, v))
            })
        })
    }
}

/// Encodes `Option<Vec<u8>>` (or `Option<&[u8]>`) with compact raw byte encoding when `Some`.
pub mod opt_bytes {
    use super::*;

    #[inline]
    pub fn encode<E, B>(value: &Option<B>, encoder: E) -> Result<(), E::Error>
    where
        E: Encoder,
        B: AsRef<[u8]>,
    {
        encode_opt(value, encoder, |v, e| e.encode_bytes(v.as_ref()))
    }

    #[inline]
    pub fn decode<'de, D>(decoder: D) -> Result<Option<Vec<u8>>, D::Error>
    where
        D: Decoder<'de>,
    {
        decode_opt(decoder, Vec::<u8>::decode_bytes)
    }
}

/// Encodes `Vec<Vec<u8>>` (or `&[B]` with `B: AsRef<[u8]>`) as a sequence of compact raw byte blobs.
pub mod vec_bytes {
    use super::*;

    #[inline]
    pub fn encode<E, B>(values: &[B], encoder: E) -> Result<(), E::Error>
    where
        E: Encoder,
        B: AsRef<[u8]>,
    {
        encode_seq(values, encoder, |v, e| e.encode_bytes(v.as_ref()))
    }

    #[inline]
    pub fn decode<'de, D>(decoder: D) -> Result<Vec<Vec<u8>>, D::Error>
    where
        D: Decoder<'de>,
    {
        decode_seq(decoder, |d| Vec::<u8>::decode_bytes(d))
    }
}

/// Encodes `Vec<(u64, Vec<u8>)>` (or borrowed `&[(u64, B)]` with `B: AsRef<[u8]>`) as a
/// sequence of `(u64, raw bytes)` pairs.
pub mod vec_u64_bytes {
    use super::*;

    #[inline]
    pub fn encode<E, B>(values: &[(u64, B)], encoder: E) -> Result<(), E::Error>
    where
        E: Encoder,
        B: AsRef<[u8]>,
    {
        encode_seq(values, encoder, |(k, v), elem| {
            elem.encode_sequence_fn(2, |pair| {
                pair.encode_next()?.encode_u64(*k)?;
                pair.encode_next()?.encode_bytes(v.as_ref())?;
                Ok(())
            })
        })
    }

    #[inline]
    pub fn decode<'de, D>(decoder: D) -> Result<Vec<(u64, Vec<u8>)>, D::Error>
    where
        D: Decoder<'de>,
    {
        decode_seq(decoder, |elem| {
            elem.decode_sequence(|pair| {
                let k = pair.decode_next()?.decode_u64()?;
                let v = Vec::<u8>::decode_bytes(pair.decode_next()?)?;
                Ok((k, v))
            })
        })
    }
}

/// Encodes `Option<[u8; N]>` as raw `N`-byte array when `Some`.
pub mod opt_byte_array {
    use super::*;

    #[inline]
    pub fn encode<E, const N: usize>(value: &Option<[u8; N]>, encoder: E) -> Result<(), E::Error>
    where
        E: Encoder,
    {
        encode_opt(value, encoder, |v, e| e.encode_array(v))
    }

    #[inline]
    pub fn decode<'de, D, const N: usize>(decoder: D) -> Result<Option<[u8; N]>, D::Error>
    where
        D: Decoder<'de>,
    {
        decode_opt(decoder, |d| d.decode_array::<N>())
    }
}

/// Encodes `Vec<[u8; N]>` as a sequence of raw `N`-byte arrays.
pub mod vec_byte_array {
    use super::*;

    #[inline]
    pub fn encode<E, const N: usize>(values: &[[u8; N]], encoder: E) -> Result<(), E::Error>
    where
        E: Encoder,
    {
        encode_seq(values, encoder, |v, e| e.encode_array(v))
    }

    #[inline]
    pub fn decode<'de, D, const N: usize>(decoder: D) -> Result<Vec<[u8; N]>, D::Error>
    where
        D: Decoder<'de>,
    {
        decode_seq(decoder, |d| d.decode_array::<N>())
    }
}

#[cfg(feature = "alloy")]
pub mod fixed_bytes {
    use super::*;
    use alloy_primitives::FixedBytes;

    #[inline]
    pub fn encode<E, const N: usize>(value: &FixedBytes<N>, encoder: E) -> Result<(), E::Error>
    where
        E: Encoder,
    {
        encoder.encode_array(&value.0)
    }

    #[inline]
    pub fn decode<'de, D, const N: usize>(decoder: D) -> Result<FixedBytes<N>, D::Error>
    where
        D: Decoder<'de>,
    {
        Ok(FixedBytes(decoder.decode_array::<N>()?))
    }
}

#[cfg(feature = "alloy")]
pub mod opt_fixed_bytes {
    use super::*;
    use alloy_primitives::FixedBytes;

    #[inline]
    pub fn encode<E, const N: usize>(
        value: &Option<FixedBytes<N>>,
        encoder: E,
    ) -> Result<(), E::Error>
    where
        E: Encoder,
    {
        encode_opt(value, encoder, fixed_bytes::encode)
    }

    #[inline]
    pub fn decode<'de, D, const N: usize>(decoder: D) -> Result<Option<FixedBytes<N>>, D::Error>
    where
        D: Decoder<'de>,
    {
        decode_opt(decoder, fixed_bytes::decode)
    }
}

#[cfg(feature = "alloy")]
pub mod vec_fixed_bytes {
    use super::*;
    use alloy_primitives::FixedBytes;

    #[inline]
    pub fn encode<E, const N: usize>(values: &[FixedBytes<N>], encoder: E) -> Result<(), E::Error>
    where
        E: Encoder,
    {
        encode_seq(values, encoder, |v, e| fixed_bytes::encode(v, e))
    }

    #[inline]
    pub fn decode<'de, D, const N: usize>(decoder: D) -> Result<Vec<FixedBytes<N>>, D::Error>
    where
        D: Decoder<'de>,
    {
        decode_seq(decoder, |d| fixed_bytes::decode(d))
    }
}

#[cfg(feature = "alloy")]
pub mod address {
    use super::*;
    use alloy_primitives::Address;

    #[inline]
    pub fn encode<E>(value: &Address, encoder: E) -> Result<(), E::Error>
    where
        E: Encoder,
    {
        encoder.encode_array(&value.0.0)
    }

    #[inline]
    pub fn decode<'de, D>(decoder: D) -> Result<Address, D::Error>
    where
        D: Decoder<'de>,
    {
        Ok(Address::from(decoder.decode_array::<20>()?))
    }
}

optional_adapter!(
    #[cfg(feature = "alloy")]
    opt_address,
    alloy_primitives::Address,
    address
);

#[cfg(feature = "alloy")]
pub mod alloy_bytes {
    use super::*;
    use alloy_primitives::Bytes;

    #[inline]
    pub fn encode<E>(value: &Bytes, encoder: E) -> Result<(), E::Error>
    where
        E: Encoder,
    {
        encoder.encode_bytes(value.as_ref())
    }

    #[inline]
    pub fn decode<'de, D>(decoder: D) -> Result<Bytes, D::Error>
    where
        D: Decoder<'de>,
    {
        Vec::<u8>::decode_bytes(decoder).map(Bytes::from)
    }
}

optional_adapter!(
    #[cfg(feature = "alloy")]
    opt_alloy_bytes,
    alloy_primitives::Bytes,
    alloy_bytes
);

#[cfg(feature = "rust-decimal")]
pub mod decimal {
    use super::*;
    use rust_decimal::Decimal;

    #[inline]
    pub fn encode<E>(value: &Decimal, encoder: E) -> Result<(), E::Error>
    where
        E: Encoder,
    {
        encoder.encode_array(&value.serialize())
    }

    #[inline]
    pub fn decode<'de, D>(decoder: D) -> Result<Decimal, D::Error>
    where
        D: Decoder<'de>,
    {
        Ok(Decimal::deserialize(decoder.decode_array::<16>()?))
    }
}

optional_adapter!(
    #[cfg(feature = "rust-decimal")]
    opt_decimal,
    rust_decimal::Decimal,
    decimal
);

#[cfg(feature = "rust-decimal")]
pub mod btree_decimal_map {
    use super::*;
    use musli::de::EntriesDecoder;
    use musli::en::{EntryEncoder, MapEncoder};
    use rust_decimal::Decimal;
    use std::collections::BTreeMap;

    #[inline]
    pub fn encode<E>(value: &BTreeMap<Decimal, Decimal>, encoder: E) -> Result<(), E::Error>
    where
        E: Encoder,
    {
        encoder.encode_map_fn(value.len(), |map| {
            for (k, v) in value {
                let mut entry = map.encode_entry()?;
                decimal::encode(k, entry.encode_key()?)?;
                decimal::encode(v, entry.encode_value()?)?;
                entry.finish_entry()?;
            }
            Ok(())
        })
    }

    #[inline]
    pub fn decode<'de, D>(decoder: D) -> Result<BTreeMap<Decimal, Decimal>, D::Error>
    where
        D: Decoder<'de>,
    {
        decoder.decode_map_entries(|entries| {
            let mut out = BTreeMap::new();
            loop {
                let k = match entries.decode_entry_key()? {
                    Some(key) => decimal::decode(key)?,
                    None => break,
                };
                let v = decimal::decode(entries.decode_entry_value()?)?;
                out.insert(k, v);
            }
            Ok(out)
        })
    }
}

#[cfg(feature = "compact-str")]
pub mod compact_str {
    use super::*;
    use ::compact_str::CompactString;
    use core::fmt;
    use musli::Context;
    use musli::de::UnsizedVisitor;

    struct StrVisitor;

    #[musli::trait_defaults]
    impl<'de, C> UnsizedVisitor<'de, C, str> for StrVisitor
    where
        C: Context,
    {
        type Ok = CompactString;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("compact string")
        }
        #[inline]
        fn visit_ref(self, _cx: C, value: &str) -> Result<Self::Ok, C::Error> {
            Ok(CompactString::new(value))
        }
    }

    #[inline]
    pub fn encode<E>(value: &CompactString, encoder: E) -> Result<(), E::Error>
    where
        E: Encoder,
    {
        encoder.encode_string(value.as_str())
    }

    #[inline]
    pub fn decode<'de, D>(decoder: D) -> Result<CompactString, D::Error>
    where
        D: Decoder<'de>,
    {
        decoder.decode_string(StrVisitor)
    }
}

#[cfg(feature = "indexmap")]
pub mod index_map {
    use super::*;
    use ::indexmap::IndexMap;
    use core::hash::{BuildHasher, Hash};
    use musli::de::EntriesDecoder;
    use musli::en::{EntryEncoder, MapEncoder};
    use musli::{Decode, Encode};

    #[inline]
    pub fn encode<E, K, V, S>(value: &IndexMap<K, V, S>, encoder: E) -> Result<(), E::Error>
    where
        E: Encoder,
        K: Encode<E::Mode>,
        V: Encode<E::Mode>,
    {
        encoder.encode_map_fn(value.len(), |map| {
            for (k, v) in value {
                let mut entry = map.encode_entry()?;
                k.encode(entry.encode_key()?)?;
                v.encode(entry.encode_value()?)?;
                entry.finish_entry()?;
            }
            Ok(())
        })
    }

    #[inline]
    pub fn decode<'de, D, K, V, S>(decoder: D) -> Result<IndexMap<K, V, S>, D::Error>
    where
        D: Decoder<'de>,
        K: Decode<'de, D::Mode, D::Allocator> + Eq + Hash,
        V: Decode<'de, D::Mode, D::Allocator>,
        S: BuildHasher + Default,
    {
        decoder.decode_map_entries(|entries| {
            let mut out = IndexMap::with_capacity_and_hasher(
                cautious_capacity::<(K, V)>(entries.size_hint()),
                S::default(),
            );
            loop {
                let k = match entries.decode_entry_key()? {
                    Some(key) => K::decode(key)?,
                    None => break,
                };
                let v = V::decode(entries.decode_entry_value()?)?;
                out.insert(k, v);
            }
            Ok(out)
        })
    }
}

#[cfg(feature = "indexmap")]
pub mod index_set {
    use super::*;
    use ::indexmap::IndexSet;
    use core::hash::{BuildHasher, Hash};
    use musli::{Decode, Encode};

    #[inline]
    pub fn encode<E, T, S>(value: &IndexSet<T, S>, encoder: E) -> Result<(), E::Error>
    where
        E: Encoder,
        T: Encode<E::Mode>,
    {
        encoder.encode_sequence_fn(value.len(), |seq| {
            for item in value {
                item.encode(seq.encode_next()?)?;
            }
            Ok(())
        })
    }

    #[inline]
    pub fn decode<'de, D, T, S>(decoder: D) -> Result<IndexSet<T, S>, D::Error>
    where
        D: Decoder<'de>,
        T: Decode<'de, D::Mode, D::Allocator> + Eq + Hash,
        S: BuildHasher + Default,
    {
        decoder.decode_sequence(|seq| {
            let mut out = IndexSet::with_capacity_and_hasher(
                cautious_capacity::<T>(seq.size_hint()),
                S::default(),
            );
            while let Some(elem) = seq.try_decode_next()? {
                out.insert(T::decode(elem)?);
            }
            Ok(out)
        })
    }
}

/// Helper to round-trip any `musli::Encode` / `Decode` value over `musli::wire`.
#[inline]
pub fn to_vec<T>(value: &T) -> Result<Vec<u8>, musli::wire::Error>
where
    T: ?Sized + musli::Encode<musli::mode::Binary>,
{
    let mut out = Vec::with_capacity(256);
    musli::wire::encode(&mut out, value)?;
    Ok(out)
}

#[inline]
pub fn from_slice<'de, T>(bytes: &'de [u8]) -> Result<T, musli::wire::Error>
where
    T: musli::Decode<'de, musli::mode::Binary, musli::alloc::Global>,
{
    musli::wire::from_slice(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use musli::{Decode, Encode};
    use ruint::aliases::U256;

    #[derive(Debug, PartialEq, Eq, Encode, Decode)]
    #[musli(name(type = usize))]
    struct MsgV1 {
        #[musli(name = 0)]
        id: u64,
        #[musli(name = 1, with = u256)]
        amount: U256,
        #[musli(name = 2, default, skip_encoding_if = Option::is_none, with = opt_bytes)]
        memo: Option<Vec<u8>>,
    }

    #[derive(Debug, PartialEq, Eq, Encode, Decode)]
    #[musli(name(type = usize))]
    struct MsgV2 {
        // Deliberately reordered declaration order with matching integer tags + new optional field
        #[musli(name = 1, with = u256)]
        amount: U256,
        #[musli(name = 0)]
        id: u64,
        #[musli(name = 2, default, skip_encoding_if = Option::is_none, with = opt_bytes)]
        memo: Option<Vec<u8>>,
        #[musli(name = 3, default, skip_encoding_if = Option::is_none)]
        extra_flag: Option<bool>,
    }

    #[test]
    fn forward_and_backward_optional_field_evolution_and_reordering() {
        let v1 = MsgV1 {
            id: 42,
            amount: U256::from(1_000_000_000_000_000_000u128),
            memo: Some(vec![1, 2, 3, 4]),
        };
        let v1_bytes = to_vec(&v1).unwrap();
        let v2_from_v1: MsgV2 = from_slice(&v1_bytes).unwrap();
        assert_eq!(
            v2_from_v1,
            MsgV2 {
                id: 42,
                amount: v1.amount,
                memo: Some(vec![1, 2, 3, 4]),
                extra_flag: None,
            }
        );

        let v2 = MsgV2 {
            id: 99,
            amount: U256::MAX,
            memo: None,
            extra_flag: Some(true),
        };
        let v2_bytes = to_vec(&v2).unwrap();
        let v1_from_v2: MsgV1 = from_slice(&v2_bytes).unwrap();
        assert_eq!(
            v1_from_v2,
            MsgV1 {
                id: 99,
                amount: U256::MAX,
                memo: None,
            }
        );
    }

    #[test]
    fn malicious_declared_length_does_not_oom_preallocate() {
        #[derive(Debug, Encode, Decode)]
        #[musli(name(type = usize))]
        struct Wrapper {
            #[musli(name = 0, with = vec_bytes)]
            blobs: Vec<Vec<u8>>,
        }

        // Valid 1-field struct tag (`0x82`, 2 entries = 1 k/v pair), field key `0` (`0xc0`),
        // then sequence tag (`0xbf` = SEQUENCE with continuation length) claiming `u64::MAX` elements,
        // followed by truncated EOF.
        let crafted = [
            0x82, 0xc0, 0xbf, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01,
        ];
        assert!(from_slice::<Wrapper>(&crafted).is_err());
    }

    #[test]
    fn wire_codec_macro_round_trips_struct_enum_transparent_and_borrowed() {
        #[crate::wire_codec]
        #[derive(Debug, PartialEq, Eq)]
        struct Owned {
            #[musli(name = 0)]
            id: u64,
            #[musli(name = 1)]
            amount: U256,
            #[musli(name = 2, default, skip_encoding_if = Option::is_none)]
            opt_amount: Option<U256>,
            #[musli(name = 3, default, skip_encoding_if = Option::is_none)]
            memo: Option<Vec<u8>>,
            #[musli(name = 4)]
            raw: Vec<u8>,
            #[musli(name = 5)]
            digest: [u8; 32],
        }

        #[crate::wire_codec(encode)]
        struct Borrowed<'a> {
            #[musli(name = 0)]
            id: u64,
            #[musli(name = 1)]
            amount: &'a U256,
            #[musli(name = 2, skip_encoding_if = Option::is_none)]
            opt_amount: Option<&'a U256>,
            #[musli(name = 3, skip_encoding_if = Option::is_none)]
            memo: Option<&'a [u8]>,
            #[musli(name = 4)]
            raw: &'a [u8],
            #[musli(name = 5)]
            digest: [u8; 32],
        }

        #[crate::wire_codec]
        #[derive(Debug, PartialEq, Eq)]
        enum Ev {
            #[musli(name = 0)]
            Empty,
            #[musli(name = 1)]
            Tuple([u8; 33]),
            #[musli(name = 2)]
            Named {
                #[musli(name = 0)]
                amount: U256,
                #[musli(name = 1)]
                blobs: Vec<Vec<u8>>,
            },
        }

        #[crate::wire_codec(transparent)]
        #[derive(Debug, PartialEq, Eq)]
        struct Salt([u8; 32]);

        #[crate::wire_codec]
        #[derive(Debug, PartialEq, Eq)]
        struct Ping;

        let owned = Owned {
            id: 7,
            amount: U256::from(12345u64),
            opt_amount: Some(U256::from(99u64)),
            memo: Some(vec![1, 2, 3]),
            raw: vec![4, 5, 6, 7],
            digest: [0xab; 32],
        };
        let borrowed = Borrowed {
            id: owned.id,
            amount: &owned.amount,
            opt_amount: owned.opt_amount.as_ref(),
            memo: owned.memo.as_deref(),
            raw: &owned.raw,
            digest: owned.digest,
        };
        let owned_bytes = to_vec(&owned).unwrap();
        let borrowed_bytes = to_vec(&borrowed).unwrap();
        assert_eq!(owned_bytes, borrowed_bytes);
        assert_eq!(from_slice::<Owned>(&owned_bytes).unwrap(), owned);

        for ev in [
            Ev::Empty,
            Ev::Tuple([0x02; 33]),
            Ev::Named {
                amount: U256::MAX,
                blobs: vec![vec![1, 2], vec![3]],
            },
        ] {
            let bytes = to_vec(&ev).unwrap();
            assert_eq!(from_slice::<Ev>(&bytes).unwrap(), ev);
        }

        let salt = Salt([0x55; 32]);
        assert_eq!(from_slice::<Salt>(&to_vec(&salt).unwrap()).unwrap(), salt);
        assert_eq!(from_slice::<Ping>(&to_vec(&Ping).unwrap()).unwrap(), Ping);
    }
}
