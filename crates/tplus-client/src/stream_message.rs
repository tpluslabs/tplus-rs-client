//! `/stream` frames decoded into their typed payloads.
//!
//! A [`shared_messages::WsEnvelope`] carries its payload as raw JSON, whose type its
//! `type` and `channel` select. [`StreamMessage`] is that payload decoded, for a caller
//! that sends requests without waiting (the `*_send` methods of
//! [`crate::TplusWsClient`], [`crate::StreamSocket::send_request`],
//! [`crate::PersistentSocket::send`]) and matches every reply to its request itself.

use oms_messages::account_stats::AccountStatsUpdate;
use oms_messages::at_risk::AtRiskOfLiquidation;
use oms_messages::order_event::OrderEvent;
use oms_messages::position::PositionUpdate;
use oms_messages::protocol_values::ProtocolValuesFrame;
use oms_messages::{
    ClearPositionEvent, ControlAck, ControlAckStatus, IntentAggregateUpdate, ObResponse,
    StreamChannel, StreamSubscriptions, SyncFillEvent,
};
use orderbook_messages::UserTrade;
use orderbook_messages::events::UserActivityEvent;
use serde::de::DeserializeOwned;
use shared_messages::{ApiErrorBody, WsEnvelope};

/// One frame of a `/stream` socket, decoded. Read with
/// [`crate::StreamSocket::next_message`], or decode a frame read elsewhere (such as a
/// [`crate::PersistentEvent::Frame`]) with [`StreamMessage::from`].
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum StreamMessage {
    /// The first frame of a connection.
    Welcome,
    /// A request was accepted. Its outcome, if it has one, arrives as later frames
    /// carrying the same `request_id`.
    Submitted { request_id: String },
    /// The answer to a subscribe or unsubscribe: every channel subscribed once it was
    /// applied.
    Subscriptions {
        request_id: String,
        subscriptions: StreamSubscriptions,
    },
    /// The outcome of one order of an order request: a create, cancel, replace or amend,
    /// alone or in a batch. A `Rejected` status is the OMS's or the orderbook's refusal
    /// of that order.
    OrderResponse {
        request_id: String,
        response: ObResponse,
    },
    /// The outcome of a clear-position request that succeeded. A failed clear is an
    /// [`StreamMessage::Error`].
    ClearPosition {
        request_id: String,
        event: ClearPositionEvent,
    },
    /// An error envelope. With a `request_id`, the refusal of that request (sent in
    /// place of its ack, or after it for a failed clear position): for example
    /// `RATE_LIMITED` or `SERVER_BUSY` load shedding. Without one, an error of the
    /// connection, such as `RESYNC_REQUIRED` before the server closes it.
    Error {
        request_id: Option<String>,
        channel: Option<String>,
        error: ApiErrorBody,
    },
    /// An event of a subscribed channel.
    Event(StreamEvent),
    /// A frame this client does not know how to decode, such as one of a channel added
    /// to the server after this client was built. It is handed out unchanged.
    Unknown(WsEnvelope),
}

/// An event of a subscribed `/stream` channel: one variant per [`StreamChannel`].
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum StreamEvent {
    /// [`StreamChannel::Orders`].
    Order(OrderEvent),
    /// [`StreamChannel::UserTrades`]: a trade confirmed, finalized or rolled back.
    UserTrade(UserTrade),
    /// [`StreamChannel::UserFinalizedTrades`]: a trade finalized.
    UserFinalizedTrade(UserTrade),
    /// [`StreamChannel::AccountStats`].
    AccountStats(AccountStatsUpdate),
    /// [`StreamChannel::UserEvents`].
    UserActivity(UserActivityEvent),
    /// [`StreamChannel::Positions`].
    Position(PositionUpdate),
    /// [`StreamChannel::PendingFills`].
    PendingFill(SyncFillEvent),
    /// [`StreamChannel::AtRisk`].
    AtRisk(AtRiskOfLiquidation),
    /// [`StreamChannel::Intent`].
    Intent(IntentAggregateUpdate),
    /// [`StreamChannel::ProtocolValues`]: a snapshot, a diff of it, or its withdrawal.
    ProtocolValues(ProtocolValuesFrame),
}

impl StreamEvent {
    /// The channel this event was delivered on.
    pub fn channel(&self) -> StreamChannel {
        match self {
            Self::Order(_) => StreamChannel::Orders,
            Self::UserTrade(_) => StreamChannel::UserTrades,
            Self::UserFinalizedTrade(_) => StreamChannel::UserFinalizedTrades,
            Self::AccountStats(_) => StreamChannel::AccountStats,
            Self::UserActivity(_) => StreamChannel::UserEvents,
            Self::Position(_) => StreamChannel::Positions,
            Self::PendingFill(_) => StreamChannel::PendingFills,
            Self::AtRisk(_) => StreamChannel::AtRisk,
            Self::Intent(_) => StreamChannel::Intent,
            Self::ProtocolValues(_) => StreamChannel::ProtocolValues,
        }
    }
}

