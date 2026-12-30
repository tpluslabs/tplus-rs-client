# tplus-rs-client

Rust clients for interacting with T+. The Rust counterpart to `tpluspy`.

## Crates

| Crate | What it does |
| --- | --- |
| `tplus-client` | HTTP/WebSocket client for the OMS and market-data services: auth, orders, trades, markets, settlement/withdrawal requests, and OMS request signing (Ed25519, or an EVM wallet registered as an additional signer). `TplusApiClient` reaches both through one api-gateway origin, presenting each service's token on every request. |
| `tplus-evm` | On-chain `DepositVault` binding (generated from the contract ABI) and the secp256k1 approval signing for settlements and withdrawals. |
| `tplus-client-managers` | Ergonomic deposit / withdrawal / settlement managers over an alloy provider and the vault. |

Public MDS reads return the shared `PublicTimebar`, `PublicTicker` and `KlinesPage`
models defined by `tplus-client` and shared with MDS. `PublicTrade` decodes public trade WebSocket
payloads; the WebSocket transport still returns raw frames. Callers that explicitly
named message-layer response types should use these SDK types. Existing field names
remain available, with `*_ms` beside `*_ns`; missing millisecond fields from older
servers are derived by integer division by 1,000,000. Open-interest timestamps use
the measurement's own time. Overlay and persisted message types are unchanged.

Use `get_open_interest_history(asset, OpenInterestHistoryQuery::default())` for the
last reported long and short quantities per UTC minute. Items are newest first.
For older observations, pass the returned `next_end_timestamp_ns` as
`end_timestamp_ns` and keep `start_timestamp_ns` unchanged. Stop when
`has_next_page` is false. Minutes without a report are absent.

Use `get_price_history(asset, PriceHistoryQuery::default())` for mark and
index prices observed together. Set `interval` to a candle interval of one minute
or wider. Preserve the interval and start across pages and pass
`next_end_timestamp_ns` as the next exclusive end. The displayed index can
be stale, so check the accompanying `price_state`.

Call `get_user_payment_totals(PaymentTotalsQuery::default(), &user)` on the
MDS client to read cumulative USD payments. Set both timestamp bounds to
whole UTC hours for hourly totals. The upper bound is exclusive. Keep all
filters unchanged with `next_cursor`. A missing `gross` means the group
includes at least one receipt without a breakdown.

## API gateway

Use one gateway URL for both services, with ordinary HTTPS/WSS certificate
verification. The `oms` and `mds` handles retain separate session tokens; MDS
authentication uses `/market-data/nonce/{user}` and `/market-data/auth`. Requests
keep the existing `Authorization` and `User-Id` headers, together with the paired
`oms-Authorization` and `mds-Authorization` headers. The SDK does not discover
shards or require backend addresses.

Private trade history over REST uses `mds.get_user_trades`. Live private trades
arrive on the OMS `/stream` channels `user-trades` and `user-finalized-trades`;
open it through `with_oms_auth_retry` to refresh a rejected handshake.

```rust,ignore
use tplus_client::{TplusApiClient, TplusClient, UserTradesQuery};

let mut api = TplusApiClient::new(gateway_url.parse()?)?;
api.authenticate(&user).await?;
let orders = api.oms.get_open_orders(&user_id, &user).await?;
let trades = api.mds.get_user_trades(
    &user_id, None, UserTradesQuery::default(), None, &user,
).await?;
let stream = api.with_oms_auth_retry(&user, async |oms, user| {
    oms.connect_stream(user).await
}).await?;
```

For one service at its own URL (the OMS, or a standalone MDS, which authenticates
at its root), use `TplusWsClient::verified_tls`: the same certificate
verification, and only the `Authorization` and `User-Id` headers. A remote
base URL must be `https` (a loopback host may be plain `http`), so the token is never
sent in the clear.

```rust,ignore
use tplus_client::{TplusClient, TplusWsClient};

let mut oms = TplusWsClient::verified_tls(oms_url.parse()?)?;
oms.authenticate(&user).await?;
```

