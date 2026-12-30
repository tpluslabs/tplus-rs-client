use crate::actions::amend_order::AmendOrder;
use crate::actions::{ReplaceOrder, UserOrder};
use crate::market_quantity::MarketQuantity;
use crate::multisig::AdditionalSigner;
use crate::order_trigger::PriceTrigger;
use crate::order_type::OrderType;
use crate::sync_time_in_force::SyncTimeInForce;
use crate::time_in_force::TimeInForce;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[messages_common::response_schema_fields]
#[messages_common::wire_codec]
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Order {
    #[musli(name = 0)]
    pub user_order: UserOrder,
    #[musli(name = 1)]
    pub signature: Vec<u8>,
    #[musli(name = 2)]
    #[schema(example = 1750146943779456128u64)]
    pub book_timestamp_ns: u64,
    #[musli(name = 3, default, skip_encoding_if = Option::is_none)]
    pub limit_overrides: Option<ReplaceOrder>,
    #[musli(name = 4, default, skip_encoding_if = Option::is_none)]
    pub limit_overrides_signature: Option<Vec<u8>>,
    #[musli(name = 5, default, skip_encoding_if = Option::is_none)]
    pub amend_overrides: Option<AmendOrder>,
    #[musli(name = 6, default, skip_encoding_if = Option::is_none)]
    pub trigger_touched: Option<bool>,
    /// System-initiated liquidation order.
    /// It carries no user signature; it is the marker the CE uses to skip the
    /// signature check.
    #[musli(name = 7)]
    pub is_liquidation: bool,
    /// System-initiated auto-deleverage (ADL) order.
    /// Like `is_liquidation`: no user signature;
    /// CE skip the signature check and the OMS bypass the active-orderbook filter.
    #[musli(name = 8)]
    pub is_auto_deleverage: bool,
    #[musli(name = 9, default)]
    #[serde(default)]
    pub additional_signers: Vec<AdditionalSigner>,
    #[musli(name = 10, default)]
    #[serde(default)]
    pub limit_overrides_additional_signers: Vec<AdditionalSigner>,
    /// Trusted orderbook timestamp for replacement signer-window validation.
    #[musli(name = 11, default, skip_encoding_if = Option::is_none)]
    #[serde(default)]
    pub limit_overrides_book_timestamp_ns: Option<u64>,
}

impl Order {
    /// Whether an attached replacement actually describes **this** order.
    pub fn replacement_binds_to_this_order(&self, replacement: &ReplaceOrder) -> bool {
        replacement.order_id == self.user_order.order_id
            && replacement.base_asset == self.user_order.base_asset
            && replacement.book_price_decimals == self.user_order.book_price_decimals
            && replacement.book_quantity_decimals == self.user_order.book_quantity_decimals
    }

    /// The attached replacement, but only if it binds to this order (see
    /// [`Self::replacement_binds_to_this_order`]).
    fn bound_limit_overrides(&self) -> Option<&ReplaceOrder> {
        self.limit_overrides
            .as_ref()
            .filter(|replacement| self.replacement_binds_to_this_order(replacement))
    }

    pub fn expiration_time(&self) -> Option<u64> {
        match self.user_order.details {
            OrderType::Limit { time_in_force, .. } => match time_in_force {
                TimeInForce::GoodTilCancel { .. } => None,
                TimeInForce::GoodTilDate { timestamp_ns, .. } => Some(timestamp_ns),
                TimeInForce::ImmediateOrCancel { .. } => None,
            },
            OrderType::SyncQuote { time_in_force, .. } => match time_in_force {
                SyncTimeInForce::GoodTilCancel => None,
                SyncTimeInForce::GoodTilDate { timestamp_ns } => Some(timestamp_ns),
            },
            OrderType::SyncTaker { .. } | OrderType::Market { .. } => None,
        }
    }

