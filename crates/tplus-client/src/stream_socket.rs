//! The OMS `/stream` socket, where every request carries a `request_id` that its replies
//! echo.
//!
//! [`StreamSocket`] sends each request as `{"request_id", "data": request}` and reads every
//! reply as a [`WsEnvelope`]: the `ack`, the `error` sent in its place (refusals, rate
//! limiting and load shedding included) and the request's later `event`s all carry its
//! `request_id`, on `channel: "control"`.

use crate::TplusClient;
use crate::stream_message::StreamMessage;
use crate::ws::TplusWsClient;
use futures::SinkExt;
use futures_util::StreamExt;
use oms_messages::{
    ControlAck, ControlAckStatus, ObResponse, StreamChannel, StreamChannels, StreamRequest,
    StreamSubscriptions,
};
use orderbook_messages::asset_index::AssetIdentifier;
use orderbook_messages::user_order_id::UserOrderId;
use serde::Serialize;
use shared_messages::{ApiErrorBody, WsEnvelope};
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

/// The WebSocket subprotocol that opts a connection into the envelope protocol.
pub(crate) const WS_PROTOCOL_V1: &str = "tplus.ws.v1";

/// The server answered a request with an error envelope.
#[derive(Debug, Clone, PartialEq)]
pub struct WsRequestError {
    pub request_id: String,
    pub error: ApiErrorBody,
}

impl fmt::Display for WsRequestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "request {} refused: {} {}",
            self.request_id, self.error.code, self.error.message
        )
    }
}

impl std::error::Error for WsRequestError {}

/// An open OMS `/stream` socket, opened by [`TplusWsClient::connect_stream`].
///
/// Requests go out two ways. A `*_wait_ack` method of [`TplusWsClient`]
/// ([`TplusWsClient::create_order_wait_ack`], [`TplusWsClient::cancel_orders_wait_ack`],
/// ...) sends one and waits until it settles, on replies carrying its own `request_id`
/// only: its ack (or the error sent in its place) and, for a create, replace, amend or
/// single-order cancel (or a batch of them), its order responses, and for a clear
/// position its `ClearPositionResponse`. Its `*_send` counterpart
/// ([`TplusWsClient::create_order_send`], ...), or [`Self::send_request`] for any request,
/// sends without waiting and returns the `request_id`, so many requests can be in flight
/// at once and the caller matches each reply to its request by
/// [`StreamMessage::request_id`].
///
/// Frames are read in order with [`Self::next_message`], decoded, or [`Self::next_frame`],
/// raw. While a `*_wait_ack` method (or [`Self::subscribe`]) waits, every other frame it
/// reads (the welcome, other requests' acks, errors and events, the events of
/// subscriptions, and its own request's events it does not wait for, such as the
/// `CancelOrderResponse`s of a batch cancel) is kept, unchanged and in order, and handed
/// out by the next reads before anything newer is read; [`Self::take_kept_frames`] drops
/// them instead.
pub struct StreamSocket {
    socket: <TplusWsClient as TplusClient>::Stream,
    next_id: u64,
    unread: VecDeque<WsEnvelope>,
}

impl StreamSocket {
    pub(crate) fn new(socket: <TplusWsClient as TplusClient>::Stream) -> Self {
        Self {
            socket,
            next_id: 1,
            unread: VecDeque::new(),
        }
    }

    /// Send `request` (a control request such as an `ObRequest` or a
    /// `BulkCancelRequest`) as `{"request_id", "data": request}` without waiting,
    /// returning its `request_id`, unique on this connection. Its replies echo it.
    pub async fn send_request<T: Serialize>(&mut self, request: &T) -> anyhow::Result<String> {
        let request_id = format!("rs-{}", self.next_id);
        self.next_id += 1;
        let text = crate::stream::stream_request_frame(&request_id, request)?;
        self.socket.send(Message::Text(text.into())).await?;
        Ok(request_id)
    }

    /// The next frame: one kept while a `*_wait_ack` method waited, else the next one
    /// read. `None` once the connection is closed.
    pub async fn next_frame(&mut self) -> Option<anyhow::Result<WsEnvelope>> {
        if let Some(frame) = self.unread.pop_front() {
            return Some(Ok(frame));
        }
        self.read_frame().await.transpose()
    }

    /// [`Self::next_frame`], decoded. A frame this client cannot decode is
    /// [`StreamMessage::Unknown`], not an error.
    pub async fn next_message(&mut self) -> Option<anyhow::Result<StreamMessage>> {
        Some(self.next_frame().await?.map(StreamMessage::from))
    }