`with_oms_auth_retry` and `with_mds_auth_retry` are opt-in wrappers around one
REST request or WebSocket upgrade. A typed session rejection refreshes only that
service and retries the operation once; a second rejection is returned. They
recognize REST `401` with the `UNAUTHORIZED`, `TOKEN_EXPIRED`, `TOKEN_EVICTED` or
`TOKEN_REVOKED` envelope code and WebSocket upgrade `401`. A REST `GATEWAY_ROUTE_CHANGED`
correction also permits one refresh and resubmission when
`details.request_executed` is explicitly `false`.
Raw signature/multisig `401`, permission `403`, routing `421`/`503`, and
transport failures are returned without replay, as is any error of the signer the
callback receives (a `&dyn AccountSigner`), however the callback signs with it.
REST calls report a non-2xx response as a typed `RestError`; the few methods that still return string-only
errors (e.g. the authentication handshake itself) do not trigger these wrappers.

## Waiting for `/stream` acks

The ack-waiting requests (`create_order_wait_ack`,
`create_orders_wait_ack`, `replace_order_wait_ack`, `batch_replace_orders_wait_ack`,
`amend_order_wait_ack`, `batch_amend_orders_wait_ack`, `cancel_order_wait_ack`,
`cancel_orders_wait_ack`, `cancel_all_orders_wait_ack`,
`arm_cancel_all_after_wait_ack`, `clear_position_wait_ack` and
`report_intent_wait_ack`) take a `StreamSocket`, opened on `/stream` by
`connect_stream`. It speaks `tplus.ws.v1`: each request is sent as
`{"request_id", "data"}`, and only replies carrying its own `request_id` settle the
wait, so another request's ack, error or order response is never taken for it:

- a create, replace, amend or single-order cancel settles on its ack and its
  `CreateOrderResponse` / `ReplaceOrderResponse` / `AmendOrderResponse` /
  `CancelOrderResponse` (`Rejected` is an error); a batch create, replace or amend
  on its ack and one response per order, returned in submission order (a rejected
  order is a successful entry carrying its reason); a batch cancel or cancel-all on
  its ack alone (its `CancelOrderResponse`s follow with the returned `request_id`);
- a clear position settles on its ack and its `ClearPositionResponse` (a failed
  clear is the error envelope that follows the ack: `CE_REJECTED`,
  `TIMEOUT_UNKNOWN_STATE`, `CE_COMMUNICATION_ERROR`); an intent report and a
  cancel-all countdown on their ack;
- the error envelope sent in place of the ack (a refusal, `RATE_LIMITED`,
  `SERVER_BUSY`) fails it with a `WsRequestError` carrying the `ApiErrorBody`;
- every other frame read meanwhile is kept, in order, for `next_message` (decoded)
  or `next_frame` (raw);
  `take_kept_frames` drops them instead.

`subscribe` / `unsubscribe` add or drop event channels (`StreamChannel`) and
return the subscriptions their own ack confirms (an error envelope fails them with
a `WsRequestError`). Subscription events carry no `request_id`, so a wait keeps them
for `next_message` like the welcome:

```rust,ignore
let mut stream = oms.connect_stream(&user).await?;
stream.subscribe(&[StreamChannel::Orders], Duration::from_secs(5)).await?;
oms.create_order_wait_ack(&order, &user, &mut stream, Duration::from_secs(5)).await?;
while let Some(message) = stream.next_message().await {
    let message = message?; // a StreamMessage: welcome, acks, errors and `orders` events
}
```

## Sending without waiting

Every ack-waiting request has a `*_send` counterpart (`create_order_send`,
`create_orders_send`, `replace_order_send`, `batch_replace_orders_send`,
`amend_order_send`, `batch_amend_orders_send`, `cancel_order_send`,
`cancel_orders_send`, `cancel_all_orders_send`, `arm_cancel_all_after_send`,
`clear_position_send`, `report_intent_send`) that signs and sends the same request
and returns its `request_id` at once, so many requests are in flight on one socket.
`next_message` reads every frame decoded as a `StreamMessage`, and the caller matches
each reply to its request by `request_id`:

