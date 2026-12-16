//! T+'s identity for an order.

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;

/// A 16-byte identifier assigned to an order by T+. It stays the same across
/// replacements and amendments. JSON encodes it as `0x` and 32 lowercase hex digits.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TplusOrderId([u8; 16]);

impl TplusOrderId {
    /// The all-zero value represents an unassigned order ID.
    pub const UNASSIGNED: Self = Self([0u8; 16]);

    /// The id, unless it is [`Self::UNASSIGNED`].
    pub const fn assigned(self) -> Option<Self> {
        if u128::from_be_bytes(self.0) == 0 {
            None
        } else {
            Some(self)
        }
    }

    pub const fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    pub const fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}

impl Default for TplusOrderId {
    fn default() -> Self {
        Self::UNASSIGNED
    }
}

impl fmt::Display for TplusOrderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "0x{}", hex::encode(self.0))
    }
}

impl fmt::Debug for TplusOrderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "TplusOrderId({self})")
    }
}

/// The string was not `"0x"` followed by 32 lowercase hexadecimal digits.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid T+ order id {0:?}: expected \"0x\" and 32 lowercase hexadecimal digits")]
pub struct ParseTplusOrderIdError(String);

impl FromStr for TplusOrderId {
    type Err = ParseTplusOrderIdError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let err = || ParseTplusOrderIdError(s.to_owned());
        let digits = s.strip_prefix("0x").ok_or_else(err)?;
        if digits.len() != 32
            || !digits
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(err());
        }
        let mut bytes = [0u8; 16];
        hex::decode_to_slice(digits, &mut bytes).map_err(|_| err())?;
        Ok(Self(bytes))
    }
}

impl Serialize for TplusOrderId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if serializer.is_human_readable() {
            serializer.collect_str(self)
        } else {
            serializer.serialize_u128(u128::from_be_bytes(self.0))
        }
    }
}

impl<'de> Deserialize<'de> for TplusOrderId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct IdVisitor;

        impl Visitor<'_> for IdVisitor {
            type Value = TplusOrderId;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a T+ order id: \"0x\" and 32 lowercase hex digits, or one u128")
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                v.parse().map_err(E::custom)
            }

            fn visit_u128<E: de::Error>(self, v: u128) -> Result<Self::Value, E> {
                Ok(TplusOrderId(v.to_be_bytes()))
            }
        }

        if deserializer.is_human_readable() {
            deserializer.deserialize_str(IdVisitor)
        } else {
            deserializer.deserialize_u128(IdVisitor)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_unassigned_id_is_the_zero_position_and_reads_as_none() {
        assert_eq!(TplusOrderId::UNASSIGNED.as_bytes(), &[0u8; 16]);
        assert_eq!(TplusOrderId::UNASSIGNED.assigned(), None);
        let first = TplusOrderId::from_bytes(1u128.to_be_bytes());
        assert_eq!(first.assigned(), Some(first));
        assert_eq!(
            TplusOrderId::UNASSIGNED.to_string(),
            "0x00000000000000000000000000000000"
        );
    }

    #[test]
    fn the_default_is_the_unassigned_id() {
        assert_eq!(TplusOrderId::default(), TplusOrderId::UNASSIGNED);
        assert_eq!(TplusOrderId::default().assigned(), None);
    }

    #[test]
    fn displays_as_0x_and_32_lowercase_hex_digits_and_parses_back() {
        let mut bytes = [0u8; 16];
        bytes[0] = 0xab;
        bytes[15] = 0x01;
        let id = TplusOrderId::from_bytes(bytes);
        let text = id.to_string();
        assert_eq!(text, "0xab000000000000000000000000000001");
        assert_eq!(text.parse::<TplusOrderId>().unwrap(), id);
        let of = TplusOrderId::from_bytes(1_234_567_890_123u128.to_be_bytes());
        assert_eq!(of.to_string().parse::<TplusOrderId>().unwrap(), of);
    }

    #[test]
    fn rejects_anything_but_0x_and_32_lowercase_hex_digits() {
        let digits = "ab".repeat(16);
        for bad in [
            String::new(),
            "0x".to_owned(),
            digits.clone(),
            format!("0X{digits}"),
            format!("0x{}", digits.to_uppercase()),
            format!("0x{}", &digits[1..]),
            format!("0x{digits}0"),
            format!("0x{digits}{digits}"),
            format!("0x{}g", &digits[1..]),
            format!(" 0x{digits}"),
            format!("0x{digits} "),
            format!("0x+{}", &digits[1..]),
        ] {
            assert!(
                bad.parse::<TplusOrderId>().is_err(),
                "{bad:?} must be rejected"
            );
        }
    }

    #[test]
    fn json_is_the_string_form_and_none_is_null() {
        let id = TplusOrderId::from_bytes(1_234_567_890_123u128.to_be_bytes());
        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(json, format!("\"{id}\""));
        assert_eq!(serde_json::from_str::<TplusOrderId>(&json).unwrap(), id);
        assert!(serde_json::from_str::<TplusOrderId>("\"0xab\"").is_err());
        assert!(serde_json::from_str::<TplusOrderId>(&format!("{:?}", id.as_bytes())).is_err());
        let none: Option<TplusOrderId> = None;
        assert_eq!(serde_json::to_string(&none).unwrap(), "null");
        assert_eq!(
            serde_json::from_str::<Option<TplusOrderId>>("null").unwrap(),
            None
        );
    }

    /// Binary formats carry the id as one 128-bit integer: bincode writes its 16 little-endian
    /// bytes and nothing else, bitcode one integer field (`Option` included), MessagePack one
    /// 16-byte binary; a shorter bincode input is refused.
    #[test]
    fn binary_formats_carry_one_128_bit_integer() {
        let id = TplusOrderId::from_bytes(1_234_567_890_123u128.to_be_bytes());
        let bytes = bincode::serialize(&id).unwrap();
        assert_eq!(bytes.len(), 16, "the integer alone, no length");
        let mut reversed = *id.as_bytes();
        reversed.reverse();
        assert_eq!(bytes, reversed, "bincode is little-endian");
        assert_eq!(bincode::deserialize::<TplusOrderId>(&bytes).unwrap(), id);
        let bitcode_bytes = bitcode::serialize(&id).unwrap();
        assert_eq!(
            bitcode::deserialize::<TplusOrderId>(&bitcode_bytes).unwrap(),
            id
        );
        let some = bitcode::serialize(&Some(id)).unwrap();
        assert_eq!(
            bitcode::deserialize::<Option<TplusOrderId>>(&some).unwrap(),
            Some(id)
        );
        let named = rmp_serde::to_vec_named(&Some(id)).unwrap();
        assert_eq!(
            rmp_serde::from_slice::<Option<TplusOrderId>>(&named).unwrap(),
            Some(id)
        );
        assert!(
            bincode::deserialize::<TplusOrderId>(&bytes[..15]).is_err(),
            "15 bytes must be refused"
        );
    }
}
