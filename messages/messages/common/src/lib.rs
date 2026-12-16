extern crate self as messages_common;

pub mod user_facing_u256;

/// Re-export attribute macros.
pub use messages_common_macros::response_schema_fields;
pub use messages_common_macros::user_facing_u256_fields;