| `StreamMessage` | Frame |
| --- | --- |
| `Welcome` | the first frame |
| `Submitted { request_id }` | a request's ack |
| `OrderResponse { request_id, response }` | one order's `ObResponse` (`CreateOrderResponse`, `CancelOrderResponse`, `ReplaceOrderResponse`, `AmendOrderResponse`) |
| `ClearPosition { request_id, event }` | a clear position that succeeded |
| `Subscriptions { request_id, subscriptions }` | a subscribe or unsubscribe ack |
| `Error { request_id, channel, error }` | a request's refusal (`request_id` set: `RATE_LIMITED`, `SERVER_BUSY`, a failed clear, ...) or a connection error (`RESYNC_REQUIRED`) |
| `Event(StreamEvent)` | an event of a subscribed channel, decoded into its payload |
| `Unknown(WsEnvelope)` | a frame this client cannot decode, such as one of a newer channel |

```rust,ignore
let mut stream = oms.connect_stream(&user).await?;
let mut in_flight = HashMap::new();
for order in &orders {
    let request_id = oms.create_order_send(order, &user, &mut stream).await?;
    in_flight.insert(request_id, order.order_id.clone());
}
while let Some(message) = stream.next_message().await {
    match message? {
        StreamMessage::OrderResponse { request_id, response } => { /* settle in_flight[&request_id] */ }
        StreamMessage::Error { request_id: Some(request_id), error, .. } => { /* refused */ }
        StreamMessage::Event(StreamEvent::Order(event)) => { /* orders channel */ }
        _ => {}
    }
}
```

`StreamMessage::from` decodes a frame read elsewhere, such as a
`PersistentEvent::Frame` of `connect_persistent_stream`, whose `send` sends any
request without waiting.

A caller driving its own socket builds the same requests with
`build_create_order_request`, `build_cancel_order_request`,
`build_amend_order_request` and `build_replace_order_request`, and wraps them with
`stream_request_frame`.

## Timeouts, busy retries and token renewal

Every `TplusWsClient` (and both handles of a `TplusApiClient`) applies, by default:

- a 10 s timeout to each REST request (`with_request_timeout`, `None` to disable).
  It is one total deadline per attempt, covering connecting, sending and reading
  the whole response body; there is no separate connect timeout. Routes the OMS
  holds open while it waits on another service (withdrawal status, queued
  transfers, `sync_book/create`, `market/create`) get a longer deadline. A request
  that misses its deadline fails with a typed `RequestTimeoutError` (see below);
- up to 4 attempts of a REST request refused with `503 SERVER_BUSY` that names a
  wait of at most 5 s, waiting that long between attempts
  (`with_server_busy_retry`, `None` to disable). The wait is the `Retry-After`
  header in whole seconds or, when there is none, the error body's
  `details.retry_after_ms` (the per-market orderbook gate sends only the latter).
  A `Retry-After` that is not a whole number of seconds (an HTTP-date, say) is not
  parsed and the body's wait is used. The OMS returns `SERVER_BUSY` from its
  admission gates, before the request has any effect, so writes are retried too.
  Any other `503` is returned at once, and a timed-out request is never retried;
- renewal of the session token before an authenticated call or WebSocket upgrade
  when the token expires within 60 s, by the same nonce/sign/`/auth` handshake
  (`with_token_refresh_margin`, `None` to disable). Only a token the client got
  from `authenticate` is renewed, and only for a call made for the user it was
  issued to; a call for another user, or a token set with `set_auth_token`,
  presents the stored token unchanged. The renewal sends the nonce and `/auth`
  requests once each, with no `SERVER_BUSY` retry, under a joint 5 s deadline
  (`RENEWAL_TIMEOUT`). While it runs, other calls present the current token if
  it has not expired yet, and wait for the renewal only if it has. A failed
  renewal never fails the call: the current token is presented, expired or not,
  and the server's answer decides (`with_oms_auth_retry` handles a `401`). After
  a failure the client waits 5 s before trying to renew again, and logs the
  failure once until a renewal succeeds.

```rust,ignore
let oms = TplusWsClient::local(url)
    .with_request_timeout(Some(Duration::from_secs(30)))
    .with_server_busy_retry(None);
```

Benchmarks and load tools that measure the server as it answers can turn all
three off at once with `without_transport_defaults()` (on `TplusWsClient` and
`TplusApiClient`).

A REST call whose deadline passes returns an error that downcasts to
`RequestTimeoutError`, with the request's `method`, `path` and `timeout`, reads
and writes alike. For a write (any method but `GET`, `HEAD` and `OPTIONS`) its
`outcome_unknown` is set: the server may have received and applied the request,
so its state is unknown. Reconcile before resubmitting, e.g. look the order up by
its id (`/orders/lookup`, `get_order`) before creating it again, as the OMS's own
`504 TIMEOUT_UNKNOWN_STATE` asks:

