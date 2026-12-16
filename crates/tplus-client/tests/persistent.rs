//! Persistent `/stream` connections against a scripted local server:
//! reconnect, resubscribe, keepalive, timeouts and in-flight request failure.
mod support;

use futures::future::BoxFuture;
use futures_util::{SinkExt, StreamExt};
use oms_messages::StreamChannel;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tplus_client::{
    CancelAllOrdersOptions, ClosedBeforeState, ConnectionEvent, ConnectionLost, ConnectionState,
    InvalidPersistentConfig, KeepalivePolicy, NotConnected, PersistentEvent, PersistentSocket,
    PersistentWsConfig, QueueFull, ReconnectPolicy, RequestTimedOut, TplusWsClient,
};
use url::Url;

type Ws = WebSocketStream<TcpStream>;
type Handler = Box<dyn FnOnce(Ws, String) -> BoxFuture<'static, ()> + Send>;

/// What the scripted server does with one incoming connection.
enum Conn {
    /// Complete the WebSocket handshake and hand the socket to the handler.
    Ws(Handler),
    /// Close the TCP connection at once, failing the handshake.
    Refuse,
    /// Accept the TCP connection and never answer the handshake.
    Hang,
    /// Accept the TCP connection, report it, and answer the handshake only once
    /// released.
    Held {
        accepted: tokio::sync::oneshot::Sender<()>,
        release: tokio::sync::oneshot::Receiver<()>,
        handler: Handler,
    },
}

fn ws(handler: Handler) -> Conn {
    Conn::Ws(handler)
}

/// Serve one connection per entry, in order, echoing the offered subprotocol. Each
/// handler gets the socket and the path it was opened on.
async fn server(conns: Vec<Conn>) -> Url {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!("ws://{}", listener.local_addr().unwrap())).unwrap();
    tokio::spawn(async move {
        for conn in conns {
            let (stream, _) = listener.accept().await.unwrap();
            let handler = match conn {
                Conn::Ws(handler) => handler,
                Conn::Held {
                    accepted,
                    release,
                    handler,
                } => {
                    accepted.send(()).unwrap();
                    let _ = release.await;
                    handler
                }
                Conn::Refuse => {
                    drop(stream);
                    continue;
                }
                Conn::Hang => {
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_secs(30)).await;
                        drop(stream);
                    });
                    continue;
                }
            };
            let mut path = String::new();
            let Ok(ws) = tokio_tungstenite::accept_hdr_async(
                stream,
                |request: &Request, mut response: Response| {
                    path = request.uri().path().to_string();
                    if let Some(protocol) = request.headers().get("sec-websocket-protocol") {
                        response
                            .headers_mut()
                            .insert("sec-websocket-protocol", protocol.clone());
                    }
                    Ok(response)
                },
            )
            .await
            else {
                // The client gave up on the handshake.
                continue;
            };
            tokio::spawn(handler(ws, path));
        }
    });
    url
}

/// [`server`] on a runtime of its own thread, so it runs while the test's runtime is
/// held.
fn server_on_own_thread(conns: Vec<Conn>) -> Url {
    let (url_tx, url_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async move {
            url_tx.send(server(conns).await).unwrap();
            std::future::pending::<()>().await
        });
    });
    url_rx.recv().unwrap()
}

fn client(url: Url) -> TplusWsClient {
    support::ensure_crypto_provider();
    let mut client = TplusWsClient::local(url);
    client.set_auth_token(support::test_auth_token());
    client
}

fn fast_config() -> PersistentWsConfig {
    PersistentWsConfig {
        reconnect: ReconnectPolicy {
            initial_delay: Duration::from_millis(10),
            max_delay: Duration::from_millis(50),
            jitter: 0.0,
            max_attempts: Some(20),
            stable_after: Duration::ZERO,
        },
        keepalive: KeepalivePolicy::default(),
        request_timeout: Duration::from_secs(5),
        connect_timeout: Duration::from_secs(5),
        write_capacity: 1024,
    }
}

fn error_envelope(request_id: &str, code: &str) -> Message {
    Message::Text(
        serde_json::json!({
            "type": "error", "channel": "stream", "request_id": request_id,
            "timestamp_ns": 1, "data": null,
            "error": {"code": code, "message": "refused", "retryable": false}
        })
        .to_string()
        .into(),
    )
}

fn envelope(kind: &str, request_id: Option<&str>, data: serde_json::Value) -> Message {
    Message::Text(
        serde_json::json!({
            "type": kind, "channel": "stream", "request_id": request_id,
            "timestamp_ns": 1, "data": data, "error": null
        })
        .to_string()
        .into(),
    )
}

async fn next_text(ws: &mut Ws) -> serde_json::Value {
    loop {
        match ws.next().await.unwrap().unwrap() {
            Message::Text(text) => return serde_json::from_str(text.as_str()).unwrap(),
            Message::Close(_) => panic!("closed while a frame was expected"),
            _ => {}
        }
    }
}

/// The connection events, skipping frames, until `stop` matches one.
async fn events_until(
    socket: &mut PersistentSocket,
    mut stop: impl FnMut(&ConnectionEvent) -> bool,
) -> Vec<ConnectionEvent> {
    let mut seen = Vec::new();
    loop {
        let event = tokio::time::timeout(Duration::from_secs(5), socket.next_event())
            .await
            .expect("an event in time")
            .expect("the connection is open");
        if let PersistentEvent::Connection(event) = event {
            let done = stop(&event);
            seen.push(event);
            if done {
                return seen;
            }
        }
    }
}

