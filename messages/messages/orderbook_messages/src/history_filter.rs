//! Predicates over a user's order/trade history, shared by the services that serve
//! it and the clients that request it. Storage-agnostic: a backend translates these
//! into its own query language or matches its records against them.

use crate::account_index::AccountIndex;
use crate::order_side::OrderSide;
use crate::user_order_id::UserOrderId;
use crate::view_model_book_order::ViewOrderStatus;
use crate::TradeStatus;
use serde::de::{self, Deserializer};
use serde::{Deserialize, Serialize};
use std::fmt::Display;
use std::str::FromStr;

/// Non-paging predicates over a user's order history. `None` leaves a field unfiltered.
/// The window applies to when the order was created, not when it last changed.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UserOrdersQuery {
    pub sub_account: Option<AccountIndex>,
    #[serde(rename = "start_time")]
    pub start_time_ns: Option<u64>,
    #[serde(rename = "end_time")]
    pub end_time_ns: Option<u64>,
    #[serde(deserialize_with = "lenient_option")]
    pub side: Option<OrderSide>,
    #[serde(deserialize_with = "lenient_option")]
    pub status: Option<ViewOrderStatus>,
    /// Every order the user placed under this client order id: one per incarnation once the
    /// orderbook lets an ended order's id be reused, told apart by their T+ order id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order_id: Option<UserOrderId>,
}

impl UserOrdersQuery {
    pub fn for_sub_account(sub_account: AccountIndex) -> Self {
        Self {
            sub_account: Some(sub_account),
            ..Default::default()
        }
    }
}

/// Non-paging predicates over a user's trade history. `None` leaves a field unfiltered.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UserTradesQuery {
    pub sub_account: Option<AccountIndex>,
    #[serde(rename = "start_time")]
    pub start_time_ns: Option<u64>,
    #[serde(rename = "end_time")]
    pub end_time_ns: Option<u64>,
    #[serde(deserialize_with = "lenient_option")]
    pub side: Option<OrderSide>,
    #[serde(deserialize_with = "lenient_option")]
    pub status: Option<TradeStatus>,
}

/// Case-insensitive, so `buy`, `Buy` and `BUY` all parse. Query strings carry these
/// as free text, unlike the PascalCase the JSON representation uses.
impl FromStr for OrderSide {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.to_ascii_lowercase().as_str() {
            "buy" => Ok(OrderSide::Buy),
            "sell" => Ok(OrderSide::Sell),
            other => Err(format!(
                "unknown order side `{other}`, expected buy or sell"
            )),
        }
    }
}

/// Case-insensitive; see [`OrderSide`]'s implementation.
impl FromStr for ViewOrderStatus {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.to_ascii_lowercase().as_str() {
            "pending" => Ok(ViewOrderStatus::Pending),
            "open" => Ok(ViewOrderStatus::Open),
            "partial" => Ok(ViewOrderStatus::Partial),
            "cancelled" => Ok(ViewOrderStatus::Cancelled),
            "closed" => Ok(ViewOrderStatus::Closed),
            "completed" => Ok(ViewOrderStatus::Completed),
            other => Err(format!(
                "unknown order status `{other}`, expected one of pending, open, partial, \
                 cancelled, closed, completed"
            )),
        }
    }
}

/// Case-insensitive; see [`OrderSide`]'s implementation.
impl FromStr for TradeStatus {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.to_ascii_lowercase().as_str() {
            "confirmed" => Ok(TradeStatus::Confirmed),
            "finalized" => Ok(TradeStatus::Finalized),
            "rollbacked" => Ok(TradeStatus::Rollbacked),
            other => Err(format!(
                "unknown trade status `{other}`, expected one of confirmed, finalized, rollbacked"
            )),
        }
    }
}

pub fn lenient_option<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: FromStr,
    T::Err: Display,
{
    let Some(raw) = Option::<String>::deserialize(deserializer)? else {
        return Ok(None);
    };

    T::from_str(&raw).map(Some).map_err(de::Error::custom)
}