```rust,ignore
match oms.create_order_rest(&order, &user).await {
    Err(error) if error
        .downcast_ref::<RequestTimeoutError>()
        .is_some_and(|timeout| timeout.outcome_unknown) =>
    {
        // The order may exist: look it up before sending it again.
        let found = oms.get_order(&order_id, &user).await;
    }
    other => { /* ... */ }
}
```

Keep the callback to one request or stream opening. Never place frame sends on an
already-open `/stream` socket inside it: accepted trading frames must not be
replayed. `local` tolerates self-signed certificates and is for local development;
`plain_http` is for an explicitly configured HTTP development gateway. Neither
constructor implements client attestation or inner encryption. Privileged
administrative clients still use their direct service endpoints.

## Persistent stream connections

`subscribe_stream` returns a raw socket that the caller keeps alive.
`connect_persistent_stream` returns a handle whose background task owns the socket
instead:

- it uses the `tplus.ws.v1` envelopes, so `request` sends `{"request_id", "data"}`
  and resolves on the first reply with that id. Every request of `StreamSocket` has
  a typed method (`create_order`, `create_orders`, `amend_order`, `replace_order`,
  `batch_replace_orders`, `batch_amend_orders`, `cancel_order`, `cancel_orders`,
  `cancel_all_orders`, `clear_position`, `report_intent`, `arm_cancel_all_after`) that
  resolves on its `submitted` ack, or fails on the error sent in its place, and a
  `*_send` counterpart that returns the `request_id` without waiting. Every frame,
  replies and the order responses that may precede an ack included, also arrives
  through `next_event` (`StreamMessage::from` decodes it);
- at most `write_capacity` (1024) requests wait to be written; past that, `send`
  and `request` fail at once with `QueueFull { capacity }`, so a server that stops
  reading cannot make the client buffer without bound;
- it pings every 15 s and presumes the socket dead after 25 s with nothing
  received (`KeepalivePolicy`); the OMS pings every 20 s and answers pings. It
  keeps reading while a write waits on the server;
- on a lost socket, every request still waiting fails with `ConnectionLost` (it
  may have been applied; nothing is ever resent), every request accepted but not
  yet written fails with `NotConnected` (it was not sent, and a request accepted
  on one socket is never written to the next), requests made while down fail with
  `NotConnected`, and it reconnects with exponential backoff and jitter
  (`ReconnectPolicy`: 250 ms doubling to 30 s, ±20 %, forever by default). The
  backoff, and the count of failed attempts that `max_attempts` limits, start over
  only once a socket stayed connected for `stable_after` (10 s): a socket lost
  sooner counts as one more failed attempt;
- each connection attempt, the first included, must complete within
  `PersistentWsConfig::connect_timeout` (10 s, as in tpluspy; tplus-ts uses 5 s);
  a reconnect attempt that runs out counts as failed;
- a request with no reply within `request_timeout` (15 s) fails with
  `RequestTimedOut { request_id, timeout }`: it may have been applied. One still
  waiting to be written then is never written (when the connection notices first,
  it fails with `RequestExpired`, which says so). A late reply only arrives through
  `next_event`, and a request whose caller stopped waiting is not counted in
  `Disconnected { failed_requests }`;
- `/stream` subscribes again to the channels the server last confirmed and stays
  `Reconnecting` until the server acknowledges it; then it is `Connected` and
  reports `ConnectionEvent::Reconnected { resubscribed }`. A refused resubscribe,
  or none acknowledged within `request_timeout`, emits
  `ConnectionEvent::ResubscribeFailed`, closes that socket and counts as a failed
  attempt. Events the new socket receives before the ack are held (at most 1024;
  more fails the attempt the same way) and delivered after `Reconnected`, in order;
  a socket that never gets its ack drops them. Events sent while no socket was
  confirmed are lost: re-read REST state on every reconnect;
- `wait_for_state` fails with `ClosedBeforeState` once the connection closes for
  good without reaching the state asked for; a `close` during a reconnect
  handshake ends with `Closed`, never `Reconnected`;
