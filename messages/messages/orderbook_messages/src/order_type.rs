use crate::market_quantity::MarketQuantity;
use crate::sync_time_in_force::SyncTimeInForce;
use crate::time_in_force::TimeInForce;
use alloy_primitives::Address;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[messages_common::wire_codec]
#[derive(Debug, PartialEq, Eq, Clone, Serialize, Deserialize, ToSchema)]
pub enum OrderType {
    #[musli(name = 0)]
    Limit {
        /// Price in book price units (example given would be $105,700.25)
        #[musli(name = 0)]
        #[schema(example = 10570025)]
        limit_price: u64,

        /// Quantity in book quantity units (example given would be 0.1000)
        #[musli(name = 1)]
        #[schema(example = 1000)]
        quantity: u64,

        #[musli(name = 2, default)]
        #[serde(default)]
        #[schema(required)]
        time_in_force: TimeInForce,
    },

    #[musli(name = 1)]
    Market {
        #[musli(name = 0)]
        quantity: MarketQuantity,

        #[musli(name = 1, default)]
        #[serde(default)]
        #[schema(required)]
        fill_or_kill: bool,
    },

    /// A market maker's sync quote, resting in that maker's sync book.
    #[musli(name = 2)]
    SyncQuote {
        /// Price in book price units (example given would be $105,700.25)
        #[musli(name = 0)]
        #[schema(example = 10570025)]
        limit_price: u64,

        /// Quantity in book quantity units (example given would be 0.1000)
        #[musli(name = 1)]
        #[schema(example = 1000)]
        quantity: u64,

        #[musli(name = 2, default)]
        #[serde(default)]
        #[schema(required)]
        time_in_force: SyncTimeInForce,

        /// Executor contract address for atomic settlement.
        #[musli(name = 3)]
        #[schema(value_type = String)]
        executor_address: Address,
    },

    /// An immediate-or-cancel limit order routed across one sync book and the main book:
    /// the orderbook picks the sync book that would fill the most of it, walks that book
    /// and the main book together by price (main wins ties), and settles the sync-book
    /// share on chain with that market maker as settler; the main-book share fills as
    /// regular fills. Execution can run main, then sync, then main again. The clearing
    /// engine settles the market's own token and picks the vault settlement nonce.
    #[musli(name = 3)]
    SyncTaker {
        /// Price in book price units (example given would be $105,700.25)
        #[musli(name = 0)]
        #[schema(example = 10570025)]
        limit_price: u64,

        /// Quantity in book quantity units (example given would be 0.1000)
        #[musli(name = 1)]
        #[schema(example = 1000)]
        quantity: u64,
    },
}