#[tokio::test]
async fn a_dropped_stream_reconnects_and_subscribes_again() {
    let first: Handler = Box::new(|mut ws, path| {
        Box::pin(async move {
            assert_eq!(path, "/stream");
            let subscribe = next_text(&mut ws).await;
            assert_eq!(
                subscribe["data"]["subscribe"]["channels"],
                serde_json::json!(["orders"])
            );
            let id = subscribe["request_id"].as_str().unwrap().to_string();
            ws.send(envelope(
                "ack",
                Some(&id),
                serde_json::json!({"subscriptions": ["orders"]}),
            ))
            .await
            .unwrap();
            // The server goes away without a close frame.
            drop(ws);
        })
    });
    let second: Handler = Box::new(|mut ws, _| {
        Box::pin(async move {
            let subscribe = next_text(&mut ws).await;
            assert_eq!(
                subscribe["data"]["subscribe"]["channels"],
                serde_json::json!(["orders"])
            );
            let id = subscribe["request_id"].as_str().unwrap().to_string();
            ws.send(envelope(
                "ack",
                Some(&id),
                serde_json::json!({"subscriptions": ["orders"]}),
            ))
            .await
            .unwrap();
            ws.send(envelope("event", None, serde_json::json!({"seq": 2})))
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_secs(5)).await;
        })
    });
    let url = server(vec![ws(first), ws(second)]).await;
    let user = orderbook_messages::user::User::random();
    let mut stream = client(url)
        .connect_persistent_stream(&user, fast_config())
        .await
        .unwrap();

    assert_eq!(
        stream.subscribe(&[StreamChannel::Orders]).await.unwrap(),
        vec![StreamChannel::Orders]
    );
    let events = events_until(&mut stream, |event| {
        matches!(event, ConnectionEvent::Reconnected { .. })
    })
    .await;
    assert!(matches!(events[0], ConnectionEvent::Connected));
    assert!(
        events
            .iter()
            .any(|event| matches!(event, ConnectionEvent::Disconnected { .. }))
    );
    assert_eq!(
        events.last(),
        Some(&ConnectionEvent::Reconnected {
            resubscribed: vec![StreamChannel::Orders]
        })
    );
    assert_eq!(stream.subscriptions(), vec![StreamChannel::Orders]);
    // Events of the new socket follow.
    let frame = loop {
        if let Some(PersistentEvent::Frame(frame)) = stream.next_event().await {
            break frame;
        }
    };
    assert_eq!(frame.r#type, "event");
}

/// A request sent but unanswered when the socket drops fails as possibly applied, and
/// nothing is sent again; a request made while down is refused unsent.
#[tokio::test]
async fn an_in_flight_request_fails_on_disconnect_and_is_never_resent() {
    let (seen_tx, mut seen_rx) = tokio::sync::mpsc::unbounded_channel::<serde_json::Value>();
    let first_seen = seen_tx.clone();
    let first: Handler = Box::new(move |mut ws, path| {
        Box::pin(async move {
            assert_eq!(path, "/stream");
            first_seen.send(next_text(&mut ws).await).unwrap();
            drop(ws);
        })
    });
    let second: Handler = Box::new(move |mut ws, _| {
        Box::pin(async move {
            // Anything the client sends on the new socket is reported.
            while let Some(Ok(message)) = ws.next().await {
                if let Message::Text(text) = message {
                    seen_tx
                        .send(serde_json::from_str(text.as_str()).unwrap())
                        .unwrap();
                }
            }
        })
    });
    let url = server(vec![ws(first), ws(second)]).await;
    let user = orderbook_messages::user::User::random();
    let mut config = fast_config();
    config.reconnect.initial_delay = Duration::from_millis(300);
    config.reconnect.max_delay = Duration::from_millis(300);
    let mut control = client(url)
        .connect_persistent_stream(&user, config)
        .await
        .unwrap();

    let request = serde_json::json!({"CancelAllOrdersRequest": {"max_ts": null}});
    let error = control.request(&request).await.unwrap_err();
    let lost = error
        .downcast_ref::<ConnectionLost>()
        .expect("connection lost");
    assert_eq!(lost.request_id, "rs-0");
    let sent = seen_rx.recv().await.unwrap();
    assert_eq!(sent["request_id"], "rs-0");
    assert_eq!(sent["data"], request);

    // Down until the reconnect delay passes.
    assert_eq!(control.state(), ConnectionState::Reconnecting);
    let error = control.request(&request).await.unwrap_err();
    assert!(error.downcast_ref::<NotConnected>().is_some(), "{error:#}");

    control
        .wait_for_state(ConnectionState::Connected)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        seen_rx.try_recv().is_err(),
        "nothing is resent after a reconnect"
    );
}

/// A server that stops answering, socket still open, is detected by the keepalive.
#[tokio::test]
async fn a_silent_server_is_detected_and_replaced() {
    let silent: Handler = Box::new(|ws, _| {
        Box::pin(async move {
            // Neither read nor write: pings go unanswered.
            tokio::time::sleep(Duration::from_secs(10)).await;
            drop(ws);
        })
    });
    let healthy: Handler =
        Box::new(|mut ws, _| Box::pin(async move { while let Some(Ok(_)) = ws.next().await {} }));
    let url = server(vec![ws(silent), ws(healthy)]).await;
    let user = orderbook_messages::user::User::random();
    let mut config = fast_config();
    config.keepalive = KeepalivePolicy {
        ping_interval: Duration::from_millis(50),
        pong_timeout: Duration::from_millis(100),
    };
    let mut control = client(url)
        .connect_persistent_stream(&user, config)
        .await
        .unwrap();

    let events = events_until(&mut control, |event| {
        matches!(event, ConnectionEvent::Reconnected { .. })
    })
    .await;
    let reason = events
        .iter()
        .find_map(|event| match event {
            ConnectionEvent::Disconnected { reason, .. } => Some(reason.clone()),
            _ => None,
        })
        .unwrap();
    assert!(reason.contains("presumed dead"), "{reason}");

    // The healthy server answers pings, so the new socket stays up past several deadlines.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(control.state(), ConnectionState::Connected);
}

/// Requests accepted while the socket was already gone, queued behind its loss, are
/// refused unsent: none reaches the next socket.
#[tokio::test]
async fn requests_queued_behind_a_lost_socket_never_reach_the_next() {
    let (drop_tx, drop_rx) = tokio::sync::oneshot::channel::<()>();
    let (dropped_tx, dropped_rx) = std::sync::mpsc::channel::<()>();
    let (seen_tx, mut seen_rx) = tokio::sync::mpsc::unbounded_channel::<serde_json::Value>();
    let first: Handler = Box::new(move |ws, _| {
        Box::pin(async move {
            drop_rx.await.unwrap();
            drop(ws);
            dropped_tx.send(()).unwrap();
        })
    });
    let second: Handler = Box::new(move |mut ws, _| {
        Box::pin(async move {
            while let Some(Ok(message)) = ws.next().await {
                if let Message::Text(text) = message {
                    seen_tx
                        .send(serde_json::from_str(text.as_str()).unwrap())
                        .unwrap();
                }
            }
        })
    });
    let url = server_on_own_thread(vec![ws(first), ws(second)]);
    let user = orderbook_messages::user::User::random();
    let mut config = fast_config();
    config.reconnect.initial_delay = Duration::from_millis(1);
    config.reconnect.max_delay = Duration::from_millis(1);
    config.write_capacity = 200_000;
    let mut control = client(url)
        .connect_persistent_stream(&user, config)
        .await
        .unwrap();

    // The server closes the socket. This test's runtime has one thread and is held
    // until the requests are queued, so the connection's task has not seen the loss:
    // the requests pass the Connected check as if their senders had been paused after
    // it.
    drop_tx.send(()).unwrap();
    dropped_rx.recv().unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(control.state(), ConnectionState::Connected);
    let request = serde_json::json!({"CancelAllOrdersRequest": {"max_ts": null}});
    for _ in 0..100_000 {
        control.send(&request).unwrap();
    }
    {
        let waiter = control.request(&request);
        tokio::pin!(waiter);
        assert!(futures::poll!(&mut waiter).is_pending());
        let error = tokio::time::timeout(Duration::from_secs(5), waiter)
            .await
            .expect("the waiter is answered")
            .unwrap_err();
        assert!(
            error.downcast_ref::<NotConnected>().is_some()
                || error.downcast_ref::<ConnectionLost>().is_some(),
            "{error:#}"
        );
    }

    control
        .wait_for_state(ConnectionState::Connected)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        seen_rx.try_recv().is_err(),
        "a request accepted on the lost socket reached the next one"
    );
}