- the connect methods refuse a config that cannot work (a zero ping interval,
  pong, request or connect timeout, reconnect delay or `write_capacity`, a
  `max_delay` below `initial_delay`, a jitter outside `[0, 1]`) with
  `InvalidPersistentConfig` before opening a socket.

The background task keeps its own copy of the client's session, taken when the
connection was opened. It presents a renewed token on each reconnect, or
re-authenticates with the user's key after a `401` handshake. `authenticate` on
the original client therefore does not change it. `logout` revokes its token too, so
OMS closes the socket and the task reconnects after logging in again with the user's
key. Call `close` on the handle, or drop it, to end the connection.

```rust,ignore
let mut stream = oms
    .connect_persistent_stream(&user, PersistentWsConfig::default())
    .await?;
stream.subscribe(&[StreamChannel::Orders]).await?;
while let Some(event) = stream.next_event().await {
    match event {
        PersistentEvent::Frame(envelope) => { /* WsEnvelope */ }
        PersistentEvent::Connection(ConnectionEvent::Reconnected { .. }) => { /* resync */ }
        PersistentEvent::Connection(_) => {}
    }
}
```

## OMS event channels

The OMS events of the authenticated user arrive on `/stream`, each on a
`StreamChannel`, and the client opens no other OMS event socket. Each event's
`data` is the payload below, and `next_message` decodes it into the `StreamEvent`
variant named:

| Channel | `StreamChannel` | `StreamEvent` | Payload |
| --- | --- | --- | --- |
| `orders` | `Orders` | `Order` | `OrderEvent` |
| `user-trades` | `UserTrades` | `UserTrade` | `UserTrade` (confirmed, finalized or rolled back) |
| `user-finalized-trades` | `UserFinalizedTrades` | `UserFinalizedTrade` | `UserTrade` (finalized) |
| `account-stats` | `AccountStats` | `AccountStats` | `AccountStatsUpdate` |
| `user-events` | `UserEvents` | `UserActivity` | `UserActivityEvent` |
| `positions` | `Positions` | `Position` | `PositionUpdate` |
| `pending-fills` | `PendingFills` | `PendingFill` | `SyncFillEvent`: `Failure` (carries `reason`) or `Approved` |
| `at_risk` | `AtRisk` | `AtRisk` | `AtRiskOfLiquidation` |
| `intent` | `Intent` | `Intent` | `IntentAggregateUpdate` (market makers only) |
| `protocol-values` | `ProtocolValues` | `ProtocolValues` | `ProtocolValuesFrame`: a snapshot, then diffs of it (`get_protocol_values` reads one over REST) |

`subscribe_intent` (`/intent/ws`) stays: intent aggregates per OMS, and `/stream`
is refused (`421`) on an OMS that does not manage the user, so `/intent/ws` is the
way to read another OMS's aggregate. The MDS streams are not affected.

## Market data streams

The market data service's public sockets send a welcome, then bare payloads of one
type. Each `connect_*` method opens one as a `MarketDataSocket<T>`, whose
`next_message` returns `Welcome`, `Data(T)`, `Ping(payload)` (already answered),
`Closed { code, reason }` (`1013 resync_required` when the reader fell behind, `1000
market_delisted`) or `Unknown` for a frame this client cannot decode; on a depth
socket, read the depth again. `get_mut` reaches the WebSocket itself,
to send a ping or a close. The raw `subscribe_*` sockets stay;
`MarketDataSocket::new` reads one of them typed.

| Method | Path | `T` |
| --- | --- | --- |
| `connect_trades` | `/trades/ws` | `PublicTrade` |
| `connect_trades_for_asset` | `/trades/ws/{asset_id}` | `PublicTrade` |
| `connect_market_depth` | `/marketdepth/diff/{asset_id}` | `JsonPriceLevelUpdated` |
| `connect_market_depth_from_snapshot` | `/marketdepth/diff/{asset_id}?snapshot=true` | `DepthUpdate` (`Snapshot`, then `Diff`s) |
| `connect_market_depth_top` | `/marketdepth/top/{asset_id}` | `DepthTop` |
| `connect_klines` | `/klines/diff/{asset_id}` | `PublicTimebar` (each closed bar) |
| `connect_ticker` | `/ticker/ws/{asset_id}` | `PublicTicker` |
| `connect_tickers` | `/tickers/ws` | `Vec<PublicTicker>` (the markets that changed in a tick) |

