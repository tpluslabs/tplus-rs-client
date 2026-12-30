//! Long-lived `/stream` connections that reconnect on their own.
//!
//! [`TplusWsClient::connect_persistent_stream`] returns a handle backed by a background
//! task that owns the socket. The task:
//!
//! - speaks the `tplus.ws.v1` envelope protocol, so every request carries a
//!   `request_id` and its replies are matched to it. [`PersistentSocket::request`]
//!   settles on the first reply; the order helpers
//!   ([`PersistentSocket::create_order`], [`PersistentSocket::cancel_order`],
//!   [`PersistentSocket::cancel_all_orders`]) on the `submitted` ack or the error
//!   sent in its place. Every frame, replies included, also arrives through
//!   [`PersistentSocket::next_event`];
//! - queues at most [`PersistentWsConfig::write_capacity`] requests not yet written;
//!   past that, requests fail at once with [`QueueFull`]. A request whose caller
//!   timed out ([`RequestTimedOut`]) or dropped it before it was written is never
//!   written; once written, a request is waited for until its reply, its deadline or
//!   the socket's loss, and a reply that comes after its caller stopped waiting only
//!   arrives through [`PersistentSocket::next_event`];
//! - sends a WebSocket ping every [`KeepalivePolicy::ping_interval`] and treats the
//!   socket as dead when nothing at all (frame, ping or pong) arrived for
//!   `ping_interval + pong_timeout`. The OMS itself pings every 20 s and answers
//!   pings, so a live socket always has traffic. Reading never waits on a write: a
//!   server that stops taking requests still has its frames delivered and its
//!   silence noticed;
//! - on a lost socket, fails every request still waiting for a reply with
//!   [`ConnectionLost`] (it may or may not have been applied: nothing is ever sent
//!   again on the caller's behalf) and every request accepted but not yet written
//!   with [`NotConnected`] (it was not sent, and never will be: a request accepted on
//!   one socket is never written to the next), then reconnects with exponential
//!   backoff and jitter ([`ReconnectPolicy`]). Each attempt, the handshake included,
//!   is bounded by [`PersistentWsConfig::connect_timeout`]. The backoff starts over
//!   only after a socket stayed connected for [`ReconnectPolicy::stable_after`];
//! - subscribes again to the channels the server last confirmed and
//!   waits for the ack before it reports [`ConnectionState::Connected`] and
//!   [`ConnectionEvent::Reconnected`]. Frames the new socket receives before the ack
//!   (the OMS may send a channel's events first) are held, at most 1024, and
//!   delivered in order right after [`ConnectionEvent::Reconnected`]. A refused or
//!   unanswered resubscribe, or more frames than that before the ack
//!   ([`ConnectionEvent::ResubscribeFailed`]), closes that socket and counts as a
//!   failed attempt; the frames it held, like those of a socket lost before its ack,
//!   are dropped and never delivered. Events sent while no socket was confirmed are
//!   lost: re-read REST state when a reconnect is reported;
//! - a close ([`PersistentSocket::close`] or dropping the handle) is honoured while a
//!   reconnect handshake is pending: that socket is never announced, and
//!   [`ConnectionEvent::Closed`] follows.
//!
//! Requests made while the connection is not [`ConnectionState::Connected`] fail at
//! once with [`NotConnected`], as does a signed request whose socket is lost or
//! replaced while the signer runs. The connect methods refuse a config that cannot work
//! (e.g. a zero ping interval) with [`InvalidPersistentConfig`] before opening a
//! socket.
//!
//! # Session
//!
//! The task holds its own copy of the client's session, taken when the connection
//! is opened; it is not shared with the client it was opened from. Each reconnect
//! presents a fresh token from that copy: renewed through the client's renewal path
//! when it was issued to this user (see [`TplusWsClient::with_token_refresh_margin`]),
//! or minted again with the user's key when the handshake is refused with `401`.
//! `authenticate` on the original client therefore does not change a persistent
//! connection. `logout` revokes its token too, so OMS closes the socket and the task
//! reconnects after logging in again with the user's key. [`PersistentSocket::close`]
//! it, or drop its handle, to end it.

use crate::TplusClient;
use crate::queries::CancelAllOrdersOptions;
use crate::signer::AccountSigner;
pub use crate::stream_socket::WsRequestError;
use crate::stream_socket::{WS_PROTOCOL_V1, own_refusal, submitted_ack};
use crate::ws::{
    TplusWsClient, amend_order_stream_request, batch_amend_stream_request,
    batch_cancel_stream_request, batch_replace_stream_request, cancel_all_request,
    cancel_order_stream_request, clear_position_stream_request, create_order_stream_request,
    create_orders_stream_request, intent_stream_request, replace_order_stream_request,
};
use futures::{SinkExt, StreamExt};
use oms_messages::IntentReport;
use oms_messages::{StreamChannel, StreamSubscriptions};
use orderbook_messages::AssetIdentifier;
use orderbook_messages::actions::{AmendOrder, ReplaceOrder, TradeTarget, UserOrder};
use orderbook_messages::multisig::AdditionalSigner;
use orderbook_messages::user_order_id::UserOrderId;
use orderbook_messages::user_requests::ClearPositionRequestInner;
use serde::Serialize;
use serde_json::value::RawValue;
use shared_messages::WsEnvelope;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Poll, ready};
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot, watch};
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::{self, Message};

/// The `request_id` of the automatic resubscribe. Caller requests are `rs-<number>`,
/// and a socket sends at most one resubscribe, so it never matches another reply.
const RESUBSCRIBE_ID: &str = "rs-resubscribe";

/// How long the closing frame may take to write before the socket is just dropped.
const CLOSE_GRACE: Duration = Duration::from_secs(1);

/// Most frames a reconnecting `/stream` socket holds back until its resubscribe is
/// acknowledged. The OMS sends the ack right after registering the subscription, so
/// only the events of that short window are held; more than this fails the attempt
/// like a refused resubscribe.
const RESUBSCRIBE_HOLD_LIMIT: usize = 1024;

/// How a persistent connection retries after losing its socket.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReconnectPolicy {
    /// Wait before the first reconnect attempt; doubled after each failed attempt.
    pub initial_delay: Duration,
    /// Longest wait between attempts.
    pub max_delay: Duration,
    /// Each wait is moved at random by up to this fraction of itself, either way.
    pub jitter: f64,
    /// Consecutive failed attempts after which the connection gives up and closes;
    /// `None` retries forever. An attempt fails when its handshake fails or times
    /// out, when, on `/stream`, its resubscribe is refused or unanswered, or when its
    /// socket is lost within [`Self::stable_after`]. The count restarts once a socket
    /// outlives that, so separate outages do not add up.
    pub max_attempts: Option<u32>,
    /// How long a socket must stay [`ConnectionState::Connected`] before the backoff
    /// and the attempt count start over. A server that accepts and then drops each
    /// socket is thus retried ever more slowly, not at `initial_delay` forever.
    pub stable_after: Duration,
}

impl Default for ReconnectPolicy {
    /// 250 ms, doubling up to 30 s, ±20 % jitter, never giving up; stable after 10 s.
    fn default() -> Self {
        Self {
            initial_delay: Duration::from_millis(250),
            max_delay: Duration::from_secs(30),
            jitter: 0.2,
            max_attempts: None,
            stable_after: Duration::from_secs(10),
        }
    }
}

