use crate::decimals::to_book_units;
use alloy_primitives::Address;
use anyhow::anyhow;
use orderbook_messages::actions::{TradeTarget, UserOrder};
use orderbook_messages::asset_index::AssetIdentifier;
use orderbook_messages::market::Market;
use orderbook_messages::market_quantity::MarketQuantity;
use orderbook_messages::order_side::OrderSide;
use orderbook_messages::order_trigger::{OrderTrigger, PriceTrigger};
use orderbook_messages::order_type::OrderType;
use orderbook_messages::sync_time_in_force::SyncTimeInForce;
use orderbook_messages::time_in_force::TimeInForce;
use orderbook_messages::user::UserPublicKey;
use orderbook_messages::user_order_id::UserOrderId;
use rust_decimal::Decimal;
use shared_messages::PROTOCOL_VERSION;
use std::time::{SystemTime, UNIX_EPOCH};

/// Default trading-fee cap, in PPM (1/100 of a bp). Ported from tpluspy's
/// `tplus/utils/{limit_order,market_order}.py`; the value itself is unsourced upstream.
pub const DEFAULT_MAX_TRADING_FEES_RATE_PPM: u64 = 50_000;

/// Fluent builder for [`UserOrder`].
///
/// Call one of `limit`, `market`, `market_base`, `market_quote`, `sync_quote` or `sync_taker`
/// before `build`. `order_id` and `creation_timestamp_ns` default to a fresh UUID and
/// `SystemTime::now()`. The target defaults to the margin account's spot balance via
/// [`TradeTarget::margin_account_spot_trade`]. A sync taker requires a spot target on a
/// trading account; an explicit margin-position target fails `build`. The integer methods take
/// book units; their `*_decimal` counterparts take whole units (`105400.25` quote per base unit,
/// `0.15` base units), scale them by the market's decimals, and return an error when a value
/// does not scale to a whole `u64`.
#[derive(Debug, Clone)]
pub struct UserOrderBuilder {
    signer: UserPublicKey,
    order_id: Option<UserOrderId>,
    base_asset: AssetIdentifier,
    book_price_decimals: i8,
    book_quantity_decimals: i8,
    side: OrderSide,
    details: Option<OrderType>,
    /// Price and quantity decimals a `*_decimal` method converted `details` with.
    details_decimals: Option<(i8, i8)>,
    trigger: Option<OrderTrigger>,
    /// Price and quantity decimals a `trigger_*_decimal` method converted `trigger` with.
    trigger_decimals: Option<(i8, i8)>,
    target: Option<TradeTarget>,
    reduce_only: bool,
    max_trading_fees_rate: u64,
    creation_timestamp_ns: Option<u64>,
}

impl UserOrderBuilder {
    pub fn new(
        signer: UserPublicKey,
        base_asset: AssetIdentifier,
        side: OrderSide,
        book_price_decimals: i8,
        book_quantity_decimals: i8,
    ) -> Self {
        Self {
            signer,
            order_id: None,
            base_asset,
            book_price_decimals,
            book_quantity_decimals,
            side,
            details: None,
            details_decimals: None,
            trigger: None,
            trigger_decimals: None,
            target: None,
            reduce_only: false,
            max_trading_fees_rate: DEFAULT_MAX_TRADING_FEES_RATE_PPM,
            creation_timestamp_ns: None,
        }
    }

    pub fn for_market(signer: UserPublicKey, market: &Market, side: OrderSide) -> Self {
        Self::new(
            signer,
            market.asset_id,
            side,
            market.book_price_decimals,
            market.book_quantity_decimals,
        )
    }

    pub fn order_id(mut self, id: UserOrderId) -> Self {
        self.order_id = Some(id);
        self
    }

    pub fn signer(mut self, signer: UserPublicKey) -> Self {
        self.signer = signer;
        self
    }

    pub fn base_asset(mut self, base_asset: AssetIdentifier) -> Self {
        self.base_asset = base_asset;
        self
    }

    /// Set before any `*_decimal` method: `build` refuses values converted at other decimals.
    pub fn decimals(mut self, price_decimals: i8, quantity_decimals: i8) -> Self {
        self.book_price_decimals = price_decimals;
        self.book_quantity_decimals = quantity_decimals;
        self
    }