impl StreamMessage {
    /// The `request_id` of the request this frame answers, if it answers one.
    pub fn request_id(&self) -> Option<&str> {
        match self {
            Self::Submitted { request_id }
            | Self::Subscriptions { request_id, .. }
            | Self::OrderResponse { request_id, .. }
            | Self::ClearPosition { request_id, .. } => Some(request_id),
            Self::Error { request_id, .. } => request_id.as_deref(),
            Self::Unknown(frame) => frame.request_id.as_deref(),
            Self::Welcome | Self::Event(_) => None,
        }
    }

    fn decode(frame: &WsEnvelope) -> Option<Self> {
        if let Some(error) = &frame.error {
            return Some(Self::Error {
                request_id: frame.request_id.clone(),
                channel: frame.channel.clone(),
                error: error.clone(),
            });
        }
        let channel = frame.channel.as_deref();
        match (frame.r#type.as_str(), channel) {
            ("welcome", _) => Some(Self::Welcome),
            ("ack", Some("stream")) => Some(Self::Subscriptions {
                request_id: frame.request_id.clone()?,
                subscriptions: data(frame)?,
            }),
            ("ack", Some("control")) => match data::<ControlAck>(frame)?.request {
                ControlAckStatus::Submitted => Some(Self::Submitted {
                    request_id: frame.request_id.clone()?,
                }),
                // `/control`'s error ack; `/stream` refuses with an error envelope.
                ControlAckStatus::Error { .. } => None,
            },
            ("event", Some("control")) => {
                let request_id = frame.request_id.clone()?;
                if let Some(response) = data::<ObResponse>(frame) {
                    return Some(Self::OrderResponse {
                        request_id,
                        response,
                    });
                }
                Some(Self::ClearPosition {
                    request_id,
                    event: data(frame)?,
                })
            }
            ("event", Some(name)) => {
                let channel = StreamChannel::ALL
                    .into_iter()
                    .find(|channel| channel.name() == name)?;
                Some(Self::Event(match channel {
                    StreamChannel::Orders => StreamEvent::Order(data(frame)?),
                    StreamChannel::UserTrades => StreamEvent::UserTrade(data(frame)?),
                    StreamChannel::UserFinalizedTrades => {
                        StreamEvent::UserFinalizedTrade(data(frame)?)
                    }
                    StreamChannel::AccountStats => StreamEvent::AccountStats(data(frame)?),
                    StreamChannel::UserEvents => StreamEvent::UserActivity(data(frame)?),
                    StreamChannel::Positions => StreamEvent::Position(data(frame)?),
                    StreamChannel::PendingFills => StreamEvent::PendingFill(data(frame)?),
                    StreamChannel::AtRisk => StreamEvent::AtRisk(data(frame)?),
                    StreamChannel::Intent => StreamEvent::Intent(data(frame)?),
                    StreamChannel::ProtocolValues => StreamEvent::ProtocolValues(data(frame)?),
                }))
            }
            _ => None,
        }
    }
}

impl From<WsEnvelope> for StreamMessage {
    fn from(frame: WsEnvelope) -> Self {
        Self::decode(&frame).unwrap_or_else(|| {
            tracing::debug!(
                r#type = frame.r#type,
                channel = frame.channel,
                "no typed decoding for a /stream frame"
            );
            Self::Unknown(frame)
        })
    }
}