impl ReconnectPolicy {
    /// The wait before attempt `attempt` (1-based).
    fn delay(&self, attempt: u32) -> Duration {
        let exponent = attempt.saturating_sub(1).min(30);
        let base = self
            .initial_delay
            .saturating_mul(1u32 << exponent)
            .min(self.max_delay);
        let jitter = self.jitter.clamp(0.0, 1.0);
        let factor = 1.0 + jitter * (2.0 * random_unit() - 1.0);
        base.mul_f64(factor.max(0.0)).min(self.max_delay)
    }
}

/// How a persistent connection detects a dead socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeepalivePolicy {
    /// How often the client sends a WebSocket ping.
    pub ping_interval: Duration,
    /// How long past a ping interval with nothing received the socket is presumed dead.
    pub pong_timeout: Duration,
}

impl Default for KeepalivePolicy {
    /// A ping every 15 s; dead after 25 s of silence.
    fn default() -> Self {
        Self {
            ping_interval: Duration::from_secs(15),
            pong_timeout: Duration::from_secs(10),
        }
    }
}

/// Settings of a persistent connection.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PersistentWsConfig {
    pub reconnect: ReconnectPolicy,
    pub keepalive: KeepalivePolicy,
    /// How long [`PersistentSocket::request`] and the helpers built on it wait for the
    /// reply that settles them, counted from when the request is accepted: one not yet
    /// written by then is never written. On `/stream`, also how long a reconnect waits
    /// for its resubscribe ack.
    pub request_timeout: Duration,
    /// How long one connection attempt may take: the WebSocket handshake, and after a
    /// `401` the re-authentication and second handshake. Bounds the first connection
    /// and every reconnect attempt; a reconnect attempt that runs out counts as
    /// failed.
    pub connect_timeout: Duration,
    /// Most requests accepted by [`PersistentSocket::send`] and
    /// [`PersistentSocket::request`] (and the helpers built on them) and not yet
    /// handed to the socket. A request holds its place from being accepted until it
    /// is written or dropped unsent; beyond this, they fail at once with
    /// [`QueueFull`]. Bounds the memory a server that stops reading requests can make
    /// the client hold.
    pub write_capacity: usize,
}

impl Default for PersistentWsConfig {
    /// 15 s per request; 10 s per connection attempt, as in tpluspy (tplus-ts uses 5 s);
    /// 1024 requests waiting to be written. A healthy socket writes a request within
    /// microseconds, so the queue only fills when the server stops reading; 1024 is
    /// far above any burst the OMS rate limit lets through, and keeps the backlog to
    /// about 1 MB of order requests.
    fn default() -> Self {
        Self {
            reconnect: ReconnectPolicy::default(),
            keepalive: KeepalivePolicy::default(),
            request_timeout: Duration::from_secs(15),
            connect_timeout: Duration::from_secs(10),
            write_capacity: 1024,
        }
    }
}

impl PersistentWsConfig {
    /// Refuse settings that would panic or never work: a zero ping interval, pong,
    /// request or connect timeout, reconnect delay or write capacity, a maximum delay
    /// below the initial one, a jitter outside `[0, 1]`, or a duration too large to
    /// set a deadline with.
    fn validate(&self) -> Result<(), InvalidPersistentConfig> {
        let invalid = |field, reason| Err(InvalidPersistentConfig { field, reason });
        let durations = [
            ("keepalive.ping_interval", self.keepalive.ping_interval),
            ("keepalive.pong_timeout", self.keepalive.pong_timeout),
            ("request_timeout", self.request_timeout),
            ("connect_timeout", self.connect_timeout),
            ("reconnect.initial_delay", self.reconnect.initial_delay),
        ];
        for (field, duration) in durations {
            if duration.is_zero() {
                return invalid(field, "must not be zero");
            }
        }
        let now = Instant::now();
        let deadlines = [
            ("request_timeout", Some(self.request_timeout)),
            ("connect_timeout", Some(self.connect_timeout)),
            ("reconnect.max_delay", Some(self.reconnect.max_delay)),
            ("reconnect.stable_after", Some(self.reconnect.stable_after)),
            (
                "keepalive",
                self.keepalive
                    .ping_interval
                    .checked_add(self.keepalive.pong_timeout),
            ),
        ];
        for (field, duration) in deadlines {
            if duration
                .and_then(|duration| now.checked_add(duration))
                .is_none()
            {
                return invalid(field, "is too large");
            }
        }
        if self.reconnect.max_delay < self.reconnect.initial_delay {
            return invalid("reconnect.max_delay", "must not be below initial_delay");
        }
        if !(0.0..=1.0).contains(&self.reconnect.jitter) {
            return invalid("reconnect.jitter", "must be within [0, 1]");
        }
        if self.write_capacity == 0 {
            return invalid("write_capacity", "must not be zero");
        }
        if self.write_capacity > Semaphore::MAX_PERMITS {
            return invalid("write_capacity", "is too large");
        }
        Ok(())
    }
}

/// Where a persistent connection stands. There is no state before the first socket:
/// the connect methods return the handle once it is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionState {
    /// Requests are accepted, and on `/stream` the confirmed channels are delivered.
    Connected,
    /// The socket was lost and a new one is being opened, or, on `/stream`, the new
    /// socket's resubscribe is not acknowledged yet. Requests fail with
    /// [`NotConnected`].
    Reconnecting,
    /// Closed by [`PersistentSocket::close`], or given up after
    /// [`ReconnectPolicy::max_attempts`].
    Closed,
}

/// A change of a persistent connection, delivered among its frames.
#[derive(Debug, Clone, PartialEq)]
pub enum ConnectionEvent {
    /// The first socket is open.
    Connected,
    /// The connected socket was lost. `failed_requests` requests were waiting for a
    /// reply and failed with [`ConnectionLost`].
    Disconnected {
        reason: String,
        failed_requests: usize,
    },
    /// A new socket is open after a loss and the connection is
    /// [`ConnectionState::Connected`] again; `resubscribed` are the channels the
    /// server confirmed subscribing again. Anything sent while the socket was down was
    /// missed.
    Reconnected { resubscribed: Vec<StreamChannel> },
    /// The server refused to subscribe again after a reconnect, or did
    /// not answer within [`PersistentWsConfig::request_timeout`]. That socket is
    /// closed and counted as a failed attempt; the next one follows the backoff and
    /// subscribes to the same channels again.
    ResubscribeFailed { error: String },
    /// The connection is closed for good.
    Closed { reason: String },
}

/// What a persistent connection delivers, in order.
#[derive(Debug, Clone)]
pub enum PersistentEvent {
    /// A frame from the server: welcome, ack, event or error, including the replies
    /// that also resolved a [`PersistentSocket::request`].
    Frame(WsEnvelope),
    Connection(ConnectionEvent),
}

/// A request was sent but the socket was lost before the reply that settles it: it may
/// or may not have been applied. Reconcile (e.g. look the order up) before sending it again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionLost {
    pub request_id: String,
    pub reason: String,
}

impl fmt::Display for ConnectionLost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "connection lost before a reply to request {} ({}); it may have been applied",
            self.request_id, self.reason
        )
    }
}

impl std::error::Error for ConnectionLost {}

/// Nothing was sent: the connection was down when the request was made, or was lost
/// after accepting it but before writing it. It is never sent later.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotConnected;

impl fmt::Display for NotConnected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "not connected; the request was not sent")
    }
}

impl std::error::Error for NotConnected {}

/// No reply came within [`PersistentWsConfig::request_timeout`]: the request may or
/// may not have been applied. Reconcile before sending it again; a late reply still
/// arrives through [`PersistentSocket::next_event`]. A request still waiting to be
/// written when it times out is never written (see [`RequestExpired`]), but the
/// caller cannot tell the two cases apart from this error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestTimedOut {
    pub request_id: String,
    pub timeout: Duration,
}