    pub fn side(mut self, side: OrderSide) -> Self {
        self.side = side;
        self
    }

    /// Values in book units, already scaled by the market's decimals.
    pub fn limit(mut self, limit_price: u64, quantity: u64, time_in_force: TimeInForce) -> Self {
        self.details_decimals = None;
        self.details = Some(OrderType::Limit {
            limit_price,
            quantity,
            time_in_force,
        });
        self
    }

    /// [`Self::limit`] in whole units.
    pub fn limit_decimal(
        self,
        limit_price: Decimal,
        quantity: Decimal,
        time_in_force: TimeInForce,
    ) -> anyhow::Result<Self> {
        let limit_price = self.to_book_price(limit_price, "limit_price")?;
        let quantity = self.to_book_quantity(quantity, "quantity")?;
        Ok(self
            .limit(limit_price, quantity, time_in_force)
            .with_details_decimals())
    }

    pub fn market(mut self, quantity: MarketQuantity, fill_or_kill: bool) -> Self {
        self.details_decimals = None;
        self.details = Some(OrderType::Market {
            quantity,
            fill_or_kill,
        });
        self
    }

    /// Values in book units, already scaled by the market's decimals.
    pub fn market_base(
        self,
        quantity: u64,
        max_sellable_amount: Option<u64>,
        fill_or_kill: bool,
    ) -> Self {
        self.market(
            MarketQuantity::BaseAsset {
                quantity,
                max_sellable_amount,
            },
            fill_or_kill,
        )
    }

    /// Values in book units, already scaled by the market's decimals.
    pub fn market_quote(
        self,
        quantity: u64,
        max_sellable_quantity: Option<u64>,
        fill_or_kill: bool,
    ) -> Self {
        self.market(
            MarketQuantity::QuoteAsset {
                quantity,
                max_sellable_quantity,
            },
            fill_or_kill,
        )
    }

    /// [`Self::market_base`] in whole units.
    pub fn market_base_decimal(
        self,
        quantity: Decimal,
        max_sellable_amount: Option<Decimal>,
        fill_or_kill: bool,
    ) -> anyhow::Result<Self> {
        let quantity = self.to_book_quantity(quantity, "quantity")?;
        let max_sellable_amount = max_sellable_amount
            .map(|amount| self.to_book_price(amount, "max_sellable_amount"))
            .transpose()?;
        Ok(self
            .market_base(quantity, max_sellable_amount, fill_or_kill)
            .with_details_decimals())
    }

    /// [`Self::market_quote`] in whole units.
    pub fn market_quote_decimal(
        self,
        quantity: Decimal,
        max_sellable_quantity: Option<Decimal>,
        fill_or_kill: bool,
    ) -> anyhow::Result<Self> {
        let quantity = self.to_book_price(quantity, "quantity")?;
        let max_sellable_quantity = max_sellable_quantity
            .map(|sellable| self.to_book_quantity(sellable, "max_sellable_quantity"))
            .transpose()?;
        Ok(self
            .market_quote(quantity, max_sellable_quantity, fill_or_kill)
            .with_details_decimals())
    }

    /// A market maker's quote in book units. `executor_address` is deprecated and unused.
    pub fn sync_quote(
        mut self,
        limit_price: u64,
        quantity: u64,
        executor_address: Address,
    ) -> Self {
        self.details_decimals = None;
        self.details = Some(OrderType::SyncQuote {
            limit_price,
            quantity,
            time_in_force: SyncTimeInForce::default(),
            executor_address,
        });
        self
    }

    /// Values in book units, already scaled by the market's decimals.
    ///
    /// An IOC limit order routed across one sync book and the main book: the orderbook picks
    /// the sync book that would fill the most of it, walks that book and the main book together
    /// by price (main wins ties), and settles the sync-book share on chain with that maker as
    /// settler; execution can run main, then sync, then main again. The clearing engine
    /// settles the market's own token and picks the vault settlement nonce.
    pub fn sync_taker(mut self, limit_price: u64, quantity: u64) -> Self {
        self.details_decimals = None;
        self.details = Some(OrderType::SyncTaker {
            limit_price,
            quantity,
        });
        self
    }

