//! Public wire model for the authenticated OMS `/orders` stream.
//!
//! The OMS producer imports this type directly, keeping the Rust client and
//! server on one definition even when new order outcomes are added.

use orderbook_messages::actions::Order;
use orderbook_messages::asset_index::AssetIdentifier;
use orderbook_messages::events::{
    OrderAmended, OrderCanceled, OrderFailureReason, OrderRemoved, OrderTriggered, OrderUpdated,
};
use orderbook_messages::tplus_order_id::TplusOrderId;
use orderbook_messages::user_order_id::UserOrderId;
use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::value::RawValue;
use utoipa::ToSchema;

/// The created order as the book admitted it, with the book's own identity for it.
///
/// The order's fields are flattened, so the JSON is the order's with one more key.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CreatedOrder {
    #[serde(flatten)]
    pub order: Order,
    /// The order's T+ order id, `"0x"` and 32 lowercase hex digits.
    #[schema(value_type = Option<String>, example = "0x00000003000000020000011f71fb04cb")]
    pub tplus_order_id: Option<TplusOrderId>,
    /// For a take-profit or stop-loss child order, the order id of the parent order the
    /// orderbook attached it to: which of the orders placed under the child's `parent_order_id`
    /// it belongs to. `null` for an order without a parent and for a child order whose parent
    /// the orderbook did not name.
    #[schema(value_type = Option<String>, example = "0x00000003000000020000011f71fb04ca")]
    pub parent_tplus_order_id: Option<TplusOrderId>,
}

#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub enum OrderEvent {
    Created(Box<CreatedOrder>),
    Replaced(OrderUpdated),
    Amended(OrderAmended),
    Triggered(OrderTriggered),
    Canceled(OrderCanceled),
    Removed(OrderRemoved),
    CreateFailed {
        #[schema(value_type = String, example = "rt6G7V8gRAG4p7lfidkeUw==")]
        order_id: UserOrderId,
        #[schema(example = "eb886a56f9f0efa64432678cebf1270e9314a758e6eb697a606202a451e3e82e")]
        user_id: String,
        /// Market of the order. An order id is only unique within its market.
        #[schema(value_type = String, example = "200")]
        asset_id: AssetIdentifier,
        /// Why the orderbook refused the request.
        reason: OrderFailureReason,
    },
    ReplaceFailed {
        #[schema(value_type = String, example = "rt6G7V8gRAG4p7lfidkeUw==")]
        order_id: UserOrderId,
        #[schema(example = "eb886a56f9f0efa64432678cebf1270e9314a758e6eb697a606202a451e3e82e")]
        user_id: String,
        /// Market of the order. An order id is only unique within its market.
        #[schema(value_type = String, example = "200")]
        asset_id: AssetIdentifier,
        /// Why the orderbook refused the request.
        reason: OrderFailureReason,
    },
    AmendFailed {
        #[schema(value_type = String, example = "rt6G7V8gRAG4p7lfidkeUw==")]
        order_id: UserOrderId,
        #[schema(example = "eb886a56f9f0efa64432678cebf1270e9314a758e6eb697a606202a451e3e82e")]
        user_id: String,
        /// Market of the order. An order id is only unique within its market.
        #[schema(value_type = String, example = "200")]
        asset_id: AssetIdentifier,
        /// Why the orderbook refused the request.
        reason: OrderFailureReason,
    },
    CancelFailed {
        #[schema(value_type = String, example = "rt6G7V8gRAG4p7lfidkeUw==")]
        order_id: UserOrderId,
        #[schema(example = "eb886a56f9f0efa64432678cebf1270e9314a758e6eb697a606202a451e3e82e")]
        user_id: String,
        /// Market of the order. An order id is only unique within its market.
        #[schema(value_type = String, example = "200")]
        asset_id: AssetIdentifier,
        /// Why the orderbook refused the request.
        reason: OrderFailureReason,
    },
}

