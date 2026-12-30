use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Identifies a trading venue a sub-account can hold balances on: the T+ book
/// itself, or an external one reached through a cross-venue adapter.
///
/// Lives here rather than in the margin engine because the state it keys —
/// margin calls, XVM allocation contributions, netting rows — is carried on wire
/// types, and those cannot depend on the engine that prices them.
#[messages_common::wire_codec(transparent)]
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    ToSchema,
    Default,
)]
pub struct VenueId(pub u64);

impl VenueId {
    /// Native (T+) book. Used when surplus is computed on a local sub-account.
    pub const NATIVE: Self = Self(0);

    pub const fn new(id: u64) -> Self {
        Self(id)
    }

    pub fn inner(&self) -> u64 {
        self.0
    }
}

impl std::fmt::Display for VenueId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Venue({})", self.0)
    }
}

/// Whether a cross-margin venue is decentralized or centralized, as `dex` or `cex`.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    strum_macros::Display,
    strum_macros::EnumString,
)]
#[serde(rename_all = "lowercase")]
#[strum(serialize_all = "lowercase")]
pub enum XmVenueClass {
    Dex,
    Cex,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_xm_venue_class_from_str_round_trip() {
        for (class, segment) in [(XmVenueClass::Dex, "dex"), (XmVenueClass::Cex, "cex")] {
            assert_eq!(class.to_string(), segment);
            assert_eq!(segment.parse::<XmVenueClass>(), Ok(class));
        }
        assert!("Dex".parse::<XmVenueClass>().is_err());
    }
}