/// The first connection and each reconnect attempt are bounded: a server that accepts
/// the TCP connection but never answers the handshake fails the attempt.
#[tokio::test]
async fn a_hung_handshake_times_out() {
    let url = server(vec![Conn::Hang]).await;
    let user = orderbook_messages::user::User::random();
    let mut config = fast_config();
    config.connect_timeout = Duration::from_millis(200);
    let started = std::time::Instant::now();
    let error = client(url)
        .connect_persistent_stream(&user, config)
        .await
        .err()
        .expect("the first connection times out");
    assert!(error.to_string().contains("within"), "{error:#}");
    assert!(started.elapsed() < Duration::from_secs(2));

    let dropped: Handler = Box::new(|ws, _| Box::pin(async move { drop(ws) }));
    let url = server(vec![ws(dropped), Conn::Hang, Conn::Hang]).await;
    config.reconnect.max_attempts = Some(2);
    let mut control = client(url)
        .connect_persistent_stream(&user, config)
        .await
        .unwrap();
    let events = events_until(&mut control, |event| {
        matches!(event, ConnectionEvent::Closed { .. })
    })
    .await;
    assert!(
        events
            .iter()
            .any(|event| matches!(event, ConnectionEvent::Disconnected { .. }))
    );
    let Some(ConnectionEvent::Closed { reason }) = events.last() else {
        unreachable!()
    };
    assert!(
        reason.contains("gave up after 2 attempts") && reason.contains("within"),
        "{reason}"
    );
    assert_eq!(control.state(), ConnectionState::Closed);
}

/// The failed-attempt count starts over once connected: two outages of one failed
/// attempt each stay under `max_attempts: 2`.
#[tokio::test]
async fn separate_outages_do_not_add_up_toward_max_attempts() {
    let dropped = || -> Handler { Box::new(|ws, _| Box::pin(async move { drop(ws) })) };
    let healthy: Handler =
        Box::new(|mut ws, _| Box::pin(async move { while let Some(Ok(_)) = ws.next().await {} }));
    let url = server(vec![
        ws(dropped()),
        Conn::Refuse,
        ws(dropped()),
        Conn::Refuse,
        ws(healthy),
    ])
    .await;
    let user = orderbook_messages::user::User::random();
    let mut config = fast_config();
    config.reconnect.max_attempts = Some(2);
    let mut control = client(url)
        .connect_persistent_stream(&user, config)
        .await
        .unwrap();

    let mut reconnects = 0;
    let events = events_until(&mut control, |event| match event {
        ConnectionEvent::Reconnected { .. } => {
            reconnects += 1;
            reconnects == 2
        }
        ConnectionEvent::Closed { .. } => true,
        _ => false,
    })
    .await;
    assert!(
        matches!(events.last(), Some(ConnectionEvent::Reconnected { .. })),
        "{events:?}"
    );
    assert_eq!(control.state(), ConnectionState::Connected);
}

/// The first socket of a `/stream` test: confirm the subscription, then go away.
fn subscribe_then_drop() -> Handler {
    Box::new(|mut ws, _| {
        Box::pin(async move {
            let subscribe = next_text(&mut ws).await;
            let id = subscribe["request_id"].as_str().unwrap().to_string();
            ws.send(envelope(
                "ack",
                Some(&id),
                serde_json::json!({"subscriptions": ["orders"]}),
            ))
            .await
            .unwrap();
            drop(ws);
        })
    })
}

/// A resubscribe refused by the server ends that socket like a lost one: the next
/// attempt subscribes again, and only its ack reports the reconnect.
#[tokio::test]
async fn a_refused_resubscribe_reconnects_and_subscribes_again() {
    let (closed_tx, closed_rx) = tokio::sync::oneshot::channel::<bool>();
    let refusing: Handler = Box::new(|mut ws, _| {
        Box::pin(async move {
            let subscribe = next_text(&mut ws).await;
            assert_eq!(subscribe["request_id"], "rs-resubscribe");
            ws.send(error_envelope("rs-resubscribe", "FORBIDDEN"))
                .await
                .unwrap();
            // The client closes this socket.
            let closed = loop {
                match ws.next().await {
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break true,
                    Some(Ok(Message::Text(_))) => break false,
                    Some(Ok(_)) => {}
                }
            };
            closed_tx.send(closed).unwrap();
        })
    });
    let accepting: Handler = Box::new(|mut ws, _| {
        Box::pin(async move {
            let subscribe = next_text(&mut ws).await;
            assert_eq!(
                subscribe["data"]["subscribe"]["channels"],
                serde_json::json!(["orders"])
            );
            ws.send(envelope(
                "ack",
                Some("rs-resubscribe"),
                serde_json::json!({"subscriptions": ["orders"]}),
            ))
            .await
            .unwrap();
            while let Some(Ok(_)) = ws.next().await {}
        })
    });
    let url = server(vec![ws(subscribe_then_drop()), ws(refusing), ws(accepting)]).await;
    let user = orderbook_messages::user::User::random();
    let mut stream = client(url)
        .connect_persistent_stream(&user, fast_config())
        .await
        .unwrap();
    stream.subscribe(&[StreamChannel::Orders]).await.unwrap();

    let events = events_until(&mut stream, |event| {
        matches!(event, ConnectionEvent::Reconnected { .. })
    })
    .await;
    assert!(
        events.iter().any(|event| matches!(
            event,
            ConnectionEvent::ResubscribeFailed { error } if error.contains("FORBIDDEN")
        )),
        "{events:?}"
    );
    assert_eq!(
        events.last(),
        Some(&ConnectionEvent::Reconnected {
            resubscribed: vec![StreamChannel::Orders]
        })
    );
    assert!(closed_rx.await.unwrap(), "the refused socket is closed");
    assert_eq!(stream.state(), ConnectionState::Connected);
}

