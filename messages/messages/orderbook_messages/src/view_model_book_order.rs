use crate::asset_registry::{RISK_PARAM_RATE_SCALING_DENOMINATOR, RISK_PARAM_SCALING_DENOMINATOR};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

const _: () =
    assert!(RISK_PARAM_RATE_SCALING_DENOMINATOR % (RISK_PARAM_SCALING_DENOMINATOR as u32) == 0);

#[derive(Debug, Eq, PartialEq, Clone, Copy, Serialize, Deserialize, ToSchema, Default)]
pub enum ViewOrderStatus {
    Pending,
    #[default]
    Open,
    Partial,
    Cancelled,
    /// Closed is for canceled order with partial fill
    Closed,
    Completed,
}