    /// [`Self::sync_quote`] in whole units.
    pub fn sync_quote_decimal(
        self,
        limit_price: Decimal,
        quantity: Decimal,
        executor_address: Address,
    ) -> anyhow::Result<Self> {
        let limit_price = self.to_book_price(limit_price, "limit_price")?;
        let quantity = self.to_book_quantity(quantity, "quantity")?;
        Ok(self
            .sync_quote(limit_price, quantity, executor_address)
            .with_details_decimals())
    }

    /// [`Self::sync_taker`] in whole units.
    pub fn sync_taker_decimal(
        self,
        limit_price: Decimal,
        quantity: Decimal,
    ) -> anyhow::Result<Self> {
        let limit_price = self.to_book_price(limit_price, "limit_price")?;
        let quantity = self.to_book_quantity(quantity, "quantity")?;
        Ok(self
            .sync_taker(limit_price, quantity)
            .with_details_decimals())
    }

    fn with_details_decimals(mut self) -> Self {
        self.details_decimals = Some(self.book_decimals());
        self
    }

    fn book_decimals(&self) -> (i8, i8) {
        (self.book_price_decimals, self.book_quantity_decimals)
    }

    fn to_book_price(&self, value: Decimal, field: &str) -> anyhow::Result<u64> {
        to_book_units(value, self.book_price_decimals, field)
    }

    fn to_book_quantity(&self, value: Decimal, field: &str) -> anyhow::Result<u64> {
        to_book_units(value, self.book_quantity_decimals, field)
    }

    pub fn target(mut self, target: TradeTarget) -> Self {
        self.target = Some(target);
        self
    }

    /// Values in book units, already scaled by the market's decimals.
    pub fn trigger(mut self, trigger: OrderTrigger) -> Self {
        self.trigger_decimals = None;
        self.trigger = Some(trigger);
        self
    }

    /// [`Self::trigger`] firing when the price crosses up through `price`, in whole units.
    pub fn trigger_above_decimal(
        self,
        price: Decimal,
        parent_order_id: Option<UserOrderId>,
    ) -> anyhow::Result<Self> {
        self.trigger_decimal(price, parent_order_id, |price| PriceTrigger::PriceAbove {
            price,
        })
    }

    /// [`Self::trigger`] firing when the price crosses down through `price`, in whole units.
    pub fn trigger_below_decimal(
        self,
        price: Decimal,
        parent_order_id: Option<UserOrderId>,
    ) -> anyhow::Result<Self> {
        self.trigger_decimal(price, parent_order_id, |price| PriceTrigger::PriceBelow {
            price,
        })
    }

    fn trigger_decimal(
        self,
        price: Decimal,
        parent_order_id: Option<UserOrderId>,
        to_condition: impl FnOnce(u64) -> PriceTrigger,
    ) -> anyhow::Result<Self> {
        let price = self.to_book_price(price, "trigger_price")?;
        Ok(self
            .trigger(OrderTrigger {
                parent_order_id,
                condition: to_condition(price),
            })
            .with_trigger_decimals())
    }

    fn with_trigger_decimals(mut self) -> Self {
        self.trigger_decimals = Some(self.book_decimals());
        self
    }

    pub fn reduce_only(mut self, reduce_only: bool) -> Self {
        self.reduce_only = reduce_only;
        self
    }

    /// PPM (1/100 of a bp). Default: [`DEFAULT_MAX_TRADING_FEES_RATE_PPM`].
    pub fn max_trading_fees_rate(mut self, rate: u64) -> Self {
        self.max_trading_fees_rate = rate;
        self
    }

    /// Override the auto-populated timestamp. Gated behind `test-helpers` since
    /// production code has no business pinning order timestamps.
    #[cfg(any(test, feature = "test-helpers"))]
    pub fn creation_timestamp_ns(mut self, ts: u64) -> Self {
        self.creation_timestamp_ns = Some(ts);
        self
    }