/// An unanswered resubscribe ends that socket after `request_timeout`; until an ack
/// arrives the connection is not Connected. An ack without a list keeps the channels
/// asked for.
#[tokio::test]
async fn an_unanswered_resubscribe_reconnects() {
    let (asked_tx, asked_rx) = tokio::sync::oneshot::channel::<()>();
    let silent: Handler = Box::new(|mut ws, _| {
        Box::pin(async move {
            next_text(&mut ws).await;
            asked_tx.send(()).unwrap();
            while let Some(Ok(_)) = ws.next().await {}
        })
    });
    let accepting: Handler = Box::new(|mut ws, _| {
        Box::pin(async move {
            next_text(&mut ws).await;
            ws.send(envelope(
                "ack",
                Some("rs-resubscribe"),
                serde_json::Value::Null,
            ))
            .await
            .unwrap();
            while let Some(Ok(_)) = ws.next().await {}
        })
    });
    let url = server(vec![ws(subscribe_then_drop()), ws(silent), ws(accepting)]).await;
    let user = orderbook_messages::user::User::random();
    let mut config = fast_config();
    config.request_timeout = Duration::from_millis(500);
    let mut stream = client(url)
        .connect_persistent_stream(&user, config)
        .await
        .unwrap();
    stream.subscribe(&[StreamChannel::Orders]).await.unwrap();

    asked_rx.await.unwrap();
    assert_eq!(stream.state(), ConnectionState::Reconnecting);
    let error = stream.request(&serde_json::json!({})).await.unwrap_err();
    assert!(error.downcast_ref::<NotConnected>().is_some(), "{error:#}");

    let events = events_until(&mut stream, |event| {
        matches!(event, ConnectionEvent::Reconnected { .. })
    })
    .await;
    assert!(
        events.iter().any(|event| matches!(
            event,
            ConnectionEvent::ResubscribeFailed { error } if error.contains("no reply")
        )),
        "{events:?}"
    );
    assert_eq!(
        events.last(),
        Some(&ConnectionEvent::Reconnected {
            resubscribed: vec![StreamChannel::Orders]
        })
    );
    assert_eq!(stream.subscriptions(), vec![StreamChannel::Orders]);
}

/// A request without a reply in time fails with a typed, downcastable error.
#[tokio::test]
async fn an_unanswered_request_times_out_with_a_typed_error() {
    let silent: Handler =
        Box::new(|mut ws, _| Box::pin(async move { while let Some(Ok(_)) = ws.next().await {} }));
    let url = server(vec![ws(silent)]).await;
    let user = orderbook_messages::user::User::random();
    let mut config = fast_config();
    config.request_timeout = Duration::from_millis(200);
    let control = client(url)
        .connect_persistent_stream(&user, config)
        .await
        .unwrap();
    let error = control
        .request(&serde_json::json!({"CancelAllOrdersRequest": {"max_ts": null}}))
        .await
        .unwrap_err();
    assert_eq!(
        error.downcast_ref::<RequestTimedOut>(),
        Some(&RequestTimedOut {
            request_id: "rs-0".to_string(),
            timeout: Duration::from_millis(200),
        })
    );
}

/// Enough unread request bytes to fill the socket buffers both ways.
fn flood(control: &PersistentSocket) {
    let payload = "x".repeat(64 * 1024);
    for _ in 0..512 {
        control.send(&payload).unwrap();
    }
}

/// A server that stops reading requests still has its frames delivered: a write
/// that cannot complete does not stop the client from reading.
#[tokio::test]
async fn frames_arrive_while_writes_are_blocked() {
    let (resume_tx, resume_rx) = tokio::sync::oneshot::channel::<()>();
    let handler: Handler = Box::new(|mut ws, _| {
        Box::pin(async move {
            // Not reading: the client's writes back up.
            tokio::time::sleep(Duration::from_millis(300)).await;
            ws.send(envelope("event", None, serde_json::json!("while blocked")))
                .await
                .unwrap();
            resume_rx.await.unwrap();
            loop {
                let request = next_text(&mut ws).await;
                if request["data"] == "last" {
                    let id = request["request_id"].as_str().unwrap();
                    ws.send(envelope("ack", Some(id), serde_json::json!({})))
                        .await
                        .unwrap();
                }
            }
        })
    });
    let url = server(vec![ws(handler)]).await;
    let user = orderbook_messages::user::User::random();
    let mut control = client(url)
        .connect_persistent_stream(&user, fast_config())
        .await
        .unwrap();
    flood(&control);

    let frame = loop {
        let event = tokio::time::timeout(Duration::from_secs(5), control.next_event())
            .await
            .expect("the frame arrives while the writes are blocked")
            .unwrap();
        if let PersistentEvent::Frame(frame) = event {
            break frame;
        }
    };
    assert_eq!(frame.data.unwrap().get(), "\"while blocked\"");

    // Once the server reads again, everything queued goes out, in order.
    resume_tx.send(()).unwrap();
    control.request(&"last").await.unwrap();
    assert_eq!(control.state(), ConnectionState::Connected);
}

/// A dead socket is noticed even while writes to it are blocked, and the requests
/// it never took are not counted as possibly applied.
#[tokio::test]
async fn a_dead_socket_is_detected_while_writes_are_blocked() {
    let silent: Handler = Box::new(|ws, _| {
        Box::pin(async move {
            tokio::time::sleep(Duration::from_secs(10)).await;
            drop(ws);
        })
    });
    let healthy: Handler =
        Box::new(|mut ws, _| Box::pin(async move { while let Some(Ok(_)) = ws.next().await {} }));
    let url = server(vec![ws(silent), ws(healthy)]).await;
    let user = orderbook_messages::user::User::random();
    let mut config = fast_config();
    config.keepalive = KeepalivePolicy {
        ping_interval: Duration::from_millis(50),
        pong_timeout: Duration::from_millis(100),
    };
    let mut control = client(url)
        .connect_persistent_stream(&user, config)
        .await
        .unwrap();
    flood(&control);
    // Queued behind the flood: never written.
    let error = control.request(&"unwritten").await.unwrap_err();
    assert!(error.downcast_ref::<NotConnected>().is_some(), "{error:#}");

    let events = events_until(&mut control, |event| {
        matches!(event, ConnectionEvent::Reconnected { .. })
    })
    .await;
    assert!(
        events.iter().any(|event| matches!(
            event,
            ConnectionEvent::Disconnected { reason, .. } if reason.contains("presumed dead")
        )),
        "{events:?}"
    );
}

