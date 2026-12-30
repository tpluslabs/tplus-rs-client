extern crate self as messages_common;

pub use musli;
pub mod musli_wire;
pub mod user_facing_u256;

/// Re-export attribute macros.
#[doc(hidden)]
pub use messages_common_macros::internal_wire_codec;
pub use messages_common_macros::response_schema_fields;
pub use messages_common_macros::user_facing_u256_fields;
pub use messages_common_macros::wire_codec;