    pub fn build(self) -> anyhow::Result<UserOrder> {
        let book_decimals = self.book_decimals();
        let conversions = [self.details_decimals, self.trigger_decimals];
        if let Some(converted_decimals) = conversions
            .into_iter()
            .flatten()
            .find(|decimals| *decimals != book_decimals)
        {
            return Err(anyhow!(
                "order values were converted at book decimals {converted_decimals:?} but the order \
                 carries {book_decimals:?}; call decimals before the *_decimal method"
            ));
        }
        let details = self
            .details
            .ok_or_else(|| anyhow!("missing order type; call limit or market"))?;
        let target = match (&details, self.target) {
            (OrderType::SyncTaker { .. }, None) => TradeTarget::margin_account_spot_trade(),
            (OrderType::SyncTaker { .. }, Some(target)) if !target.is_spot => {
                return Err(anyhow!(
                    "a sync taker trades a trading account's spot balance; got {target:?}"
                ));
            }
            (_, Some(target)) => target,
            (_, None) => TradeTarget::margin_account_spot_trade(),
        };
        let order_id = match self.order_id {
            Some(id) => id,
            None => UserOrderId::uuid()?,
        };
        let creation_timestamp_ns = match self.creation_timestamp_ns {
            Some(ts) => ts,
            None => SystemTime::now()
                .duration_since(UNIX_EPOCH)?
                .as_nanos()
                .try_into()?,
        };

        Ok(UserOrder {
            signer: self.signer,
            order_id,
            base_asset: self.base_asset,
            book_price_decimals: self.book_price_decimals,
            book_quantity_decimals: self.book_quantity_decimals,
            details,
            side: self.side,
            trigger: self.trigger,
            creation_timestamp_ns,
            target,
            reduce_only: self.reduce_only,
            max_trading_fees_rate: self.max_trading_fees_rate,
            protocol_version: PROTOCOL_VERSION,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orderbook_messages::account_index::TradingAccountIndex;
    use orderbook_messages::user::User;
    use shared_messages::SignableMessage;
    use std::str::FromStr;

    fn market() -> Market {
        Market {
            asset_id: AssetIdentifier::Index(1),
            book_price_decimals: 2,
            book_quantity_decimals: 4,
        }
    }

    fn builder() -> UserOrderBuilder {
        UserOrderBuilder::for_market(UserPublicKey::default(), &market(), OrderSide::Buy)
    }

    fn decimal(value: &str) -> Decimal {
        Decimal::from_str(value).unwrap()
    }

    #[test]
    fn test_defaults() {
        let order = builder()
            .limit(1, 1, TimeInForce::default())
            .build()
            .unwrap();
        assert_eq!(order.target, TradeTarget::margin_account_spot_trade());
        assert_eq!(
            order.max_trading_fees_rate,
            DEFAULT_MAX_TRADING_FEES_RATE_PPM
        );
        assert_eq!(order.protocol_version, PROTOCOL_VERSION);
        assert!(!order.reduce_only);
        assert!(order.trigger.is_none());
    }

    #[test]
    fn test_for_market_copies_inputs() {
        let m = market();
        let order = UserOrderBuilder::for_market(UserPublicKey::default(), &m, OrderSide::Sell)
            .limit(1, 1, TimeInForce::default())
            .build()
            .unwrap();
        assert_eq!(order.base_asset, m.asset_id);
        assert_eq!(order.book_price_decimals, m.book_price_decimals);
        assert_eq!(order.book_quantity_decimals, m.book_quantity_decimals);
        assert_eq!(order.side, OrderSide::Sell);
    }

    #[test]
    fn test_build_errors_without_order_type() {
        assert!(builder().build().is_err());
    }

    #[test]
    fn test_limit() {
        let tif = TimeInForce::ImmediateOrCancel { fill_or_kill: true };
        let order = builder().limit(123, 456, tif).build().unwrap();
        assert_eq!(
            order.details,
            OrderType::Limit {
                limit_price: 123,
                quantity: 456,
                time_in_force: tif
            }
        );
    }

    #[test]
    fn test_market_base() {
        let order = builder()
            .market_base(789, Some(1000), true)
            .build()
            .unwrap();
        assert_eq!(
            order.details,
            OrderType::Market {
                quantity: MarketQuantity::BaseAsset {
                    quantity: 789,
                    max_sellable_amount: Some(1000)
                },
                fill_or_kill: true,
            }
        );
    }

    #[test]
    fn test_market_quote() {
        let order = builder().market_quote(789, None, false).build().unwrap();
        assert_eq!(
            order.details,
            OrderType::Market {
                quantity: MarketQuantity::QuoteAsset {
                    quantity: 789,
                    max_sellable_quantity: None
                },
                fill_or_kill: false,
            }
        );
    }

    #[test]
    fn test_limit_decimal_scales_by_book_decimals() {
        let tif = TimeInForce::default();
        let order = builder()
            .limit_decimal(decimal("105400.25"), decimal("0.15"), tif)
            .unwrap()
            .build()
            .unwrap();
        assert_eq!(
            order.details,
            OrderType::Limit {
                limit_price: 10_540_025,
                quantity: 1_500,
                time_in_force: tif
            }
        );

        let order = builder()
            .decimals(2, -3)
            .limit_decimal(decimal("105400.25"), decimal("5000"), tif)
            .unwrap()
            .build()
            .unwrap();
        assert_eq!(
            order.details,
            OrderType::Limit {
                limit_price: 10_540_025,
                quantity: 5,
                time_in_force: tif
            }
        );
    }

    #[test]
    fn test_market_and_sync_decimal_methods_scale_by_book_decimals() {
        let cases = [
            (
                builder().market_base_decimal(decimal("0.15"), Some(decimal("250.5")), true),
                OrderType::Market {
                    quantity: MarketQuantity::BaseAsset {
                        quantity: 1_500,
                        max_sellable_amount: Some(25_050),
                    },
                    fill_or_kill: true,
                },
            ),
            (
                builder().market_quote_decimal(decimal("250.5"), Some(decimal("0.15")), false),
                OrderType::Market {
                    quantity: MarketQuantity::QuoteAsset {
                        quantity: 25_050,
                        max_sellable_quantity: Some(1_500),
                    },
                    fill_or_kill: false,
                },
            ),
            (
                builder().sync_quote_decimal(decimal("105400.25"), decimal("0.15"), Address::ZERO),
                OrderType::SyncQuote {
                    limit_price: 10_540_025,
                    quantity: 1_500,
                    time_in_force: SyncTimeInForce::default(),
                    executor_address: Address::ZERO,
                },
            ),
            (
                builder().sync_taker_decimal(decimal("105400.25"), decimal("0.15")),
                OrderType::SyncTaker {
                    limit_price: 10_540_025,
                    quantity: 1_500,
                },
            ),
        ];
        for (with_details, expected) in cases {
            assert_eq!(with_details.unwrap().build().unwrap().details, expected);
        }
    }

    #[test]
    fn test_trigger_decimal_scales_by_book_price_decimals() {
        let parent = UserOrderId::from_str("parent").unwrap();
        let cases = [
            (
                builder().trigger_above_decimal(decimal("95000"), None),
                OrderTrigger {
                    parent_order_id: None,
                    condition: PriceTrigger::PriceAbove { price: 9_500_000 },
                },
            ),
            (
                builder().trigger_below_decimal(decimal("94999.99"), Some(parent.clone())),
                OrderTrigger {
                    parent_order_id: Some(parent),
                    condition: PriceTrigger::PriceBelow { price: 9_499_999 },
                },
            ),
        ];
        for (with_trigger, expected) in cases {
            let order = with_trigger
                .unwrap()
                .limit(1, 1, TimeInForce::default())
                .build()
                .unwrap();
            assert_eq!(order.trigger, Some(expected));
        }
    }

    #[test]
    fn test_trigger_above_decimal_signs_like_book_units() {
        let order_id = UserOrderId::from_str("same-order").unwrap();
        let tif = TimeInForce::default();
        let whole_units = builder()
            .order_id(order_id.clone())
            .creation_timestamp_ns(42)
            .trigger_above_decimal(decimal("96000"), None)
            .unwrap()
            .limit_decimal(decimal("95000"), decimal("0.15"), tif)
            .unwrap()
            .build()
            .unwrap();
        let book_units = builder()
            .order_id(order_id)
            .creation_timestamp_ns(42)
            .trigger(OrderTrigger {
                parent_order_id: None,
                condition: PriceTrigger::PriceAbove { price: 9_600_000 },
            })
            .limit(9_500_000, 1_500, tif)
            .build()
            .unwrap();
        assert_eq!(
            whole_units.signable_part().unwrap(),
            book_units.signable_part().unwrap()
        );
    }

    #[test]
    fn test_limit_decimal_rejects_unscalable_values() {
        let tif = TimeInForce::default();
        let fractional_price = builder().limit_decimal(decimal("105400.255"), decimal("0.15"), tif);
        let fractional_quantity =
            builder()
                .decimals(2, -3)
                .limit_decimal(decimal("105400.25"), decimal("5500"), tif);
        let price_past_u64 =
            builder().limit_decimal(decimal("184467440737095516.16"), decimal("0.15"), tif);
        assert!(fractional_price.is_err());
        assert!(fractional_quantity.is_err());
        assert!(price_past_u64.is_err());
    }

    #[test]
    fn test_trigger_above_decimal_rejects_fractional_price() {
        let fractional_trigger = builder().trigger_above_decimal(decimal("95000.001"), None);
        let error = fractional_trigger
            .expect_err("fractional trigger")
            .to_string();
        assert!(error.starts_with("trigger_price"), "{error}");
    }

    #[test]
    fn test_build_rejects_decimals_changed_after_a_decimal_method() {
        let tif = TimeInForce::default();
        let relabeled = builder()
            .limit_decimal(decimal("105400.25"), decimal("0.15"), tif)
            .unwrap()
            .decimals(3, 4)
            .build();
        assert!(relabeled.is_err());

        let relabeled_trigger = builder()
            .trigger_above_decimal(decimal("95000"), None)
            .unwrap()
            .limit(1, 1, tif)
            .decimals(3, 4)
            .build();
        assert!(relabeled_trigger.is_err());

        let decimals_first = builder()
            .decimals(3, 4)
            .limit_decimal(decimal("105400.25"), decimal("0.15"), tif)
            .unwrap()
            .build()
            .unwrap();
        assert_eq!(decimals_first.book_price_decimals, 3);
        assert!(builder().limit(1, 1, tif).decimals(3, 4).build().is_ok());
    }

    #[test]
    fn test_overrides() {
        let id = UserOrderId::from_str("custom-id").unwrap();
        let order = builder()
            .limit(1, 1, TimeInForce::default())
            .order_id(id.clone())
            .target(TradeTarget::margin_account_spot_trade())
            .max_trading_fees_rate(7)
            .creation_timestamp_ns(42)
            .reduce_only(true)
            .build()
            .unwrap();
        assert_eq!(order.order_id, id);
        assert_eq!(order.target, TradeTarget::margin_account_spot_trade());
        assert_eq!(order.max_trading_fees_rate, 7);
        assert_eq!(order.creation_timestamp_ns, 42);
        assert!(order.reduce_only);
    }

    #[test]
    fn test_sync_taker_defaults_to_the_margin_account_spot_target() {
        let order = builder().sync_taker(1, 1).build().unwrap();
        assert_eq!(order.target, TradeTarget::margin_account_spot_trade());
    }

    #[test]
    fn test_sync_taker_keeps_an_explicit_nonzero_account_spot_target() {
        let target = TradeTarget {
            account: TradingAccountIndex::new(3).unwrap(),
            is_spot: true,
        };
        let order = builder()
            .target(target.clone())
            .sync_taker(1, 1)
            .build()
            .unwrap();
        assert_eq!(order.target, target);
    }

    #[test]
    fn test_sync_taker_rejects_unsupported_explicit_targets() {
        let unsupported = [
            TradeTarget::margin_account_margin_trade(),
            TradeTarget {
                account: TradingAccountIndex::DEFAULT,
                is_spot: false,
            },
        ];
        for target in unsupported {
            // Whichever order the target and the order type are set in.
            let before = builder().target(target.clone()).sync_taker(1, 1).build();
            let after = builder().sync_taker(1, 1).target(target.clone()).build();
            assert!(before.is_err(), "{target:?} accepted before sync_taker");
            assert!(after.is_err(), "{target:?} accepted after sync_taker");
        }
    }

    #[test]
    fn test_sync_quote_keeps_the_margin_account_default() {
        let order = builder().sync_quote(1, 1, Address::ZERO).build().unwrap();
        assert_eq!(order.target, TradeTarget::margin_account_spot_trade());
    }

    #[test]
    fn test_signable() {
        let user = User::random();
        let order = UserOrderBuilder::for_market(user.inner, &market(), OrderSide::Buy)
            .limit(1, 1, TimeInForce::default())
            .build()
            .unwrap();
        assert!(!order.signable_part().unwrap().is_empty());
    }
}
