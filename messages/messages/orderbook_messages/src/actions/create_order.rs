use crate::account_index::TradingAccountIndex;
use crate::asset_index::AssetIdentifier;
use crate::books_config::MAX_TRADING_FEES_RATE_PPM_BOUND;
use crate::multisig::AdditionalSigner;
use crate::order_side::OrderSide;
use crate::order_trigger::OrderTrigger;
use crate::order_type::OrderType;
use crate::time_in_force::TimeInForce;
use crate::user::UserPublicKey;
use crate::user_order_id::UserOrderId;
use serde::{Deserialize, Serialize};
use shared_messages::{encode_signable, SignableMessage, TplusProtocolVersion, PROTOCOL_VERSION};
use utoipa::ToSchema;

/// User-provided information for an order
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct UserOrder {
    /// Public-key used to sign this order
    pub signer: UserPublicKey,
    /// User-defined (presumably unique) identifier for this order
    #[schema(value_type = String, example = "rt6G7V8gRAG4p7lfidkeUw==")]
    pub order_id: UserOrderId,
    /// Asset being traded
    #[schema(example = "200", value_type = String)]
    pub base_asset: AssetIdentifier,
    /// Decimal precision of prices in the order book for this asset
    #[schema(example = 2)]
    pub book_price_decimals: i8,
    /// Decimal precision of quantities in the order book for this asset
    #[schema(example = 4)]
    pub book_quantity_decimals: i8,
    /// Type of this order (i.e., limit or market)
    pub details: OrderType,
    /// Which side of the market that this order is on
    pub side: OrderSide,
    /// Criteria to enable the order
    #[schema(required)]
    pub trigger: Option<OrderTrigger>,
    /// Timestamp, in nanoseconds, when this order was created
    #[schema(example = 1750146943779456128u64)]
    pub creation_timestamp_ns: u64,
    /// Specify subaccount and trade type (spot or margin) for this order
    pub target: TradeTarget,
    /// Set to true if the order should be rejected if it would increase position or flip position side
    pub reduce_only: bool,
    /// Maximal trading fees rate for the execution of the order.
    /// This is expressed as 100th of bps (divided by 1 000 000)
    pub max_trading_fees_rate: u64,
    /// Used for backward compatibility
    pub protocol_version: TplusProtocolVersion,
}

impl UserOrder {
    #[inline]
    pub fn is_margin(&self) -> bool {
        !self.target.is_spot
    }

    #[inline]
    pub fn has_valid_max_trading_fees_rate(&self) -> bool {
        self.max_trading_fees_rate <= MAX_TRADING_FEES_RATE_PPM_BOUND
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, ToSchema, PartialOrd, Ord)]
pub struct TradeTarget {
    /// Trading account to trade from. Account zero is the Funding account and cannot trade.
    pub account: TradingAccountIndex,
    /// Identifies whether to spend on the spot balance or margin balances.
    pub is_spot: bool,
}

impl Default for TradeTarget {
    fn default() -> Self {
        Self {
            account: TradingAccountIndex::DEFAULT,
            is_spot: false,
        }
    }
}

impl TradeTarget {
    /// Trade target set to margin account and to spend spot balance
    pub fn margin_account_spot_trade() -> Self {
        TradeTarget {
            account: TradingAccountIndex::DEFAULT,
            is_spot: true,
        }
    }

    /// Trade target set to margin account and to spend margin balance
    pub fn margin_account_margin_trade() -> Self {
        TradeTarget {
            account: TradingAccountIndex::DEFAULT,
            is_spot: false,
        }
    }
}

impl SignableMessage for UserOrder {
    fn signable_part(&self) -> anyhow::Result<Vec<u8>> {
        encode_signable(&self, &self.protocol_version, &PROTOCOL_VERSION)
    }

