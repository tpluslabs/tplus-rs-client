use crate::asset_registry::{RISK_PARAM_RATE_SCALING_DENOMINATOR, RISK_PARAM_SCALING_DENOMINATOR};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

const _: () =
    assert!(RISK_PARAM_RATE_SCALING_DENOMINATOR % (RISK_PARAM_SCALING_DENOMINATOR as u32) == 0);

#[messages_common::wire_codec]
#[derive(Debug, Eq, PartialEq, Clone, Copy, Serialize, Deserialize, ToSchema, Default)]
pub enum ViewOrderStatus {
    #[musli(name = 0)]
    Pending,
    #[musli(name = 1)]
    #[default]
    Open,
    #[musli(name = 2)]
    Partial,
    #[musli(name = 3)]
    Cancelled,
    /// Closed is for canceled order with partial fill
    #[musli(name = 4)]
    Closed,
    #[musli(name = 5)]
    Completed,
}
