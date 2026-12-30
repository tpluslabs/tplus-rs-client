use serde_repr::{Deserialize_repr, Serialize_repr};

pub const PROTOCOL_VERSION: TplusProtocolVersion = TplusProtocolVersion::InitialVersion;

#[repr(u8)]
#[messages_common::wire_codec]
#[derive(Debug, Deserialize_repr, Serialize_repr, Clone, Ord, PartialOrd, Eq, PartialEq)]
pub enum TplusProtocolVersion {
    #[musli(name = 0)]
    Unknown = 0,
    #[musli(name = 1)]
    InitialVersion = 1,
    /// Settlement requests: drops the `mm_pubkey` field from the signed payload.
    #[musli(name = 2)]
    Version2 = 2,
    /// Settlement requests: signs the `max_fee` bound, `null` when the request sets none.
    #[musli(name = 3)]
    Version3 = 3,
}

impl utoipa::PartialSchema for TplusProtocolVersion {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
        utoipa::openapi::schema::ObjectBuilder::new()
            .schema_type(utoipa::openapi::schema::SchemaType::new(
                utoipa::openapi::schema::Type::Integer,
            ))
            .description(Some(
                "Protocol version: 0 = Unknown, 1 = InitialVersion, 2 = Version2, 3 = Version3",
            ))
            .examples([serde_json::json!(1)])
            .enum_values(Some([0u8, 1, 2, 3]))
            .into()
    }
}

impl utoipa::ToSchema for TplusProtocolVersion {
    fn name() -> std::borrow::Cow<'static, str> {
        std::borrow::Cow::Borrowed("TplusProtocolVersion")
    }
}

/// Implement a signable message with a protocol version for backward compatibility
///
/// If data was generated with a newest version:
/// - It should error (old protocol can't handle new messages)
///
/// If data was generated with a previous version:
/// - It should generate the old representation
/// - New protocol should be able to handle old messages: new fields must have default values
/// - If a new field is mandatory, then we should error here
pub trait SignableMessage {
    /// Get a signable (deterministic representation) of a message for a given protocol version
    fn signable_part(&self) -> anyhow::Result<Vec<u8>>;

    /// Force message to have a version
    fn version(&self) -> &TplusProtocolVersion;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_protocol_version_serializes_as_u8() {
        let version = TplusProtocolVersion::InitialVersion;
        let serialized = serde_json::to_string(&version).unwrap();
        // Should serialize as the numeric value (1), not as a string
        assert_eq!(serialized, "1");

        let unknown = TplusProtocolVersion::Unknown;
        let serialized_unknown = serde_json::to_string(&unknown).unwrap();
        assert_eq!(serialized_unknown, "0");
    }

    #[test]
    fn test_protocol_version_deserializes_from_u8() {
        let deserialized: TplusProtocolVersion = serde_json::from_str("1").unwrap();
        assert_eq!(deserialized, TplusProtocolVersion::InitialVersion);

        let deserialized_unknown: TplusProtocolVersion = serde_json::from_str("0").unwrap();
        assert_eq!(deserialized_unknown, TplusProtocolVersion::Unknown);
    }
}