    fn version(&self) -> &TplusProtocolVersion {
        &self.protocol_version
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct CreateOrderRequest {
    pub order: UserOrder,
    pub signature: Vec<u8>,
    /// Client-set timestamp (nanoseconds since Unix epoch) of when the order was signed.
    #[schema(example = 1750146943779456128u64)]
    pub post_sign_timestamp: u64,
    /// Timestamp (nanoseconds since Unix epoch) of order reception by the OMS. Set by the server.
    #[serde(default)]
    pub receive_timestamp_ns: Option<u64>,
    #[serde(default)]
    pub additional_signers: Vec<AdditionalSigner>,
}

impl UserOrder {
    pub fn is_fill_or_kill(&self) -> bool {
        match self.details {
            OrderType::Limit { time_in_force, .. } => match time_in_force {
                TimeInForce::GoodTilCancel { .. } => false,
                TimeInForce::GoodTilDate { .. } => false,
                TimeInForce::ImmediateOrCancel { fill_or_kill } => fill_or_kill,
            },
            OrderType::SyncQuote { .. } | OrderType::SyncTaker { .. } => false,
            OrderType::Market { fill_or_kill, .. } => fill_or_kill,
        }
    }

    /// A sync taker is always immediate-or-cancel: whatever its sync-book fill leaves
    /// over takes from the main book and never rests.
    pub fn time_in_force(&self) -> Option<TimeInForce> {
        match self.details {
            OrderType::Limit { time_in_force, .. } => Some(time_in_force),
            OrderType::SyncTaker { .. } => Some(TimeInForce::ImmediateOrCancel {
                fill_or_kill: false,
            }),
            OrderType::SyncQuote { .. } | OrderType::Market { .. } => None,
        }
    }

    pub fn is_immediate_or_cancel(&self) -> bool {
        self.time_in_force()
            .map(|x| matches!(x, TimeInForce::ImmediateOrCancel { .. }))
            .unwrap_or(false)
    }

    /// `true` for either side of a sync trade: a maker's sync quote or a sync taker.
    pub fn is_sync_order(&self) -> bool {
        matches!(
            self.details,
            OrderType::SyncQuote { .. } | OrderType::SyncTaker { .. }
        )
    }

    /// A market maker's sync quote is the post-only sync order; a sync taker is
    /// immediate-or-cancel.
    pub fn is_sync_quote(&self) -> bool {
        self.is_sync_order() && self.is_post_only()
    }

    /// A sync quote only ever rests in its sync book, so it is post-only.
    pub fn is_post_only(&self) -> bool {
        matches!(
            self.details,
            OrderType::SyncQuote { .. }
                | OrderType::Limit {
                    time_in_force: TimeInForce::GoodTilCancel { post_only: true }
                        | TimeInForce::GoodTilDate {
                            post_only: true,
                            ..
                        },
                    ..
                }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::user_order_id::UserOrderId;
    use shared_messages::PROTOCOL_VERSION;
    use std::str::FromStr;

    fn sync_taker_order() -> UserOrder {
        UserOrder {
            signer: UserPublicKey::default(),
            order_id: UserOrderId::from_str("sync-test").unwrap(),
            base_asset: AssetIdentifier::Index(1),
            book_price_decimals: 2,
            book_quantity_decimals: 4,
            details: OrderType::SyncTaker {
                limit_price: 10000,
                quantity: 1000,
            },
            side: OrderSide::Buy,
            trigger: None,
            creation_timestamp_ns: 0,
            target: TradeTarget::margin_account_spot_trade(),
            reduce_only: false,
            max_trading_fees_rate: 0,
            protocol_version: PROTOCOL_VERSION,
        }
    }

    #[test]
    fn sync_taker_is_never_fill_or_kill() {
        assert!(!sync_taker_order().is_fill_or_kill());
    }

    #[test]
    fn sync_taker_is_always_immediate_or_cancel() {
        let order = sync_taker_order();
        assert_eq!(
            order.time_in_force(),
            Some(TimeInForce::ImmediateOrCancel {
                fill_or_kill: false
            })
        );
        assert!(order.is_immediate_or_cancel());
        assert!(!order.is_post_only());
    }

    #[test]
    fn a_sync_quote_is_the_post_only_sync_order() {
        let taker = sync_taker_order();
        assert!(taker.is_sync_order());
        assert!(taker.is_immediate_or_cancel());
        assert!(!taker.is_post_only());
        assert!(!taker.is_sync_quote());

        let maker = UserOrder {
            details: OrderType::SyncQuote {
                limit_price: 10000,
                quantity: 1000,
                time_in_force: Default::default(),
                executor_address: Default::default(),
            },
            ..taker.clone()
        };
        assert!(maker.is_sync_order());
        assert!(maker.is_post_only());
        assert!(!maker.is_immediate_or_cancel());
        assert!(maker.is_sync_quote());

        // A post-only limit order is not a sync order, so not a sync quote either.
        let limit = UserOrder {
            details: OrderType::Limit {
                limit_price: 10000,
                quantity: 1000,
                time_in_force: TimeInForce::GoodTilCancel { post_only: true },
            },
            ..taker
        };
        assert!(limit.is_post_only());
        assert!(!limit.is_sync_order());
        assert!(!limit.is_sync_quote());
    }
}