impl fmt::Display for RequestTimedOut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "no reply to request {} within {:?}; it may have been applied",
            self.request_id, self.timeout
        )
    }
}

impl std::error::Error for RequestTimedOut {}

/// The request was still waiting to be written when its
/// [`PersistentWsConfig::request_timeout`] ran out (the server was not reading), so
/// it was dropped unsent and is never written. Returned only when the connection
/// noticed it before the caller's own timer did; otherwise the caller gets
/// [`RequestTimedOut`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestExpired {
    pub request_id: String,
    pub timeout: Duration,
}

impl fmt::Display for RequestExpired {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "request {} could not be written within {:?}; it was not sent",
            self.request_id, self.timeout
        )
    }
}

impl std::error::Error for RequestExpired {}

/// Nothing was sent: [`PersistentWsConfig::write_capacity`] requests are already
/// waiting to be written, because the server is not reading them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueueFull {
    pub capacity: usize,
}

impl fmt::Display for QueueFull {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} requests already wait to be written; the request was not sent",
            self.capacity
        )
    }
}

impl std::error::Error for QueueFull {}

/// [`PersistentSocket::wait_for_state`]: the connection closed for good before
/// reaching `state`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClosedBeforeState {
    pub state: ConnectionState,
}

impl fmt::Display for ClosedBeforeState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the connection closed before it was {:?}", self.state)
    }
}

impl std::error::Error for ClosedBeforeState {}

/// A [`PersistentWsConfig`] the connect methods refuse before opening a socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidPersistentConfig {
    pub field: &'static str,
    pub reason: &'static str,
}

impl fmt::Display for InvalidPersistentConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "invalid persistent connection config: {} {}",
            self.field, self.reason
        )
    }
}

impl std::error::Error for InvalidPersistentConfig {}

type Reply = oneshot::Sender<anyhow::Result<WsEnvelope>>;

/// What settles a request's waiter.
#[derive(Clone, Copy)]
enum Settle {
    /// The first frame carrying its `request_id`.
    FirstReply,
    /// Its `submitted` ack, or the error sent in its place; the operation names it in
    /// errors. Its other frames (e.g. the order responses of a cancel) only go to
    /// [`PersistentSocket::next_event`].
    Ack(&'static str),
}

/// A caller waiting for the reply to its request.
struct Waiter {
    reply: Reply,
    settle: Settle,
    /// When the caller stops waiting: past it, an unwritten request is never written.
    deadline: Instant,
}

impl Waiter {
    /// The caller still waits: it neither timed out nor dropped the request.
    fn is_live(&self) -> bool {
        !self.reply.is_closed() && Instant::now() < self.deadline
    }
}

enum Command {
    Send {
        /// The connection generation the request was accepted on.
        generation: u64,
        request_id: String,
        text: String,
        waiter: Option<Waiter>,
        /// The request's place in [`PersistentWsConfig::write_capacity`], held until
        /// it is written or dropped.
        permit: OwnedSemaphorePermit,
    },
    Close,
}

/// The state the handle reads, with the generation of the connection it describes:
/// read together, so a request is tagged with the socket it was accepted on.
#[derive(Debug, Clone, Copy)]
struct Status {
    state: ConnectionState,
    /// Advanced on every connection loss.
    generation: u64,
}

/// The handle of a persistent connection; see the module docs. Dropping it closes
/// the connection.
pub struct PersistentSocket {
    commands: mpsc::UnboundedSender<Command>,
    events: mpsc::UnboundedReceiver<PersistentEvent>,
    status: watch::Receiver<Status>,
    subscriptions: watch::Receiver<Vec<StreamChannel>>,
    next_id: AtomicU64,
    request_timeout: Duration,
    /// Places left in [`PersistentWsConfig::write_capacity`].
    capacity: Arc<Semaphore>,
    write_capacity: usize,
}

impl PersistentSocket {
    /// The next frame or connection change. `None` once the connection is closed and
    /// everything was read. Read it continuously: frames queue up until read.
    pub async fn next_event(&mut self) -> Option<PersistentEvent> {
        self.events.recv().await
    }

    pub fn state(&self) -> ConnectionState {
        self.status.borrow().state
    }

    /// Wait until the connection is in `state`. Fails with [`ClosedBeforeState`] when
    /// it closes for good first; waiting for [`ConnectionState::Closed`] itself
    /// succeeds then.
    pub async fn wait_for_state(
        &mut self,
        state: ConnectionState,
    ) -> Result<(), ClosedBeforeState> {
        let waited = self
            .status
            .wait_for(|current| current.state == state || current.state == ConnectionState::Closed)
            .await
            .map(|current| current.state);
        // When the task is gone, its last word stands.
        let reached = waited.unwrap_or_else(|_| self.status.borrow().state);
        if reached == state {
            Ok(())
        } else {
            Err(ClosedBeforeState { state })
        }
    }

    /// Send `request` as `{"request_id", "data": request}` and wait for its first reply
    /// (an ack, a response or an error). Later replies to the same request (e.g. the
    /// per-order responses of a batch) arrive through [`Self::next_event`], as does
    /// this one. Fails with [`NotConnected`] when it was not sent, [`QueueFull`] when
    /// too many requests wait to be written, [`ConnectionLost`] when the socket is lost
    /// before the reply, [`RequestTimedOut`] after
    /// [`PersistentWsConfig::request_timeout`] (both: it may have been applied),
    /// [`RequestExpired`] when it timed out before it could be written, and
    /// [`WsRequestError`] on an error envelope. Never resent; never written once it
    /// timed out.
    pub async fn request<T: Serialize>(&self, request: &T) -> anyhow::Result<WsEnvelope> {
        self.request_until(request, Settle::FirstReply).await
    }

    /// Send `request` without waiting: its replies arrive through [`Self::next_event`]
    /// with the returned `request_id`. Fails with [`NotConnected`] only when the
    /// connection is known to be down, and with [`QueueFull`] when too many requests
    /// wait to be written; one lost before the request is written drops it unsent. It
    /// has no deadline: it waits to be written for as long as the socket lasts.
    pub fn send<T: Serialize>(&self, request: &T) -> anyhow::Result<String> {
        self.send_command(self.connected()?, request, None)
    }

    /// [`Self::send`] for a request `sign` builds, as [`Self::signed_request_until`].
    fn signed_send<T: Serialize>(
        &self,
        sign: impl FnOnce() -> anyhow::Result<T>,
    ) -> anyhow::Result<String> {
        let status = self.connected()?;
        let request = sign()?;
        self.send_command(status, &request, None)
    }

