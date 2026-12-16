//! Subscription frames of the OMS `/stream` WebSocket. A [`StreamRequest`] is sent as the
//! `data` of a `WsEnvelopeIn`; the `ack` answering it (channel `stream`) carries a
//! [`StreamSubscriptions`].

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// An event stream a `/stream` socket can subscribe to.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize, ToSchema,
)]
pub enum StreamChannel {
    /// The events of `GET /orders`.
    #[serde(rename = "orders")]
    Orders,
    /// The events of `GET /trades/user/events/{user_id}`.
    #[serde(rename = "user-trades")]
    UserTrades,
    /// The events of `GET /trades/user/{user_id}`.
    #[serde(rename = "user-finalized-trades")]
    UserFinalizedTrades,
    /// The events of `GET /account/stats/{user_id}`.
    #[serde(rename = "account-stats")]
    AccountStats,
    /// The events of `GET /account/events/{user_id}`.
    #[serde(rename = "user-events")]
    UserEvents,
    /// The events of `GET /positions/ws/{user_id}`.
    #[serde(rename = "positions")]
    Positions,
    /// The events of `GET /sync/pending-fills`, all on this channel: a failure carries
    /// `reason`, an approval does not.
    #[serde(rename = "pending-fills")]
    PendingFills,
    /// The events of `GET /liquidation/at_risk/ws`.
    #[serde(rename = "at_risk")]
    AtRisk,
    /// The events of `GET /intent/ws`. Market makers only.
    #[serde(rename = "intent")]
    Intent,
    /// Public protocol totals and rebalancing inputs: a `ProtocolValuesFrame` snapshot, then
    /// conflated diffs.
    #[serde(rename = "protocol-values")]
    ProtocolValues,
}

impl StreamChannel {
    /// Every channel, in declaration order.
    pub const ALL: [Self; 10] = [
        Self::Orders,
        Self::UserTrades,
        Self::UserFinalizedTrades,
        Self::AccountStats,
        Self::UserEvents,
        Self::Positions,
        Self::PendingFills,
        Self::AtRisk,
        Self::Intent,
        Self::ProtocolValues,
    ];

    /// The channel's name on the wire: its JSON string and the `channel` of its event frames.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Orders => "orders",
            Self::UserTrades => "user-trades",
            Self::UserFinalizedTrades => "user-finalized-trades",
            Self::AccountStats => "account-stats",
            Self::UserEvents => "user-events",
            Self::Positions => "positions",
            Self::PendingFills => "pending-fills",
            Self::AtRisk => "at_risk",
            Self::Intent => "intent",
            Self::ProtocolValues => "protocol-values",
        }
    }
}

/// A `/stream` subscription request, sent as the `data` of a `WsEnvelopeIn`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum StreamRequest {
    /// Start receiving the named channels. A channel already subscribed is left as it is.
    Subscribe(StreamChannels),
    /// Stop receiving the named channels. A channel not subscribed is ignored.
    Unsubscribe(StreamChannels),
}

/// The channels a [`StreamRequest`] names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct StreamChannels {
    /// An unknown name refuses the request with `INVALID_REQUEST`.
    #[schema(example = json!(["orders", "user-trades"]))]
    pub channels: Vec<StreamChannel>,
}

/// The `data` of the `ack` that answers a [`StreamRequest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct StreamSubscriptions {
    /// Every channel the socket is subscribed to once the request is applied.
    pub subscriptions: Vec<StreamChannel>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn channel_names_are_their_json_strings() {
        for channel in StreamChannel::ALL {
            assert_eq!(
                serde_json::to_value(channel).unwrap(),
                json!(channel.name())
            );
            assert_eq!(
                serde_json::from_value::<StreamChannel>(json!(channel.name())).unwrap(),
                channel
            );
        }
    }

    #[test]
    fn subscription_requests_round_trip_their_wire_json() {
        for wire in [
            json!({"subscribe": {"channels": ["orders", "at_risk"]}}),
            json!({"unsubscribe": {"channels": ["user-finalized-trades"]}}),
            json!({"subscribe": {"channels": []}}),
        ] {
            let request: StreamRequest = serde_json::from_value(wire.clone()).unwrap();
            assert_eq!(serde_json::to_value(&request).unwrap(), wire);
        }
        let subscribe: StreamRequest =
            serde_json::from_value(json!({"subscribe": {"channels": ["orders", "intent"]}}))
                .unwrap();
        assert_eq!(
            subscribe,
            StreamRequest::Subscribe(StreamChannels {
                channels: vec![StreamChannel::Orders, StreamChannel::Intent],
            })
        );
    }

    #[test]
    fn an_unknown_channel_does_not_parse() {
        assert!(serde_json::from_value::<StreamChannels>(json!({"channels": ["nope"]})).is_err());
    }

    #[test]
    fn the_subscription_ack_round_trips_its_wire_json() {
        let wire = json!({"subscriptions": [
            "orders", "user-trades", "user-finalized-trades", "account-stats", "user-events",
            "positions", "pending-fills", "at_risk", "intent", "protocol-values"
        ]});
        let ack: StreamSubscriptions = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(ack.subscriptions, StreamChannel::ALL);
        assert_eq!(serde_json::to_value(&ack).unwrap(), wire);
    }
}
