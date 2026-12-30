use crate::user_order_id::UserOrderId;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[messages_common::wire_codec]
#[derive(Debug, PartialEq, Eq, Clone, Serialize, Deserialize, ToSchema)]
pub struct OrderTrigger {
    /// This order will only be enabled when the parent order id is executed
    #[musli(name = 0, default, skip_encoding_if = Option::is_none)]
    #[schema(value_type = Option<String>, example = "rt6G7V8gRAG4p7lfidkeUw==", required)]
    pub parent_order_id: Option<UserOrderId>,
    /// Conditional matching semantics for this order
    #[musli(name = 1)]
    pub condition: PriceTrigger,
}

#[messages_common::wire_codec]
#[derive(Debug, PartialEq, Eq, Clone, Copy, Serialize, Deserialize, ToSchema)]
pub enum PriceTrigger {
    #[musli(name = 0)]
    PriceAbove {
        /// Price in book price units (example given would be 105_700.25$)
        #[musli(name = 0)]
        #[schema(example = 10570025)]
        price: u64,
    },
    #[musli(name = 1)]
    PriceBelow {
        /// Price in book price units (example given would be 105_700.25$)
        #[musli(name = 0)]
        #[schema(example = 10570025)]
        price: u64,
    },
}