## User trade history

Authenticate a client against MDS, then use the existing `get_user_trades`
method with optional limit and page values:

```rust,ignore
use tplus_client::{TplusClient, UserTradesQuery};

let recent = mds.get_user_trades(&user_id, None, Default::default(), None, &user).await?;
let filters = UserTradesQuery {
    start_time_ns: Some(1_750_000_000_000_000_000),
    end_time_ns: Some(1_750_086_400_000_000_000),
    ..Default::default()
};
let requested = mds.get_user_trades(&user_id, Some(2500), filters, None, &user).await?;
let older = mds.get_user_trades(&user_id, Some(1000), filters, Some(1), &user).await?;
```

The method returns `Vec<HistoricalUserTrade>`, newest first, using one request.
`limit: None` uses the MDS default; `Some(0)` is an error. Asking for 2,500 emits a
`tracing::warn!` event and requests at most 1,000 rows. Configure a tracing
subscriber to display warnings. `page: None` means page 0.

MDS applies the filters before pagination. `start_time_ns` and `end_time_ns`
are inclusive Unix nanoseconds, sent as `start_time` and `end_time` on the wire.
`side`, `status`, and `sub_account` are also optional; `UserTradesQuery::default()`
leaves everything unfiltered. The SDK does not filter rows locally.

For more history, increment `page` with the same filters and capped limit.
Stop when a page contains fewer rows than requested; a full last page may
require one final empty read. Rows can combine multiple fills.

The existing `get_user_trades_all(&user_id, &user)` remains available for callers
that explicitly want all available unfiltered history. It reuses the same
single-page method for each 1,000-row request.

## Ordered batches (client side)

`TplusWsClient::execute_ordered_batch` runs your trading actions one at a time, starting each only
after the previous one completed.

**The batch runs in your client, as one OMS request per step.** It is not atomic: completed steps
stay done when a later step fails. An `Uncertain` step may have taken effect, so check your orders
and balances before running anything again. A refused transfer or position clear may or may not
have used its signed nonce, so check balances before rerunning one.
A batch takes up to 50 steps; each step gets 30 seconds (including the wait for a fill), within 5
minutes for the whole batch (`OrderedBatchLimits`), and an unfilled order's remainder cancel and
the wait for it to end get 30 seconds each more. An invalid batch is refused
before anything is sent; `validate_ordered_batch(&steps)` checks one without running it.

Each `OrderedBatchStep` pairs a `TradingAction` with `allow_failure`. A plain `TradingAction`
converts with `.into()` and gets `false`; `OrderedBatchStep::allow_all_failures(actions)` and
`allow_no_failures(actions)` set it on every step. `crates/tplus-client/src/ordered_batch/mod.rs`
holds the step and outcome tables. `TradingAction::create_order(order)` takes a whole
`UserOrder` in book units; the Python client's order steps take the order terms of its order
methods under `params`, in whole units. A create step's `wait_for_fill` chooses whether it waits
for its order to fill; a trigger order does not wait by default, any other order does. Sync orders
are not batch steps, because they settle after matching.

See [`crates/tplus-client/examples/ordered_batch.rs`](crates/tplus-client/examples/ordered_batch.rs)
(`cargo run -p tplus-client --example ordered_batch`).

## Migrating Rust calls

Replace `get_user_trades(&user_id, &user)` with
`get_user_trades(&user_id, None, Default::default(), None, &user)`.
`get_user_trades_all` keeps its original signature.

## Build and test

```shell
cargo build --workspace
cargo test --workspace
```

The EVM end-to-end tests deploy the real `DepositVault` on a local anvil node.
They are `#[ignore]`d so a plain `cargo test` stays green without Foundry
installed. Run them with Foundry on `PATH`:

```shell
cargo test --workspace --features test-helpers -- --ignored
```

## Wire types

The `*-messages` crates hold the request, response and event types the client
sends and receives. They come from the private tplus-messages repo.

- In tplus-services they are pinned by git rev in the workspace `Cargo.toml`.
  That rev must stay byte-identical to the one `tplus-core` pins (which
  `tplus-services` follows). A mismatch makes Cargo build two copies of the
  shared crates, and the duplicated types stop unifying when services depends
  on this client.