    /// Effective limit price.
    ///
    /// A replacement carries the complete effective terms, so when one is installed its price
    /// IS the effective price — there is nothing to fall back to. Only market orders have no
    /// price.
    pub fn price(&self) -> Option<u64> {
        match self.user_order.details {
            OrderType::Limit { limit_price, .. }
            | OrderType::SyncQuote { limit_price, .. }
            | OrderType::SyncTaker { limit_price, .. } => Some(
                self.bound_limit_overrides()
                    .map(|x| x.new_price_limit)
                    .unwrap_or(limit_price),
            ),
            OrderType::Market { .. } => None,
        }
    }

    /// Effective trigger condition, if the order has one.
    ///
    /// A replacement states the complete effective trigger state, so once one is installed its
    /// `new_trigger` is authoritative — including `None`, which means the replacement left the
    /// order with no trigger. It does NOT fall through to the originally signed trigger.
    pub fn trigger(&self) -> Option<PriceTrigger> {
        match self.bound_limit_overrides() {
            Some(replacement) => replacement.new_trigger,
            None => self.user_order.trigger.as_ref().map(|x| x.condition),
        }
    }

    pub fn trigger_price(&self) -> Option<u64> {
        match self.trigger() {
            None => None,
            Some(PriceTrigger::PriceAbove { price }) => Some(price),
            Some(PriceTrigger::PriceBelow { price }) => Some(price),
        }
    }

    pub fn signature(&self) -> &Vec<u8> {
        self.limit_overrides_signature
            .as_ref()
            .unwrap_or(&self.signature)
    }

    /// Revision of the authorization currently in force on this order.
    ///
    /// The `timestamp_ns` of the most recent mutation — an amendment or a replacement,
    /// whichever landed later. `None` means the order still rests on its originally signed
    /// terms. This is the value an [`AmendOrder::expected_authorization_revision`] is checked
    /// against, and the reason an amend advances it: two amendments racing against the same
    /// pre-state cannot both pass.
    ///
    /// NB: deliberately the LATER of the two, not the higher-precedence one. An amendment wins
    /// over a replacement for *quantity* (see [`Self::base_quantity`]), but a replacement that
    /// lands afterwards still moves the order to new signed terms, and an amend computed before
    /// it must not be allowed to apply.
    pub fn authorization_revision(&self) -> Option<u64> {
        let amended = self.amend_overrides.as_ref().map(|a| a.timestamp_ns);
        let replaced = self.bound_limit_overrides().map(|r| r.timestamp_ns);

        match (amended, replaced) {
            (Some(a), Some(r)) => Some(a.max(r)),
            (a, r) => a.or(r),
        }
    }

    /// Effective base quantity (the full order line, not the remaining part).
    ///
    /// A replacement carries the complete effective lifetime-total quantity, so when one is
    /// installed its `new_quantity` IS the effective quantity. Amendments still take
    /// precedence over user replaces.
    pub fn base_quantity(&self) -> Option<u64> {
        match self.user_order.details {
            OrderType::Limit { quantity, .. }
            | OrderType::SyncQuote { quantity, .. }
            | OrderType::SyncTaker { quantity, .. } => Some(
                self.amend_overrides
                    .as_ref()
                    .map(|x| x.new_quantity)
                    .or_else(|| self.bound_limit_overrides().map(|x| x.new_quantity))
                    .unwrap_or(quantity),
            ),
            OrderType::Market { quantity, .. } => match quantity {
                MarketQuantity::BaseAsset { quantity, .. } => Some(
                    self.amend_overrides
                        .as_ref()
                        .map(|x| x.new_quantity)
                        .unwrap_or(quantity),
                ),
                MarketQuantity::QuoteAsset { .. } => None,
            },
        }
    }

    pub fn max_sellable_quantity(&self) -> Option<u64> {
        match self.user_order.details {
            OrderType::Limit { .. } | OrderType::SyncQuote { .. } | OrderType::SyncTaker { .. } => {
                None
            }
            OrderType::Market { quantity, .. } => match quantity {
                MarketQuantity::BaseAsset { .. } => None,
                MarketQuantity::QuoteAsset {
                    max_sellable_quantity,
                    ..
                } => max_sellable_quantity,
            },
        }
    }

