//! Frames of the OMS `/stream` WebSocket: order requests and event subscriptions on one
//! socket. Every frame sent is `{"request_id", "data"}` and every frame received parses as a
//! [`shared_messages::WsEnvelope`], whose `channel` names the stream it belongs to.

use oms_messages::cancel_all_after::CancelAllAfterRequest;
use oms_messages::{AccountControlRequest, StreamChannels, StreamRequest};
pub use oms_messages::{StreamChannel, StreamSubscriptions};
use orderbook_messages::account_index::AccountIndex;
use serde::Serialize;

#[derive(Serialize)]
struct Frame<'a, T> {
    request_id: &'a str,
    data: T,
}

/// The frame carrying an order request, such as an `ObRequest`, on `/stream`. Its
/// replies echo `request_id` on the channel `control`.
pub fn stream_request_frame<T: Serialize>(
    request_id: &str,
    request: &T,
) -> serde_json::Result<String> {
    serde_json::to_string(&Frame {
        request_id,
        data: request,
    })
}

/// The frame that arms, re-arms or (with `timeout_ms` 0) disarms the cancel-all countdown
/// of the sub-account `sub_account`. Its ack echoes `request_id` on the channel `control`.
pub fn stream_cancel_all_after_frame(
    request_id: &str,
    sub_account: u64,
    timeout_ms: u64,
) -> serde_json::Result<String> {
    stream_request_frame(
        request_id,
        &cancel_all_after_request(sub_account, timeout_ms),
    )
}

pub(crate) fn cancel_all_after_request(sub_account: u64, timeout_ms: u64) -> AccountControlRequest {
    AccountControlRequest::CancelAllAfterRequest(CancelAllAfterRequest {
        sub_account: AccountIndex::new(sub_account),
        timeout_ms,
    })
}

/// The frame that starts delivery of `channels`. An unknown or forbidden channel refuses
/// the whole request with an `error` frame.
pub fn stream_subscribe_frame(
    request_id: &str,
    channels: &[StreamChannel],
) -> serde_json::Result<String> {
    stream_request_frame(
        request_id,
        &StreamRequest::Subscribe(StreamChannels {
            channels: channels.to_vec(),
        }),
    )
}

/// The frame that stops delivery of `channels`.
pub fn stream_unsubscribe_frame(
    request_id: &str,
    channels: &[StreamChannel],
) -> serde_json::Result<String> {
    stream_request_frame(
        request_id,
        &StreamRequest::Unsubscribe(StreamChannels {
            channels: channels.to_vec(),
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use shared_messages::WsEnvelope;

    #[test]
    fn subscription_frames_carry_the_request_in_the_envelope_data() {
        let frame: serde_json::Value = serde_json::from_str(
            &stream_subscribe_frame("r1", &[StreamChannel::Orders, StreamChannel::AtRisk]).unwrap(),
        )
        .unwrap();
        assert_eq!(
            frame,
            json!({"request_id": "r1", "data": {"subscribe": {"channels": ["orders", "at_risk"]}}})
        );

        let frame: serde_json::Value = serde_json::from_str(
            &stream_unsubscribe_frame("r2", &[StreamChannel::UserFinalizedTrades]).unwrap(),
        )
        .unwrap();
        assert_eq!(
            frame,
            json!({"request_id": "r2", "data": {"unsubscribe": {"channels": ["user-finalized-trades"]}}})
        );
    }

    #[test]
    fn a_control_request_is_wrapped_as_is() {
        let request = json!({"CancelAllOrdersRequest": {"max_ts": null}});
        let frame: serde_json::Value =
            serde_json::from_str(&stream_request_frame("r3", &request).unwrap()).unwrap();
        assert_eq!(frame, json!({"request_id": "r3", "data": request}));
    }

    #[test]
    fn a_cancel_all_after_frame_carries_the_control_request() {
        let frame: serde_json::Value =
            serde_json::from_str(&stream_cancel_all_after_frame("r4", 2, 30_000).unwrap()).unwrap();
        assert_eq!(
            frame,
            json!({"request_id": "r4", "data": {"CancelAllAfterRequest": {"sub_account": 2, "timeout_ms": 30000}}})
        );
    }

    #[test]
    fn the_subscription_ack_parses_from_its_envelope() {
        let ack: WsEnvelope = serde_json::from_value(json!({
            "type": "ack", "channel": "stream", "request_id": "r1", "timestamp_ns": 1,
            "data": {"subscriptions": StreamChannel::ALL}
        }))
        .unwrap();
        let data: StreamSubscriptions =
            serde_json::from_str(ack.data.as_ref().unwrap().get()).unwrap();
        assert_eq!(data.subscriptions, StreamChannel::ALL);
    }
}