- In the public tplus-rs-client repo they are vendored under `messages/`,
  retaining their upstream workspace layout and manifests.
  The release script (`scripts/release-tplus-rs-client.sh` in tplus-services)
  copies them from that pinned rev and points the workspace at the copies.
  Don't edit them there; changes go to tplus-messages.

## Releasing

From a clean, up-to-date `main` checkout of tplus-services, with Python 3.11+,
Rust 1.89 and an authenticated GitHub CLI (`gh auth login`):

```bash
./scripts/release-tplus-rs-client.sh 0.2.0
```

Use the next unused version, without `v`. You need read access to
tplus-messages and push access to the public tplus-rs-client repository.
The script checks the prepared tree, pushes `release/v0.2.0` and opens a PR
against public `main`. Review the complete public diff before merging it.
It leaves `main` and version tags untouched.

After that PR is merged:

```bash
./scripts/release-tplus-rs-client.sh --tag 0.2.0
```

This verifies the merged release PR and crate versions, then tags its merge
commit, even if `main` has moved on. It refuses to tag an unmerged PR.
Neither command publishes to crates.io.

`TPLUS_RS_CLIENT_PUBLIC_REPO`, `TPLUS_RS_CLIENT_PUBLIC_BRANCH` and
`TPLUS_MESSAGES_REPO` override the repositories and public base branch, for
example when rehearsing against a disposable repository.

## Contract bindings

`tplus-evm` builds its `DepositVault`, `CredentialManager`, `ERC1967ProxyFactory` and
`DepositForwarderFactory` bindings from the committed Foundry artifacts
`crates/tplus-evm/src/DepositVault.json`, `CredentialManager.json`, `ERC1967ProxyFactory.json` and
`DepositForwarderFactory.json`. Refresh them from `tplus-contracts` when the
contracts change:

```shell
TPLUS_CONTRACTS_PATH=/path/to/tplus-contracts ./scripts/sync-contracts.sh
```

Without `TPLUS_CONTRACTS_PATH` the script shallow-clones `tplus-contracts` main.
The hand-written helpers in `deposit_vault.rs` and `credential_manager.rs` are
preserved; only the artifact
JSON and the test bytecode are regenerated.

## Additional signers

`add_multisig_signer(signer, weight, session_duration_ns, max_multisig_permission_level, &user)`
registers an additional signer on `user`'s account (authenticate first).
`max_multisig_permission_level` caps it: `Some(MultisigPermissionLevel::ReadOnly)` allows only
logging in to read the account, `Some(MultisigPermissionLevel::Low)` allows orders, position
closes and sub-account transfers, `Some(MultisigPermissionLevel::Medium)` also settlements, and
the clearing engine rejects anything above the cap that the signer co-signs, so a capped
signer can trade but never withdraw. `None` leaves the field out of the signed request
and the signer uncapped.

To operate an account as one of its additional signers, build the `User` with
`delegated_user(account_public_key, signer_signing_key)` and pass it to any method that
takes a user. Requests keep naming the account, leave the master `signature` empty and
carry the signer's co-signature in `additional_signers`. A capped signer can add further
signers, capped from `Low` up to its own level.

An account whose additional signer is an EVM wallet, as the T+ frontend registers, is operated
with `EvmDelegatedUser::new(account_public_key, &wallet_private_key)`, which every method that
takes a user accepts. It co-signs with the wallet's EIP-191 (`personal_sign`) signature.
`get_accounts_for_signer(&user.signer_key())` lists the accounts a wallet signs for. The
wallet's key also moves the wallet's own funds: for an unattended trader, register an Ed25519
signer capped at `Low` instead. For a key held elsewhere, implement `AccountSigner`, the trait
those methods take.

`authenticate_with_signer(&user, AddSignerTerms { .. })` logs in through
`POST /auth/with-signer` instead of `POST /auth`: it signs an add-signer request for the
terms over a fresh nonce and keeps the token, as `authenticate` does. The login registers
nothing; the server checks the signatures against the account's stored multisig config.
It returns the signed request too, so one master signature can log in and then register
the signer with `add_signed_multisig_signer(&login.request, &user)`. Send the OMS login's
request: the market-data service's nonce carries no `ce_nonce`.