impl OrderEvent {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Created(_) => "created",
            Self::Replaced(_) => "replaced",
            Self::Amended(_) => "amended",
            Self::Triggered(_) => "triggered",
            Self::Canceled(_) => "canceled",
            Self::Removed(_) => "removed",
            Self::CreateFailed { .. } => "create_failed",
            Self::ReplaceFailed { .. } => "replace_failed",
            Self::AmendFailed { .. } => "amend_failed",
            Self::CancelFailed { .. } => "cancel_failed",
        }
    }

    pub fn order_id(&self) -> &UserOrderId {
        match self {
            Self::Created(event) => &event.order.user_order.order_id,
            Self::Replaced(event) => &event.order_id,
            Self::Amended(event) => &event.order_id,
            Self::Triggered(event) => &event.order_id,
            Self::Canceled(event) => &event.order_id,
            Self::Removed(event) => &event.order_id,
            Self::CreateFailed { order_id, .. }
            | Self::ReplaceFailed { order_id, .. }
            | Self::AmendFailed { order_id, .. }
            | Self::CancelFailed { order_id, .. } => order_id,
        }
    }

    pub fn asset_id(&self) -> Option<AssetIdentifier> {
        match self {
            Self::Created(event) => Some(event.order.user_order.base_asset),
            Self::Replaced(event) => Some(event.asset_id),
            Self::Amended(event) => Some(event.asset_id),
            Self::Triggered(event) => Some(event.asset_id),
            Self::Canceled(event) => Some(event.asset_id),
            Self::Removed(event) => Some(event.asset_id),
            Self::CreateFailed { asset_id, .. }
            | Self::ReplaceFailed { asset_id, .. }
            | Self::AmendFailed { asset_id, .. }
            | Self::CancelFailed { asset_id, .. } => Some(*asset_id),
        }
    }

    pub fn timestamp_ns(&self) -> Option<u64> {
        match self {
            Self::Created(event) => Some(event.order.book_timestamp_ns),
            Self::Replaced(event) => Some(event.timestamp_ns),
            Self::Amended(event) => Some(event.timestamp_ns),
            Self::Triggered(event) => Some(event.timestamp_ns),
            Self::Canceled(event) => Some(event.timestamp_ns),
            Self::Removed(event) => Some(event.timestamp_ns),
            Self::CreateFailed { .. }
            | Self::ReplaceFailed { .. }
            | Self::AmendFailed { .. }
            | Self::CancelFailed { .. } => None,
        }
    }
}

/// [`OrderEvent`] as flat JSON named by a `type` field: `{"type": "removed", "order_id": ..}`.
///
/// Serialization is serde's internal tagging. Deserialization reads the tag first and then the
/// payload as its own document, because serde's internally tagged decoder buffers the payload
/// in a form that holds no `u128`, which `OrderRemoved`'s amounts are. It therefore decodes
/// from JSON only.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum OrderEventJson {
    Created(Box<CreatedOrder>),
    Replaced(OrderUpdated),
    Amended(OrderAmended),
    Triggered(OrderTriggered),
    Canceled(OrderCanceled),
    Removed(OrderRemoved),
    CreateFailed {
        #[schema(value_type = String, example = "rt6G7V8gRAG4p7lfidkeUw==")]
        order_id: UserOrderId,
        #[schema(example = "eb886a56f9f0efa64432678cebf1270e9314a758e6eb697a606202a451e3e82e")]
        user_id: String,
        /// Market of the order. An order id is only unique within its market.
        #[schema(value_type = String, example = "200")]
        asset_id: AssetIdentifier,
        /// Why the orderbook refused the request.
        reason: OrderFailureReason,
    },
    ReplaceFailed {
        #[schema(value_type = String, example = "rt6G7V8gRAG4p7lfidkeUw==")]
        order_id: UserOrderId,
        #[schema(example = "eb886a56f9f0efa64432678cebf1270e9314a758e6eb697a606202a451e3e82e")]
        user_id: String,
        /// Market of the order. An order id is only unique within its market.
        #[schema(value_type = String, example = "200")]
        asset_id: AssetIdentifier,
        /// Why the orderbook refused the request.
        reason: OrderFailureReason,
    },
    AmendFailed {
        #[schema(value_type = String, example = "rt6G7V8gRAG4p7lfidkeUw==")]
        order_id: UserOrderId,
        #[schema(example = "eb886a56f9f0efa64432678cebf1270e9314a758e6eb697a606202a451e3e82e")]
        user_id: String,
        /// Market of the order. An order id is only unique within its market.
        #[schema(value_type = String, example = "200")]
        asset_id: AssetIdentifier,
        /// Why the orderbook refused the request.
        reason: OrderFailureReason,
    },
    CancelFailed {
        #[schema(value_type = String, example = "rt6G7V8gRAG4p7lfidkeUw==")]
        order_id: UserOrderId,
        #[schema(example = "eb886a56f9f0efa64432678cebf1270e9314a758e6eb697a606202a451e3e82e")]
        user_id: String,
        /// Market of the order. An order id is only unique within its market.
        #[schema(value_type = String, example = "200")]
        asset_id: AssetIdentifier,
        /// Why the orderbook refused the request.
        reason: OrderFailureReason,
    },
}

