//! WebSocket-level tests for `TplusWsClient`, driven by the shared fake-WS
//! server in `support` (there is no HTTP-mocking equivalent for WS -
//! `wiremock`, used by `rest.rs`, is HTTP-only).

mod support;

use ed25519_dalek::Verifier;
use futures_util::{SinkExt, StreamExt};
use oms_messages::create_order::CreateOrderStatus;
use oms_messages::{BulkCancelRequest, ObRequest};
use orderbook_messages::actions::{AmendOrder, AmendSource, TradeTarget, UserOrder};
use orderbook_messages::asset_index::AssetIdentifier;
use orderbook_messages::events::OrderFailureReason;
use orderbook_messages::user::User;
use orderbook_messages::user_order_id::UserOrderId;
use shared_messages::SignableMessage;
use std::str::FromStr;
use std::time::Duration;
use support::{FakeWsScript, assert_bearer_and_user_id, create_order_response_frame, sample_order};
use tokio_tungstenite::tungstenite::Message;
use tplus_client::{BATCH_CREATE_MAX_ORDERS, BatchCreateRequest, StreamChannel, TplusClient};

#[tokio::test]
async fn test_sync_taker_sends_current_terms_and_signature() {
    use orderbook_messages::order_side::OrderSide;

    let user = User::random();
    let order = tplus_client::UserOrderBuilder::new(
        user.inner,
        AssetIdentifier::Address(orderbook_messages::AssetAddress::new(
            [3u8; 32],
            shared_messages::ChainId::ETH,
        )),
        OrderSide::Buy,
        2,
        4,
    )
    .sync_taker(10_050, 25_000)
    .build()
    .unwrap();
    let (server, client, mut stream) = support::stream_socket(&user, vec![], 1).await;
    client
        .create_order_send(&order, &user, &mut stream)
        .await
        .unwrap();
    drop(stream);
    let capture = server.finish().await.unwrap();
    let frame: serde_json::Value =
        serde_json::from_str(capture.received[0].to_text().unwrap()).unwrap();
    let request: ObRequest = serde_json::from_value(frame["data"].clone()).unwrap();
    let ObRequest::CreateOrderRequest(request) = request else {
        panic!("expected a CreateOrderRequest");
    };
    assert_eq!(request.order, order);
    assert_eq!(
        request.order.target,
        TradeTarget::margin_account_spot_trade()
    );
    user.inner
        .verify(&order.signable_part().unwrap(), &request.signature)
        .unwrap();
    let wire = serde_json::to_value(&request.order).unwrap();
    assert_eq!(
        wire["details"],
        serde_json::json!({"SyncTaker": {
            "limit_price": 10_050,
            "quantity": 25_000,
        }})
    );
}

/// End-to-end smoke test for the fake-WS harness: exercises the
/// authenticated raw `subscribe_stream` socket, asserting the path and auth
/// headers the client sent on the handshake, and that frames flow both ways.
#[tokio::test]
async fn test_subscribe_stream_sends_expected_headers_and_streams_frames() {
    let user = User::random();
    let user_id_hex = hex::encode(user.inner.0);

    let (server, client) = support::authed_ws(FakeWsScript {
        expected_path: Some("stream".to_string()),
        expected_bearer: Some("Bearer test-token".to_string()),
        expected_user_id: Some(user_id_hex.clone()),
        frames_to_send: vec![Message::Text("hello from server".into())],
        read_frames: 1,
        close: Some((1000, "done".to_string())),
    })
    .await;

    let mut stream = client
        .subscribe_stream(&user)
        .await
        .expect("subscribe_stream should connect through the fake WS server");

    let received = stream
        .next()
        .await
        .expect("server should have sent a frame")
        .expect("frame should decode cleanly");
    assert_eq!(received, Message::Text("hello from server".into()));

    stream
        .send(Message::Text("ack from client".into()))
        .await
        .expect("client should be able to send a frame back");

    drop(stream);

    let capture = server
        .finish()
        .await
        .expect("connection should satisfy the scripted expectations");

    assert_bearer_and_user_id(&capture, "stream", &user_id_hex);
    assert_eq!(
        capture.received,
        vec![Message::Text("ack from client".into())]
    );
}

/// `create_orders_wait_ack` must reject an empty, over-limit, or
/// duplicate-`(order_id, base_asset)`-containing batch locally, without ever sending a
/// frame.
#[tokio::test]
async fn test_create_orders_rejects_empty_oversized_and_duplicate_batches_locally() {
    let user = User::random();
    let empty: Vec<UserOrder> = vec![];
    let oversized: Vec<UserOrder> = (0..=BATCH_CREATE_MAX_ORDERS)
        .map(|i| sample_order(&user, &format!("order-{i}"), AssetIdentifier::Index(1)))
        .collect();
    let dup = vec![
        sample_order(&user, "dup", AssetIdentifier::Index(1)),
        sample_order(&user, "dup", AssetIdentifier::Index(1)),
    ];
    let cases = [
        (&empty, "at least one order"),
        (&oversized, "at most"),
        (&dup, "duplicate"),
    ];

    let (server, client, mut stream) = support::stream_socket(&user, vec![], 0).await;
    for (orders, expected) in cases {
        let err = client
            .create_orders_wait_ack(orders, &user, &mut stream, Duration::from_millis(50))
            .await
            .expect_err("the batch must be rejected locally");
        assert!(err.to_string().contains(expected), "{err}");
    }
    drop(stream);
    let capture = server.finish().await.unwrap();
    assert!(
        capture.received.is_empty(),
        "no frame should have been sent for a locally-rejected batch: {:?}",
        capture.received
    );
}

/// The `submitted` ack of `request_id`, as the OMS sends it under `tplus.ws.v1`.
fn submitted(request_id: &str) -> Message {
    support::control_envelope(
        "ack",
        Some(request_id),
        Some(serde_json::json!({"request": {"status": "submitted"}})),
        None,
    )
}

/// The v0 frame `frame` (an `ObResponse`) as the `event` of `request_id`.
fn event_of(request_id: &str, frame: Message) -> Message {
    let data: serde_json::Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
    support::control_envelope("event", Some(request_id), Some(data), None)
}

/// The error envelope the OMS sends in place of the ack of `request_id`.
fn refusal(request_id: &str, code: &str, retryable: bool) -> Message {
    support::control_envelope(
        "error",
        Some(request_id),
        None,
        Some(serde_json::json!({"code": code, "message": "refused", "retryable": retryable})),
    )
}