## Deposit addresses

`DepositManager::verify_deposit_address` is a client-side check against the chain, run before you
send funds to a deposit address from the deposit sweeper. It checks, in order, that the manager is
on the address's chain, that the address has a factory, that the vault approves the factory as a
depositor, that the factory deposits into this vault, that the factory derives the address for the
user and index, and that the factory's beta gate admits the user. A failure is a
`DepositAddressError` variant, and the four refusals carry a `code()` shared with the other clients.
See `crates/tplus-client-managers/examples/verify_deposit_address.rs`.

```rust
match manager.verify_deposit_address(&deposit_address, None).await {
    Ok(()) => println!("{} is your deposit address", deposit_address.address),
    Err(DepositAddressError::BetaGateBlocked { .. }) => println!("Ask to join the beta first"),
    Err(error) => return Err(error.into()),
}
```

## Placing orders

Build an order with `UserOrderBuilder`. Its `limit`, `market_base`, `market_quote`, `sync_quote` and `sync_taker`
take `u64` values already in book units, scaled by the market's `book_price_decimals` and
`book_quantity_decimals`. Their `*_decimal` counterparts take `rust_decimal::Decimal` in whole
units (`105400.25` quote per base unit, `0.15` base units) and scale them by the builder's
decimals. `trigger` takes an `OrderTrigger` in book units, and `trigger_above_decimal` and
`trigger_below_decimal` take its price in whole units. A value that does not scale to a whole
`u64` is an error; nothing is rounded.

```rust,ignore
use rust_decimal::Decimal;
use tplus_client::UserOrderBuilder;

let order = UserOrderBuilder::for_market(user_public_key, &market, OrderSide::Buy)
    .limit_decimal(Decimal::from_str("105400.25")?, Decimal::from_str("0.15")?, TimeInForce::default())?
    .build()?;
```

## Sync orders

1. Authenticate the market maker and call `ensure_sync_book(asset_id, &maker)`.
2. Before quoting, open `connect_stream(&maker)` and subscribe it to
   `StreamChannel::PendingFills`. Deserialize the `data` of a `pending-fills`
   event carrying `reason` as `tplus_client::SyncFillFailure` and any other as
   `tplus_client::SyncSettlementApproved`.
3. Quote with `UserOrderBuilder::sync_quote(limit_price, quantity, executor_address)`
   (book units) or `sync_quote_decimal` (whole units). `executor_address` is
   deprecated and unused, so pass `Address::ZERO`. The executor that calls the
   deposit contract must be registered for the maker.
4. The taker submits `UserOrderBuilder::sync_taker(limit_price, quantity)`
   (book units) or `sync_taker_decimal` (whole units) through the usual order
   endpoints. The order names no settlement terms: the CE settles the market's own
   token on that token's chain and picks the vault settlement nonce. The builder defaults sync takers to the
   main account's spot balance. A sync taker is an IOC limit order that can fill
   against both the main book and a selected sync book.
5. For the sync fill, the CE derives and approves the settlement. The maker receives
   `SyncSettlementApproved`, containing the taker, sub-account, settler, vault,
   chain, tokens, exact on-chain amounts, and approval signature/nonce/expiry.
   Execute those approved terms through the maker's registered executor; do not
   recompute amounts from book quantities or call `init_settlement` again.

A fill that will not settle (the CE refused it, or the approval deadline passed
with no execution on chain) reaches the maker and the taker as
`SyncFillFailure`, each getting its own view: its own taker order or maker
quotes, never the other party's, and the reason. That reason reads
`counterparty_at_fault` when the other party's order or balance caused the refusal,
and `details` is filled in only when the reader's own did. A successful settlement
is not on this stream: the taker gets `SettlementCompleted` on its account-events
stream, like any settlement. A sync leg emits no trade and carries no trading fee,
so a taker follows its fill on these streams. A fill the CE never applies (dropped
on arrival during a failover, a freeze or a reconciliation) gets no event: past the
10 s approval window, no approval and no on-chain execution means it did not settle.

Events are one-shot broadcasts without replay. Events emitted during connection
setup or a reconnect can be missed; the stream is not a query of pending work.
Observe settlement execution on chain. `PendingSyncSettlement` and its unsigned
`settlement_request` are no longer the stream's payload.