/// The fields every `*_failed` event carries.
#[derive(Deserialize)]
struct FailedFields {
    order_id: UserOrderId,
    user_id: String,
    asset_id: AssetIdentifier,
    reason: OrderFailureReason,
}

impl<'de> Deserialize<'de> for OrderEventJson {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Tag {
            #[serde(rename = "type")]
            kind: String,
        }

        fn payload<T: DeserializeOwned, E: serde::de::Error>(raw: &RawValue) -> Result<T, E> {
            serde_json::from_str(raw.get()).map_err(E::custom)
        }

        let raw = Box::<RawValue>::deserialize(deserializer)?;
        let Tag { kind } = payload(&raw)?;
        let failed = |raw: &RawValue| payload::<FailedFields, D::Error>(raw);
        Ok(match kind.as_str() {
            "created" => Self::Created(payload(&raw)?),
            "replaced" => Self::Replaced(payload(&raw)?),
            "amended" => Self::Amended(payload(&raw)?),
            "triggered" => Self::Triggered(payload(&raw)?),
            "canceled" => Self::Canceled(payload(&raw)?),
            "removed" => Self::Removed(payload(&raw)?),
            "create_failed" => {
                let FailedFields {
                    order_id,
                    user_id,
                    asset_id,
                    reason,
                } = failed(&raw)?;
                Self::CreateFailed {
                    order_id,
                    user_id,
                    asset_id,
                    reason,
                }
            }
            "replace_failed" => {
                let FailedFields {
                    order_id,
                    user_id,
                    asset_id,
                    reason,
                } = failed(&raw)?;
                Self::ReplaceFailed {
                    order_id,
                    user_id,
                    asset_id,
                    reason,
                }
            }
            "amend_failed" => {
                let FailedFields {
                    order_id,
                    user_id,
                    asset_id,
                    reason,
                } = failed(&raw)?;
                Self::AmendFailed {
                    order_id,
                    user_id,
                    asset_id,
                    reason,
                }
            }
            "cancel_failed" => {
                let FailedFields {
                    order_id,
                    user_id,
                    asset_id,
                    reason,
                } = failed(&raw)?;
                Self::CancelFailed {
                    order_id,
                    user_id,
                    asset_id,
                    reason,
                }
            }
            other => {
                return Err(D::Error::unknown_variant(
                    other,
                    &[
                        "created",
                        "replaced",
                        "amended",
                        "triggered",
                        "canceled",
                        "removed",
                        "create_failed",
                        "replace_failed",
                        "amend_failed",
                        "cancel_failed",
                    ],
                ));
            }
        })
    }
}

impl From<OrderEvent> for OrderEventJson {
    fn from(event: OrderEvent) -> Self {
        match event {
            OrderEvent::Created(order) => Self::Created(order),
            OrderEvent::Replaced(event) => Self::Replaced(event),
            OrderEvent::Amended(event) => Self::Amended(event),
            OrderEvent::Triggered(event) => Self::Triggered(event),
            OrderEvent::Canceled(event) => Self::Canceled(event),
            OrderEvent::Removed(event) => Self::Removed(event),
            OrderEvent::CreateFailed {
                order_id,
                user_id,
                asset_id,
                reason,
            } => Self::CreateFailed {
                order_id,
                user_id,
                asset_id,
                reason,
            },
            OrderEvent::ReplaceFailed {
                order_id,
                user_id,
                asset_id,
                reason,
            } => Self::ReplaceFailed {
                order_id,
                user_id,
                asset_id,
                reason,
            },
            OrderEvent::AmendFailed {
                order_id,
                user_id,
                asset_id,
                reason,
            } => Self::AmendFailed {
                order_id,
                user_id,
                asset_id,
                reason,
            },
            OrderEvent::CancelFailed {
                order_id,
                user_id,
                asset_id,
                reason,
            } => Self::CancelFailed {
                order_id,
                user_id,
                asset_id,
                reason,
            },
        }
    }
}

