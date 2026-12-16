use crate::market_quantity::MarketQuantity;
use crate::sync_time_in_force::SyncTimeInForce;
use crate::time_in_force::TimeInForce;
use alloy_primitives::Address;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, PartialEq, Eq, Clone, Serialize, Deserialize, ToSchema)]
pub enum OrderType {
    Limit {
        /// Price in book price units (example given would be $105,700.25)
        #[schema(example = 10570025)]
        limit_price: u64,

        /// Quantity in book quantity units (example given would be 0.1000)
        #[schema(example = 1000)]
        quantity: u64,

        #[serde(default)]
        #[schema(required)]
        time_in_force: TimeInForce,
    },

    Market {
        quantity: MarketQuantity,

        #[serde(default)]
        #[schema(required)]
        fill_or_kill: bool,
    },

    /// A market maker's sync quote, resting in that maker's sync book.
    SyncQuote {
        /// Price in book price units (example given would be $105,700.25)
        #[schema(example = 10570025)]
        limit_price: u64,

        /// Quantity in book quantity units (example given would be 0.1000)
        #[schema(example = 1000)]
        quantity: u64,

        #[serde(default)]
        #[schema(required)]
        time_in_force: SyncTimeInForce,

        /// Executor contract address for atomic settlement.
        #[schema(value_type = String)]
        executor_address: Address,
    },

    /// An immediate-or-cancel limit order routed across one sync book and the main book:
    /// the orderbook picks the sync book that would fill the most of it, walks that book
    /// and the main book together by price (main wins ties), and settles the sync-book
    /// share on chain with that market maker as settler; the main-book share fills as
    /// regular fills. Execution can run main, then sync, then main again. The clearing
    /// engine settles the market's own token and picks the vault settlement nonce.
    SyncTaker {
        /// Price in book price units (example given would be $105,700.25)
        #[schema(example = 10570025)]
        limit_price: u64,

        /// Quantity in book quantity units (example given would be 0.1000)
        #[schema(example = 1000)]
        quantity: u64,
    },
}