/// The `(type, request_id)` of each frame `stream` kept.
fn kept(stream: &mut tplus_client::StreamSocket) -> Vec<(String, Option<String>)> {
    stream
        .take_kept_frames()
        .into_iter()
        .map(|frame| (frame.r#type, frame.request_id))
        .collect()
}

fn kept_frame(kind: &str, request_id: Option<&str>) -> (String, Option<String>) {
    (kind.to_string(), request_id.map(str::to_string))
}

/// A `CreateOrderResponse` frame of `order` with `status`.
fn create_response(order: &UserOrder, status: CreateOrderStatus) -> Message {
    let rejected = status == CreateOrderStatus::Rejected;
    create_order_response_frame(
        order.order_id.clone(),
        order.base_asset,
        status,
        rejected.then_some(OrderFailureReason::WouldCross),
        rejected.then_some("WOULD_CROSS"),
        rejected.then_some(false),
    )
}

/// `create_orders_wait_ack` sends the batch in a `tplus.ws.v1` envelope and gathers its
/// own per-order `CreateOrderResponse` events, which may arrive out of order and before
/// the ack, returning one result per order in submission order - a rejected order is a
/// successful entry, not an error. A repeated response, an event of another request and
/// the welcome are kept.
#[tokio::test]
async fn test_create_orders_wait_ack_gathers_out_of_order_responses_and_one_rejection() {
    let user = User::random();
    let order_a = sample_order(&user, "order-a", AssetIdentifier::Index(1));
    let order_b = sample_order(&user, "order-b", AssetIdentifier::Index(2));
    let orders = vec![order_a.clone(), order_b.clone()];
    let unrelated = sample_order(&user, "unrelated-order", AssetIdentifier::Index(9));

    let (server, client, mut stream) = support::stream_socket(
        &user,
        vec![
            support::control_envelope("welcome", None, Some(serde_json::json!({})), None),
            // pre-ack, out of order
            event_of(
                "rs-1",
                create_response(&order_b, CreateOrderStatus::Received),
            ),
            // a repeated response for an order already resolved: kept
            event_of(
                "rs-1",
                create_response(&order_b, CreateOrderStatus::Received),
            ),
            // an event of another request: kept
            event_of(
                "rs-9",
                create_response(&unrelated, CreateOrderStatus::Received),
            ),
            submitted("rs-1"),
            event_of(
                "rs-1",
                create_response(&order_a, CreateOrderStatus::Rejected),
            ),
        ],
        1,
    )
    .await;

    let results = client
        .create_orders_wait_ack(&orders, &user, &mut stream, Duration::from_secs(5))
        .await
        .expect("should gather every per-order result before the shared timeout");

    assert_eq!(results.len(), 2);
    assert_eq!(results[0].order_id, order_a.order_id);
    assert_eq!(results[0].status, CreateOrderStatus::Rejected);
    assert_eq!(results[0].reason, Some(OrderFailureReason::WouldCross));
    assert_eq!(results[0].code.as_deref(), Some("WOULD_CROSS"));
    assert_eq!(results[0].retryable, Some(false));
    assert_eq!(results[1].order_id, order_b.order_id);
    assert_eq!(results[1].status, CreateOrderStatus::Received);
    assert_eq!(results[1].reason, None);
    assert_eq!(
        (results[1].code.as_deref(), results[1].retryable),
        (None, None)
    );
    assert_eq!(
        kept(&mut stream),
        vec![
            kept_frame("welcome", None),
            kept_frame("event", Some("rs-1")),
            kept_frame("event", Some("rs-9")),
        ]
    );

    drop(stream);
    let capture = server.finish().await.unwrap();
    let sent: serde_json::Value =
        serde_json::from_str(capture.received[0].to_text().unwrap()).unwrap();
    assert_eq!(sent["request_id"], "rs-1");
    let batch: BatchCreateRequest =
        serde_json::from_value(sent["data"]["BatchCreateRequest"].clone()).unwrap();
    assert_eq!(batch.orders.len(), 2);
    assert_eq!(batch.orders[0].order, order_a);
    assert_eq!(batch.orders[1].order, order_b);
}

/// The batch's error envelope in place of its ack (a wholesale refusal or load
/// shedding) fails `create_orders_wait_ack` at once with a `WsRequestError`.
#[tokio::test]
async fn test_create_orders_wait_ack_errors_on_its_error_envelope() {
    for (code, retryable) in [("BATCH_TOO_LARGE", false), ("RATE_LIMITED", true)] {
        let user = User::random();
        let orders = vec![sample_order(&user, "order-a", AssetIdentifier::Index(1))];
        let (server, client, mut stream) =
            support::stream_socket(&user, vec![refusal("rs-1", code, retryable)], 1).await;

        let started = std::time::Instant::now();
        let err = client
            .create_orders_wait_ack(&orders, &user, &mut stream, Duration::from_secs(5))
            .await
            .expect_err("the error envelope must fail the wait");
        assert!(err.to_string().contains(code), "{code}: {err}");
        let refusal = err.downcast_ref::<tplus_client::WsRequestError>().unwrap();
        assert_eq!(
            (refusal.request_id.as_str(), refusal.error.retryable),
            ("rs-1", Some(retryable))
        );
        assert!(started.elapsed() < Duration::from_secs(5), "must fail fast");

        drop(stream);
        server.finish().await.unwrap();
    }
}

/// An earlier request's unread error, ack and `CreateOrderResponse` (for the same
/// order id) do not settle `create_orders_wait_ack`, which returns its own result;
/// the earlier frames stay readable.
#[tokio::test]
async fn test_create_orders_wait_ack_does_not_take_an_earlier_requests_replies() {
    let user = User::random();
    let order = sample_order(&user, "order-a", AssetIdentifier::Index(1));
    let (server, client, mut stream) = support::stream_socket(
        &user,
        vec![
            refusal("rs-1", "SERVER_BUSY", true),
            submitted("rs-1"),
            event_of("rs-1", create_response(&order, CreateOrderStatus::Received)),
            submitted("rs-2"),
            event_of("rs-2", create_response(&order, CreateOrderStatus::Rejected)),
        ],
        2,
    )
    .await;

    assert_eq!(
        client
            .create_order_send(&order, &user, &mut stream)
            .await
            .unwrap(),
        "rs-1"
    );
    let results = client
        .create_orders_wait_ack(
            std::slice::from_ref(&order),
            &user,
            &mut stream,
            Duration::from_secs(5),
        )
        .await
        .expect("only the batch's own replies settle it");
    assert_eq!(results[0].status, CreateOrderStatus::Rejected);

    for expected in ["error", "ack", "event"] {
        let frame = stream.next_frame().await.unwrap().unwrap();
        assert_eq!(
            (frame.r#type.as_str(), frame.request_id.as_deref()),
            (expected, Some("rs-1"))
        );
    }

    drop(stream);
    server.finish().await.unwrap();
}

/// The submission ack and all per-order results share one `ack_timeout`: when it
/// fires before every result has arrived, the error names the still-outstanding
/// order ids.
#[tokio::test]
async fn test_create_orders_wait_ack_times_out_and_reports_outstanding_ids() {
    let user = User::random();
    let order_a = sample_order(&user, "order-a", AssetIdentifier::Index(1));
    let order_b = sample_order(&user, "order-b", AssetIdentifier::Index(2));
    let orders = vec![order_a.clone(), order_b.clone()];

    // `read_frames: 2` - wait for one more frame than the client will ever
    // send, so the fake server holds the connection open until the client's own
    // ack_timeout fires instead of dropping the socket the instant it has read
    // the one BatchCreateRequest frame.
    let (server, client, mut stream) = support::stream_socket(
        &user,
        vec![
            submitted("rs-1"),
            event_of(
                "rs-1",
                create_response(&order_a, CreateOrderStatus::Received),
            ),
        ],
        2,
    )
    .await;

    let err = client
        .create_orders_wait_ack(&orders, &user, &mut stream, Duration::from_millis(150))
        .await
        .expect_err("order-b's result never arrives: the wait must time out");
    let message = err.to_string();
    assert!(message.contains("Timed out"), "{message}");
    assert!(
        message.contains("order-b"),
        "expected the outstanding order id in the timeout error, got: {message}"
    );
    assert!(
        !message.contains("order-a"),
        "order-a already resolved and must not be reported outstanding, got: {message}"
    );

    // A client-side timeout just drops the socket (no graceful WS close
    // handshake), so the fake server's still-pending `read_frames` await may
    // observe a connection reset rather than a clean stream end; don't assert
    // on `finish()` here.
    drop(stream);
    let _ = server.finish().await;
}

/// `create_order_wait_ack` sends the create in a `tplus.ws.v1` envelope and settles on
/// its own ack and `CreateOrderResponse`, in either order: neither is left behind, the
/// welcome is kept.
#[tokio::test]
async fn test_create_order_wait_ack_settles_on_its_ack_and_response() {
    let user = User::random();
    let order = sample_order(&user, "order-a", AssetIdentifier::Index(1));
    let (server, client, mut stream) = support::stream_socket(
        &user,
        vec![
            support::control_envelope("welcome", None, Some(serde_json::json!({})), None),
            event_of("rs-1", create_response(&order, CreateOrderStatus::Received)),
            submitted("rs-1"),
        ],
        1,
    )
    .await;

    client
        .create_order_wait_ack(&order, &user, &mut stream, Duration::from_secs(5))
        .await
        .expect("a Received response completes the wait");
    assert_eq!(kept(&mut stream), vec![kept_frame("welcome", None)]);

    drop(stream);
    let capture = server.finish().await.unwrap();
    let sent: serde_json::Value =
        serde_json::from_str(capture.received[0].to_text().unwrap()).unwrap();
    assert_eq!(sent["request_id"], "rs-1");
    let request: ObRequest = serde_json::from_value(sent["data"].clone()).unwrap();
    let ObRequest::CreateOrderRequest(request) = request else {
        panic!("expected a CreateOrderRequest, got {request:?}");
    };
    assert_eq!(request.order, order);
}

/// A `Rejected` response fails `create_order_wait_ack` with the reason; the error
/// envelope sent in place of the ack fails it at once with a `WsRequestError`.
#[tokio::test]
async fn test_create_order_wait_ack_fails_on_its_rejection_or_error_envelope() {
    let user = User::random();
    let order = sample_order(&user, "order-a", AssetIdentifier::Index(1));
    let (server, client, mut stream) = support::stream_socket(
        &user,
        vec![
            submitted("rs-1"),
            event_of("rs-1", create_response(&order, CreateOrderStatus::Rejected)),
            refusal("rs-2", "ORDER_ID_TOO_LONG", false),
        ],
        2,
    )
    .await;

    let err = client
        .create_order_wait_ack(&order, &user, &mut stream, Duration::from_secs(5))
        .await
        .expect_err("a Rejected response fails the wait");
    assert!(err.to_string().contains("Order rejected"), "{err}");
    assert!(err.to_string().contains("WouldCross"), "{err}");

    let err = client
        .create_order_wait_ack(&order, &user, &mut stream, Duration::from_secs(5))
        .await
        .expect_err("the error envelope fails the wait");
    let refusal = err.downcast_ref::<tplus_client::WsRequestError>().unwrap();
    assert_eq!(
        (refusal.request_id.as_str(), refusal.error.code.as_str()),
        ("rs-2", "ORDER_ID_TOO_LONG")
    );
    assert!(kept(&mut stream).is_empty());

    drop(stream);
    server.finish().await.unwrap();
}

/// An earlier create's unread error and `Rejected` response for the same order id do
/// not settle `create_order_wait_ack`, which succeeds on its own replies; the earlier
/// frames stay readable.
#[tokio::test]
async fn test_create_order_wait_ack_does_not_take_an_earlier_requests_replies() {
    let user = User::random();
    let order = sample_order(&user, "order-a", AssetIdentifier::Index(1));
    let (server, client, mut stream) = support::stream_socket(
        &user,
        vec![
            refusal("rs-1", "RATE_LIMITED", true),
            event_of("rs-1", create_response(&order, CreateOrderStatus::Rejected)),
            submitted("rs-2"),
            event_of("rs-2", create_response(&order, CreateOrderStatus::Received)),
        ],
        2,
    )
    .await;

    client
        .create_order_send(&order, &user, &mut stream)
        .await
        .unwrap();
    client
        .create_order_wait_ack(&order, &user, &mut stream, Duration::from_secs(5))
        .await
        .expect("only the create's own replies settle it");

    for expected in ["error", "event"] {
        let frame = stream.next_frame().await.unwrap().unwrap();
        assert_eq!(
            (frame.r#type.as_str(), frame.request_id.as_deref()),
            (expected, Some("rs-1"))
        );
    }

    drop(stream);
    server.finish().await.unwrap();
}

fn sample_amend(order_id: &str) -> AmendOrder {
    AmendOrder {
        order_id: UserOrderId::from_str(order_id).expect("order id"),
        base_asset: AssetIdentifier::Index(7),
        new_quantity: 500,
        book_quantity_decimals: 2,
        expected_authorization_revision: Some(1_750_146_943_779_456_128),
        timestamp_ns: 1_750_146_943_900_000_000,
        source: AmendSource::User,
    }
}

/// The `AmendOrderResponse` event of `request_id` for `amend`.
fn amend_event(request_id: &str, amend: &AmendOrder, received: bool) -> Message {
    let response = if received {
        serde_json::json!({"order_id": amend.order_id, "status": "Received", "reason": null})
    } else {
        serde_json::json!({
            "order_id": amend.order_id, "status": "Rejected", "reason": "InvalidOrder",
            "code": "INVALID_ORDER", "retryable": false
        })
    };
    support::control_envelope(
        "event",
        Some(request_id),
        Some(serde_json::json!({"AmendOrderResponse": {
            "response": response, "asset_id": amend.base_asset,
            "initial_receive_timestamp_ns": null
        }})),
        None,
    )
}

/// `amend_order_wait_ack` sends the amend in a `tplus.ws.v1` envelope and settles on its
/// own ack and `Received` response; an earlier amend's unread error and `Rejected`
/// response for the same order are not its own and stay readable.
#[tokio::test]
async fn test_amend_order_wait_ack_settles_on_its_own_replies() {
    let user = User::random();
    let amend = sample_amend("amend-test-order");
    let target = TradeTarget::margin_account_spot_trade();
    let (server, client, mut stream) = support::stream_socket(
        &user,
        vec![
            refusal("rs-1", "SERVER_BUSY", true),
            amend_event("rs-1", &amend, false),
            submitted("rs-2"),
            amend_event("rs-2", &amend, true),
        ],
        2,
    )
    .await;

    let earlier = ObRequest::AmendOrderRequest(orderbook_messages::actions::AmendOrderRequest {
        request: amend.clone(),
        user_id: user.inner,
        target: target.clone(),
        oms_operator_pubkey: String::new(),
        receive_timestamp_ns: None,
    });
    assert_eq!(stream.send_request(&earlier).await.unwrap(), "rs-1");
    client
        .amend_order_wait_ack(
            amend.clone(),
            target.clone(),
            &user,
            &mut stream,
            Duration::from_secs(5),
        )
        .await
        .expect("only the amend's own replies settle it");

    for expected in ["error", "event"] {
        let frame = stream.next_frame().await.unwrap().unwrap();
        assert_eq!(
            (frame.r#type.as_str(), frame.request_id.as_deref()),
            (expected, Some("rs-1"))
        );
    }

    drop(stream);
    let capture = server.finish().await.unwrap();
    let sent: serde_json::Value =
        serde_json::from_str(capture.received[1].to_text().unwrap()).unwrap();
    assert_eq!(sent["request_id"], "rs-2");
    let request: ObRequest = serde_json::from_value(sent["data"].clone()).unwrap();
    let ObRequest::AmendOrderRequest(request) = request else {
        panic!("expected an AmendOrderRequest, got {request:?}");
    };
    assert_eq!((request.request, request.target), (amend, target));
}

/// A `Rejected` response fails `amend_order_wait_ack` with the reason; the error
/// envelope sent in place of the ack fails it at once with a `WsRequestError`.
#[tokio::test]
async fn test_amend_order_wait_ack_fails_on_its_rejection_or_error_envelope() {
    let user = User::random();
    let amend = sample_amend("amend-test-order");
    let target = TradeTarget::margin_account_spot_trade();
    let (server, client, mut stream) = support::stream_socket(
        &user,
        vec![
            amend_event("rs-1", &amend, false),
            submitted("rs-1"),
            refusal("rs-2", "UNAUTHORIZED", false),
        ],
        2,
    )
    .await;

    let err = client
        .amend_order_wait_ack(
            amend.clone(),
            target.clone(),
            &user,
            &mut stream,
            Duration::from_secs(5),
        )
        .await
        .expect_err("a Rejected response fails the wait");
    assert!(err.to_string().contains("Amend rejected"), "{err}");
    assert!(err.to_string().contains("InvalidOrder"), "{err}");

    let err = client
        .amend_order_wait_ack(amend, target, &user, &mut stream, Duration::from_secs(5))
        .await
        .expect_err("the error envelope fails the wait");
    let refusal = err.downcast_ref::<tplus_client::WsRequestError>().unwrap();
    assert_eq!(
        (refusal.request_id.as_str(), refusal.error.code.as_str()),
        ("rs-2", "UNAUTHORIZED")
    );
    assert!(kept(&mut stream).is_empty());

    drop(stream);
    server.finish().await.unwrap();
}

/// The `CancelOrderResponse` event of `request_id` for `order_id` on asset 7.
fn cancel_event(request_id: &str, order_id: &UserOrderId, received: bool) -> Message {
    let response = if received {
        serde_json::json!({"order_id": order_id, "status": "Received", "reason": null})
    } else {
        serde_json::json!({
            "order_id": order_id, "status": "Rejected", "reason": "OrderNotFound",
            "code": "ORDER_NOT_FOUND", "retryable": false
        })
    };
    support::control_envelope(
        "event",
        Some(request_id),
        Some(serde_json::json!({"CancelOrderResponse": {
            "response": response, "asset_id": AssetIdentifier::Index(7),
            "initial_receive_timestamp_ns": null
        }})),
        None,
    )
}

/// `cancel_order_wait_ack` sends one `CancelOrderRequest` in a `tplus.ws.v1` envelope
/// and settles on its own ack and `Received` response. An earlier cancel of the same
/// order, sent with `cancel_order_send`, has its unread error and `Rejected`
/// response kept: they are not the wait's own.
#[tokio::test]
async fn test_cancel_order_wait_ack_settles_on_its_own_replies() {
    let user = User::random();
    let order_id = UserOrderId::from_str("cancel-test-order").unwrap();
    let asset_id = AssetIdentifier::Index(7);
    let (server, client, mut stream) = support::stream_socket(
        &user,
        vec![
            refusal("rs-1", "SERVER_BUSY", true),
            cancel_event("rs-1", &order_id, false),
            cancel_event("rs-2", &order_id, true),
            submitted("rs-2"),
        ],
        2,
    )
    .await;

    let earlier = client
        .cancel_order_send(order_id.clone(), asset_id, &user, &mut stream)
        .await
        .unwrap();
    assert_eq!(earlier, "rs-1");
    client
        .cancel_order_wait_ack(
            order_id.clone(),
            asset_id,
            &user,
            &mut stream,
            Duration::from_secs(5),
        )
        .await
        .expect("only the cancel's own replies settle it");

    for expected in ["error", "event"] {
        let frame = stream.next_frame().await.unwrap().unwrap();
        assert_eq!(
            (frame.r#type.as_str(), frame.request_id.as_deref()),
            (expected, Some("rs-1"))
        );
    }

    drop(stream);
    let capture = server.finish().await.unwrap();
    for (index, request_id) in [(0, "rs-1"), (1, "rs-2")] {
        let sent: serde_json::Value =
            serde_json::from_str(capture.received[index].to_text().unwrap()).unwrap();
        assert_eq!(sent["request_id"], request_id);
        let request: ObRequest = serde_json::from_value(sent["data"].clone()).unwrap();
        let ObRequest::CancelOrderRequest(request) = request else {
            panic!("expected a CancelOrderRequest, got {request:?}");
        };
        assert_eq!(
            (request.cancel.order_id, request.cancel.asset_id),
            (order_id.clone(), asset_id)
        );
    }
}

/// A `Rejected` response fails `cancel_order_wait_ack` with the reason; the error
/// envelope sent in place of the ack fails it at once with a `WsRequestError`.
#[tokio::test]
async fn test_cancel_order_wait_ack_fails_on_its_rejection_or_error_envelope() {
    let user = User::random();
    let order_id = UserOrderId::from_str("cancel-test-order").unwrap();
    let asset_id = AssetIdentifier::Index(7);
    let (server, client, mut stream) = support::stream_socket(
        &user,
        vec![
            submitted("rs-1"),
            cancel_event("rs-1", &order_id, false),
            refusal("rs-2", "UNAUTHORIZED", false),
        ],
        2,
    )
    .await;

    let err = client
        .cancel_order_wait_ack(
            order_id.clone(),
            asset_id,
            &user,
            &mut stream,
            Duration::from_secs(5),
        )
        .await
        .expect_err("a Rejected response fails the wait");
    assert!(err.to_string().contains("Cancel rejected"), "{err}");
    assert!(err.to_string().contains("OrderNotFound"), "{err}");

    let err = client
        .cancel_order_wait_ack(
            order_id,
            asset_id,
            &user,
            &mut stream,
            Duration::from_secs(5),
        )
        .await
        .expect_err("the error envelope fails the wait");
    let refusal = err.downcast_ref::<tplus_client::WsRequestError>().unwrap();
    assert_eq!(
        (refusal.request_id.as_str(), refusal.error.code.as_str()),
        ("rs-2", "UNAUTHORIZED")
    );
    assert!(kept(&mut stream).is_empty());

    drop(stream);
    server.finish().await.unwrap();
}

/// An `orders` subscription event on `/stream`: no `request_id`.
fn orders_event() -> Message {
    support::envelope(
        "event",
        Some("orders"),
        None,
        Some(serde_json::json!({"Created": {"order_id": "someone-elses"}})),
        None,
    )
}

/// The `(type, channel, request_id)` of a frame.
fn frame_key(frame: &shared_messages::WsEnvelope) -> (&str, Option<&str>, Option<&str>) {
    (
        frame.r#type.as_str(),
        frame.channel.as_deref(),
        frame.request_id.as_deref(),
    )
}

/// On `/stream` (opened with `connect_stream`), `create_order_wait_ack` settles on
/// its own `control` replies; the welcome and an `orders` subscription event (no
/// `request_id`) read meanwhile stay readable through `next_frame`.
#[tokio::test]
async fn test_stream_wait_ack_keeps_interleaved_events() {
    let user = User::random();
    let order = sample_order(&user, "order-a", AssetIdentifier::Index(7));
    let (server, client, mut stream) = support::stream_socket(
        &user,
        vec![
            support::stream_welcome(),
            submitted("rs-1"),
            orders_event(),
            event_of("rs-1", create_response(&order, CreateOrderStatus::Received)),
        ],
        1,
    )
    .await;

    client
        .create_order_wait_ack(&order, &user, &mut stream, Duration::from_secs(5))
        .await
        .expect("the create's own replies on /stream settle it");

    let mut read = Vec::new();
    for _ in 0..2 {
        read.push(stream.next_frame().await.unwrap().unwrap());
    }
    assert_eq!(
        read.iter().map(frame_key).collect::<Vec<_>>(),
        vec![
            ("welcome", Some("control"), None),
            ("event", Some("orders"), None),
        ]
    );
    assert!(stream.take_kept_frames().is_empty());

    drop(stream);
    let capture = server.finish().await.unwrap();
    assert_eq!(capture.path, "stream");
}

/// Requests sent with the `*_send` methods are in flight together, and
/// `next_message` hands out every frame decoded: each reply with the `request_id` that
/// matches it to its request, channel events, connection errors, and what it cannot
/// decode as `Unknown`.
#[tokio::test]
async fn test_stream_sends_without_waiting_and_reads_typed_replies() {
    use tplus_client::{ObResponse, OrderEvent, StreamEvent, StreamMessage};

    let user = User::random();
    let a = sample_order(&user, "order-a", AssetIdentifier::Index(7));
    let b = sample_order(&user, "order-b", AssetIdentifier::Index(7));
    let create_failed = OrderEvent::CreateFailed {
        order_id: b.order_id.clone(),
        user_id: "user".to_string(),
        asset_id: AssetIdentifier::Index(7),
        reason: OrderFailureReason::WouldCross,
    };
    let (server, client, mut stream) = support::stream_socket(
        &user,
        vec![
            support::stream_welcome(),
            submitted("rs-1"),
            refusal("rs-2", "RATE_LIMITED", true),
            support::envelope(
                "event",
                Some("orders"),
                None,
                Some(serde_json::to_value(&create_failed).unwrap()),
                None,
            ),
            event_of("rs-1", create_response(&a, CreateOrderStatus::Received)),
            submitted("rs-3"),
            orders_event(),
            support::envelope(
                "error",
                Some("orders"),
                None,
                None,
                Some(serde_json::json!({"code": "RESYNC_REQUIRED", "message": "lagged", "retryable": true})),
            ),
        ],
        3,
    )
    .await;

    assert_eq!(
        client
            .create_order_send(&a, &user, &mut stream)
            .await
            .unwrap(),
        "rs-1"
    );
    assert_eq!(
        client
            .create_order_send(&b, &user, &mut stream)
            .await
            .unwrap(),
        "rs-2"
    );
    assert_eq!(
        client
            .cancel_orders_send(std::slice::from_ref(&a.order_id), &mut stream)
            .await
            .unwrap(),
        "rs-3"
    );

    let mut messages = Vec::new();
    for _ in 0..8 {
        messages.push(stream.next_message().await.unwrap().unwrap());
    }
    assert!(matches!(messages[0], StreamMessage::Welcome));
    assert!(
        matches!(&messages[1], StreamMessage::Submitted { request_id } if request_id == "rs-1")
    );
    assert!(matches!(
        &messages[2],
        StreamMessage::Error { request_id: Some(id), error, .. }
            if id == "rs-2" && error.code == "RATE_LIMITED"
    ));
    assert!(matches!(
        &messages[3],
        StreamMessage::Event(StreamEvent::Order(OrderEvent::CreateFailed { order_id, .. }))
            if *order_id == b.order_id
    ));
    assert!(matches!(
        &messages[4],
        StreamMessage::OrderResponse {
            request_id,
            response: ObResponse::CreateOrderResponse { response, .. },
        } if request_id == "rs-1"
            && response.order_id == a.order_id
            && response.status == CreateOrderStatus::Received
    ));
    assert_eq!(messages[5].request_id(), Some("rs-3"));
    assert!(
        matches!(&messages[6], StreamMessage::Unknown(frame) if frame.channel.as_deref() == Some("orders"))
    );
    assert!(matches!(
        &messages[7],
        StreamMessage::Error { request_id: None, channel: Some(channel), error }
            if channel == "orders" && error.code == "RESYNC_REQUIRED"
    ));

    drop(stream);
    let capture = server.finish().await.unwrap();
    let sent: Vec<serde_json::Value> = capture
        .received
        .iter()
        .map(|frame| serde_json::from_str(frame.to_text().unwrap()).unwrap())
        .collect();
    assert_eq!(
        sent.iter()
            .map(|frame| frame["request_id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["rs-1", "rs-2", "rs-3"]
    );
    assert!(sent[0]["data"]["CreateOrderRequest"].is_object());
    assert!(sent[1]["data"]["CreateOrderRequest"].is_object());
    assert_eq!(
        sent[2]["data"]["BatchCancelRequest"]["order_ids"],
        serde_json::json!([a.order_id])
    );
}

/// `subscribe` and `unsubscribe` send a `StreamRequest` in a `{"request_id", "data"}`
/// frame and return the subscriptions confirmed by their own `stream` ack, keeping the
/// events read meanwhile; the error envelope sent in place of the ack fails them with
/// a `WsRequestError`.
#[tokio::test]
async fn test_stream_subscribe_returns_the_confirmed_subscriptions() {
    let user = User::random();
    let (server, _client, mut stream) = support::stream_socket(
        &user,
        vec![
            support::stream_welcome(),
            orders_event(),
            support::envelope(
                "ack",
                Some("stream"),
                Some("rs-1"),
                Some(serde_json::json!({"subscriptions": ["orders", "positions"]})),
                None,
            ),
            support::envelope(
                "error",
                Some("stream"),
                Some("rs-2"),
                None,
                Some(serde_json::json!({
                    "code": "WRONG_AUTHORIZATION",
                    "message": "the aggregated intent stream is restricted to market makers",
                    "retryable": false
                })),
            ),
            support::envelope(
                "ack",
                Some("stream"),
                Some("rs-3"),
                Some(serde_json::json!({"subscriptions": ["positions"]})),
                None,
            ),
        ],
        3,
    )
    .await;

    let confirmed = stream
        .subscribe(
            &[StreamChannel::Orders, StreamChannel::Positions],
            Duration::from_secs(5),
        )
        .await
        .expect("the subscription ack settles it");
    assert_eq!(
        confirmed.subscriptions,
        vec![StreamChannel::Orders, StreamChannel::Positions]
    );

    let err = stream
        .subscribe(&[StreamChannel::Intent], Duration::from_secs(5))
        .await
        .expect_err("the error envelope fails it");
    let refusal = err.downcast_ref::<tplus_client::WsRequestError>().unwrap();
    assert_eq!(
        (refusal.request_id.as_str(), refusal.error.code.as_str()),
        ("rs-2", "WRONG_AUTHORIZATION")
    );

    let left = stream
        .unsubscribe(&[StreamChannel::Orders], Duration::from_secs(5))
        .await
        .expect("the unsubscription ack settles it");
    assert_eq!(left.subscriptions, vec![StreamChannel::Positions]);

    let kept: Vec<_> = stream.take_kept_frames();
    assert_eq!(
        kept.iter().map(frame_key).collect::<Vec<_>>(),
        vec![
            ("welcome", Some("control"), None),
            ("event", Some("orders"), None)
        ]
    );

    drop(stream);
    let capture = server.finish().await.unwrap();
    let sent: Vec<serde_json::Value> = capture
        .received
        .iter()
        .map(|frame| serde_json::from_str(frame.to_text().unwrap()).unwrap())
        .collect();
    assert_eq!(
        sent,
        vec![
            serde_json::json!({"request_id": "rs-1", "data": {"subscribe": {"channels": ["orders", "positions"]}}}),
            serde_json::json!({"request_id": "rs-2", "data": {"subscribe": {"channels": ["intent"]}}}),
            serde_json::json!({"request_id": "rs-3", "data": {"unsubscribe": {"channels": ["orders"]}}}),
        ]
    );
}

fn order_ids(ids: &[&str]) -> Vec<UserOrderId> {
    ids.iter()
        .map(|id| UserOrderId::from_str(id).expect("valid order id"))
        .collect()
}

/// `arm_cancel_all_after_wait_ack` sends the countdown in a `tplus.ws.v1` envelope and
/// settles on its own ack, keeping an earlier request's unread ack.
#[tokio::test]
async fn test_arm_cancel_all_after_wait_ack_settles_on_its_own_ack() {
    let user = User::random();
    let (server, client, mut stream) =
        support::stream_socket(&user, vec![submitted("rs-1"), submitted("rs-2")], 2).await;

    let earlier = BulkCancelRequest::CancelAllOrdersRequest {
        max_ts: None,
        sub_account: None,
    };
    stream.send_request(&earlier).await.unwrap();
    let request_id = client
        .arm_cancel_all_after_wait_ack(2, 0, &mut stream, Duration::from_secs(5))
        .await
        .expect("its submitted ack should complete the wait");
    assert_eq!(request_id, "rs-2");
    assert_eq!(kept(&mut stream), vec![kept_frame("ack", Some("rs-1"))]);

    drop(stream);
    let capture = server.finish().await.unwrap();
    let sent: serde_json::Value =
        serde_json::from_str(capture.received[1].to_text().unwrap()).unwrap();
    assert_eq!(
        sent,
        serde_json::json!({"request_id": "rs-2", "data": {"CancelAllAfterRequest": {"sub_account": 2, "timeout_ms": 0}}})
    );
}

/// A refused countdown fails `arm_cancel_all_after_wait_ack` with the OMS's error code.
#[tokio::test]
async fn test_arm_cancel_all_after_wait_ack_errors_on_its_refusal() {
    let user = User::random();
    let (server, client, mut stream) =
        support::stream_socket(&user, vec![refusal("rs-1", "INVALID_REQUEST", false)], 1).await;

    let err = client
        .arm_cancel_all_after_wait_ack(2, 1_000, &mut stream, Duration::from_secs(5))
        .await
        .expect_err("a refusal must fail the wait");
    assert!(err.to_string().contains("INVALID_REQUEST"), "{err}");
    let refusal = err.downcast_ref::<tplus_client::WsRequestError>().unwrap();
    assert_eq!(refusal.request_id, "rs-1");

    drop(stream);
    let _ = server.finish().await;
}

/// `cancel_orders_wait_ack` must reject an empty or repeated-id batch locally, without
/// ever sending a frame.
#[tokio::test]
async fn test_cancel_orders_rejects_empty_and_duplicate_batches_locally() {
    let user = User::random();
    let dup = order_ids(&["oid_1", "oid_2", "oid_1"]);

    let (server, client, mut stream) = support::stream_socket(&user, vec![], 0).await;
    let err = client
        .cancel_orders_wait_ack(&[], &mut stream, Duration::from_millis(50))
        .await
        .expect_err("empty batch must be rejected locally");
    assert!(err.to_string().contains("at least one order id"), "{err}");
    let err = client
        .cancel_orders_wait_ack(&dup, &mut stream, Duration::from_millis(50))
        .await
        .expect_err("repeated id must be rejected locally");
    assert!(
        err.to_string().contains("duplicate order id oid_1"),
        "{err}"
    );
    drop(stream);
    let capture = server
        .finish()
        .await
        .expect("connection should satisfy the scripted expectations");
    assert!(
        capture.received.is_empty(),
        "no frame should have been sent for a locally-rejected batch: {:?}",
        capture.received
    );
}

/// `cancel_orders_wait_ack` sends the batch cancel in a `tplus.ws.v1` envelope and
/// returns its `request_id` on the `submitted` ack carrying it. The frames read
/// before the ack (the welcome, and the request's own `CancelOrderResponse` event)
/// are kept for `next_frame`; a non-envelope text frame is skipped.
#[tokio::test]
async fn test_cancel_orders_wait_ack_keeps_other_frames_until_its_submitted_ack() {
    let user = User::random();
    let cancel_response = serde_json::json!({"CancelOrderResponse":{"response":{"order_id":"oid_1","status":"Received","reason":null},"asset_id":{"Index":1},"initial_receive_timestamp_ns":null}});
    let (server, client, mut stream) = support::stream_socket(
        &user,
        vec![
            support::control_envelope("welcome", None, Some(serde_json::json!({})), None),
            support::control_envelope("event", Some("rs-1"), Some(cancel_response.clone()), None),
            Message::Text("Could not propagate request".into()),
            support::control_envelope(
                "ack",
                Some("rs-1"),
                Some(serde_json::json!({"request": {"status": "submitted"}})),
                None,
            ),
        ],
        1,
    )
    .await;

    let request_id = client
        .cancel_orders_wait_ack(
            &order_ids(&["oid_1", "oid_2"]),
            &mut stream,
            Duration::from_secs(5),
        )
        .await
        .expect("submitted ack should complete the wait");
    assert_eq!(request_id, "rs-1");

    let welcome = stream.next_frame().await.unwrap().unwrap();
    assert_eq!(welcome.r#type, "welcome");
    let event = stream.next_frame().await.unwrap().unwrap();
    assert_eq!(
        (event.r#type.as_str(), event.request_id.as_deref()),
        ("event", Some("rs-1"))
    );
    let data: serde_json::Value = serde_json::from_str(event.data.unwrap().get()).unwrap();
    assert_eq!(data, cancel_response);

    drop(stream);
    let capture = server
        .finish()
        .await
        .expect("connection should satisfy the scripted expectations");
    assert_eq!(capture.received.len(), 1, "exactly one frame must be sent");
    let sent: serde_json::Value =
        serde_json::from_str(capture.received[0].to_text().unwrap()).unwrap();
    assert_eq!(
        sent,
        serde_json::json!({"request_id": "rs-1", "data": {"BatchCancelRequest": {"order_ids": ["oid_1", "oid_2"]}}})
    );
}

/// An error envelope carrying the request's id (a refusal, rate limiting or load
/// shedding) fails `cancel_orders_wait_ack` at once with a `WsRequestError`.
#[tokio::test]
async fn test_cancel_orders_wait_ack_errors_on_its_error_envelope() {
    for (code, retryable) in [
        ("INVALID_REQUEST", false),
        ("RATE_LIMITED", true),
        ("SERVER_BUSY", true),
    ] {
        let user = User::random();
        let error = serde_json::json!({
            "code": code, "message": "refused", "details": {"retry_after_ms": 250},
            "retryable": retryable
        });
        let (server, client, mut stream) = support::stream_socket(
            &user,
            vec![support::control_envelope(
                "error",
                Some("rs-1"),
                None,
                Some(error),
            )],
            1,
        )
        .await;

        let started = std::time::Instant::now();
        let err = client
            .cancel_orders_wait_ack(&order_ids(&["oid_1"]), &mut stream, Duration::from_secs(5))
            .await
            .expect_err("the error envelope must fail the wait");
        assert!(err.to_string().contains(code), "{code}: {err}");
        let refusal = err.downcast_ref::<tplus_client::WsRequestError>().unwrap();
        assert_eq!(
            (refusal.request_id.as_str(), refusal.error.retryable),
            ("rs-1", Some(retryable))
        );
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "must fail fast, not wait out the timeout"
        );

        drop(stream);
        server
            .finish()
            .await
            .expect("connection should satisfy the scripted expectations");
    }
}

/// With no ack at all, `cancel_orders_wait_ack` fails once `ack_timeout` expires.
#[tokio::test]
async fn test_cancel_orders_wait_ack_times_out_without_ack() {
    let user = User::random();
    // `read_frames: 2` keeps the fake server's socket open past the client's
    // timeout; with 1 it would drop the connection right after the cancel frame.
    let (server, client, mut stream) = support::stream_socket(&user, vec![], 2).await;

    let err = client
        .cancel_orders_wait_ack(
            &order_ids(&["oid_1"]),
            &mut stream,
            Duration::from_millis(100),
        )
        .await
        .expect_err("missing ack must time out");
    assert!(err.to_string().contains("Timed out"), "{err}");

    // As in the batch-create timeout test: a client-side timeout just drops the
    // socket, so the fake server may see a connection reset; don't assert on
    // `finish()` here.
    drop(stream);
    let _ = server.finish().await;
}

/// The earlier request's unread `submitted` ack is not the cancel-all's: a cancel-all
/// refused with `SUB_ACCOUNT_NOT_FOUND` fails, and the earlier ack stays readable.
#[tokio::test]
async fn test_cancel_all_wait_ack_reports_its_refusal_past_an_earlier_unread_ack() {
    let user = User::random();
    let (server, client, mut stream) = support::stream_socket(
        &user,
        vec![
            support::control_envelope(
                "ack",
                Some("rs-1"),
                Some(serde_json::json!({"request": {"status": "submitted"}})),
                None,
            ),
            support::control_envelope(
                "error",
                Some("rs-2"),
                None,
                Some(serde_json::json!({
                    "code": "SUB_ACCOUNT_NOT_FOUND", "message": "Sub-account not found",
                    "retryable": false
                })),
            ),
        ],
        2,
    )
    .await;

    let earlier = BulkCancelRequest::CancelAllOrdersRequest {
        max_ts: None,
        sub_account: None,
    };
    assert_eq!(stream.send_request(&earlier).await.unwrap(), "rs-1");
    let options = tplus_client::CancelAllOrdersOptions {
        sub_account: Some(9),
        ..Default::default()
    };
    let err = client
        .cancel_all_orders_wait_ack(&options, &mut stream, Duration::from_secs(5))
        .await
        .expect_err("the refusal of the cancel-all must fail it");
    assert!(err.to_string().contains("SUB_ACCOUNT_NOT_FOUND"), "{err}");
    let refusal = err.downcast_ref::<tplus_client::WsRequestError>().unwrap();
    assert_eq!(refusal.request_id, "rs-2");

    let kept = stream.next_frame().await.unwrap().unwrap();
    assert_eq!(
        (kept.r#type.as_str(), kept.request_id.as_deref()),
        ("ack", Some("rs-1"))
    );

    drop(stream);
    let capture = server.finish().await.unwrap();
    let sent: serde_json::Value =
        serde_json::from_str(capture.received[1].to_text().unwrap()).unwrap();
    assert_eq!(
        sent,
        serde_json::json!({"request_id": "rs-2", "data": {"CancelAllOrdersRequest": {"max_ts": null, "sub_account": 9}}})
    );
}

/// The reverse: an earlier request's unread error, and an id-less load-shedding
/// error, are not the cancel-all's, which succeeds on its own ack; both errors stay
/// readable.
#[tokio::test]
async fn test_cancel_all_wait_ack_does_not_take_an_earlier_error_as_its_own() {
    let user = User::random();
    let (server, client, mut stream) = support::stream_socket(
        &user,
        vec![
            support::control_envelope(
                "error",
                Some("rs-1"),
                None,
                Some(serde_json::json!({
                    "code": "SUB_ACCOUNT_NOT_FOUND", "message": "Sub-account not found",
                    "retryable": false
                })),
            ),
            support::control_envelope(
                "error",
                None,
                None,
                Some(serde_json::json!({
                    "code": "SERVER_BUSY", "message": "OMS is temporarily overloaded",
                    "retryable": true
                })),
            ),
            support::control_envelope(
                "ack",
                Some("rs-2"),
                Some(serde_json::json!({"request": {"status": "submitted"}})),
                None,
            ),
        ],
        2,
    )
    .await;

    let earlier = BulkCancelRequest::CancelAllOrdersRequest {
        max_ts: None,
        sub_account: None,
    };
    stream.send_request(&earlier).await.unwrap();
    let request_id = client
        .cancel_all_orders_wait_ack(
            &tplus_client::CancelAllOrdersOptions::default(),
            &mut stream,
            Duration::from_secs(5),
        )
        .await
        .expect("only the cancel-all's own ack settles it");
    assert_eq!(request_id, "rs-2");

    for expected in [Some("rs-1"), None] {
        let kept = stream.next_frame().await.unwrap().unwrap();
        assert_eq!(
            (kept.r#type.as_str(), kept.request_id.as_deref()),
            ("error", expected)
        );
    }

    drop(stream);
    server.finish().await.unwrap();
}

#[tokio::test]
async fn test_user_events_channel_decodes_transfer_fill_remainder_and_signature_hint() {
    use orderbook_messages::AssetAddress;
    use orderbook_messages::events::UserActivityEvent;
    use shared_messages::ChainId;
    let user = User::random();
    let token = AssetAddress::new([1; 32], ChainId::evm(1));
    let frames = vec![
        serde_json::json!({"SubAccountAssetTransferred": {
            "user": user.inner, "source_sub_account_index": 2, "target_sub_account_index": 0,
            "nonce": 3, "debited": {"Canonical": {"asset": 2, "amount": "4"}},
            "credited": {"Token": {"asset": token, "amount": "8"}},
            "redemption": {"filled_principal": "4", "remaining_principal": "6"},
            "timestamp_ns": 10
        }}),
        serde_json::json!({"TransferRemainderEnded": {
            "user": user.inner, "source_sub_account_index": 2, "token": token, "nonce": 3,
            "progress": {"filled_principal": "4", "remaining_principal": "6"},
            "reason": "Cancelled", "timestamp_ns": 11
        }}),
        serde_json::json!({"WithdrawalSignatureAvailable": {
            "user": user.inner, "asset": "01".repeat(32), "amount": "8", "chain_id": ChainId::evm(1),
            "withdrawal_nonce": 3, "valid_until_secs": 123, "timestamp_ns": 12
        }}),
    ];
    let (server, _client, mut stream) = support::stream_socket(
        &user,
        frames
            .iter()
            .map(|v| support::envelope("event", Some("user-events"), None, Some(v.clone()), None))
            .collect(),
        0,
    )
    .await;
    for expected in frames {
        let frame = stream.next_frame().await.unwrap().unwrap();
        assert_eq!(frame.channel.as_deref(), Some("user-events"));
        let event: UserActivityEvent = serde_json::from_str(frame.data.unwrap().get()).unwrap();
        let decoded = serde_json::to_value(event).unwrap();
        let name = expected.as_object().unwrap().keys().next().unwrap();
        for (key, value) in expected[name].as_object().unwrap() {
            assert_eq!(&decoded[name][key], value);
        }
    }
    drop(stream);
    server.finish().await.unwrap();
}

#[tokio::test]
async fn sync_book_depth_streams_connect_under_the_market_and_its_market_maker() {
    use orderbook_messages::events::JsonPriceLevelUpdated;
    use orderbook_messages::user::UserPublicKey;
    use tplus_client::DepthTop;

    let mm_pubkey = UserPublicKey([0xa1; 32]);
    let mm_hex = "a1".repeat(32);
    let asset = AssetIdentifier::Index(7);

    let diff = serde_json::json!({
        "bids": [], "asks": [["101", "6"]], "sequence_number": 4
    });
    let (server, client) = support::authed_ws(FakeWsScript {
        expected_path: Some(format!("internal/syncdepth/diff/7/{mm_hex}")),
        frames_to_send: vec![Message::Text(diff.to_string().into())],
        close: Some((1000, "done".into())),
        ..Default::default()
    })
    .await;
    let mut stream = client
        .subscribe_sync_book_depth(asset, &mm_pubkey)
        .await
        .unwrap();
    let frame = stream.next().await.unwrap().unwrap();
    let decoded: JsonPriceLevelUpdated = serde_json::from_str(frame.to_text().unwrap()).unwrap();
    assert_eq!(decoded.sequence_number, 4);
    assert_eq!(decoded.asks[0].quantity.to_string(), "6");
    assert!(!decoded.reset && !decoded.stale);
    drop(stream);
    let capture = server.finish().await.unwrap();
    assert!(
        !capture.headers.contains_key("authorization"),
        "the stream is unauthenticated"
    );

    let top = serde_json::json!({
        "asset_id": "7", "best_bid": null,
        "best_ask": {"price": "101", "size": "6"},
        "timestamp_ns": 2_000_000, "timestamp_ms": 2,
        "book_timestamp_ns": 1_000_000, "book_timestamp_ms": 1
    });
    let (server, client) = support::authed_ws(FakeWsScript {
        expected_path: Some(format!("internal/syncdepth/top/7/{mm_hex}")),
        frames_to_send: vec![Message::Text(top.to_string().into())],
        close: Some((1000, "done".into())),
        ..Default::default()
    })
    .await;
    let mut stream = client
        .subscribe_sync_book_depth_top(asset, &mm_pubkey)
        .await
        .unwrap();
    let frame = stream.next().await.unwrap().unwrap();
    let decoded: DepthTop = serde_json::from_str(frame.to_text().unwrap()).unwrap();
    assert_eq!(decoded.asset_id, asset);
    assert!(decoded.best_bid.is_none());
    assert_eq!(decoded.best_ask.unwrap().price.to_string(), "101");
    assert_eq!(
        (decoded.book_timestamp_ns, decoded.book_timestamp_ms),
        (Some(1_000_000), Some(1))
    );
    drop(stream);
    server.finish().await.unwrap();
}

#[tokio::test]
async fn market_depth_from_snapshot_asks_for_the_book_snapshot_and_reads_both_frames() {
    use orderbook_messages::events::JsonPriceLevelUpdated;
    use orderbook_messages::market_data::MarketDepthSnapshot;

    let snapshot = serde_json::json!({
        "snapshot": true, "asks": [["101", "6"]], "bids": [["99", "1"]],
        "sequence_number": 40, "stale": true,
        "timestamp_ns": 5_000_000, "timestamp_ms": 5
    });
    let diff = serde_json::json!({
        "bids": [["99", "0"]], "asks": [], "sequence_number": 41,
        "timestamp_ns": 7_000_000, "timestamp_ms": 7
    });
    let (server, client) = support::authed_ws(FakeWsScript {
        expected_path: Some("marketdepth/diff/7".to_string()),
        frames_to_send: [snapshot, diff]
            .map(|frame| Message::Text(frame.to_string().into()))
            .to_vec(),
        close: Some((1000, "done".into())),
        ..Default::default()
    })
    .await;
    let mut stream = client
        .subscribe_market_depth_from_snapshot(AssetIdentifier::Index(7))
        .await
        .unwrap();

    let frame = stream.next().await.unwrap().unwrap();
    let frame: serde_json::Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
    assert_eq!(frame["snapshot"], true);
    let book: MarketDepthSnapshot = serde_json::from_value(frame).unwrap();
    assert_eq!(book.sequence_number, 40);
    assert!(book.stale);
    assert_eq!(
        (book.timestamp_ns, book.timestamp_ms),
        (Some(5_000_000), Some(5))
    );
    assert_eq!(book.asks.len(), 1);
    assert_eq!(book.bids.len(), 1);

    let frame = stream.next().await.unwrap().unwrap();
    let frame: serde_json::Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
    assert!(frame.get("snapshot").is_none());
    let diff: JsonPriceLevelUpdated = serde_json::from_value(frame).unwrap();
    assert_eq!(diff.sequence_number, book.sequence_number + 1);
    assert!(!diff.reset && !diff.stale);
    assert_eq!(
        (diff.timestamp_ns, diff.timestamp_ms),
        (Some(7_000_000), Some(7))
    );

    drop(stream);
    let capture = server.finish().await.unwrap();
    assert_eq!(capture.query.as_deref(), Some("snapshot=true"));
    assert!(
        !capture.headers.contains_key("authorization"),
        "the stream is unauthenticated"
    );
}

/// The typed depth socket reads the welcome, the snapshot and a diff as their own
/// frames, a ping (answered) as `Ping`, a frame of no known shape as `Unknown`, and the
/// server's close with its code. Its socket takes frames of the caller's own.
#[tokio::test]
async fn the_typed_depth_socket_reads_every_frame_kind_and_the_close_code() {
    use tplus_client::{DepthUpdate, MarketDataMessage};

    let frames = [
        serde_json::json!({"type": "subscriptions", "channels": [{"name": "depth"}], "errors": null}),
        serde_json::json!({"snapshot": true, "asks": [["101", "6"]], "bids": [], "sequence_number": 40}),
        serde_json::json!({"bids": [["99", "1"]], "asks": [], "sequence_number": 41, "stale": true}),
        serde_json::json!({"funding": 1}),
    ];
    let mut frames_to_send: Vec<_> = frames
        .map(|frame| Message::Text(frame.to_string().into()))
        .to_vec();
    frames_to_send.insert(1, Message::Ping(b"beat".to_vec().into()));
    let (server, client) = support::authed_ws(FakeWsScript {
        expected_path: Some("marketdepth/diff/7".to_string()),
        frames_to_send,
        read_frames: 2,
        close: Some((1013, "resync_required".into())),
        ..Default::default()
    })
    .await;
    let mut depth = client
        .connect_market_depth_from_snapshot(AssetIdentifier::Index(7))
        .await
        .unwrap();
    depth
        .get_mut()
        .send(Message::Text("client-frame".into()))
        .await
        .unwrap();

    let mut next = async || depth.next_message().await.unwrap().unwrap();
    assert!(matches!(next().await, MarketDataMessage::Welcome(w) if w.channels[0].name == "depth"));
    assert!(matches!(next().await, MarketDataMessage::Ping(payload) if payload == b"beat"));
    assert!(matches!(
        next().await,
        MarketDataMessage::Data(DepthUpdate::Snapshot(s)) if s.sequence_number == 40 && s.asks.len() == 1
    ));
    assert!(matches!(
        next().await,
        MarketDataMessage::Data(DepthUpdate::Diff(d))
            if d.sequence_number == 41 && d.bids.len() == 1 && d.stale
    ));
    assert!(matches!(next().await, MarketDataMessage::Unknown(text) if text == r#"{"funding":1}"#));
    assert!(matches!(
        next().await,
        MarketDataMessage::Closed { code: 1013, reason } if reason == "resync_required"
    ));
    assert!(depth.next_message().await.is_none());

    let capture = server.finish().await.unwrap();
    assert_eq!(capture.query.as_deref(), Some("snapshot=true"));
    assert_eq!(
        capture.received,
        [
            Message::Text("client-frame".into()),
            Message::Pong(b"beat".to_vec().into())
        ]
    );
}

/// The public market-data streams connect unauthenticated to their own paths.
#[tokio::test]
async fn public_market_data_streams_connect_to_their_paths() {
    let asset = AssetIdentifier::Index(7);
    for path in [
        "marketdepth/top/7",
        "ticker/ws/7",
        "tickers/ws",
        "trades/ws",
        "trades/ws/7",
    ] {
        let (server, client) = support::authed_ws(FakeWsScript {
            expected_path: Some(path.to_string()),
            close: Some((1000, "done".into())),
            ..Default::default()
        })
        .await;
        let stream = match path {
            "marketdepth/top/7" => client.subscribe_market_depth_top(asset).await,
            "ticker/ws/7" => client.subscribe_ticker(asset).await,
            "tickers/ws" => client.subscribe_tickers().await,
            "trades/ws" => client.subscribe_trades().await,
            _ => client.subscribe_trades_for_asset(asset).await,
        }
        .unwrap();
        drop(stream);
        let capture = server.finish().await.unwrap();
        assert!(!capture.headers.contains_key("authorization"), "{path}");
    }
}

fn sample_replace(order_id: &str, asset: u16) -> orderbook_messages::actions::ReplaceOrder {
    orderbook_messages::actions::ReplaceOrder {
        order_id: UserOrderId::from_str(order_id).expect("order id"),
        base_asset: AssetIdentifier::Index(asset.into()),
        timestamp_ns: 1_750_146_943_900_000_000,
        new_price_limit: 10_100,
        new_quantity: 3,
        new_trigger: None,
        book_quantity_decimals: 4,
        book_price_decimals: 2,
        protocol_version: shared_messages::PROTOCOL_VERSION,
    }
}

/// The `ReplaceOrderResponse` event of `request_id` for `replace`.
fn replace_event(
    request_id: &str,
    replace: &orderbook_messages::actions::ReplaceOrder,
    received: bool,
) -> Message {
    let response = if received {
        serde_json::json!({"order_id": replace.order_id, "status": "Received", "reason": null})
    } else {
        serde_json::json!({
            "order_id": replace.order_id, "status": "Rejected", "reason": "WouldCross",
            "code": "WOULD_CROSS", "retryable": false
        })
    };
    support::control_envelope(
        "event",
        Some(request_id),
        Some(serde_json::json!({"ReplaceOrderResponse": {
            "response": response, "asset_id": replace.base_asset,
            "initial_receive_timestamp_ns": null
        }})),
        None,
    )
}

/// The `{"request_id", "data"}` frame `index` the fake server read.
fn sent_frame(capture: &support::FakeWsCapture, index: usize) -> serde_json::Value {
    serde_json::from_str(capture.received[index].to_text().unwrap()).unwrap()
}

/// On `/stream`, `replace_order_wait_ack` sends a `ReplaceOrderRequest` in a
/// `{"request_id", "data"}` frame and settles on its own ack and `Received` response.
/// An earlier replace of the same order, sent with `replace_order_send`, has its
/// unread error and `Rejected` response kept with the welcome and an `orders` event.
#[tokio::test]
async fn test_replace_order_wait_ack_settles_on_its_own_replies() {
    let user = User::random();
    let replace = sample_replace("replace-test-order", 7);
    let (server, client, mut stream) = support::stream_socket(
        &user,
        vec![
            support::stream_welcome(),
            refusal("rs-1", "SERVER_BUSY", true),
            replace_event("rs-1", &replace, false),
            replace_event("rs-2", &replace, true),
            orders_event(),
            submitted("rs-2"),
        ],
        2,
    )
    .await;

    let earlier = client
        .replace_order_send(replace.clone(), vec![], &user, &mut stream)
        .await
        .unwrap();
    assert_eq!(earlier, "rs-1");
    client
        .replace_order_wait_ack(
            replace.clone(),
            vec![],
            &user,
            &mut stream,
            Duration::from_secs(5),
        )
        .await
        .expect("only the replace's own replies settle it");

    let mut read = Vec::new();
    for _ in 0..4 {
        read.push(stream.next_frame().await.unwrap().unwrap());
    }
    assert_eq!(
        read.iter().map(frame_key).collect::<Vec<_>>(),
        vec![
            ("welcome", Some("control"), None),
            ("error", Some("control"), Some("rs-1")),
            ("event", Some("control"), Some("rs-1")),
            ("event", Some("orders"), None),
        ]
    );
    assert!(stream.take_kept_frames().is_empty());

    drop(stream);
    let capture = server.finish().await.unwrap();
    assert_eq!(capture.path, "stream");
    for (index, request_id) in [(0, "rs-1"), (1, "rs-2")] {
        let sent = sent_frame(&capture, index);
        assert_eq!(sent["request_id"], request_id);
        let request: ObRequest = serde_json::from_value(sent["data"].clone()).unwrap();
        let ObRequest::ReplaceOrderRequest(request) = request else {
            panic!("expected a ReplaceOrderRequest, got {request:?}");
        };
        assert_eq!(
            (request.request, request.signer),
            (replace.clone(), user.inner)
        );
    }
}

/// A `Rejected` response fails `replace_order_wait_ack` with the reason; the error
/// envelope sent in place of the ack fails it at once with a `WsRequestError`.
#[tokio::test]
async fn test_replace_order_wait_ack_fails_on_its_rejection_or_error_envelope() {
    let user = User::random();
    let replace = sample_replace("replace-test-order", 7);
    let (server, client, mut stream) = support::stream_socket(
        &user,
        vec![
            replace_event("rs-1", &replace, false),
            submitted("rs-1"),
            refusal("rs-2", "UNAUTHORIZED", false),
        ],
        2,
    )
    .await;

    let err = client
        .replace_order_wait_ack(
            replace.clone(),
            vec![],
            &user,
            &mut stream,
            Duration::from_secs(5),
        )
        .await
        .expect_err("a Rejected response fails the wait");
    assert!(err.to_string().contains("Replace rejected"), "{err}");
    assert!(err.to_string().contains("WouldCross"), "{err}");

    let err = client
        .replace_order_wait_ack(replace, vec![], &user, &mut stream, Duration::from_secs(5))
        .await
        .expect_err("the error envelope fails the wait");
    let refusal = err.downcast_ref::<tplus_client::WsRequestError>().unwrap();
    assert_eq!(
        (refusal.request_id.as_str(), refusal.error.code.as_str()),
        ("rs-2", "UNAUTHORIZED")
    );
    assert!(kept(&mut stream).is_empty());

    drop(stream);
    server.finish().await.unwrap();
}

/// `batch_replace_orders_wait_ack` sends one `BatchReplaceRequest` in a
/// `{"request_id", "data"}` frame and gathers its own per-item `ReplaceOrderResponse`s,
/// which may arrive out of order and before the ack, returning one result per replace in
/// submission order: a rejected item is a successful entry. Another request's event and
/// error, and the welcome, are kept.
#[tokio::test]
async fn test_batch_replace_orders_wait_ack_gathers_per_item_results_in_order() {
    let user = User::random();
    let replace_a = sample_replace("replace-a", 1);
    let replace_b = sample_replace("replace-b", 2);
    let unrelated = sample_replace("unrelated", 9);
    let (server, client, mut stream) = support::stream_socket(
        &user,
        vec![
            support::control_envelope("welcome", None, Some(serde_json::json!({})), None),
            replace_event("rs-1", &replace_b, true),
            replace_event("rs-9", &unrelated, true),
            submitted("rs-1"),
            refusal("rs-7", "RATE_LIMITED", true),
            replace_event("rs-1", &replace_a, false),
        ],
        1,
    )
    .await;

    let results = client
        .batch_replace_orders_wait_ack(
            vec![replace_a.clone(), replace_b.clone()],
            &user,
            &mut stream,
            Duration::from_secs(5),
        )
        .await
        .expect("every item's own response settles it");

    assert_eq!(results.len(), 2);
    assert_eq!(results[0].order_id, replace_a.order_id);
    assert_eq!(
        results[0].status,
        tplus_client::ReplaceOrderStatus::Rejected
    );
    assert_eq!(results[0].reason, Some(OrderFailureReason::WouldCross));
    assert_eq!(
        results[0].code,
        Some(tplus_client::ApiErrorCode::WouldCross)
    );
    assert_eq!(results[0].retryable, Some(false));
    assert_eq!(results[1].order_id, replace_b.order_id);
    assert_eq!(
        results[1].status,
        tplus_client::ReplaceOrderStatus::Received
    );
    assert_eq!(
        (&results[1].reason, &results[1].code, results[1].retryable),
        (&None, &None, None)
    );
    assert_eq!(
        kept(&mut stream),
        vec![
            kept_frame("welcome", None),
            kept_frame("event", Some("rs-9")),
            kept_frame("error", Some("rs-7")),
        ]
    );

    drop(stream);
    let capture = server.finish().await.unwrap();
    let sent = sent_frame(&capture, 0);
    assert_eq!(sent["request_id"], "rs-1");
    let request: oms_messages::AccountControlRequest =
        serde_json::from_value(sent["data"].clone()).unwrap();
    let oms_messages::AccountControlRequest::BatchReplaceRequest(batch) = request else {
        panic!("expected a BatchReplaceRequest, got {request:?}");
    };
    let items: Vec<_> = batch
        .replaces
        .iter()
        .map(|item| (item.request.clone(), item.signer))
        .collect();
    assert_eq!(
        items,
        vec![(replace_a, user.inner), (replace_b, user.inner)]
    );
}

/// The batch's error envelope in place of its ack fails `batch_replace_orders_wait_ack`
/// and `batch_amend_orders_wait_ack` with a `WsRequestError`; an empty batch or one
/// naming an order id twice is refused before anything is sent.
#[tokio::test]
async fn test_batch_replace_and_amend_wait_ack_fail_on_their_error_envelope_or_locally() {
    let user = User::random();
    let target = TradeTarget::margin_account_spot_trade();
    let (server, client, mut stream) = support::stream_socket(
        &user,
        vec![
            refusal("rs-1", "BATCH_TOO_LARGE", false),
            refusal("rs-2", "SERVER_BUSY", true),
        ],
        2,
    )
    .await;

    let err = client
        .batch_replace_orders_wait_ack(
            vec![sample_replace("replace-a", 1)],
            &user,
            &mut stream,
            Duration::from_secs(5),
        )
        .await
        .expect_err("the batch's error envelope fails it");
    let refusal = err.downcast_ref::<tplus_client::WsRequestError>().unwrap();
    assert_eq!(
        (refusal.request_id.as_str(), refusal.error.code.as_str()),
        ("rs-1", "BATCH_TOO_LARGE")
    );
    let err = client
        .batch_amend_orders_wait_ack(
            vec![(sample_amend("amend-a"), target.clone())],
            &user,
            &mut stream,
            Duration::from_secs(5),
        )
        .await
        .expect_err("the batch's error envelope fails it");
    let refusal = err.downcast_ref::<tplus_client::WsRequestError>().unwrap();
    assert_eq!(
        (refusal.request_id.as_str(), refusal.error.code.as_str()),
        ("rs-2", "SERVER_BUSY")
    );

    let duplicate = sample_replace("replace-a", 1);
    for replaces in [vec![], vec![duplicate.clone(), duplicate]] {
        let err = client
            .batch_replace_orders_wait_ack(replaces, &user, &mut stream, Duration::from_secs(5))
            .await
            .expect_err("refused locally");
        assert!(err.to_string().starts_with("batch replace"), "{err}");
    }
    let duplicate = (sample_amend("amend-a"), target);
    for amends in [vec![], vec![duplicate.clone(), duplicate]] {
        let err = client
            .batch_amend_orders_wait_ack(amends, &user, &mut stream, Duration::from_secs(5))
            .await
            .expect_err("refused locally");
        assert!(err.to_string().starts_with("batch amend"), "{err}");
    }
    assert!(kept(&mut stream).is_empty());

    drop(stream);
    // Only the two batches that passed local validation were sent.
    let capture = server.finish().await.unwrap();
    assert_eq!(capture.received.len(), 2);
}

/// `batch_amend_orders_wait_ack` sends one `BatchAmendRequest` in a
/// `{"request_id", "data"}` frame and gathers its own per-item `AmendOrderResponse`s,
/// returning one result per amend in submission order (a rejected item is a successful
/// entry); an earlier amend's response for the same order is not its own and is kept.
#[tokio::test]
async fn test_batch_amend_orders_wait_ack_gathers_per_item_results_in_order() {
    let user = User::random();
    let target = TradeTarget::margin_account_spot_trade();
    let amend_a = sample_amend("amend-a");
    let amend_b = sample_amend("amend-b");
    let (server, client, mut stream) = support::stream_socket(
        &user,
        vec![
            amend_event("rs-5", &amend_a, true),
            amend_event("rs-1", &amend_b, false),
            submitted("rs-1"),
            submitted("rs-5"),
            amend_event("rs-1", &amend_a, true),
        ],
        1,
    )
    .await;

    let results = client
        .batch_amend_orders_wait_ack(
            vec![
                (amend_a.clone(), target.clone()),
                (amend_b.clone(), target.clone()),
            ],
            &user,
            &mut stream,
            Duration::from_secs(5),
        )
        .await
        .expect("every item's own response settles it");

    assert_eq!(results.len(), 2);
    assert_eq!(results[0].order_id, amend_a.order_id);
    assert_eq!(
        results[0].status,
        oms_messages::amend_order::AmendOrderStatus::Received
    );
    assert_eq!(results[0].reason, None);
    assert_eq!(results[1].order_id, amend_b.order_id);
    assert_eq!(
        results[1].status,
        oms_messages::amend_order::AmendOrderStatus::Rejected
    );
    assert_eq!(results[1].reason, Some(OrderFailureReason::InvalidOrder));
    assert_eq!(
        results[1].code,
        Some(tplus_client::ApiErrorCode::InvalidOrder)
    );
    assert_eq!(results[1].retryable, Some(false));
    assert_eq!(
        kept(&mut stream),
        vec![
            kept_frame("event", Some("rs-5")),
            kept_frame("ack", Some("rs-5"))
        ]
    );

    drop(stream);
    let capture = server.finish().await.unwrap();
    let sent = sent_frame(&capture, 0);
    assert_eq!(sent["request_id"], "rs-1");
    let request: oms_messages::AccountControlRequest =
        serde_json::from_value(sent["data"].clone()).unwrap();
    let oms_messages::AccountControlRequest::BatchAmendRequest(batch) = request else {
        panic!("expected a BatchAmendRequest, got {request:?}");
    };
    let items: Vec<_> = batch
        .amends
        .into_iter()
        .map(|item| (item.request, item.target, item.user_id))
        .collect();
    assert_eq!(
        items,
        vec![
            (amend_a, target.clone(), user.inner),
            (amend_b, target, user.inner)
        ]
    );
}

fn sample_clear_position(
    user: &User,
) -> orderbook_messages::user_requests::ClearPositionRequestInner {
    orderbook_messages::user_requests::ClearPositionRequestInner {
        user: user.inner,
        account: orderbook_messages::account_index::TradingAccountIndex::DEFAULT,
        asset: 7,
        nonce: 11,
    }
}

/// The `ClearPositionResponse` event of `request_id`.
fn clear_position_event(request_id: &str) -> Message {
    support::control_envelope(
        "event",
        Some(request_id),
        Some(serde_json::json!({"ClearPositionResponse": {
            "success": true, "failure_reason": null
        }})),
        None,
    )
}

/// `clear_position_wait_ack` sends a signed `ClearPositionRequest` in a
/// `{"request_id", "data"}` frame and settles on its own ack and `ClearPositionResponse`;
/// another request's error and clear-position outcome read meanwhile are kept.
#[tokio::test]
async fn test_clear_position_wait_ack_settles_on_its_ack_and_outcome() {
    let user = User::random();
    let inner = sample_clear_position(&user);
    let (server, client, mut stream) = support::stream_socket(
        &user,
        vec![
            refusal("rs-9", "CE_REJECTED", false),
            submitted("rs-1"),
            clear_position_event("rs-8"),
            clear_position_event("rs-1"),
        ],
        1,
    )
    .await;

    client
        .clear_position_wait_ack(inner.clone(), &user, &mut stream, Duration::from_secs(5))
        .await
        .expect("its own ack and outcome settle it");
    assert_eq!(
        kept(&mut stream),
        vec![
            kept_frame("error", Some("rs-9")),
            kept_frame("event", Some("rs-8"))
        ]
    );

    drop(stream);
    let capture = server.finish().await.unwrap();
    let sent = sent_frame(&capture, 0);
    assert_eq!(sent["request_id"], "rs-1");
    let request: oms_messages::AccountControlRequest =
        serde_json::from_value(sent["data"].clone()).unwrap();
    let oms_messages::AccountControlRequest::ClearPositionRequest(request) = request else {
        panic!("expected a ClearPositionRequest, got {request:?}");
    };
    assert_eq!(request.inner, inner);
    user.inner
        .verify(
            &tplus_client::signing_payload(&inner).unwrap(),
            &request.signature,
        )
        .unwrap();
}

/// A failed clear (the error envelope the OMS sends after the ack) and a refusal in place
/// of the ack fail `clear_position_wait_ack` with a `WsRequestError`.
#[tokio::test]
async fn test_clear_position_wait_ack_fails_on_its_error_envelope() {
    let user = User::random();
    let (server, client, mut stream) = support::stream_socket(
        &user,
        vec![
            submitted("rs-1"),
            refusal("rs-1", "CE_REJECTED", false),
            refusal("rs-2", "UNAUTHORIZED", false),
        ],
        2,
    )
    .await;

    for expected in [("rs-1", "CE_REJECTED"), ("rs-2", "UNAUTHORIZED")] {
        let err = client
            .clear_position_wait_ack(
                sample_clear_position(&user),
                &user,
                &mut stream,
                Duration::from_secs(5),
            )
            .await
            .expect_err("its error envelope fails it");
        let refusal = err.downcast_ref::<tplus_client::WsRequestError>().unwrap();
        assert_eq!(
            (refusal.request_id.as_str(), refusal.error.code.as_str()),
            expected
        );
    }
    assert!(kept(&mut stream).is_empty());

    drop(stream);
    server.finish().await.unwrap();
}

/// `report_intent_wait_ack` sends an `IntentRequest` in a `{"request_id", "data"}` frame
/// and returns on its own `submitted` ack, keeping another request's ack; an invalid
/// report's `INVALID_REQUEST` error envelope fails it with a `WsRequestError`.
#[tokio::test]
async fn test_report_intent_wait_ack_settles_on_its_own_ack_or_error() {
    let user = User::random();
    let report = oms_messages::IntentReport {
        asset_id: AssetIdentifier::Index(7),
        watching: true,
        quantity: rust_decimal::Decimal::ONE,
    };
    let (server, client, mut stream) = support::stream_socket(
        &user,
        vec![
            submitted("rs-9"),
            submitted("rs-1"),
            refusal("rs-2", "INVALID_REQUEST", false),
        ],
        2,
    )
    .await;

    let request_id = client
        .report_intent_wait_ack(&report, &mut stream, Duration::from_secs(5))
        .await
        .expect("its own ack settles it");
    assert_eq!(request_id, "rs-1");
    let err = client
        .report_intent_wait_ack(&report, &mut stream, Duration::from_secs(5))
        .await
        .expect_err("its error envelope fails it");
    let refusal = err.downcast_ref::<tplus_client::WsRequestError>().unwrap();
    assert_eq!(
        (refusal.request_id.as_str(), refusal.error.code.as_str()),
        ("rs-2", "INVALID_REQUEST")
    );
    assert_eq!(kept(&mut stream), vec![kept_frame("ack", Some("rs-9"))]);

    drop(stream);
    let capture = server.finish().await.unwrap();
    for (index, request_id) in [(0, "rs-1"), (1, "rs-2")] {
        let sent = sent_frame(&capture, index);
        assert_eq!(sent["request_id"], request_id);
        let request: oms_messages::AccountControlRequest =
            serde_json::from_value(sent["data"].clone()).unwrap();
        let oms_messages::AccountControlRequest::IntentRequest(sent) = request else {
            panic!("expected an IntentRequest, got {request:?}");
        };
        assert_eq!(sent, report);
    }
}