/// A server that accepts each socket and drops it at once is not retried at the
/// initial delay forever: sockets lost before `stable_after` count as failed attempts.
#[tokio::test]
async fn a_flapping_server_backs_off_and_is_given_up_on() {
    let dropped = || -> Handler { Box::new(|ws, _| Box::pin(async move { drop(ws) })) };
    let url = server(vec![
        ws(dropped()),
        ws(dropped()),
        ws(dropped()),
        ws(dropped()),
    ])
    .await;
    let user = orderbook_messages::user::User::random();
    let mut config = fast_config();
    config.reconnect.max_attempts = Some(3);
    config.reconnect.stable_after = Duration::from_secs(30);
    let mut control = client(url)
        .connect_persistent_stream(&user, config)
        .await
        .unwrap();

    let events = events_until(&mut control, |event| {
        matches!(event, ConnectionEvent::Closed { .. })
    })
    .await;
    let reconnects = events
        .iter()
        .filter(|event| matches!(event, ConnectionEvent::Reconnected { .. }))
        .count();
    assert_eq!(reconnects, 3, "{events:?}");
    assert!(
        matches!(events.last(), Some(ConnectionEvent::Closed { reason }) if reason.contains("gave up after 3 attempts")),
        "{events:?}"
    );
    assert_eq!(control.state(), ConnectionState::Closed);
}

/// Every event, connection changes and frames alike, until `stop` matches one.
async fn all_events_until(
    socket: &mut PersistentSocket,
    mut stop: impl FnMut(&PersistentEvent) -> bool,
) -> Vec<PersistentEvent> {
    let mut seen = Vec::new();
    loop {
        let event = tokio::time::timeout(Duration::from_secs(5), socket.next_event())
            .await
            .expect("an event in time")
            .expect("the connection is open");
        let done = stop(&event);
        seen.push(event);
        if done {
            return seen;
        }
    }
}

/// A request that timed out while queued behind writes the server did not take is
/// never written once the server reads again: with `max_ts: None` the OMS picks the
/// cutoff when it processes a cancel-all, so a late one could cancel newer orders.
#[tokio::test]
async fn a_request_that_timed_out_unwritten_is_never_written() {
    let (resume_tx, resume_rx) = tokio::sync::oneshot::channel::<()>();
    let (seen_tx, seen_rx) = tokio::sync::oneshot::channel::<bool>();
    let handler: Handler = Box::new(|mut ws, _| {
        Box::pin(async move {
            resume_rx.await.unwrap();
            let mut cancel_seen = false;
            loop {
                let request = next_text(&mut ws).await;
                if request["data"] == "last" {
                    break;
                }
                cancel_seen |= request["data"].get("CancelAllOrdersRequest").is_some();
            }
            seen_tx.send(cancel_seen).unwrap();
            while let Some(Ok(_)) = ws.next().await {}
        })
    });
    let url = server(vec![ws(handler)]).await;
    let user = orderbook_messages::user::User::random();
    let mut config = fast_config();
    config.request_timeout = Duration::from_millis(150);
    let control = client(url)
        .connect_persistent_stream(&user, config)
        .await
        .unwrap();
    flood(&control);
    let error = control
        .cancel_all_orders(&CancelAllOrdersOptions::default())
        .await
        .unwrap_err();
    assert!(
        error.downcast_ref::<RequestTimedOut>().is_some(),
        "{error:#}"
    );

    resume_tx.send(()).unwrap();
    control.send(&"last").unwrap();
    let cancel_seen = tokio::time::timeout(Duration::from_secs(10), seen_rx)
        .await
        .expect("the server reads everything")
        .unwrap();
    assert!(!cancel_seen, "the timed-out cancel-all was written");
    assert_eq!(control.state(), ConnectionState::Connected);
}

