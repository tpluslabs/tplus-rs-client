//! T+'s identity for an order.

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;

/// T+'s identity for an order: the position, in its market's replicated history, of the
/// entry that admitted it. Sixteen bytes, big-endian: the stream epoch (`u32`), the rank of the
/// admitting tenure within that epoch (`u32`), then the entry's sequence (`u64`).
///
/// The orderbook assigns it when it admits the order; the client never chooses it. It is the
/// same on every node and for the order's whole life, a replace or an amend included, no two
/// orders of one market share it, and it travels on `OrderCreated` and on every event of the
/// order.
///
/// An order that never enters a book (an ADL order, which the liquidator builds and fills
/// itself) has no such position: its issuer draws its id in a range no orderbook stamps
/// ([`Self::off_book`]), so that every order has an id and is keyed by it everywhere.
///
/// JSON carries it as `"0x"` followed by 32 lowercase hexadecimal digits; binary formats carry
/// one 128-bit integer. Within a market, ids order as the entries that admitted the orders, and
/// an id drawn off the book orders after all of them.
/// [`Self::UNASSIGNED`], the all-zero position, is the id of no order; it stands where an event
/// carries the field without an `Option`.
// How the orderbook guarantees this: it stamps the position it reserved for the entry before
// applying it, and a replica reads the same position off the replayed entry. The tenure rank
// comes from the orderbook's register of the epoch's tenures (every tenure that admitted an
// order, oldest first, the ones a reconstruction steps over included), so a rank is never
// reused within an epoch and an entry a dead tenure published but never replicated keeps its
// own tenure; a sequence is never reused within a tenure, and epochs only grow (the history
// starts over at a council reset). An input re-executed after a reconstruction keeps the id its
// first admission gave it. No entry is ever reserved or applied at sequence 0, so the all-zero
// position names no order. Bincode writes the integer's 16 little-endian bytes, MessagePack a
// 16-byte binary.
// The integer form and the plain field on `OrderCreated` are the matching engine's hot path:
// bitcode encodes one integer field where a bytes field costs it a length and 16 element
// encodes, and an `Option` an enum encoder per event, measured at 5 % of the saturated engine
// on 2026-11-13 (tplus-services#2814, Performance).
#[messages_common::wire_codec(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TplusOrderId([u8; 16]);

impl TplusOrderId {
    /// The id of no order: the all-zero position (epoch 0, tenure 0, sequence 0), the position of
    /// no entry. Carried where an event has no `Option` to say "none".
    pub const UNASSIGNED: Self = Self([0u8; 16]);

    /// The id, unless it is [`Self::UNASSIGNED`].
    pub const fn assigned(self) -> Option<Self> {
        if u128::from_be_bytes(self.0) == 0 {
            None
        } else {
            Some(self)
        }
    }

    /// The stream epoch of an id drawn off the book ([`Self::off_book`]). No orderbook stamps
    /// it: [`Self::from_position`] refuses it.
    pub const OFF_BOOK_STREAM_EPOCH: u32 = u32::MAX;