    /// Read the next envelope off the socket, answering pings. The bare
    /// `{"type":"pong"}` reply to an application ping is the only text frame that is
    /// not an envelope; it is skipped. `None` on close.
    async fn read_frame(&mut self) -> anyhow::Result<Option<WsEnvelope>> {
        while let Some(message) = self.socket.next().await {
            match message? {
                Message::Text(text) => match serde_json::from_str::<WsEnvelope>(&text) {
                    Ok(frame) => return Ok(Some(frame)),
                    Err(_) => tracing::debug!("skipping a non-envelope stream frame: {text}"),
                },
                Message::Ping(payload) => self.socket.send(Message::Pong(payload)).await?,
                Message::Close(_) => return Ok(None),
                _ => {}
            }
        }
        Ok(None)
    }

    /// Every frame kept while a `*_wait_ack` method waited and not yet handed out by
    /// [`Self::next_frame`] or [`Self::next_message`], oldest first, without reading the
    /// socket. A caller that never reads the frames it does not wait for (e.g. the
    /// replies to requests sent with [`Self::send_request`]) can drop them this way, so
    /// they do not pile up.
    pub fn take_kept_frames(&mut self) -> Vec<WsEnvelope> {
        self.unread.drain(..).collect()
    }

    /// Send `request` and wait for the `submitted` ack carrying its `request_id`,
    /// returning that id. Only a frame carrying this request's id settles the wait: its
    /// `ack`, or the `error` the OMS sends in its place (a refusal such as
    /// `SUB_ACCOUNT_NOT_FOUND`, or load shedding: `RATE_LIMITED`, `SERVER_BUSY`), which
    /// fails it with a [`WsRequestError`]. Every other frame is kept for
    /// [`Self::next_frame`]. `operation` names the request in errors.
    pub(crate) async fn request_ack<T: Serialize>(
        &mut self,
        request: &T,
        ack_timeout: Duration,
        operation: &str,
    ) -> anyhow::Result<String> {
        self.request_ack_and_events(request, ack_timeout, operation, &mut AckOnly)
            .await
    }

    /// [`Self::request_ack`], also waiting, within the same `ack_timeout`, for the
    /// request's own `event`s that `events` takes (the `CreateOrderResponse`,
    /// `ReplaceOrderResponse`, `AmendOrderResponse` or `CancelOrderResponse` of each order
    /// it names, or a `ClearPositionResponse`); they may arrive before or after
    /// the ack. The wait settles once the ack and every awaited event have been read,
    /// or on the request's error. Events of this request that `events` does not take
    /// are kept like every other frame.
    pub(crate) async fn request_ack_and_events<T: Serialize>(
        &mut self,
        request: &T,
        ack_timeout: Duration,
        operation: &str,
        events: &mut impl OwnEvents,
    ) -> anyhow::Result<String> {
        let (request_id, ()) = self
            .request_reply(request, ack_timeout, operation, events, submitted_ack)
            .await?;
        Ok(request_id)
    }

    /// Start delivery of `channels` and wait, within
    /// `ack_timeout`, for the request's own `ack` (on `channel: "stream"`), returning
    /// the [`StreamSubscriptions`] it confirms: every channel subscribed once the request
    /// is applied. An empty `channels` reads the current subscriptions.
    ///
    /// The request's own error envelope fails it with a [`WsRequestError`]:
    /// `INVALID_REQUEST` for a channel the server does not know, `WRONG_AUTHORIZATION`
    /// for `intent` asked by a user who is not a market maker (neither changes any
    /// subscription), `RATE_LIMITED` past the rate limit. Every other frame is kept for
    /// [`Self::next_frame`], including the first events of the new subscriptions, which
    /// may arrive before the ack. Nothing earlier is replayed.
    pub async fn subscribe(
        &mut self,
        channels: &[StreamChannel],
        ack_timeout: Duration,
    ) -> anyhow::Result<StreamSubscriptions> {
        let request = StreamRequest::Subscribe(StreamChannels {
            channels: channels.to_vec(),
        });
        self.stream_request(&request, ack_timeout, "subscribe")
            .await
    }

    /// Stop delivery of `channels`: the counterpart of
    /// [`Self::subscribe`], settling and failing the same way and returning the
    /// subscriptions left. Unsubscribing from a channel not subscribed changes nothing.
    /// Events of a channel already read off the socket stay kept.
    pub async fn unsubscribe(
        &mut self,
        channels: &[StreamChannel],
        ack_timeout: Duration,
    ) -> anyhow::Result<StreamSubscriptions> {
        let request = StreamRequest::Unsubscribe(StreamChannels {
            channels: channels.to_vec(),
        });
        self.stream_request(&request, ack_timeout, "unsubscribe")
            .await
    }