fn data<T: DeserializeOwned>(frame: &WsEnvelope) -> Option<T> {
    serde_json::from_str(frame.data.as_ref()?.get()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn frame(kind: &str, channel: &str, request_id: Option<&str>, data: Value) -> WsEnvelope {
        serde_json::from_value(json!({
            "type": kind, "channel": channel, "request_id": request_id,
            "timestamp_ns": 1, "data": data, "error": null
        }))
        .unwrap()
    }

    #[test]
    fn a_subscription_ack_is_the_confirmed_subscriptions() {
        let message = StreamMessage::from(frame(
            "ack",
            "stream",
            Some("rs-4"),
            json!({"subscriptions": ["orders", "at_risk"]}),
        ));
        let StreamMessage::Subscriptions {
            request_id,
            subscriptions,
        } = message
        else {
            panic!("{message:?}");
        };
        assert_eq!(request_id, "rs-4");
        assert_eq!(
            subscriptions.subscriptions,
            [StreamChannel::Orders, StreamChannel::AtRisk]
        );
    }

    #[test]
    fn a_control_event_that_is_no_order_response_is_a_clear_position_outcome() {
        let message = StreamMessage::from(frame(
            "event",
            "control",
            Some("rs-2"),
            json!({"ClearPositionResponse": {"success": true, "failure_reason": null}}),
        ));
        assert!(matches!(
            message,
            StreamMessage::ClearPosition {
                event: ClearPositionEvent::ClearPositionResponse { success: true, .. },
                ..
            }
        ));
    }

    #[test]
    fn user_events_distinguish_offsetting_flows_from_a_legacy_zero() {
        use rust_decimal::Decimal;
        let mut payment = json!({
            "funding_amount":"0", "borrow_interest_amount":"0", "quote_borrow_interest_amount":"0",
            "funding_rate":"0", "borrow_rate":"0", "quote_borrow_rate":"0.05"
        });
        for present in [false, true] {
            if present {
                payment["gross"] = json!({
                    "borrow_interest_paid":"0", "borrow_interest_received":"0",
                    "quote_borrow_interest_paid":"350", "quote_borrow_interest_received":"350"
                });
            }
            let message = StreamMessage::from(frame(
                "event",
                "user-events",
                None,
                json!({
                    "InterestEpochOccurred": {
                        "user":"11".repeat(32), "timestamp_ns":7, "payments":{"7":{"1":payment}}
                    }
                }),
            ));
            let StreamMessage::Event(StreamEvent::UserActivity(
                UserActivityEvent::InterestEpochOccurred(epoch),
            )) = message
            else {
                panic!("{message:?}")
            };
            let receipt = epoch.payments[&7].values().next().unwrap();
            assert_eq!(receipt.quote_borrow_interest_amount, Decimal::ZERO);
            assert_eq!(receipt.gross.is_some(), present);
            if let Some(gross) = &receipt.gross {
                assert_eq!(gross.protocol_funding_credit, Decimal::ZERO);
                assert_eq!(gross.quote_borrow_interest_paid, Decimal::from(350));
                assert_eq!(gross.quote_borrow_interest_received, Decimal::from(350));
            }
        }
    }

    #[test]
    fn a_channel_event_decodes_into_its_channel_payload() {
        let failure = orderbook_messages::events::SyncFillFailure {
            asset: orderbook_messages::AssetIdentifier::Index(7),
            taker_order_id: None,
            maker_quotes: vec![],
            reason: "sync_settlement_expired".to_string(),
            details: None,
            timestamp_ns: 1,
        };
        let message = StreamMessage::from(frame(
            "event",
            "pending-fills",
            None,
            serde_json::to_value(&failure).unwrap(),
        ));
        let StreamMessage::Event(StreamEvent::PendingFill(SyncFillEvent::Failure(decoded))) =
            &message
        else {
            panic!("{message:?}");
        };
        assert_eq!(decoded.reason, "sync_settlement_expired");
        assert_eq!(
            StreamEvent::PendingFill(SyncFillEvent::Failure(failure)).channel(),
            StreamChannel::PendingFills
        );

        // A payload that is not the channel's is handed out undecoded.
        let message = StreamMessage::from(frame("event", "pending-fills", None, json!({"x": 1})));
        assert!(matches!(message, StreamMessage::Unknown(_)), "{message:?}");
    }

    #[test]
    fn a_protocol_values_event_decodes_and_keeps_its_removed_rows() {
        let message = StreamMessage::from(frame(
            "event",
            "protocol-values",
            None,
            json!({
                "kind": "diff",
                "stream_id": "7-1",
                "sequence": 5,
                "previous_sequence": 4,
                "ce_view": 3,
                "timestamp_ns": 10,
                "state_timestamp_ns": 9,
                "valid_until_ns": 20,
                "assets": {"2": null},
                "tokens": {},
                "netting_offset_usage": {},
                "risk_parameters": {},
                "deficit_value_divisor": 1000000,
                "reward_haircut_scale": 1000000,
                "rebalancing_fee_account": null
            }),
        ));
        let StreamMessage::Event(event @ StreamEvent::ProtocolValues(values)) = &message else {
            panic!("{message:?}");
        };
        assert_eq!(event.channel(), StreamChannel::ProtocolValues);
        assert_eq!(values.previous_sequence, Some(4));
        assert_eq!(values.assets.get("2"), Some(&None));
    }

    #[test]
    fn a_frame_of_a_channel_this_client_does_not_know_is_unknown() {
        let message = StreamMessage::from(frame("event", "funding", None, json!({"rate": 1})));
        assert!(
            matches!(message, StreamMessage::Unknown(ref frame) if frame.channel.as_deref() == Some("funding"))
        );
        assert_eq!(message.request_id(), None);
    }
}
