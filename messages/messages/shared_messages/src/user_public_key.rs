use alloy_primitives::hex::{FromHex, FromHexError};
use derive_more::From;
use ed25519_dalek::SignatureError as Error;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::de::{SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::any::type_name;
use std::fmt;
use std::fmt::Display;
use std::str::FromStr;

#[derive(Serialize, Deserialize)]
struct UserPublicKeyRepr([u8; 32]);

impl From<UserPublicKeyRepr> for UserPublicKey {
    fn from(r: UserPublicKeyRepr) -> Self {
        UserPublicKey(r.0)
    }
}

/// t+ user public keys are derived using the ed25519 format which is 32-bytes.
/// A benefit to using 32-bytes is that it fits into the EVM word size and
/// can be used as hash-map keys on smart-contracts.
#[messages_common::wire_codec(transparent)]
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, From, Copy, Default)]
pub struct UserPublicKey(pub [u8; 32]);

impl utoipa::PartialSchema for UserPublicKey {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
        utoipa::openapi::schema::ObjectBuilder::new()
            .schema_type(utoipa::openapi::schema::SchemaType::new(
                utoipa::openapi::schema::Type::String,
            ))
            .description(Some(
                "Ed25519 public key as a 64-character hex string (32 bytes)",
            ))
            .examples([serde_json::json!(
                "eb886a56f9f0efa64432678cebf1270e9314a758e6eb697a606202a451e3e82e"
            )])
            .into()
    }
}

impl utoipa::ToSchema for UserPublicKey {
    fn name() -> std::borrow::Cow<'static, str> {
        std::borrow::Cow::Borrowed("UserPublicKey")
    }
}

impl fmt::Debug for UserPublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", hex::encode(self.0))
    }
}

impl<'de> Deserialize<'de> for UserPublicKey {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct UserPublicKeyVisitor;

        impl<'de> Visitor<'de> for UserPublicKeyVisitor {
            type Value = UserPublicKey;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a string or list of integers for UserPublicKey")
            }

            fn visit_str<E>(self, s: &str) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                UserPublicKey::from_str(s).map_err(E::custom)
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                let mut out = [0u8; 32];
                for out_byte in &mut out {
                    match seq.next_element()? {
                        Some(byte) => *out_byte = byte,
                        None => {
                            // right-pad short arrays with zeros
                            break;
                        }
                    }
                }

                if seq.next_element::<u8>()?.is_some() {
                    return Err(serde::de::Error::invalid_length(33, &"at most 32 bytes"));
                }

                Ok(UserPublicKey::from(out))
            }
        }

        let is_json = type_name::<D>().contains("serde_json::");
        if is_json {
            deserializer.deserialize_any(UserPublicKeyVisitor)
        } else {
            let repr = UserPublicKeyRepr::deserialize(deserializer)?;
            Ok(repr.into())
        }
    }
}

impl Serialize for UserPublicKey {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let is_json = type_name::<S>().contains("serde_json::");
        if is_json {
            serializer.serialize_str(&self.to_string())
        } else {
            UserPublicKeyRepr(self.0).serialize(serializer)
        }
    }
}

impl FromHex for UserPublicKey {
    type Error = FromHexError;

    fn from_hex<T: AsRef<[u8]>>(hex: T) -> Result<Self, Self::Error> {
        let bytes = alloy_primitives::hex::decode(hex)?;
        let slice: &[u8] = &bytes;
        let array: [u8; 32] = slice
            .try_into()
            .map_err(|_| FromHexError::InvalidStringLength)?;

        Ok(UserPublicKey(array))
    }
}

impl FromStr for UserPublicKey {
    type Err = FromHexError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::from_hex(s)
    }
}

impl From<VerifyingKey> for UserPublicKey {
    fn from(v: VerifyingKey) -> Self {
        Self(v.to_bytes())
    }
}

impl AsRef<[u8]> for UserPublicKey {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl TryFrom<&[u8]> for UserPublicKey {
    type Error = anyhow::Error;

