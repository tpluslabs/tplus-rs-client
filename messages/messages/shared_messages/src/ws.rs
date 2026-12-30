//! WebSocket framing shared by the services' streams: the welcome frame, the pong, and the
//! `tplus.ws.v1` envelope.

use crate::api_error::ApiErrorBody;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use utoipa::ToSchema;

/// One channel a connection is subscribed to.
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct WsChannel {
    /// Channel name, such as `orders`. Empty on the OMS `/control` welcome.
    #[schema(example = "orders")]
    pub name: String,
}

/// The first frame a WebSocket stream sends. Under v0 an OMS stream that refuses the caller after
/// the upgrade sends it again, with no channels and `errors` set.
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct WsWelcome {
    /// `subscriptions` on a stream, `control` on the OMS `/control` channel.
    #[schema(example = "subscriptions")]
    pub r#type: String,
    /// Channels the connection is subscribed to. Empty on a refusal.
    pub channels: Vec<WsChannel>,
    /// Null, or `unauthorized` when the stream refuses the caller.
    pub errors: Option<String>,
}

/// The reply to an application `{"type":"ping"}` text frame. It is sent bare under the v1
/// protocol too, never in an envelope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum WsPong {
    /// The only reply: `{"type":"pong"}`.
    Pong,
}

/// Every frame of a `tplus.ws.v1` connection except the pong: the v0 frame in `data`, or an
/// error in `error`.
// `data` is a `RawValue` so the sender splices an already-serialized payload in verbatim,
// and a reader parses it into the channel's own type.
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct WsEnvelope {
    /// `welcome`, `event`, `ack` or `error`.
    #[schema(example = "event")]
    pub r#type: String,
    /// The stream's channel, such as `orders`; on `/sync/pending-fills` the event's kind,
    /// `sync-settlement-approved` or `sync-fill-failed`; null on an in-band refusal and on the
    /// `/control` welcome.
    #[schema(example = "orders")]
    pub channel: Option<String>,
    /// The `request_id` of the `/control` request this frame answers; null otherwise.
    #[schema(example = "req_123")]
    pub request_id: Option<String>,
    /// Send time, in nanoseconds since the Unix epoch.
    #[schema(example = 1710000000000000000u64)]
    pub timestamp_ns: u64,
    /// The frame's v0 payload; null on an `error` frame.
    #[schema(value_type = Option<serde_json::Value>)]
    pub data: Option<Box<RawValue>>,
    /// What went wrong, on an `error` frame; null otherwise.
    pub error: Option<ApiErrorBody>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_the_payload_verbatim() {
        let event = WsEnvelope {
            r#type: "event".to_string(),
            channel: Some("orders".to_string()),
            request_id: None,
            timestamp_ns: 7,
            data: Some(RawValue::from_string(r#"{"b":1,"a":[2,3]}"#.to_string()).unwrap()),
            error: None,
        };
        assert_eq!(
            serde_json::to_string(&event).unwrap(),
            r#"{"type":"event","channel":"orders","request_id":null,"timestamp_ns":7,"data":{"b":1,"a":[2,3]},"error":null}"#
        );
    }
}
