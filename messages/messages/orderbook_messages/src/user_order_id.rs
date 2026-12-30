//! A type representing user-provided identifiers for orders during submission
//!
//! Not to be confused with the internal identifier used by the order book
//! (see [`OrderId`]).
use anyhow::anyhow;
use base64::{prelude::BASE64_STANDARD, Engine};
use compact_str::CompactString;
use serde::{Deserialize, Serialize};
use std::{fmt::Display, str::FromStr};
use uuid::Uuid;

/// The maximum length of an [`OrderId`] string in bytes
pub const OID_MAX_LEN_BYTES: usize = 24;

/// User-defined identifier for orders submitted to the T+ system
///
/// This newtype is not strictly necessary but improves T+ in two ways:
///
/// - It allows for a useful memory optimisation by way of [`CompactString`].
///     Essentially, on 64-bit architectures, if our (compacted) string is
///     less than or equal to 24 bytes in length, we will never allocate on the
///     heap.
/// - It mitigates a potential DoS vector whereby an adversary submits orders
///    with extremely large IDs (or, equivalently, many orders with still
///    large IDs) and exhaust memory in either the OB or the OMS.
#[messages_common::wire_codec(transparent)]
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, PartialOrd, Ord, Default, Debug, Hash)]
pub struct UserOrderId(pub CompactString);

impl UserOrderId {
    pub fn too_long(&self) -> bool {
        self.0.len() > OID_MAX_LEN_BYTES
    }

    pub fn uuid() -> anyhow::Result<Self> {
        UserOrderId::from_str(&BASE64_STANDARD.encode(Uuid::new_v4()))
            .map_err(|_| anyhow!("bad UUID!"))
    }
}

impl AsRef<str> for UserOrderId {
    fn as_ref(&self) -> &str {
        self.0.as_ref()
    }
}

impl FromStr for UserOrderId {
    /**
     * We don't need a "real" error type here as there is only one cause for
     * failure of this conversion
     * */
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.len() > OID_MAX_LEN_BYTES {
            Err(())
        } else {
            Ok(Self(CompactString::new(s)))
        }
    }
}

impl Display for UserOrderId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_user_order_id_conversion_from_string() {
        let small = "tplus good!";
        let big = "tplus is good for health, bad for education";
        assert!(small.len() < OID_MAX_LEN_BYTES);
        assert!(big.len() > OID_MAX_LEN_BYTES);

        let small_id = UserOrderId::from_str(small);
        assert!(small_id.is_ok());
        let small_id = small_id.unwrap();
        assert_eq!(small_id.as_ref().len(), small.len());
        assert!(small_id.as_ref().len() < OID_MAX_LEN_BYTES);
        assert_eq!(small_id.0, small);

        let big_id = UserOrderId::from_str(big);
        assert!(big_id.is_err());
    }
}
