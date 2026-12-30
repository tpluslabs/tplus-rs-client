use serde::{Deserialize, Serialize};
use std::fmt::Display;
use utoipa::ToSchema;

#[messages_common::wire_codec]
#[derive(Debug, PartialEq, Eq, Clone, Copy, Serialize, Deserialize, ToSchema)]
pub enum OrderSide {
    #[musli(name = 0)]
    Buy, // Buy<=>Bid
    #[musli(name = 1)]
    Sell, // Sell<=>Ask
}

impl OrderSide {
    pub fn opposite(self) -> Self {
        match self {
            Self::Buy => Self::Sell,
            Self::Sell => Self::Buy,
        }
    }
}

impl Display for OrderSide {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OrderSide::Sell => write!(f, "SELL"),
            OrderSide::Buy => write!(f, "BUY"),
        }
    }
}