    pub const fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    pub const fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }

    /// The id of the order admitted by the entry at `sequence` of the tenure of rank
    /// `tenure` in the history of `stream_epoch`.
    pub const fn from_parts(stream_epoch: u32, tenure: u32, sequence: u64) -> Self {
        let e = stream_epoch.to_be_bytes();
        let t = tenure.to_be_bytes();
        let q = sequence.to_be_bytes();
        Self([
            e[0], e[1], e[2], e[3], t[0], t[1], t[2], t[3], q[0], q[1], q[2], q[3], q[4], q[5],
            q[6], q[7],
        ])
    }

    /// [`Self::from_parts`] as an orderbook stamps it, from the position of the admitting
    /// entry: `None` when `stream_epoch` or `tenure` does not fit 32 bits (four billion council
    /// resets, or as many views in one stream epoch), and for the last stream epoch, which is
    /// kept for the ids drawn off the book.
    pub fn from_position(stream_epoch: u64, tenure: usize, sequence: u64) -> Option<Self> {
        let stream_epoch = u32::try_from(stream_epoch)
            .ok()
            .filter(|epoch| *epoch != Self::OFF_BOOK_STREAM_EPOCH)?;
        let tenure = u32::try_from(tenure).ok()?;
        Some(Self::from_parts(stream_epoch, tenure, sequence))
    }

    /// The id of an order that never enters a book: [`Self::OFF_BOOK_STREAM_EPOCH`], then
    /// `unique`, twelve bytes its issuer draws. It is no entry's position, so it is the id of
    /// no order a book admitted.
    pub const fn off_book(unique: [u8; 12]) -> Self {
        let e = Self::OFF_BOOK_STREAM_EPOCH.to_be_bytes();
        let u = unique;
        Self([
            e[0], e[1], e[2], e[3], u[0], u[1], u[2], u[3], u[4], u[5], u[6], u[7], u[8], u[9],
            u[10], u[11],
        ])
    }

    /// [`Self::off_book`] with its twelve bytes drawn at random: the last twelve of a version
    /// 4 UUID, 90 random bits.
    pub fn random_off_book() -> Self {
        let uuid = uuid::Uuid::new_v4();
        let mut unique = [0u8; 12];
        unique.copy_from_slice(&uuid.as_bytes()[4..]);
        Self::off_book(unique)
    }

    /// The stream epoch of the admitting entry.
    pub const fn stream_epoch(&self) -> u32 {
        u32::from_be_bytes([self.0[0], self.0[1], self.0[2], self.0[3]])
    }

    /// The rank of the admitting tenure in its epoch's replication history.
    pub const fn tenure(&self) -> u32 {
        u32::from_be_bytes([self.0[4], self.0[5], self.0[6], self.0[7]])
    }

    /// The replicated sequence of the admitting entry.
    pub const fn sequence(&self) -> u64 {
        u64::from_be_bytes([
            self.0[8], self.0[9], self.0[10], self.0[11], self.0[12], self.0[13], self.0[14],
            self.0[15],
        ])
    }
}

