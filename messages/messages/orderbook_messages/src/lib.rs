#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::unwrap_used))]
#![cfg_attr(not(test), deny(clippy::expect_used))]
#![cfg_attr(not(test), deny(clippy::panic))]
#![cfg_attr(test, allow(clippy::arithmetic_side_effects))]

extern crate core;

pub mod account_index;
pub mod accounting_operation;
pub mod actions;
pub mod asset_index;
pub mod books_config;
pub mod events;
pub mod history_filter;
pub mod interval;
pub mod json;
pub mod margin_tables;
pub mod market;
pub mod market_data;
pub mod market_quantity;
pub mod match_finalization_result;
pub mod open_interest;
pub mod order_side;
pub mod order_trigger;
pub mod order_type;
pub mod sync_time_in_force;
pub mod ticker;
pub mod time_in_force;
mod trade;
pub mod trade_id;
pub use messages_common::user_facing_u256;
pub mod tplus_order_id;
pub mod user;
mod user_inventory;
pub mod user_order_id;
mod venue;
mod view_model_book_order;

pub mod approval;
pub mod asset_config;
pub mod asset_registry;
pub mod funding_fee_tier;
pub mod multisig;
pub mod operator_settings;
pub mod risk_parameters;
pub mod risk_params_map;
pub mod serde_u64_key;
pub mod sub_account;
pub mod user_requests;

pub use asset_index::*;
pub use history_filter::{UserOrdersQuery, UserTradesQuery};
pub use margin_tables::{AssetNettingRow, VenueFadeRow};
pub use match_finalization_result::*;
pub use shared_messages::pagination::{pagination_meta, PageMeta};
pub use trade::*;
pub use user_inventory::*;
pub use venue::*;
pub use view_model_book_order::*;
