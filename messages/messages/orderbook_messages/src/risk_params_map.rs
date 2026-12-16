use crate::risk_parameters::RiskParameters;
use crate::{AssetIdentifier, AssetIndex};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Risk parameters by canonical asset index; JSON object keys are the index as a decimal string.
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

    pub fn get(&self, asset_id: &AssetIdentifier) -> Option<&RiskParameters> {
        if let AssetIdentifier::Index(idx) = asset_id {
            self.0.get(idx)
        } else {
            None
        }
    }
}