impl From<OrderEventJson> for OrderEvent {
    fn from(event: OrderEventJson) -> Self {
        match event {
            OrderEventJson::Created(order) => Self::Created(order),
            OrderEventJson::Replaced(event) => Self::Replaced(event),
            OrderEventJson::Amended(event) => Self::Amended(event),
            OrderEventJson::Triggered(event) => Self::Triggered(event),
            OrderEventJson::Canceled(event) => Self::Canceled(event),
            OrderEventJson::Removed(event) => Self::Removed(event),
            OrderEventJson::CreateFailed {
                order_id,
                user_id,
                asset_id,
                reason,
            } => Self::CreateFailed {
                order_id,
                user_id,
                asset_id,
                reason,
            },
            OrderEventJson::ReplaceFailed {
                order_id,
                user_id,
                asset_id,
                reason,
            } => Self::ReplaceFailed {
                order_id,
                user_id,
                asset_id,
                reason,
            },
            OrderEventJson::AmendFailed {
                order_id,
                user_id,
                asset_id,
                reason,
            } => Self::AmendFailed {
                order_id,
                user_id,
                asset_id,
                reason,
            },
            OrderEventJson::CancelFailed {
                order_id,
                user_id,
                asset_id,
                reason,
            } => Self::CancelFailed {
                order_id,
                user_id,
                asset_id,
                reason,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orderbook_messages::actions::{TradeTarget, UserOrder};
    use orderbook_messages::events::OrderRemovalReason;
    use orderbook_messages::order_side::OrderSide;
    use orderbook_messages::order_type::OrderType;
    use shared_messages::PROTOCOL_VERSION;
    use std::str::FromStr;

    /// A T+ order id for tests: `n` in the last eight bytes, so ids order as their `n`.
    const fn tplus_id(n: u64) -> orderbook_messages::tplus_order_id::TplusOrderId {
        let be = n.to_be_bytes();
        let mut bytes = [0u8; 16];
        let mut i = 0;
        while i < 8 {
            bytes[8 + i] = be[i];
            i += 1;
        }
        orderbook_messages::tplus_order_id::TplusOrderId::from_bytes(bytes)
    }

    fn order_id(value: &str) -> UserOrderId {
        UserOrderId::from_str(value).unwrap()
    }

    fn created_order() -> Order {
        Order {
            user_order: UserOrder {
                signer: Default::default(),
                order_id: order_id("created-order"),
                base_asset: AssetIdentifier::Index(7),
                book_price_decimals: 2,
                book_quantity_decimals: 4,
                details: OrderType::Limit {
                    limit_price: 105_000,
                    quantity: 1_000,
                    time_in_force: Default::default(),
                },
                side: OrderSide::Buy,
                trigger: None,
                creation_timestamp_ns: 100,
                target: TradeTarget::margin_account_spot_trade(),
                reduce_only: false,
                max_trading_fees_rate: 0,
                protocol_version: PROTOCOL_VERSION,
            },
            signature: vec![1, 2, 3],
            book_timestamp_ns: 103,
            limit_overrides: None,
            limit_overrides_signature: None,
            limit_overrides_additional_signers: Vec::new(),
            limit_overrides_book_timestamp_ns: None,
            amend_overrides: None,
            trigger_touched: None,
            is_liquidation: false,
            is_auto_deleverage: false,
            additional_signers: Vec::new(),
        }
    }

    fn assert_accessors_and_roundtrip(
        event: OrderEvent,
        kind: &str,
        expected_order_id: &str,
        expected_asset: Option<AssetIdentifier>,
        expected_timestamp: Option<u64>,
    ) {
        assert_eq!(event.kind(), kind);
        assert_eq!(event.order_id().as_ref(), expected_order_id);
        assert_eq!(event.asset_id(), expected_asset);
        assert_eq!(event.timestamp_ns(), expected_timestamp);

        let encoded = serde_json::to_string(&event).unwrap();
        let decoded: OrderEvent = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.kind(), kind);
        assert_eq!(decoded.order_id().as_ref(), expected_order_id);
        assert_eq!(decoded.asset_id(), expected_asset);
        assert_eq!(decoded.timestamp_ns(), expected_timestamp);

        let wire = serde_json::to_value(&event).unwrap();
        let flat = serde_json::to_string(&OrderEventJson::from(event)).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&flat).unwrap()["type"],
            kind
        );
        let back = OrderEvent::from(serde_json::from_str::<OrderEventJson>(&flat).unwrap());
        assert_eq!(serde_json::to_value(&back).unwrap(), wire);
    }