/// `cancel_all_orders` waits for its `submitted` ack, not the first frame of its
/// request: a `CancelOrderResponse` before the ack still arrives through
/// `next_event`, ahead of the ack.
#[tokio::test]
async fn cancel_all_orders_waits_for_its_submitted_ack() {
    let cancel_response = serde_json::json!({"CancelOrderResponse":{"response":{"order_id":"oid_1","status":"Received","reason":null},"asset_id":{"Index":1},"initial_receive_timestamp_ns":null}});
    let event = cancel_response.clone();
    let handler: Handler = Box::new(move |mut ws, _| {
        Box::pin(async move {
            let request = next_text(&mut ws).await;
            assert!(request["data"].get("CancelAllOrdersRequest").is_some());
            let id = request["request_id"].as_str().unwrap().to_string();
            ws.send(envelope("event", Some(&id), event)).await.unwrap();
            ws.send(envelope(
                "ack",
                Some(&id),
                serde_json::json!({"request": {"status": "submitted"}}),
            ))
            .await
            .unwrap();
            // A refused cancel-all fails with the error carrying its id.
            let request = next_text(&mut ws).await;
            let id = request["request_id"].as_str().unwrap().to_string();
            ws.send(error_envelope(&id, "RATE_LIMITED")).await.unwrap();
            while let Some(Ok(_)) = ws.next().await {}
        })
    });
    let url = server(vec![ws(handler)]).await;
    let user = orderbook_messages::user::User::random();
    let mut control = client(url)
        .connect_persistent_stream(&user, fast_config())
        .await
        .unwrap();

    let ack = control
        .cancel_all_orders(&CancelAllOrdersOptions::default())
        .await
        .unwrap();
    assert_eq!(ack.r#type, "ack");
    assert_eq!(ack.request_id.as_deref(), Some("rs-0"));

    let frames: Vec<_> = all_events_until(
        &mut control,
        |event| matches!(event, PersistentEvent::Frame(frame) if frame.r#type == "ack"),
    )
    .await
    .into_iter()
    .filter_map(|event| match event {
        PersistentEvent::Frame(frame) => Some(frame),
        PersistentEvent::Connection(_) => None,
    })
    .collect();
    assert_eq!(frames.len(), 2, "{frames:?}");
    assert_eq!(frames[0].r#type, "event");
    assert_eq!(frames[0].request_id.as_deref(), Some("rs-0"));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(frames[0].data.as_ref().unwrap().get()).unwrap(),
        cancel_response
    );

    let error = control
        .cancel_all_orders(&CancelAllOrdersOptions::default())
        .await
        .unwrap_err();
    let refused = error
        .downcast_ref::<tplus_client::WsRequestError>()
        .expect("a correlated refusal");
    assert_eq!(refused.request_id, "rs-1");
    assert_eq!(refused.error.code, "RATE_LIMITED");
}

/// A server that confirms a reconnected `/stream`'s subscription with an ack.
fn resubscribe_with_events_first(events: Vec<serde_json::Value>) -> Handler {
    Box::new(move |mut ws, _| {
        Box::pin(async move {
            let subscribe = next_text(&mut ws).await;
            assert_eq!(subscribe["request_id"], "rs-resubscribe");
            for event in events {
                ws.send(envelope("event", None, event)).await.unwrap();
            }
            ws.send(envelope(
                "ack",
                Some("rs-resubscribe"),
                serde_json::json!({"subscriptions": ["orders"]}),
            ))
            .await
            .unwrap();
            ws.send(envelope("event", None, serde_json::json!({"seq": 3})))
                .await
                .unwrap();
            while let Some(Ok(_)) = ws.next().await {}
        })
    })
}

fn seq(event: &PersistentEvent) -> Option<u64> {
    match event {
        PersistentEvent::Frame(frame) if frame.r#type == "event" => {
            serde_json::from_str::<serde_json::Value>(frame.data.as_ref()?.get())
                .ok()?
                .get("seq")?
                .as_u64()
        }
        _ => None,
    }
}

/// Events the server sends before acknowledging the resubscribe are held until
/// `Reconnected`, then delivered in order: nothing reaches the consumer before the
/// reconnect it resyncs on.
#[tokio::test]
async fn events_before_the_resubscribe_ack_follow_reconnected() {
    let url = server(vec![
        ws(subscribe_then_drop()),
        ws(resubscribe_with_events_first(vec![
            serde_json::json!({"seq": 1}),
            serde_json::json!({"seq": 2}),
        ])),
    ])
    .await;
    let user = orderbook_messages::user::User::random();
    let mut stream = client(url)
        .connect_persistent_stream(&user, fast_config())
        .await
        .unwrap();
    stream.subscribe(&[StreamChannel::Orders]).await.unwrap();

    let events = all_events_until(&mut stream, |event| seq(event) == Some(3)).await;
    let disconnected = events
        .iter()
        .position(|event| {
            matches!(
                event,
                PersistentEvent::Connection(ConnectionEvent::Disconnected { .. })
            )
        })
        .expect("disconnected");
    let after: Vec<String> = events[disconnected..]
        .iter()
        .map(|event| match event {
            PersistentEvent::Connection(ConnectionEvent::Disconnected { .. }) => {
                "disconnected".to_string()
            }
            PersistentEvent::Connection(ConnectionEvent::Reconnected { .. }) => {
                "reconnected".to_string()
            }
            other => match seq(other) {
                Some(seq) => format!("seq {seq}"),
                None => format!("{other:?}"),
            },
        })
        .collect();
    assert_eq!(
        after,
        ["disconnected", "reconnected", "seq 1", "seq 2", "seq 3"],
        "{events:?}"
    );
}

/// Events of a socket whose resubscribe is never acknowledged are dropped with it.
#[tokio::test]
async fn events_of_an_unconfirmed_resubscribe_are_dropped() {
    let closing: Handler = Box::new(|mut ws, _| {
        Box::pin(async move {
            next_text(&mut ws).await;
            ws.send(envelope("event", None, serde_json::json!({"seq": 1})))
                .await
                .unwrap();
            // Gone before the ack.
            drop(ws);
        })
    });
    let url = server(vec![ws(subscribe_then_drop()), ws(closing)]).await;
    let user = orderbook_messages::user::User::random();
    let mut config = fast_config();
    config.reconnect.max_attempts = Some(1);
    let mut stream = client(url)
        .connect_persistent_stream(&user, config)
        .await
        .unwrap();
    stream.subscribe(&[StreamChannel::Orders]).await.unwrap();

    let events = all_events_until(&mut stream, |event| {
        matches!(
            event,
            PersistentEvent::Connection(ConnectionEvent::Closed { .. })
        )
    })
    .await;
    assert!(
        events.iter().all(|event| seq(event).is_none()),
        "{events:?}"
    );
    assert!(
        !events.iter().any(|event| matches!(
            event,
            PersistentEvent::Connection(ConnectionEvent::Reconnected { .. })
        )),
        "{events:?}"
    );
}

/// A server that keeps sending but stops reading cannot make the client queue
/// requests without bound: past `write_capacity` they fail at once with
/// `QueueFull`, while frames are still delivered and `close` still ends the
/// connection.
#[tokio::test]
async fn a_server_that_stops_reading_fills_a_bounded_queue() {
    let handler: Handler = Box::new(|mut ws, _| {
        Box::pin(async move {
            for beat in 0u64.. {
                if ws
                    .send(envelope("event", None, serde_json::json!({"beat": beat})))
                    .await
                    .is_err()
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
    });
    let url = server(vec![ws(handler)]).await;
    let user = orderbook_messages::user::User::random();
    let mut config = fast_config();
    config.write_capacity = 8;
    let mut control = client(url)
        .connect_persistent_stream(&user, config)
        .await
        .unwrap();

    let payload = "x".repeat(64 * 1024);
    let mut accepted = 0;
    let full = loop {
        match control.send(&payload) {
            Ok(_) => accepted += 1,
            Err(error) => break error,
        }
        assert!(accepted < 5_000, "the queue never filled");
        // Lets the connection hand what it can to the socket.
        tokio::time::sleep(Duration::from_millis(1)).await;
    };
    assert_eq!(
        full.downcast_ref::<QueueFull>(),
        Some(&QueueFull { capacity: 8 }),
        "{full:#}"
    );
    // Places come back as frames are written: more than the capacity got through.
    assert!(accepted > 8, "{accepted}");
    let error = control.request(&"more").await.unwrap_err();
    assert!(error.downcast_ref::<QueueFull>().is_some(), "{error:#}");
    assert_eq!(control.state(), ConnectionState::Connected);

    // Still reading.
    let beat = all_events_until(&mut control, |event| {
        matches!(event, PersistentEvent::Frame(_))
    })
    .await;
    assert!(matches!(beat.last(), Some(PersistentEvent::Frame(_))));

    control.close();
    let started = std::time::Instant::now();
    let events = events_until(&mut control, |event| {
        matches!(event, ConnectionEvent::Closed { .. })
    })
    .await;
    assert!(matches!(
        events.last(),
        Some(ConnectionEvent::Closed { .. })
    ));
    assert!(started.elapsed() < Duration::from_secs(3));
}

/// Requests whose callers timed out are not counted as lost when the socket goes,
/// and a late reply to one still arrives through `next_event`.
#[tokio::test]
async fn timed_out_requests_are_not_counted_as_lost() {
    let handler: Handler = Box::new(|mut ws, _| {
        Box::pin(async move {
            for _ in 0..3 {
                next_text(&mut ws).await;
            }
            let fourth = next_text(&mut ws).await;
            let id = fourth["request_id"].as_str().unwrap().to_string();
            ws.send(envelope("ack", Some(&id), serde_json::json!({})))
                .await
                .unwrap();
            ws.send(envelope(
                "ack",
                Some("rs-0"),
                serde_json::json!({"late": true}),
            ))
            .await
            .unwrap();
            drop(ws);
        })
    });
    let url = server(vec![ws(handler)]).await;
    let user = orderbook_messages::user::User::random();
    let mut config = fast_config();
    config.request_timeout = Duration::from_millis(200);
    // Not reconnecting keeps the event stream short.
    config.reconnect.max_attempts = Some(0);
    let mut control = client(url)
        .connect_persistent_stream(&user, config)
        .await
        .unwrap();

    let (first, second, third) = futures::join!(
        control.request(&"one"),
        control.request(&"two"),
        control.request(&"three"),
    );
    for result in [first, second, third] {
        let error = result.unwrap_err();
        assert!(
            error.downcast_ref::<RequestTimedOut>().is_some(),
            "{error:#}"
        );
    }
    control.request(&"four").await.unwrap();

    let events = all_events_until(&mut control, |event| {
        matches!(
            event,
            PersistentEvent::Connection(ConnectionEvent::Disconnected { .. })
        )
    })
    .await;
    assert!(
        events.iter().any(|event| matches!(
            event,
            PersistentEvent::Frame(frame) if frame.request_id.as_deref() == Some("rs-0")
        )),
        "{events:?}"
    );
    assert!(
        matches!(
            events.last(),
            Some(PersistentEvent::Connection(ConnectionEvent::Disconnected {
                failed_requests: 0,
                ..
            }))
        ),
        "{events:?}"
    );
}

/// Waiting for a state the connection can no longer reach fails once it closes for
/// good; waiting for `Closed` succeeds.
#[tokio::test]
async fn waiting_for_a_state_fails_when_the_connection_gives_up() {
    let dropped: Handler = Box::new(|ws, _| Box::pin(async move { drop(ws) }));
    let url = server(vec![ws(dropped), Conn::Refuse]).await;
    let user = orderbook_messages::user::User::random();
    let mut config = fast_config();
    config.reconnect.max_attempts = Some(1);
    let mut control = client(url)
        .connect_persistent_stream(&user, config)
        .await
        .unwrap();
    events_until(&mut control, |event| {
        matches!(event, ConnectionEvent::Disconnected { .. })
    })
    .await;

    let waited = tokio::time::timeout(
        Duration::from_secs(5),
        control.wait_for_state(ConnectionState::Connected),
    )
    .await
    .expect("the wait ends");
    assert_eq!(
        waited,
        Err(ClosedBeforeState {
            state: ConnectionState::Connected
        })
    );
    assert_eq!(control.state(), ConnectionState::Closed);
    assert_eq!(
        control.wait_for_state(ConnectionState::Closed).await,
        Ok(())
    );
}

/// A close while a reconnect handshake is pending is not preceded by a
/// `Reconnected`: the handshake's socket is never announced.
#[tokio::test]
async fn a_close_during_a_reconnect_handshake_is_not_reconnected_first() {
    let (accepted_tx, accepted_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    let dropped: Handler = Box::new(|ws, _| Box::pin(async move { drop(ws) }));
    let healthy: Handler =
        Box::new(|mut ws, _| Box::pin(async move { while let Some(Ok(_)) = ws.next().await {} }));
    let url = server(vec![
        ws(dropped),
        Conn::Held {
            accepted: accepted_tx,
            release: release_rx,
            handler: healthy,
        },
    ])
    .await;
    let user = orderbook_messages::user::User::random();
    let mut control = client(url)
        .connect_persistent_stream(&user, fast_config())
        .await
        .unwrap();
    events_until(&mut control, |event| {
        matches!(event, ConnectionEvent::Disconnected { .. })
    })
    .await;
    accepted_rx.await.unwrap();

    control.close();
    release_tx.send(()).unwrap();
    let events = events_until(&mut control, |event| {
        matches!(
            event,
            ConnectionEvent::Closed { .. } | ConnectionEvent::Reconnected { .. }
        )
    })
    .await;
    assert!(
        matches!(events.as_slice(), [ConnectionEvent::Closed { .. }]),
        "{events:?}"
    );
    assert_eq!(control.state(), ConnectionState::Closed);
}

/// Settings that would panic or never work are refused before any socket is opened.
#[tokio::test]
async fn an_invalid_config_is_refused_before_connecting() {
    // Nothing listens: a connection attempt would fail differently.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!("ws://{}", listener.local_addr().unwrap())).unwrap();
    drop(listener);
    let user = orderbook_messages::user::User::random();
    let client = client(url);
    type Break = fn(&mut PersistentWsConfig);
    let cases: Vec<(&str, Break)> = vec![
        ("keepalive.ping_interval", |config| {
            config.keepalive.ping_interval = Duration::ZERO
        }),
        ("keepalive.pong_timeout", |config| {
            config.keepalive.pong_timeout = Duration::ZERO
        }),
        ("request_timeout", |config| {
            config.request_timeout = Duration::ZERO
        }),
        ("request_timeout", |config| {
            config.request_timeout = Duration::MAX
        }),
        ("connect_timeout", |config| {
            config.connect_timeout = Duration::ZERO
        }),
        ("reconnect.initial_delay", |config| {
            config.reconnect.initial_delay = Duration::ZERO
        }),
        ("reconnect.max_delay", |config| {
            config.reconnect.max_delay = Duration::from_millis(1)
        }),
        ("reconnect.jitter", |config| {
            config.reconnect.jitter = f64::NAN
        }),
        ("write_capacity", |config| config.write_capacity = 0),
    ];
    for (field, break_config) in cases {
        let mut config = fast_config();
        break_config(&mut config);
        let control = client.connect_persistent_stream(&user, config).await;
        let error = control.err().expect("refused");
        assert_eq!(
            error
                .downcast_ref::<InvalidPersistentConfig>()
                .map(|invalid| invalid.field),
            Some(field),
            "{error:#}"
        );
        let stream = client.connect_persistent_stream(&user, config).await;
        assert!(
            stream
                .err()
                .expect("refused")
                .downcast_ref::<InvalidPersistentConfig>()
                .is_some()
        );
    }
}

/// The typed sends of a persistent `/stream` write their request's frame without waiting
/// for a reply, each under its own `request_id`; a batch the client refuses locally is
/// never written.
#[tokio::test]
async fn typed_sends_write_their_requests_without_waiting() {
    let (sent_tx, sent_rx) = tokio::sync::oneshot::channel();
    let handler: Handler = Box::new(move |mut ws, _| {
        Box::pin(async move {
            let mut sent = Vec::new();
            for _ in 0..3 {
                sent.push(next_text(&mut ws).await);
            }
            sent_tx.send(sent).unwrap();
            while let Some(Ok(_)) = ws.next().await {}
        })
    });
    let url = server(vec![ws(handler)]).await;
    let user = orderbook_messages::user::User::random();
    let stream = client(url)
        .connect_persistent_stream(&user, fast_config())
        .await
        .unwrap();

    let asset = orderbook_messages::AssetIdentifier::Index(1);
    let orders = [
        support::sample_order(&user, "oid_1", asset),
        support::sample_order(&user, "oid_2", asset),
    ];
    let ids = [orders[0].order_id.clone(), orders[1].order_id.clone()];
    assert_eq!(stream.create_orders_send(&orders, &user).unwrap(), "rs-0");
    assert!(
        stream
            .cancel_orders_send(&[ids[0].clone(), ids[0].clone()])
            .is_err(),
        "a batch naming an order twice is refused"
    );
    assert_eq!(stream.cancel_orders_send(&ids).unwrap(), "rs-1");
    assert_eq!(stream.arm_cancel_all_after_send(2, 0).unwrap(), "rs-2");

    let sent = tokio::time::timeout(Duration::from_secs(5), sent_rx)
        .await
        .expect("three frames in time")
        .unwrap();
    let created = &sent[0]["data"]["BatchCreateRequest"]["orders"];
    assert_eq!(sent[0]["request_id"], "rs-0");
    assert_eq!(created[0]["order"]["order_id"], "oid_1");
    assert_eq!(created[1]["order"]["order_id"], "oid_2");
    assert_eq!(
        sent[1],
        serde_json::json!({"request_id": "rs-1", "data": {"BatchCancelRequest": {"order_ids": ["oid_1", "oid_2"]}}})
    );
    assert_eq!(
        sent[2],
        serde_json::json!({"request_id": "rs-2", "data": {"CancelAllAfterRequest": {"sub_account": 2, "timeout_ms": 0}}})
    );
}

/// Signs as `user`, running `before_sign` first.
struct SlowSigner {
    user: orderbook_messages::user::User,
    before_sign: Box<dyn Fn() + Send + Sync>,
}

impl tplus_client::AccountSigner for SlowSigner {
    fn account(&self) -> orderbook_messages::user::UserPublicKey {
        self.user.inner
    }

    fn signing_parts(
        &self,
        payload: &[u8],
    ) -> anyhow::Result<(Vec<u8>, Vec<orderbook_messages::multisig::AdditionalSigner>)> {
        (self.before_sign)();
        tplus_client::AccountSigner::signing_parts(&self.user, payload)
    }

    fn to_shared(&self) -> std::sync::Arc<dyn tplus_client::AccountSigner> {
        std::sync::Arc::new(self.user.clone())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_order_signed_while_the_socket_is_replaced_is_never_sent() {
    let (drop_tx, drop_rx) = tokio::sync::oneshot::channel::<()>();
    let first: Handler = Box::new(move |ws, _| {
        Box::pin(async move {
            let _ = drop_rx.await;
            drop(ws);
        })
    });
    let (seen_tx, mut seen_rx) = tokio::sync::mpsc::unbounded_channel::<serde_json::Value>();
    let second: Handler = Box::new(move |mut ws, _| {
        Box::pin(async move {
            while let Some(Ok(message)) = ws.next().await {
                if let Message::Text(text) = message {
                    seen_tx
                        .send(serde_json::from_str(text.as_str()).unwrap())
                        .unwrap();
                }
            }
        })
    });
    let url = server(vec![ws(first), ws(second)]).await;
    let user = orderbook_messages::user::User::random();
    // Long enough a reconnect delay for the signer to see the socket down.
    let mut config = fast_config();
    config.reconnect.initial_delay = Duration::from_millis(200);
    config.reconnect.max_delay = Duration::from_millis(200);
    let stream = std::sync::Arc::new(
        client(url)
            .connect_persistent_stream(&user, config)
            .await
            .unwrap(),
    );
    // While the order is signed, the socket is lost and a new one connects.
    let drop_tx = std::sync::Mutex::new(Some(drop_tx));
    let watched = std::sync::Arc::clone(&stream);
    let signer = SlowSigner {
        user: user.clone(),
        before_sign: Box::new(move || {
            drop_tx.lock().unwrap().take().unwrap().send(()).unwrap();
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            let wait_until = |connected: bool| {
                while (watched.state() == ConnectionState::Connected) != connected {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "connected: {connected}"
                    );
                    std::thread::sleep(Duration::from_millis(1));
                }
            };
            wait_until(false);
            wait_until(true);
        }),
    };
    let order = support::sample_order(
        &user,
        "oid_1",
        orderbook_messages::AssetIdentifier::Index(1),
    );

    let error = stream.create_order_send(&order, &signer).unwrap_err();

    assert!(error.downcast_ref::<NotConnected>().is_some(), "{error:#}");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        seen_rx.try_recv().is_err(),
        "nothing reaches the new socket"
    );
}

#[tokio::test]
async fn a_refusing_signer_does_not_hide_a_lost_connection() {
    let first: Handler = Box::new(move |ws, _| Box::pin(async move { drop(ws) }));
    let url = server(vec![ws(first), Conn::Hang]).await;
    let user = orderbook_messages::user::User::random();
    let mut stream = client(url)
        .connect_persistent_stream(&user, fast_config())
        .await
        .unwrap();
    stream
        .wait_for_state(ConnectionState::Reconnecting)
        .await
        .unwrap();
    let signer = support::RefusingSigner(user.inner);
    let order = support::sample_order(
        &user,
        "oid_1",
        orderbook_messages::AssetIdentifier::Index(1),
    );

    let error = stream.create_order_send(&order, &signer).unwrap_err();

    assert!(error.downcast_ref::<NotConnected>().is_some(), "{error:#}");
}