    /// Sign and create `order` (`CreateOrderRequest`), waiting for its `submitted` ack;
    /// the order's `CreateOrderResponse` arrives through [`Self::next_event`], before
    /// or after the ack. Fails like [`Self::request`], and on an ack refusing it.
    pub async fn create_order(
        &self,
        order: &UserOrder,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<WsEnvelope> {
        self.signed_request_until(
            || create_order_stream_request(order, user),
            Settle::Ack("create order"),
        )
        .await
    }

    /// Sign and send the create of [`Self::create_order`] without waiting, returning its
    /// `request_id`, as [`Self::send`] does.
    pub fn create_order_send(
        &self,
        order: &UserOrder,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<String> {
        self.signed_send(|| create_order_stream_request(order, user))
    }

    /// Amend an open order (`AmendOrderRequest`, built by
    /// [`crate::build_amend_order_request`]), waiting for its `submitted` ack; its
    /// `AmendOrderResponse` arrives through [`Self::next_event`]. Fails like
    /// [`Self::create_order`].
    pub async fn amend_order(
        &self,
        amend: AmendOrder,
        target: TradeTarget,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<WsEnvelope> {
        self.signed_request_until(
            || Ok(amend_order_stream_request(amend, target, user)),
            Settle::Ack("amend order"),
        )
        .await
    }

    /// Send the amend of [`Self::amend_order`] without waiting, returning its
    /// `request_id`.
    pub fn amend_order_send(
        &self,
        amend: AmendOrder,
        target: TradeTarget,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<String> {
        self.signed_send(|| Ok(amend_order_stream_request(amend, target, user)))
    }

    /// Sign and replace an open order (`ReplaceOrderRequest`, built by
    /// [`crate::build_replace_order_request`]), waiting for its `submitted` ack; its
    /// `ReplaceOrderResponse` arrives through [`Self::next_event`]. Fails like
    /// [`Self::create_order`].
    pub async fn replace_order(
        &self,
        replace: ReplaceOrder,
        additional_signers: Vec<AdditionalSigner>,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<WsEnvelope> {
        self.signed_request_until(
            || replace_order_stream_request(replace, additional_signers, user),
            Settle::Ack("replace order"),
        )
        .await
    }

    /// Sign and send the replace of [`Self::replace_order`] without waiting, returning
    /// its `request_id`.
    pub fn replace_order_send(
        &self,
        replace: ReplaceOrder,
        additional_signers: Vec<AdditionalSigner>,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<String> {
        self.signed_send(|| replace_order_stream_request(replace, additional_signers, user))
    }

    /// Sign and create a batch of orders (`BatchCreateRequest`), waiting for its
    /// `submitted` ack; one `CreateOrderResponse` per order arrives through
    /// [`Self::next_event`]. Fails like [`Self::create_order`], and before anything is
    /// sent on an empty batch, one over [`crate::BATCH_CREATE_MAX_ORDERS`] or one naming
    /// an order twice.
    pub async fn create_orders(
        &self,
        orders: &[UserOrder],
        user: &dyn AccountSigner,
    ) -> anyhow::Result<WsEnvelope> {
        self.signed_request_until(
            || create_orders_stream_request(orders, user),
            Settle::Ack("batch create"),
        )
        .await
    }

    /// Sign and send the batch create of [`Self::create_orders`] without waiting,
    /// returning its `request_id`. It refuses the same batches, with nothing sent.
    pub fn create_orders_send(
        &self,
        orders: &[UserOrder],
        user: &dyn AccountSigner,
    ) -> anyhow::Result<String> {
        self.signed_send(|| create_orders_stream_request(orders, user))
    }

    /// Sign and replace a batch of open orders (`BatchReplaceRequest`), each signed on
    /// its own, waiting for its `submitted` ack; one `ReplaceOrderResponse` per replace
    /// arrives through [`Self::next_event`]. Fails like [`Self::create_order`], and
    /// before anything is sent on an empty batch or one naming an order twice.
    pub async fn batch_replace_orders(
        &self,
        replaces: Vec<ReplaceOrder>,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<WsEnvelope> {
        self.signed_request_until(
            || batch_replace_stream_request(replaces, user),
            Settle::Ack("batch replace"),
        )
        .await
    }

    /// Sign and send the batch replace of [`Self::batch_replace_orders`] without
    /// waiting, returning its `request_id`. It refuses the same batches, with nothing
    /// sent.
    pub fn batch_replace_orders_send(
        &self,
        replaces: Vec<ReplaceOrder>,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<String> {
        self.signed_send(|| batch_replace_stream_request(replaces, user))
    }

    /// Amend a batch of open orders (`BatchAmendRequest`), waiting for its `submitted`
    /// ack; one `AmendOrderResponse` per amend arrives through [`Self::next_event`].
    /// Fails like [`Self::create_order`], and before anything is sent on an empty batch
    /// or one naming an order twice.
    pub async fn batch_amend_orders(
        &self,
        amends: Vec<(AmendOrder, TradeTarget)>,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<WsEnvelope> {
        self.signed_request_until(
            || batch_amend_stream_request(amends, user),
            Settle::Ack("batch amend"),
        )
        .await
    }

    /// Send the batch amend of [`Self::batch_amend_orders`] without waiting, returning
    /// its `request_id`. It refuses the same batches, with nothing sent.
    pub fn batch_amend_orders_send(
        &self,
        amends: Vec<(AmendOrder, TradeTarget)>,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<String> {
        self.signed_send(|| batch_amend_stream_request(amends, user))
    }

    /// Cancel one order (`CancelOrderRequest`), waiting for its `submitted` ack; its
    /// `CancelOrderResponse` arrives through [`Self::next_event`], before or after the
    /// ack. Fails like [`Self::request`], and on an ack refusing it.
    pub async fn cancel_order(
        &self,
        order_id: UserOrderId,
        asset_id: AssetIdentifier,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<WsEnvelope> {
        self.signed_request_until(
            || cancel_order_stream_request(order_id, asset_id, user),
            Settle::Ack("cancel order"),
        )
        .await
    }

    /// Send the cancel of [`Self::cancel_order`] without waiting, returning its
    /// `request_id`.
    pub fn cancel_order_send(
        &self,
        order_id: UserOrderId,
        asset_id: AssetIdentifier,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<String> {
        self.signed_send(|| cancel_order_stream_request(order_id, asset_id, user))
    }

    /// Cancel a batch of orders (`BatchCancelRequest`), waiting for its `submitted`
    /// ack; the dispatched orders' `CancelOrderResponse`s arrive through
    /// [`Self::next_event`], and an id the OMS does not find open gets none. Fails like
    /// [`Self::create_order`], and before anything is sent on an empty batch or one
    /// naming an order twice.
    pub async fn cancel_orders(&self, order_ids: &[UserOrderId]) -> anyhow::Result<WsEnvelope> {
        self.request_until(
            &batch_cancel_stream_request(order_ids)?,
            Settle::Ack("batch cancel"),
        )
        .await
    }

    /// Send the batch cancel of [`Self::cancel_orders`] without waiting, returning its
    /// `request_id`. It refuses the same batches, with nothing sent.
    pub fn cancel_orders_send(&self, order_ids: &[UserOrderId]) -> anyhow::Result<String> {
        self.send(&batch_cancel_stream_request(order_ids)?)
    }

    /// Cancel every open order `options` names, waiting for the `submitted` ack; the
    /// cancelled orders' responses arrive through [`Self::next_event`], before or
    /// after the ack. Fails like [`Self::request`], and on an ack refusing it.
    pub async fn cancel_all_orders(
        &self,
        options: &CancelAllOrdersOptions,
    ) -> anyhow::Result<WsEnvelope> {
        self.request_until(
            &cancel_all_request(options),
            Settle::Ack("cancel all orders"),
        )
        .await
    }

    /// Send the cancel-all of [`Self::cancel_all_orders`] without waiting, returning its
    /// `request_id`.
    pub fn cancel_all_orders_send(
        &self,
        options: &CancelAllOrdersOptions,
    ) -> anyhow::Result<String> {
        self.send(&cancel_all_request(options))
    }

    /// Sign and clear a position (`ClearPositionRequest`, signed as
    /// [`crate::sign_clear_position_request`] does), waiting for its `submitted` ack.
    /// The clearing engine's outcome follows through [`Self::next_event`]: a
    /// `ClearPositionResponse` event when the position was cleared, else an error
    /// envelope carrying the request's `request_id`. Fails like [`Self::create_order`].
    pub async fn clear_position(
        &self,
        inner: ClearPositionRequestInner,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<WsEnvelope> {
        self.signed_request_until(
            || clear_position_stream_request(inner, user),
            Settle::Ack("clear position"),
        )
        .await
    }

    /// Sign and send the clear of [`Self::clear_position`] without waiting, returning its
    /// `request_id`.
    pub fn clear_position_send(
        &self,
        inner: ClearPositionRequestInner,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<String> {
        self.signed_send(|| clear_position_stream_request(inner, user))
    }

    /// Report what the user is looking at (`IntentRequest`), waiting for its
    /// `submitted` ack. Fails like [`Self::create_order`].
    pub async fn report_intent(&self, report: &IntentReport) -> anyhow::Result<WsEnvelope> {
        self.request_until(&intent_stream_request(report), Settle::Ack("intent"))
            .await
    }

    /// Send the intent report of [`Self::report_intent`] without waiting, returning its
    /// `request_id`.
    pub fn report_intent_send(&self, report: &IntentReport) -> anyhow::Result<String> {
        self.send(&intent_stream_request(report))
    }

    /// Arm, re-arm or (with `timeout_ms` 0) disarm the cancel-all countdown of the
    /// sub-account `sub_account`, waiting for its `submitted` ack. Fails like
    /// [`Self::create_order`]; a refusal carries `INVALID_REQUEST`,
    /// `SUB_ACCOUNT_NOT_FOUND` or `WARMING_UP`.
    pub async fn arm_cancel_all_after(
        &self,
        sub_account: u64,
        timeout_ms: u64,
    ) -> anyhow::Result<WsEnvelope> {
        self.request_until(
            &crate::stream::cancel_all_after_request(sub_account, timeout_ms),
            Settle::Ack("cancel-all countdown"),
        )
        .await
    }

    /// Send the countdown of [`Self::arm_cancel_all_after`] without waiting, returning
    /// its `request_id`.
    pub fn arm_cancel_all_after_send(
        &self,
        sub_account: u64,
        timeout_ms: u64,
    ) -> anyhow::Result<String> {
        self.send(&crate::stream::cancel_all_after_request(
            sub_account,
            timeout_ms,
        ))
    }

    async fn request_until<T: Serialize>(
        &self,
        request: &T,
        settle: Settle,
    ) -> anyhow::Result<WsEnvelope> {
        self.request_on(self.connected()?, request, settle).await
    }

    /// [`Self::request_until`] for a request `sign` builds, on the connection that was up
    /// before signing: a socket lost or replaced while the signer ran gets nothing.
    async fn signed_request_until<T: Serialize>(
        &self,
        sign: impl FnOnce() -> anyhow::Result<T>,
        settle: Settle,
    ) -> anyhow::Result<WsEnvelope> {
        let status = self.connected()?;
        let request = sign()?;
        self.request_on(status, &request, settle).await
    }

    async fn request_on<T: Serialize>(
        &self,
        status: Status,
        request: &T,
        settle: Settle,
    ) -> anyhow::Result<WsEnvelope> {
        let (reply, answer) = oneshot::channel();
        let deadline = Instant::now() + self.request_timeout;
        let waiter = Waiter {
            reply,
            settle,
            deadline,
        };
        let request_id = self.send_command(status, request, Some(waiter))?;
        // The connection never writes the request past the same deadline.
        match tokio::time::timeout_at(deadline, answer).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => anyhow::bail!("persistent connection closed"),
            Err(_) => Err(RequestTimedOut {
                request_id,
                timeout: self.request_timeout,
            }
            .into()),
        }
    }

    /// Close the connection. Requests still waiting fail; a [`ConnectionEvent::Closed`]
    /// event ends the event stream.
    pub fn close(&self) {
        let _ = self.commands.send(Command::Close);
    }

    /// The connection's status, when it is up.
    fn connected(&self) -> anyhow::Result<Status> {
        let status = *self.status.borrow();
        if status.state != ConnectionState::Connected {
            return Err(NotConnected.into());
        }
        Ok(status)
    }

    /// Queue `request` for the connection `status` describes, refused when that one is no
    /// longer up.
    fn send_command<T: Serialize>(
        &self,
        status: Status,
        request: &T,
        waiter: Option<Waiter>,
    ) -> anyhow::Result<String> {
        if self.connected()?.generation != status.generation {
            return Err(NotConnected.into());
        }
        let permit = Arc::clone(&self.capacity)
            .try_acquire_owned()
            .map_err(|_| QueueFull {
                capacity: self.write_capacity,
            })?;
        let request_id = format!("rs-{}", self.next_id.fetch_add(1, Ordering::Relaxed));
        let text = crate::stream::stream_request_frame(&request_id, request)?;
        self.commands
            .send(Command::Send {
                generation: status.generation,
                request_id: request_id.clone(),
                text,
                waiter,
                permit,
            })
            .map_err(|_| anyhow::anyhow!("persistent connection closed"))?;
        Ok(request_id)
    }
}

impl Drop for PersistentSocket {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Close);
    }
}

/// A persistent `/stream` connection (see the module docs): order requests and
/// event subscriptions, resubscribed after every reconnect.
pub struct PersistentStream(PersistentSocket);

impl std::ops::Deref for PersistentStream {
    type Target = PersistentSocket;
    fn deref(&self) -> &PersistentSocket {
        &self.0
    }
}

impl std::ops::DerefMut for PersistentStream {
    fn deref_mut(&mut self) -> &mut PersistentSocket {
        &mut self.0
    }
}

impl PersistentStream {
    /// Start delivery of `channels`, returning every channel now subscribed.
    pub async fn subscribe(
        &self,
        channels: &[StreamChannel],
    ) -> anyhow::Result<Vec<StreamChannel>> {
        self.change_subscription(oms_messages::StreamRequest::Subscribe(
            oms_messages::StreamChannels {
                channels: channels.to_vec(),
            },
        ))
        .await
    }

    /// Stop delivery of `channels`, returning every channel still subscribed.
    pub async fn unsubscribe(
        &self,
        channels: &[StreamChannel],
    ) -> anyhow::Result<Vec<StreamChannel>> {
        self.change_subscription(oms_messages::StreamRequest::Unsubscribe(
            oms_messages::StreamChannels {
                channels: channels.to_vec(),
            },
        ))
        .await
    }

    /// The channels the server last confirmed, which a reconnect subscribes again.
    /// They are delivered only while the state is [`ConnectionState::Connected`].
    pub fn subscriptions(&self) -> Vec<StreamChannel> {
        self.0.subscriptions.borrow().clone()
    }

    async fn change_subscription(
        &self,
        request: oms_messages::StreamRequest,
    ) -> anyhow::Result<Vec<StreamChannel>> {
        let ack = self.request(&request).await?;
        let data = ack
            .data
            .ok_or_else(|| anyhow::anyhow!("subscription ack without data"))?;
        Ok(serde_json::from_str::<StreamSubscriptions>(data.get())?.subscriptions)
    }
}

impl TplusWsClient {
    /// Open a persistent `/stream` connection for `user` (see [`crate::persistent`]).
    /// Waits for the first socket, at most [`PersistentWsConfig::connect_timeout`]:
    /// its failure is returned and nothing keeps running. The connection keeps its
    /// own copy of this client's session: `logout` here does not end it; close or
    /// drop the handle.
    pub async fn connect_persistent_stream(
        &self,
        user: &dyn AccountSigner,
        config: PersistentWsConfig,
    ) -> anyhow::Result<PersistentStream> {
        Ok(PersistentStream(
            spawn_persistent(self.clone(), user.to_shared(), config).await?,
        ))
    }
}

type Socket = <TplusWsClient as TplusClient>::Stream;

async fn spawn_persistent(
    client: TplusWsClient,
    user: Arc<dyn AccountSigner>,
    config: PersistentWsConfig,
) -> anyhow::Result<PersistentSocket> {
    config.validate()?;
    let first = connect(&client, &user, config.connect_timeout).await?;
    let (commands_tx, commands) = mpsc::unbounded_channel();
    let (events_tx, events) = mpsc::unbounded_channel();
    let (status_tx, status) = watch::channel(Status {
        state: ConnectionState::Connected,
        generation: 0,
    });
    let (subscriptions_tx, subscriptions) = watch::channel(Vec::new());
    let _ = events_tx.send(PersistentEvent::Connection(ConnectionEvent::Connected));
    let task = Task {
        client,
        user,
        config,
        commands,
        events: events_tx,
        status: status_tx,
        subscriptions: subscriptions_tx,
        pending: HashMap::new(),
        outbox: Outbox::new(config.request_timeout),
        attempt: 0,
        connected_at: Instant::now(),
    };
    tokio::spawn(task.run(first));
    Ok(PersistentSocket {
        commands: commands_tx,
        events,
        status,
        subscriptions,
        next_id: AtomicU64::new(0),
        request_timeout: config.request_timeout,
        capacity: Arc::new(Semaphore::new(config.write_capacity)),
        write_capacity: config.write_capacity,
    })
}

/// Open one socket within `timeout`, re-authenticating once when the handshake is
/// refused with `401`.
async fn connect(
    client: &TplusWsClient,
    user: &dyn AccountSigner,
    timeout: Duration,
) -> anyhow::Result<Socket> {
    let attempt = async {
        match client
            .connect_authed_ws_with_protocol("stream", user, Some(WS_PROTOCOL_V1))
            .await
        {
            Err(error) if is_unauthorized(&error) => {
                client.reauthenticate(user).await?;
                client
                    .connect_authed_ws_with_protocol("stream", user, Some(WS_PROTOCOL_V1))
                    .await
            }
            result => result,
        }
    };
    tokio::time::timeout(timeout, attempt)
        .await
        .map_err(|_| anyhow::anyhow!("no WebSocket connection within {timeout:?}"))?
}

fn is_unauthorized(error: &anyhow::Error) -> bool {
    matches!(
        error.downcast_ref::<tungstenite::Error>(),
        Some(tungstenite::Error::Http(response)) if response.status() == 401
    )
}

/// Fail a request that was accepted but never written.
fn refuse(waiter: Option<Waiter>) {
    if let Some(waiter) = waiter {
        let _ = waiter.reply.send(Err(NotConnected.into()));
    }
}

/// What settles a waiter with `settle` among the frames carrying its `request_id`;
/// `None` while it keeps waiting.
fn settlement(
    settle: Settle,
    envelope: &WsEnvelope,
    request_id: &str,
) -> Option<anyhow::Result<WsEnvelope>> {
    match settle {
        Settle::FirstReply => Some(match &envelope.error {
            Some(error) => Err(WsRequestError {
                request_id: request_id.to_string(),
                error: error.clone(),
            }
            .into()),
            None => Ok(envelope.clone()),
        }),
        Settle::Ack(operation) => {
            if let Some(error) = own_refusal(envelope, request_id, operation) {
                return Some(Err(error));
            }
            (envelope.r#type == "ack")
                .then(|| submitted_ack(envelope, request_id, operation).map(|()| envelope.clone()))
        }
    }
}

/// The channels a subscription ack confirms, sorted and without repeats.
fn confirmed_channels(data: Option<&RawValue>) -> Option<Vec<StreamChannel>> {
    let confirmed = serde_json::from_str::<StreamSubscriptions>(data?.get()).ok()?;
    Some(
        confirmed
            .subscriptions
            .into_iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect(),
    )
}

type Sink = futures::stream::SplitSink<Socket, Message>;

/// A frame waiting to be written.
struct Queued {
    message: Message,
    /// The `request_id` of the caller's request it carries, and the caller waiting for
    /// its reply, if any; `None` for the task's own frames (pings, the resubscribe).
    request: Option<(String, Option<Waiter>)>,
    /// The request's place in [`PersistentWsConfig::write_capacity`], given back when
    /// the frame leaves the queue.
    _permit: Option<OwnedSemaphorePermit>,
}

impl Queued {
    /// A request whose caller stopped waiting (timed out or dropped it): it is never
    /// written, since the caller was or will be told it may not have been sent.
    fn expired(&self) -> bool {
        matches!(&self.request, Some((_, Some(waiter))) if !waiter.is_live())
    }
}

/// Frames waiting to be written. Written from the serve loop's `select!`, so a slow
/// write never stops the loop from reading.
struct Outbox {
    queue: VecDeque<Queued>,
    /// Frames were handed to the sink since its last completed flush.
    unflushed: bool,
    request_timeout: Duration,
}

impl Outbox {
    fn new(request_timeout: Duration) -> Self {
        Self {
            queue: VecDeque::new(),
            unflushed: false,
            request_timeout,
        }
    }

    fn push(&mut self, queued: Queued) {
        self.queue.push_back(queued);
    }

    fn has_work(&self) -> bool {
        self.unflushed || !self.queue.is_empty()
    }

    /// Drop every expired request, wherever it is queued, giving back its place.
    fn drop_expired(&mut self) {
        let (expired, kept) = std::mem::take(&mut self.queue)
            .into_iter()
            .partition::<Vec<_>, _>(Queued::expired);
        self.queue = kept.into();
        for queued in expired {
            self.answer_expired(queued);
        }
    }

    /// Tell a caller whose timer has not fired yet that its request was not sent.
    fn answer_expired(&self, queued: Queued) {
        if let Some((request_id, Some(waiter))) = queued.request {
            let _ = waiter.reply.send(Err(RequestExpired {
                request_id,
                timeout: self.request_timeout,
            }
            .into()));
        }
    }

    /// Hand every queued frame to `sink` and flush it, moving the waiter of each
    /// request handed over to `pending`. Safe to drop and call again: a frame leaves
    /// the queue only when the sink takes it, and an expired request never reaches it.
    async fn write(
        &mut self,
        sink: &mut Sink,
        pending: &mut HashMap<String, Waiter>,
    ) -> Result<(), tungstenite::Error> {
        std::future::poll_fn(|cx| {
            while let Some(front) = self.queue.front() {
                if front.expired() {
                    if let Some(queued) = self.queue.pop_front() {
                        self.answer_expired(queued);
                    }
                    continue;
                }
                ready!(sink.poll_ready_unpin(cx))?;
                // Checked again once the sink is ready: a request that waited for it
                // past its deadline is dropped all the same.
                if self.queue.front().is_some_and(Queued::expired) {
                    continue;
                }
                let Some(Queued {
                    message,
                    request,
                    _permit,
                }) = self.queue.pop_front()
                else {
                    break;
                };
                self.unflushed = true;
                // Waiting before the write, so a failed write fails it as possibly
                // applied.
                if let Some((request_id, Some(waiter))) = request {
                    pending.insert(request_id, waiter);
                }
                sink.start_send_unpin(message)?;
            }
            ready!(sink.poll_flush_unpin(cx))?;
            self.unflushed = false;
            Poll::Ready(Ok(()))
        })
        .await
    }
}

/// Send the closing frame, giving up after [`CLOSE_GRACE`].
async fn send_close(sink: &mut Sink) {
    let _ = tokio::time::timeout(CLOSE_GRACE, sink.send(Message::Close(None))).await;
}

struct Task {
    client: TplusWsClient,
    user: Arc<dyn AccountSigner>,
    config: PersistentWsConfig,
    commands: mpsc::UnboundedReceiver<Command>,
    events: mpsc::UnboundedSender<PersistentEvent>,
    status: watch::Sender<Status>,
    subscriptions: watch::Sender<Vec<StreamChannel>>,
    /// Callers waiting for the reply to a request already handed to the socket.
    pending: HashMap<String, Waiter>,
    /// Frames of the current socket not yet handed to it.
    outbox: Outbox,
    /// Failed reconnect attempts since a socket last stayed connected for
    /// [`ReconnectPolicy::stable_after`].
    attempt: u32,
    /// When the connection last became [`ConnectionState::Connected`].
    connected_at: Instant,
}

/// The resubscribe of a reconnected `/stream` socket, until its ack.
struct Resubscribe {
    channels: Vec<StreamChannel>,
    deadline: Instant,
    /// Frames received before the ack, released after
    /// [`ConnectionEvent::Reconnected`]; dropped with the socket if it never comes.
    held: Vec<WsEnvelope>,
}

/// Why a socket stopped being served.
enum Ended {
    Lost(String),
    Closed,
}

impl Task {
    async fn run(mut self, first: Socket) {
        let mut socket = first;
        let mut reconnected = false;
        loop {
            let ended = self.serve(socket, reconnected).await;
            self.refuse_unwritten();
            let reason = match ended {
                Ended::Closed => {
                    self.close("closed by the caller".to_string());
                    return;
                }
                Ended::Lost(reason) => reason,
            };
            // A socket whose resubscribe failed never became Connected: it is a failed
            // attempt, with nothing accepted on it to fail.
            if self.status.borrow().state == ConnectionState::Connected {
                if !self.disconnected(&reason) {
                    return;
                }
            } else {
                tracing::debug!(attempt = self.attempt, %reason, "reconnect failed");
            }
            socket = match self.reconnect(reason).await {
                Some(socket) => socket,
                None => return,
            };
            reconnected = true;
        }
    }

    /// Mark the connected socket lost and fail every request accepted on it. False
    /// when the caller closed the connection meanwhile.
    fn disconnected(&mut self, reason: &str) -> bool {
        if self.connected_at.elapsed() >= self.config.reconnect.stable_after {
            self.attempt = 0;
        }
        // Down, and a new generation, before the waiting requests learn it: none is
        // retried onto this connection, and none accepted on it reaches the next one.
        self.status.send_modify(|status| {
            status.state = ConnectionState::Reconnecting;
            status.generation = status.generation.wrapping_add(1);
        });
        let failed_requests = self.fail_pending(reason);
        let mut closed = false;
        while let Ok(command) = self.commands.try_recv() {
            match command {
                Command::Close => closed = true,
                Command::Send { waiter, .. } => refuse(waiter),
            }
        }
        tracing::warn!(%reason, failed_requests, "persistent WebSocket lost; reconnecting");
        self.emit(ConnectionEvent::Disconnected {
            reason: reason.to_string(),
            failed_requests,
        });
        if closed {
            self.close("closed by the caller".to_string());
        }
        !closed
    }

    /// Open a new socket after `reason` ended the last one, answering commands with
    /// [`NotConnected`] meanwhile. `None` when closed or given up.
    async fn reconnect(&mut self, mut reason: String) -> Option<Socket> {
        loop {
            if self
                .config
                .reconnect
                .max_attempts
                .is_some_and(|max| self.attempt >= max)
            {
                self.close(format!("gave up after {} attempts: {reason}", self.attempt));
                return None;
            }
            self.attempt = self.attempt.saturating_add(1);
            let delay = self.config.reconnect.delay(self.attempt);
            if !self.wait_disconnected(delay).await {
                self.close("closed by the caller".to_string());
                return None;
            }
            let connected = {
                let connecting = connect(&self.client, &self.user, self.config.connect_timeout);
                tokio::pin!(connecting);
                // A close does not wait for the handshake.
                loop {
                    tokio::select! {
                        biased;
                        command = self.commands.recv() => match command {
                            None | Some(Command::Close) => break None,
                            Some(Command::Send { waiter, .. }) => refuse(waiter),
                        },
                        result = &mut connecting => break Some(result),
                    }
                }
            };
            match connected {
                None => {
                    self.close("closed by the caller".to_string());
                    return None;
                }
                Some(Ok(socket)) => return Some(socket),
                Some(Err(error)) => {
                    reason = format!("{error:#}");
                    tracing::debug!(attempt = self.attempt, "reconnect failed: {reason}");
                }
            }
        }
    }

    /// Wait `delay`, refusing requests. False when the caller closed the connection.
    async fn wait_disconnected(&mut self, delay: Duration) -> bool {
        let deadline = tokio::time::sleep(delay);
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                _ = &mut deadline => return true,
                command = self.commands.recv() => match command {
                    None | Some(Command::Close) => return false,
                    Some(Command::Send { waiter, .. }) => refuse(waiter),
                }
            }
        }
    }

    /// The connection is usable again: requests are accepted. The attempts count
    /// starts over only if it lasts (see [`Self::disconnected`]).
    fn connected(&mut self, reconnected: bool, resubscribed: Vec<StreamChannel>) {
        self.connected_at = Instant::now();
        self.status
            .send_modify(|status| status.state = ConnectionState::Connected);
        if reconnected {
            self.emit(ConnectionEvent::Reconnected { resubscribed });
        }
    }

    /// Whether the caller closed the connection, refusing the requests queued before
    /// that. Only while not Connected: every request queued then is stale.
    fn close_requested(&mut self) -> bool {
        loop {
            match self.commands.try_recv() {
                Ok(Command::Close) | Err(mpsc::error::TryRecvError::Disconnected) => {
                    return true;
                }
                Ok(Command::Send { waiter, .. }) => refuse(waiter),
                Err(mpsc::error::TryRecvError::Empty) => return false,
            }
        }
    }

    async fn serve(&mut self, socket: Socket, reconnected: bool) -> Ended {
        let (mut sink, mut source) = socket.split();
        // A close that raced the handshake ends the new socket before it is announced
        // or subscribed.
        if reconnected && self.close_requested() {
            send_close(&mut sink).await;
            return Ended::Closed;
        }
        let keepalive = self.config.keepalive;
        // On a reconnected `/stream`, the resubscribe waiting for its ack: Connected
        // only once it arrives.
        let mut resubscribe = None;
        let channels = self.subscriptions.borrow().clone();
        if reconnected && !channels.is_empty() {
            let frame = match crate::stream::stream_subscribe_frame(RESUBSCRIBE_ID, &channels) {
                Ok(frame) => frame,
                Err(error) => return Ended::Lost(error.to_string()),
            };
            self.outbox.push(Queued {
                message: Message::Text(frame.into()),
                request: None,
                _permit: None,
            });
            resubscribe = Some(Resubscribe {
                channels,
                deadline: Instant::now() + self.config.request_timeout,
                held: Vec::new(),
            });
        } else {
            self.connected(reconnected, Vec::new());
        }

        let mut ping = tokio::time::interval_at(
            Instant::now() + keepalive.ping_interval,
            keepalive.ping_interval,
        );
        let mut last_received = Instant::now();
        loop {
            let silence_deadline = last_received + keepalive.ping_interval + keepalive.pong_timeout;
            let resubscribe_deadline = resubscribe.as_ref().map(|pending| pending.deadline);
            tokio::select! {
                written = self.outbox.write(&mut sink, &mut self.pending), if self.outbox.has_work() => {
                    if let Err(error) = written {
                        return Ended::Lost(error.to_string());
                    }
                }
                command = self.commands.recv() => match command {
                    None | Some(Command::Close) => {
                        send_close(&mut sink).await;
                        return Ended::Closed;
                    }
                    Some(Command::Send { generation, request_id, text, waiter, permit }) => {
                        if generation != self.status.borrow().generation {
                            // Accepted on a connection since lost.
                            refuse(waiter);
                            continue;
                        }
                        self.outbox.push(Queued {
                            message: Message::Text(text.into()),
                            request: Some((request_id, waiter)),
                            _permit: Some(permit),
                        });
                    }
                },
                message = source.next() => {
                    last_received = Instant::now();
                    match message {
                        None => return Ended::Lost("closed by the server".to_string()),
                        Some(Err(error)) => return Ended::Lost(error.to_string()),
                        Some(Ok(Message::Close(frame))) => {
                            return Ended::Lost(match frame {
                                Some(frame) => format!("closed by the server: {} {}", u16::from(frame.code), frame.reason),
                                None => "closed by the server".to_string(),
                            });
                        }
                        Some(Ok(Message::Text(text))) => {
                            if let Err(reason) = self.route(text.as_str(), &mut resubscribe) {
                                send_close(&mut sink).await;
                                return Ended::Lost(reason);
                            }
                        }
                        Some(Ok(_)) => {}
                    }
                }
                _ = ping.tick() => {
                    // Callers that stopped waiting give back their place in the queue
                    // and their entry, even while nothing is written or answered.
                    self.outbox.drop_expired();
                    self.pending.retain(|_, waiter| waiter.is_live());
                    // Writes already waiting would only queue pings behind them.
                    if !self.outbox.has_work() {
                        self.outbox.push(Queued {
                            message: Message::Ping(Vec::new().into()),
                            request: None,
                            _permit: None,
                        });
                    }
                }
                _ = tokio::time::sleep_until(silence_deadline) => {
                    return Ended::Lost(format!(
                        "nothing received for {:?}; the connection is presumed dead",
                        keepalive.ping_interval + keepalive.pong_timeout
                    ));
                }
                _ = tokio::time::sleep_until(resubscribe_deadline.unwrap_or(silence_deadline)),
                    if resubscribe_deadline.is_some() =>
                {
                    let error = format!(
                        "no reply to the resubscribe within {:?}",
                        self.config.request_timeout
                    );
                    self.emit(ConnectionEvent::ResubscribeFailed { error: error.clone() });
                    send_close(&mut sink).await;
                    return Ended::Lost(error);
                }
            }
        }
    }

    /// Deliver one text frame. `Err` with the reason when it refuses the resubscribe,
    /// which ends the socket.
    fn route(&mut self, text: &str, resubscribe: &mut Option<Resubscribe>) -> Result<(), String> {
        let Ok(envelope) = serde_json::from_str::<WsEnvelope>(text) else {
            // The bare `{"type":"pong"}` answer to an application ping, or a v0 frame.
            tracing::debug!(frame = text, "ignoring a frame that is not an envelope");
            return Ok(());
        };
        if let Some(pending) = resubscribe.as_mut()
            && envelope.request_id.as_deref() != Some(RESUBSCRIBE_ID)
        {
            // The OMS may send a channel's events before acking the subscription. Held
            // so that nothing of a socket that may never be confirmed is delivered,
            // and nothing before the Reconnected a consumer resyncs on.
            if pending.held.len() >= RESUBSCRIBE_HOLD_LIMIT {
                let error =
                    format!("more than {RESUBSCRIBE_HOLD_LIMIT} frames before the resubscribe ack");
                self.emit(ConnectionEvent::ResubscribeFailed {
                    error: error.clone(),
                });
                return Err(error);
            }
            pending.held.push(envelope);
            return Ok(());
        }
        if envelope.request_id.as_deref() == Some(RESUBSCRIBE_ID)
            && let Some(Resubscribe {
                channels: requested,
                held,
                ..
            }) = resubscribe.take()
        {
            if let Some(error) = &envelope.error {
                let error = format!("{} {}", error.code, error.message);
                self.emit(ConnectionEvent::ResubscribeFailed {
                    error: error.clone(),
                });
                return Err(format!("the server refused to subscribe again: {error}"));
            }
            // The OMS always confirms the full list; without one, the channels asked
            // for stay the ones to subscribe again.
            let resubscribed = confirmed_channels(envelope.data.as_deref()).unwrap_or(requested);
            let _ = self.subscriptions.send(resubscribed.clone());
            self.connected(true, resubscribed);
            for frame in held {
                let _ = self.events.send(PersistentEvent::Frame(frame));
            }
            return Ok(());
        }
        if envelope.r#type == "ack"
            && envelope.error.is_none()
            && let Some(confirmed) = confirmed_channels(envelope.data.as_deref())
        {
            let _ = self.subscriptions.send(confirmed);
        }
        if let Some(request_id) = envelope.request_id.as_deref()
            && let Some(waiter) = self.pending.get(request_id)
            && let Some(result) = settlement(waiter.settle, &envelope, request_id)
            && let Some(waiter) = self.pending.remove(request_id)
        {
            let _ = waiter.reply.send(result);
        }
        let _ = self.events.send(PersistentEvent::Frame(envelope));
        Ok(())
    }

    /// Drop the frames the ended socket never took, failing their requests as unsent.
    fn refuse_unwritten(&mut self) {
        for queued in self.outbox.queue.drain(..) {
            if let Some((_, waiter)) = queued.request {
                refuse(waiter);
            }
        }
        self.outbox.unflushed = false;
    }

    /// Fail the requests written and still waiting for a reply, returning how many.
    /// A caller that timed out or dropped its request is neither told nor counted.
    fn fail_pending(&mut self, reason: &str) -> usize {
        let mut failed = 0usize;
        for (request_id, waiter) in self.pending.drain() {
            if !waiter.is_live() {
                continue;
            }
            failed = failed.saturating_add(1);
            let _ = waiter.reply.send(Err(ConnectionLost {
                request_id,
                reason: reason.to_string(),
            }
            .into()));
        }
        failed
    }

    fn close(&mut self, reason: String) {
        self.status
            .send_modify(|status| status.state = ConnectionState::Closed);
        self.fail_pending(&reason);
        while let Ok(command) = self.commands.try_recv() {
            if let Command::Send { waiter, .. } = command {
                refuse(waiter);
            }
        }
        self.emit(ConnectionEvent::Closed { reason });
    }

    fn emit(&self, event: ConnectionEvent) {
        let _ = self.events.send(PersistentEvent::Connection(event));
    }
}

/// A number in `[0, 1)`, varied enough to spread reconnects; not for anything secret.
fn random_unit() -> f64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.subsec_nanos())
        .unwrap_or(0);
    let mixed = u64::from(nanos).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 11;
    mixed as f64 / (1u64 << 53) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_up_to_the_cap_within_its_jitter() {
        let policy = ReconnectPolicy {
            initial_delay: Duration::from_millis(100),
            max_delay: Duration::from_secs(1),
            jitter: 0.2,
            max_attempts: None,
            stable_after: Duration::ZERO,
        };
        for (attempt, base) in [
            (1, 100),
            (2, 200),
            (3, 400),
            (4, 800),
            (5, 1000),
            (40, 1000),
        ] {
            let delay = policy.delay(attempt).as_millis();
            let base = base as u128;
            assert!(
                delay >= base * 8 / 10 && delay <= (base * 12 / 10).min(1000),
                "{attempt}: {delay}"
            );
        }
        let exact = ReconnectPolicy {
            jitter: 0.0,
            ..policy
        };
        assert_eq!(exact.delay(2), Duration::from_millis(200));
    }
}