    pub fn max_sellable_amount(&self) -> Option<u64> {
        match self.user_order.details {
            OrderType::Limit { .. } | OrderType::SyncQuote { .. } | OrderType::SyncTaker { .. } => {
                None
            }
            OrderType::Market { quantity, .. } => match quantity {
                MarketQuantity::BaseAsset {
                    max_sellable_amount,
                    ..
                } => max_sellable_amount,
                MarketQuantity::QuoteAsset { .. } => None,
            },
        }
    }

    pub fn quote_quantity(&self) -> Option<u64> {
        match self.user_order.details {
            OrderType::Limit { .. } | OrderType::SyncQuote { .. } | OrderType::SyncTaker { .. } => {
                None
            }
            OrderType::Market { quantity, .. } => match quantity {
                MarketQuantity::BaseAsset { .. } => None,
                MarketQuantity::QuoteAsset { quantity, .. } => Some(quantity),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::amend_order::AmendSource;
    use crate::actions::TradeTarget;
    use crate::order_side::OrderSide;
    use crate::time_in_force::TimeInForce;
    use crate::user_order_id::UserOrderId;
    use crate::AssetIdentifier;
    use shared_messages::PROTOCOL_VERSION;
    use std::str::FromStr;

    fn limit_order_gtc() -> Order {
        Order {
            user_order: UserOrder {
                signer: Default::default(),
                order_id: UserOrderId::from_str("sync-test").unwrap(),
                base_asset: AssetIdentifier::Index(1),
                book_price_decimals: 2,
                book_quantity_decimals: 4,
                details: OrderType::Limit {
                    limit_price: 10000,
                    quantity: 1000,
                    time_in_force: TimeInForce::GoodTilCancel { post_only: false },
                },
                side: OrderSide::Buy,
                trigger: None,
                creation_timestamp_ns: 0,
                target: TradeTarget::margin_account_spot_trade(),
                reduce_only: false,
                max_trading_fees_rate: 0,
                protocol_version: PROTOCOL_VERSION,
            },
            signature: vec![],
            book_timestamp_ns: 0,
            limit_overrides: None,
            limit_overrides_signature: None,
            limit_overrides_additional_signers: vec![],
            limit_overrides_book_timestamp_ns: None,
            amend_overrides: None,
            trigger_touched: None,
            is_liquidation: false,
            is_auto_deleverage: false,
            additional_signers: vec![],
        }
    }

    /// A replacement that binds to `limit_order_gtc()` — same order id, book and
    /// declared precision.
    fn replace_override(new_price_limit: u64, new_quantity: u64) -> ReplaceOrder {
        ReplaceOrder {
            order_id: UserOrderId::from_str("sync-test").unwrap(),
            base_asset: AssetIdentifier::Index(1),
            timestamp_ns: 1,
            new_price_limit,
            new_quantity,
            new_trigger: None,
            book_quantity_decimals: 4,
            book_price_decimals: 2,
            protocol_version: PROTOCOL_VERSION,
        }
    }

    #[test]
    fn price_without_override_is_signed_limit_price() {
        assert_eq!(limit_order_gtc().price(), Some(10000));
    }

    #[test]
    fn price_uses_override_when_replace_sets_a_new_price() {
        let mut order = limit_order_gtc();
        order.limit_overrides = Some(replace_override(20000, 500));
        assert_eq!(order.price(), Some(20000));
    }

    #[test]
    fn base_quantity_without_override_is_signed_quantity() {
        assert_eq!(limit_order_gtc().base_quantity(), Some(1000));
    }

    #[test]
    fn base_quantity_uses_replace_override_quantity() {
        let mut order = limit_order_gtc();
        order.limit_overrides = Some(replace_override(20000, 500));
        assert_eq!(order.base_quantity(), Some(500));
    }

    /// The whole point of mandatory terms: a replacement's effective price and quantity come
    /// from the replacement alone. Neither is ever resolved from the originally signed order,
    /// so chaining replacements composes — the second one cannot silently reinstate the first
    /// one's superseded terms under a signature that never covered them.
    #[test]
    fn chained_replacements_compose_without_reinstating_signed_terms() {
        let mut order = limit_order_gtc(); // signed 10000 / 1000

        // First replacement moves the price, restating the unchanged quantity.
        order.limit_overrides = Some(replace_override(20000, 1000));
        assert_eq!(
            (order.price(), order.base_quantity()),
            (Some(20000), Some(1000))
        );

        // Second replacement changes only the quantity — but must restate the price it is
        // keeping. Under the old sparse schema this omitted the price and silently fell back
        // to the signed 10000.
        order.limit_overrides = Some(replace_override(20000, 1200));
        assert_eq!(
            (order.price(), order.base_quantity()),
            (Some(20000), Some(1200))
        );
    }

    /// A replacement that does not describe THIS order must never reach the effective terms,
    /// whichever field is off. A signature only proves the signer authorised *some*
    /// replacement — these fields are what tie it to the order it is attached to.
    ///
    /// Each case is a real attack shape:
    /// * different `order_id` — an unrelated order's replacement re-attached;
    /// * different `base_asset` — a genuine replacement for the *same* `order_id` on another
    ///   book (ids are unique only per (signer, book)), which is byte-identical to the real
    ///   one and so passes every signature check;
    /// * mismatched declared decimals — the signer's raw integers reinterpreted at the target
    ///   order's precision, silently rescaling price or quantity by a power of ten.
    #[test]
    fn unbound_replacement_never_reaches_the_effective_terms() {
        let signed_price = 10000;
        let signed_quantity = 1000;

        let unbound: [(&str, fn(&mut ReplaceOrder)); 4] = [
            ("order_id", |r| {
                r.order_id = UserOrderId::from_str("other-order").unwrap()
            }),
            ("base_asset", |r| r.base_asset = AssetIdentifier::Index(2)),
            ("book_price_decimals", |r| r.book_price_decimals = 0),
            ("book_quantity_decimals", |r| r.book_quantity_decimals = 0),
        ];

        for (field, break_binding) in unbound {
            let mut replacement = replace_override(20000, 500);
            break_binding(&mut replacement);

            let mut order = limit_order_gtc();
            order.limit_overrides = Some(replacement.clone());

            assert!(
                !order.replacement_binds_to_this_order(&replacement),
                "{field} mismatch must not bind"
            );
            assert_eq!(
                order.price(),
                Some(signed_price),
                "{field} mismatch must not move the effective price"
            );
            assert_eq!(
                order.base_quantity(),
                Some(signed_quantity),
                "{field} mismatch must not move the effective quantity"
            );
        }
    }

    /// The other half: a correctly bound replacement is still applied in full.
    #[test]
    fn bound_replacement_is_applied() {
        let replacement = replace_override(20000, 500);
        let mut order = limit_order_gtc();
        assert!(order.replacement_binds_to_this_order(&replacement));

        order.limit_overrides = Some(replacement);
        assert_eq!(
            (order.price(), order.base_quantity()),
            (Some(20000), Some(500))
        );
    }

    /// An unbound replacement must not carry its trigger across either — the signed trigger
    /// stands, rather than the attacker's.
    #[test]
    fn unbound_replacement_does_not_move_the_trigger() {
        use crate::order_trigger::{OrderTrigger, PriceTrigger};

        let mut order = limit_order_gtc();
        order.user_order.trigger = Some(OrderTrigger {
            parent_order_id: None,
            condition: PriceTrigger::PriceAbove { price: 12345 },
        });

        let mut replacement = replace_override(20000, 500);
        replacement.base_asset = AssetIdentifier::Index(2);
        replacement.new_trigger = Some(PriceTrigger::PriceBelow { price: 1 });
        order.limit_overrides = Some(replacement);

        assert_eq!(
            order.trigger(),
            Some(PriceTrigger::PriceAbove { price: 12345 }),
            "an unbound replacement must not install its trigger"
        );
    }

    #[test]
    fn base_quantity_prefers_amend_over_replace() {
        // An amend shrinks the line after a user replace: the amendment wins.
        let mut order = limit_order_gtc();
        order.limit_overrides = Some(replace_override(20000, 500));
        order.amend_overrides = Some(AmendOrder {
            order_id: UserOrderId::from_str("sync-test").unwrap(),
            base_asset: AssetIdentifier::Index(1),
            timestamp_ns: 2,
            new_quantity: 300,
            book_quantity_decimals: 4,
            expected_authorization_revision: Some(1),
            source: AmendSource::AutoReduce,
        });
        assert_eq!(order.base_quantity(), Some(300));
    }

    #[test]
    fn market_base_quantity_uses_amend_override() {
        let mut order = limit_order_gtc();
        order.user_order.details = OrderType::Market {
            quantity: MarketQuantity::BaseAsset {
                quantity: 1000,
                max_sellable_amount: Some(20_000),
            },
            fill_or_kill: false,
        };
        order.amend_overrides = Some(AmendOrder {
            order_id: UserOrderId::from_str("sync-test").unwrap(),
            base_asset: AssetIdentifier::Index(1),
            timestamp_ns: 2,
            new_quantity: 300,
            book_quantity_decimals: 4,
            expected_authorization_revision: None,
            source: AmendSource::AutoReduce,
        });

        assert_eq!(order.base_quantity(), Some(300));
    }

    /// `new_trigger` states the effective trigger state, so `None` on a replacement means the
    /// order has no trigger — not "leave the signed trigger alone".
    #[test]
    fn replacement_trigger_state_is_authoritative() {
        use crate::order_trigger::{OrderTrigger, PriceTrigger};

        let mut order = limit_order_gtc();
        order.user_order.trigger = Some(OrderTrigger {
            parent_order_id: None,
            condition: PriceTrigger::PriceAbove { price: 12345 },
        });
        assert_eq!(
            order.trigger(),
            Some(PriceTrigger::PriceAbove { price: 12345 }),
            "no replacement -> the signed trigger applies"
        );

        // A replacement restating the trigger keeps it.
        let mut kept = replace_override(20000, 500);
        kept.new_trigger = Some(PriceTrigger::PriceAbove { price: 12345 });
        order.limit_overrides = Some(kept);
        assert_eq!(
            order.trigger(),
            Some(PriceTrigger::PriceAbove { price: 12345 })
        );

        // A replacement with no trigger clears it rather than inheriting the signed one.
        order.limit_overrides = Some(replace_override(20000, 500));
        assert_eq!(order.trigger(), None);
    }

    #[test]
    fn limit_gtc_expiration_time_is_none() {
        assert_eq!(limit_order_gtc().expiration_time(), None);
    }

    #[test]
    fn limit_gtd_expiration_time_returns_timestamp() {
        let mut order = limit_order_gtc();
        order.user_order.details = OrderType::Limit {
            limit_price: 10000,
            quantity: 1000,
            time_in_force: TimeInForce::GoodTilDate {
                post_only: false,
                timestamp_ns: 42_000_000_000,
            },
        };
        assert_eq!(order.expiration_time(), Some(42_000_000_000));
    }

    #[test]
    fn sync_taker_reads_like_a_limit_order() {
        let mut order = limit_order_gtc();
        order.user_order.details = OrderType::SyncTaker {
            limit_price: 10000,
            quantity: 1000,
        };
        assert_eq!(order.expiration_time(), None);
        assert_eq!(order.price(), Some(10000));
        assert_eq!(order.base_quantity(), Some(1000));
        assert_eq!(order.quote_quantity(), None);
    }

    #[test]
    fn limit_price_returns_limit_price() {
        assert_eq!(limit_order_gtc().price(), Some(10000));
    }

    #[test]
    fn limit_base_quantity_returns_quantity() {
        assert_eq!(limit_order_gtc().base_quantity(), Some(1000));
    }

    #[test]
    fn limit_max_sellable_quantity_is_none() {
        assert_eq!(limit_order_gtc().max_sellable_quantity(), None);
    }

    #[test]
    fn limit_max_sellable_amount_is_none() {
        assert_eq!(limit_order_gtc().max_sellable_amount(), None);
    }

    #[test]
    fn limit_quote_quantity_is_none() {
        assert_eq!(limit_order_gtc().quote_quantity(), None);
    }
}
