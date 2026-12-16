use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Identifies a trading venue a sub-account can hold balances on: the T+ book
/// itself, or an external one reached through a cross-venue adapter.
///
/// Lives here rather than in the margin engine because the state it keys —
/// margin calls, XVM allocation contributions, netting rows — is carried on wire
/// types, and those cannot depend on the engine that prices them.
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