    async fn stream_request(
        &mut self,
        request: &StreamRequest,
        ack_timeout: Duration,
        operation: &str,
    ) -> anyhow::Result<StreamSubscriptions> {
        let (_, subscriptions) = self
            .request_reply(
                request,
                ack_timeout,
                operation,
                &mut AckOnly,
                subscriptions_ack,
            )
            .await?;
        Ok(subscriptions)
    }

    /// Send `request` and wait for its own `ack`, read by `read_ack`, and its own
    /// `event`s that `events` takes, as [`Self::request_ack_and_events`] describes.
    async fn request_reply<T: Serialize, A>(
        &mut self,
        request: &T,
        ack_timeout: Duration,
        operation: &str,
        events: &mut impl OwnEvents,
        read_ack: fn(&WsEnvelope, &str, &str) -> anyhow::Result<A>,
    ) -> anyhow::Result<(String, A)> {
        let request_id = self.send_request(request).await?;
        let deadline = tokio::time::Instant::now() + ack_timeout;
        let mut ack = None;
        while !(ack.is_some() && events.complete()) {
            let frame = match tokio::time::timeout_at(deadline, self.read_frame()).await {
                Err(_) => {
                    let awaited = match (ack.is_some(), events.outstanding()) {
                        (false, None) => "ack".to_string(),
                        (false, Some(events)) => format!("ack and {events}"),
                        (true, events) => events.unwrap_or_default(),
                    };
                    anyhow::bail!(
                        "Timed out waiting for OMS {operation} {awaited} to request {request_id} after {}s",
                        ack_timeout.as_secs()
                    )
                }
                Ok(frame) => frame?.ok_or_else(|| {
                    anyhow::anyhow!(
                        "WebSocket stream ended before the {operation} ack to request {request_id}"
                    )
                })?,
            };
            let own = frame.request_id.as_deref() == Some(request_id.as_str());
            if own && let Some(error) = own_refusal(&frame, &request_id, operation) {
                return Err(error);
            }
            if own && ack.is_none() && frame.r#type == "ack" {
                ack = Some(read_ack(&frame, &request_id, operation)?);
                continue;
            }
            if own && frame.r#type == "event" && events.take(&frame) {
                continue;
            }
            self.unread.push_back(frame);
        }
        let ack = ack.expect("the loop ends only once the ack is read");
        Ok((request_id, ack))
    }
}

/// Read the own `ack` of a subscription request: its [`StreamSubscriptions`].
fn subscriptions_ack(
    frame: &WsEnvelope,
    request_id: &str,
    operation: &str,
) -> anyhow::Result<StreamSubscriptions> {
    frame
        .data
        .as_ref()
        .and_then(|data| serde_json::from_str::<StreamSubscriptions>(data.get()).ok())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "unexpected {operation} ack to request {request_id}: {:?}",
                frame.data
            )
        })
}

/// The error that settles a request whose own `frame` (one carrying its `request_id`)
/// is an error envelope: a refusal such as `SUB_ACCOUNT_NOT_FOUND`, or load shedding
/// (`RATE_LIMITED`, `SERVER_BUSY`). A [`WsRequestError`] with `operation` as context.
pub(crate) fn own_refusal(
    frame: &WsEnvelope,
    request_id: &str,
    operation: &str,
) -> Option<anyhow::Error> {
    let error = frame.error.as_ref()?;
    let refusal = match error.code.as_str() {
        "RATE_LIMITED" | "SERVER_BUSY" => "refused by OMS load shedding",
        _ => "rejected",
    };
    let context = format!("{operation} {refusal}: {} {}", error.code, error.message);
    Some(
        anyhow::Error::new(WsRequestError {
            request_id: request_id.to_string(),
            error: error.clone(),
        })
        .context(context),
    )
}

/// Read the request's own `ack` frame: `Ok` when it is the `submitted` ack. A refusal
/// is an error envelope, never an ack (the error ack is `/control`'s alone).
pub(crate) fn submitted_ack(
    frame: &WsEnvelope,
    request_id: &str,
    operation: &str,
) -> anyhow::Result<()> {
    match frame
        .data
        .as_ref()
        .and_then(|data| serde_json::from_str::<ControlAck>(data.get()).ok())
    {
        Some(ControlAck {
            request: ControlAckStatus::Submitted,
        }) => Ok(()),
        _ => anyhow::bail!(
            "unexpected {operation} ack to request {request_id}: {:?}",
            frame.data
        ),
    }
}