/// [`TplusOrderId::UNASSIGNED`], the id of no order: what a test fixture built without an
/// order carries.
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

    /// An id drawn off the book is an id like any other (assigned, sixteen bytes, its own),
    /// in the one stream epoch no orderbook stamps: a position in that stream epoch, or
    /// whose `stream_epoch` or `tenure` does not fit 32 bits, gives no id, and every other
    /// position gives the id of its parts.
    #[test]
    fn an_id_drawn_off_the_book_is_no_position_an_orderbook_stamps() {
        let drawn = TplusOrderId::random_off_book();
        assert_eq!(drawn.assigned(), Some(drawn));
        assert_eq!(drawn.stream_epoch(), TplusOrderId::OFF_BOOK_STREAM_EPOCH);
        assert_ne!(
            drawn,
            TplusOrderId::random_off_book(),
            "each draw is its own"
        );
        let fixed = TplusOrderId::off_book([7; 12]);
        assert_eq!(&fixed.as_bytes()[..4], &u32::MAX.to_be_bytes());
        assert_eq!(&fixed.as_bytes()[4..], &[7; 12]);
        assert_eq!(fixed.to_string().parse(), Ok(fixed));

        let last_epoch = u64::from(TplusOrderId::OFF_BOOK_STREAM_EPOCH);
        assert_eq!(TplusOrderId::from_position(last_epoch, 0, 1), None);
        assert_eq!(TplusOrderId::from_position(last_epoch + 1, 0, 1), None);
        assert_eq!(
            TplusOrderId::from_position(3, u32::MAX as usize + 1, 1),
            None
        );
        assert_eq!(
            TplusOrderId::from_position(last_epoch - 1, u32::MAX as usize, 9),
            Some(TplusOrderId::from_parts(u32::MAX - 1, u32::MAX, 9))
        );
        assert_eq!(
            TplusOrderId::from_position(3, 2, 1),
            Some(TplusOrderId::from_parts(3, 2, 1))
        );
        assert!(
            TplusOrderId::from_parts(u32::MAX - 1, u32::MAX, u64::MAX) < fixed,
            "after every position"
        );
    }

    #[test]
    fn the_id_is_the_epoch_the_tenure_rank_then_the_sequence() {
        let id = TplusOrderId::from_parts(3, 2, 1_234_567_890_123);
        assert_eq!(&id.as_bytes()[..4], &3u32.to_be_bytes());
        assert_eq!(&id.as_bytes()[4..8], &2u32.to_be_bytes());
        assert_eq!(&id.as_bytes()[8..], &1_234_567_890_123u64.to_be_bytes());
        assert_eq!(id.stream_epoch(), 3);
        assert_eq!(id.tenure(), 2);
        assert_eq!(id.sequence(), 1_234_567_890_123);
    }

    /// Two entries are two orders: another sequence, another tenure or another epoch each
    /// give another id, and ids order as the history does, epoch first.
    #[test]
    fn ids_of_one_market_order_as_the_entries_that_admitted_the_orders() {
        let id = TplusOrderId::from_parts(1, 1, 500);
        assert!(
            id < TplusOrderId::from_parts(1, 1, 501),
            "the next entry of the tenure"
        );
        assert!(
            id < TplusOrderId::from_parts(1, 2, 7),
            "a later tenure, a lower sequence"
        );
        assert!(
            id < TplusOrderId::from_parts(2, 0, 0),
            "a later epoch, everything restarted"
        );
        assert_ne!(
            id,
            TplusOrderId::from_parts(1, 0, 500),
            "a dead tenure's entry at 500"
        );
    }

    /// The all-zero id is the position of no entry and reads as none; any admitted position,
    /// entry 1 of the first tenure of epoch 0 included, is assigned.
    #[test]
    fn the_unassigned_id_is_the_zero_position_and_reads_as_none() {
        assert_eq!(TplusOrderId::UNASSIGNED.as_bytes(), &[0u8; 16]);
        assert_eq!(TplusOrderId::UNASSIGNED.assigned(), None);
        assert_eq!(TplusOrderId::from_parts(0, 0, 0), TplusOrderId::UNASSIGNED);
        let first = TplusOrderId::from_parts(0, 0, 1);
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
        let of = TplusOrderId::from_parts(3, 2, 1_234_567_890_123);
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
        let id = TplusOrderId::from_parts(3, 2, 1_234_567_890_123);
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

    /// Binary formats carry the id compactly: bincode writes its 16 little-endian bytes and
    /// nothing else, `musli::wire` writes its 16 raw bytes (`#[musli(bytes)]`), and MessagePack
    /// writes one 16-byte binary; a shorter bincode input is refused.
    #[test]
    fn binary_formats_carry_one_128_bit_integer() {
        let id = TplusOrderId::from_parts(3, 2, 1_234_567_890_123);
        let bytes = bincode::serialize(&id).unwrap();
        assert_eq!(bytes.len(), 16, "the integer alone, no length");
        let mut reversed = *id.as_bytes();
        reversed.reverse();
        assert_eq!(bytes, reversed, "bincode is little-endian");
        assert_eq!(bincode::deserialize::<TplusOrderId>(&bytes).unwrap(), id);
        let musli_bytes = messages_common::musli_wire::to_vec(&id).unwrap();
        // 1-byte musli length/prefix tag (16 bytes) + 16 raw big-endian bytes.
        assert_eq!(musli_bytes.len(), 17);
        assert_eq!(&musli_bytes[1..], id.as_bytes());
        assert_eq!(
            messages_common::musli_wire::from_slice::<TplusOrderId>(&musli_bytes).unwrap(),
            id
        );
        let some = messages_common::musli_wire::to_vec(&Some(id)).unwrap();
        assert_eq!(
            messages_common::musli_wire::from_slice::<Option<TplusOrderId>>(&some).unwrap(),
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
