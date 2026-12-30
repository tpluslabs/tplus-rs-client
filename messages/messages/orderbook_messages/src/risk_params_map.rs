use crate::risk_parameters::RiskParameters;
use crate::{AssetIdentifier, AssetIndex};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Risk parameters by canonical asset index; JSON object keys are the index as a decimal string.
#[messages_common::wire_codec(transparent)]
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, ToSchema)]
#[schema(value_type = std::collections::BTreeMap<String, RiskParameters>)]
pub struct RiskParamsMap(
    #[serde(serialize_with = "crate::serde_u64_key::serialize")]
    #[serde(deserialize_with = "crate::serde_u64_key::deserialize")]
    pub IndexMap<AssetIndex, RiskParameters>,
);

impl RiskParamsMap {
    pub fn new() -> Self {
        Self(IndexMap::new())
    }

    pub fn risk_parameters(&self, asset_id: &AssetIdentifier) -> RiskParameters {
        self.risk_parameters_ref(asset_id).clone()
    }

    /// Borrowing form of [`Self::risk_parameters`], for read-only callers.
    ///
    /// The owned version clones a `RiskParameters` on every lookup, which the
    /// clearing engine's solvency path does once per asset per user per fill —
    /// enough malloc and drop traffic to show up in a profile. Unknown assets
    /// borrow a shared default rather than materialising one, so the miss path
    /// allocates nothing either.
    pub fn risk_parameters_ref(&self, asset_id: &AssetIdentifier) -> &RiskParameters {
        static DEFAULT: std::sync::LazyLock<RiskParameters> =
            std::sync::LazyLock::new(RiskParameters::default);
        match asset_id {
            AssetIdentifier::Index(idx) => self.0.get(idx).unwrap_or(&DEFAULT),
            AssetIdentifier::Address(_) => &DEFAULT,
        }
    }

    pub fn get(&self, asset_id: &AssetIdentifier) -> Option<&RiskParameters> {
        if let AssetIdentifier::Index(idx) = asset_id {
            self.0.get(idx)
        } else {
            None
        }
    }
}