    /// A created child order names its parent order by order id in both JSON forms, and an
    /// event from a server without the field reads none.
    #[test]
    fn a_created_child_order_names_its_parent_order() {
        let parent = tplus_id(1000);
        let event = OrderEvent::Created(Box::new(CreatedOrder {
            order: created_order(),
            tplus_order_id: Some(tplus_id(1001)),
            parent_tplus_order_id: Some(parent),
        }));
        let wire = serde_json::to_value(&event).unwrap();
        assert_eq!(wire["Created"]["parent_tplus_order_id"], parent.to_string());
        let flat = serde_json::to_value(OrderEventJson::from(event)).unwrap();
        assert_eq!(flat["parent_tplus_order_id"], parent.to_string());

        let mut older = wire;
        older["Created"]
            .as_object_mut()
            .unwrap()
            .remove("parent_tplus_order_id");
        let OrderEvent::Created(created) = serde_json::from_value(older).unwrap() else {
            panic!("a created event");
        };
        assert_eq!(created.parent_tplus_order_id, None);
        assert_eq!(created.tplus_order_id, Some(tplus_id(1001)));
    }

    #[test]
    fn accessors_and_wire_roundtrip_cover_every_variant() {
        assert_accessors_and_roundtrip(
            OrderEvent::Created(Box::new(CreatedOrder {
                order: created_order(),
                tplus_order_id: Some(tplus_id(1001)),
                parent_tplus_order_id: Some(tplus_id(1000)),
            })),
            "created",
            "created-order",
            Some(AssetIdentifier::Index(7)),
            Some(103),
        );
        assert_accessors_and_roundtrip(
            OrderEvent::Replaced(OrderUpdated {
                order_id: order_id("replaced-order"),
                asset_id: AssetIdentifier::Index(8),
                user_id: "user".into(),
                new_quantity: 900,
                new_price: 104_000,
                timestamp_ns: 200,
                authorization_revision: 200,
                operator_pubkey: "operator".into(),
                initial_receive_timestamp_ns: Some(199),
                sequence: 0,
                tplus_order_id: None,
                new_trigger: None,
            }),
            "replaced",
            "replaced-order",
            Some(AssetIdentifier::Index(8)),
            Some(200),
        );
        assert_accessors_and_roundtrip(
            OrderEvent::Amended(OrderAmended {
                order_id: order_id("amended-order"),
                asset_id: AssetIdentifier::Index(9),
                user_id: "user".into(),
                new_quantity: 800,
                remaining_quantity: 750,
                authorization_revision: 300,
                book_quantity_decimals: 4,
                timestamp_ns: 300,
                operator_pubkey: "operator".into(),
                initial_receive_timestamp_ns: Some(299),
                sequence: 0,
                tplus_order_id: None,
            }),
            "amended",
            "amended-order",
            Some(AssetIdentifier::Index(9)),
            Some(300),
        );
        assert_accessors_and_roundtrip(
            OrderEvent::Triggered(OrderTriggered {
                order_id: order_id("triggered-order"),
                asset_id: AssetIdentifier::Index(10),
                user_id: "user".into(),
                timestamp_ns: 400,
                quantity: 700,
                trigger_touched: true,
                operator_pubkey: "operator".into(),
                sequence: 0,
                tplus_order_id: None,
            }),
            "triggered",
            "triggered-order",
            Some(AssetIdentifier::Index(10)),
            Some(400),
        );
        assert_accessors_and_roundtrip(
            OrderEvent::Canceled(OrderCanceled {
                order_id: order_id("canceled-order"),
                asset_id: AssetIdentifier::Index(11),
                user_id: "user".into(),
                timestamp_ns: 500,
                operator_pubkey: "operator".into(),
                initial_receive_timestamp_ns: Some(499),
                sequence: 0,
                tplus_order_id: None,
            }),
            "canceled",
            "canceled-order",
            Some(AssetIdentifier::Index(11)),
            Some(500),
        );
        assert_accessors_and_roundtrip(
            OrderEvent::Removed(OrderRemoved {
                order_id: order_id("removed-order"),
                asset_id: AssetIdentifier::Index(12),
                user_id: "user".into(),
                timestamp_ns: 600,
                operator_pubkey: "operator".into(),
                reason: OrderRemovalReason::Canceled,
                filled_quantity: 0,
                filled_amount: u128::from(u64::MAX) + 1,
                finalized_quantity: 0,
                finalized_amount: u128::from(u64::MAX) + 2,
                book_quantity_decimals: 4,
                initial_receive_timestamp_ns: Some(599),
                sequence: 0,
                tplus_order_id: None,
            }),
            "removed",
            "removed-order",
            Some(AssetIdentifier::Index(12)),
            Some(600),
        );

        for (index, kind) in (13u64..).zip([
            "create_failed",
            "replace_failed",
            "amend_failed",
            "cancel_failed",
        ]) {
            let id = kind.replace('_', "-");
            let (order_id, user_id, asset_id, reason) = (
                order_id(&id),
                "user".to_string(),
                AssetIdentifier::Index(index),
                OrderFailureReason::InsufficientMargin,
            );
            let event = match kind {
                "create_failed" => OrderEvent::CreateFailed {
                    order_id,
                    user_id,
                    asset_id,
                    reason,
                },
                "replace_failed" => OrderEvent::ReplaceFailed {
                    order_id,
                    user_id,
                    asset_id,
                    reason,
                },
                "amend_failed" => OrderEvent::AmendFailed {
                    order_id,
                    user_id,
                    asset_id,
                    reason,
                },
                _ => OrderEvent::CancelFailed {
                    order_id,
                    user_id,
                    asset_id,
                    reason,
                },
            };
            assert_accessors_and_roundtrip(event, kind, &id, Some(asset_id), None);
        }
    }