/// The request's own `event`s a `*_wait_ack` method waits for besides its ack.
pub(crate) trait OwnEvents {
    /// Offered every `event` carrying the request's `request_id` while the wait lasts;
    /// returns whether it is one awaited, and so consumed. One it does not take is
    /// kept for [`StreamSocket::next_frame`].
    fn take(&mut self, event: &WsEnvelope) -> bool;
    /// Whether every awaited event has been taken.
    fn complete(&self) -> bool;
    /// What is still awaited, for the timeout error; `None` when nothing is.
    fn outstanding(&self) -> Option<String>;
}

/// No event: the ack alone settles the request (cancels, whose `CancelOrderResponse`s
/// are kept for the caller).
pub(crate) struct AckOnly;

impl OwnEvents for AckOnly {
    fn take(&mut self, _event: &WsEnvelope) -> bool {
        false
    }

    fn complete(&self) -> bool {
        true
    }

    fn outstanding(&self) -> Option<String> {
        None
    }
}

/// An order's `(order_id, base_asset)`, as its responses carry it.
pub(crate) type OrderKey = (UserOrderId, AssetIdentifier);

/// One order response per order the request names, keyed by `(order_id, base_asset)`:
/// the `CreateOrderResponse`s of a create or batch create, the `ReplaceOrderResponse`s
/// of a replace or batch replace, the `AmendOrderResponse`s of an amend or batch amend,
/// the `CancelOrderResponse` of a single-order cancel. `pick` reads an `ObResponse` of
/// the awaited kind as its key and value.
pub(crate) struct OrderResponses<R> {
    pending: HashMap<OrderKey, usize>,
    results: Vec<Option<R>>,
    pick: fn(ObResponse) -> Option<(OrderKey, R)>,
}

impl<R> OrderResponses<R> {
    /// Await one response for each of `keys`, which are distinct.
    pub(crate) fn new(
        keys: impl IntoIterator<Item = OrderKey>,
        pick: fn(ObResponse) -> Option<(OrderKey, R)>,
    ) -> Self {
        let pending: HashMap<_, _> = keys
            .into_iter()
            .enumerate()
            .map(|(index, key)| (key, index))
            .collect();
        let results = std::iter::repeat_with(|| None)
            .take(pending.len())
            .collect();
        Self {
            pending,
            results,
            pick,
        }
    }

    /// The responses, in the order of the keys given to [`Self::new`]. Only once
    /// [`OwnEvents::complete`].
    pub(crate) fn into_results(self) -> Vec<R> {
        self.results
            .into_iter()
            .map(|result| result.expect("every awaited response was taken"))
            .collect()
    }
}

impl<R> OwnEvents for OrderResponses<R> {
    fn take(&mut self, event: &WsEnvelope) -> bool {
        let Some((key, response)) = event
            .data
            .as_ref()
            .and_then(|data| serde_json::from_str::<ObResponse>(data.get()).ok())
            .and_then(self.pick)
        else {
            return false;
        };
        let Some(index) = self.pending.remove(&key) else {
            return false;
        };
        self.results[index] = Some(response);
        true
    }

    fn complete(&self) -> bool {
        self.pending.is_empty()
    }

    fn outstanding(&self) -> Option<String> {
        if self.pending.is_empty() {
            return None;
        }
        let mut outstanding: Vec<(usize, &str)> = self
            .pending
            .iter()
            .map(|((order_id, _), index)| (*index, order_id.as_ref()))
            .collect();
        outstanding.sort_unstable();
        let ids: Vec<&str> = outstanding.into_iter().map(|(_, id)| id).collect();
        Some(format!("results (outstanding order ids: {ids:?})"))
    }
}

/// The `ClearPositionResponse` event of a clear-position request. The OMS sends it
/// only for a clear that succeeded (a failed clear is the request's
/// error envelope), so seeing it is all a waiter needs.
#[derive(Default)]
pub(crate) struct ClearPositionOutcome {
    seen: bool,
}

impl OwnEvents for ClearPositionOutcome {
    fn take(&mut self, event: &WsEnvelope) -> bool {
        if self.seen {
            return false;
        }
        self.seen = event.data.as_ref().is_some_and(|data| {
            serde_json::from_str::<oms_messages::ClearPositionEvent>(data.get()).is_ok()
        });
        self.seen
    }

    fn complete(&self) -> bool {
        self.seen
    }

    fn outstanding(&self) -> Option<String> {
        (!self.seen).then(|| "ClearPositionResponse".to_string())
    }
}