    fn try_from(v: &[u8]) -> Result<Self, Self::Error> {
        let arr: [u8; 32] = v.try_into()?;
        Ok(Self(arr))
    }
}

impl TryFrom<Vec<u8>> for UserPublicKey {
    type Error = anyhow::Error;

    fn try_from(v: Vec<u8>) -> Result<Self, Self::Error> {
        let arr: [u8; 32] = v
            .try_into()
            .map_err(|_| anyhow::Error::msg("Invalid size"))?;
        Ok(Self(arr))
    }
}

impl Verifier<Vec<u8>> for UserPublicKey {
    fn verify(&self, msg: &[u8], signature: &Vec<u8>) -> Result<(), Error> {
        let sig_arr: &[u8; 64] = signature.as_slice().try_into().map_err(|_| Error::new())?;
        let signature = Signature::from_bytes(sig_arr);
        let key = self.verifying_key().map_err(|_err| Error::new())?;
        key.verify(msg, &signature)
    }
}

impl UserPublicKey {
    pub const ZERO: Self = UserPublicKey([0u8; 32]);

    pub const fn new(p0: [u8; 32]) -> UserPublicKey {
        Self(p0)
    }

    fn verifying_key(&self) -> Result<VerifyingKey, anyhow::Error> {
        Ok(VerifyingKey::from_bytes(&self.0)?)
    }
}

impl Display for UserPublicKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", hex::encode(self.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloy_primitives::hex;

    #[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
    struct Test {
        pub user: UserPublicKey,
    }

    #[test]
    fn test_valid() {
        let user = UserPublicKey(hex!(
            "eb886a56f9f0efa64432678cebf1270e9314a758e6eb697a606202a451e3e82e"
        ));
        let expected = hex!("eb886a56f9f0efa64432678cebf1270e9314a758e6eb697a606202a451e3e82e");
        assert_eq!(user.0, expected);
    }

    #[test]
    fn test_invalid() {
        let bigger: &[u8] = &[0u8; 64];
        let user = UserPublicKey::try_from(bigger);
        assert!(user.is_err());
    }

    #[test]
    fn test_parse() {
        let user_str = "0xeb886a56f9f0efa64432678cebf1270e9314a758e6eb697a606202a451e3e82e";
        let user: UserPublicKey = user_str.parse().unwrap();
        let expected = hex!("eb886a56f9f0efa64432678cebf1270e9314a758e6eb697a606202a451e3e82e");
        assert_eq!(user.0, expected);
    }

    #[test]
    fn test_json() {
        assert_eq!(
            serde_json::from_str::<Test>(
                r#"{"user": "0xeb886a56f9f0efa64432678cebf1270e9314a758e6eb697a606202a451e3e82e"}"#
            )
            .unwrap(),
            Test {
                user: UserPublicKey(hex!(
                    "eb886a56f9f0efa64432678cebf1270e9314a758e6eb697a606202a451e3e82e"
                ))
            }
        );
        assert_eq!(
            serde_json::from_str::<Test>(
                r#"{"user": [235, 136, 106, 86, 249, 240, 239, 166, 68,  50, 103, 140, 235, 241,  39, 14, 147,  20, 167,  88, 230, 235, 105, 122, 96,  98,  2, 164,  81, 227, 232, 46]}"#
            ).unwrap(),
            Test {
                user: UserPublicKey(hex!("eb886a56f9f0efa64432678cebf1270e9314a758e6eb697a606202a451e3e82e"))
            }
        );
    }

    #[test]
    fn test_musli_wire() {
        let user = UserPublicKey(hex!(
            "eb886a56f9f0efa64432678cebf1270e9314a758e6eb697a606202a451e3e82e"
        ));
        assert_eq!(
            messages_common::musli_wire::from_slice::<UserPublicKey>(
                &messages_common::musli_wire::to_vec(&user).unwrap()
            )
            .unwrap(),
            user
        );
    }
}