    #[test]
    fn a_failure_names_its_market_and_reason_on_the_wire() {
        let event = OrderEvent::CancelFailed {
            order_id: order_id("cancel-failed"),
            user_id: "user".into(),
            asset_id: AssetIdentifier::Index(200),
            reason: OrderFailureReason::OrderNotFound,
        };

        let wire = serde_json::to_value(&event).unwrap();

        assert_eq!(wire["CancelFailed"]["asset_id"], "200");
        assert_eq!(wire["CancelFailed"]["reason"], "OrderNotFound");
    }

    #[test]
    fn the_json_flavor_is_flat_and_named_by_its_type() {
        let event = OrderEventJson::from(OrderEvent::CancelFailed {
            order_id: order_id("cancel-failed"),
            user_id: "user".into(),
            asset_id: AssetIdentifier::Index(200),
            reason: OrderFailureReason::OrderNotFound,
        });

        let flat = serde_json::to_value(&event).unwrap();

        assert_eq!(flat["type"], "cancel_failed");
        assert_eq!(flat["asset_id"], "200");
        assert_eq!(flat["reason"], "OrderNotFound");
        assert!(flat.get("CancelFailed").is_none());
    }

    #[test]
    fn the_json_flavor_refuses_an_unknown_type() {
        let error = serde_json::from_str::<OrderEventJson>(r#"{"type": "exploded"}"#).unwrap_err();

        assert!(
            error.to_string().contains("unknown variant `exploded`"),
            "{error}"
        );
        assert!(serde_json::from_str::<OrderEventJson>(r#"{"order_id": "x"}"#).is_err());
    }
}
