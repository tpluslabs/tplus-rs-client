//! Shared test helpers: a mock OMS over HTTP and a scripted WebSocket server.
//!
//! Not itself a test binary: pulled in via `mod support;` from integration
//! test files. The WebSocket server is a real `tokio-tungstenite` server on an
//! ephemeral localhost port (`wiremock` only mocks HTTP), scripted with the
//! frames to send and (optionally) the path/auth headers the handshake must
//! carry, and hands back whatever the client actually sent.
#![allow(dead_code)]

use alloy_primitives::{Address, address};
use futures_util::{SinkExt, StreamExt};
use oms_messages::ObResponse;
use oms_messages::auth::AuthToken;
use oms_messages::auth::Nonce;
use oms_messages::create_order::{CreateOrderResponse, CreateOrderStatus};
use orderbook_messages::actions::UserOrder;
use orderbook_messages::asset_index::{AssetAddress, AssetIdentifier};
use orderbook_messages::events::OrderFailureReason;
use orderbook_messages::order_side::OrderSide;
use orderbook_messages::time_in_force::TimeInForce;
use orderbook_messages::user::{User, UserPublicKey};
use orderbook_messages::user_order_id::UserOrderId;
use serde::Serialize;
use serde_json::Value;
use shared_messages::chainid::EvmChain;
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::Mutex;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tplus_client::{StreamSocket, TplusClient, TplusWsClient};
use url::Url;
use wiremock::matchers::{header, method, path, path_regex};
use wiremock::{Mock, MockBuilder, MockServer, ResponseTemplate, Times};

/// The example USD token's EVM address that the repo's docs and tests use.
pub const USD_TOKEN_EVM_ADDRESS: Address = address!("62622e77d1349face943c6e7d5c01c61465fe1dc");

/// Configures a single accepted connection: what the server demands of the
/// handshake, what it sends, and how many client frames it waits to capture
/// before optionally closing.
#[derive(Default)]
pub struct FakeWsScript {
    /// Path (no leading slash) the client must connect to, e.g. "orders".
    /// If set and it doesn't match, the handshake is rejected with 404.
    pub expected_path: Option<String>,
    /// Full `Authorization` header value expected, e.g. "Bearer tok". If set
    /// and it doesn't match (or is missing), the handshake is rejected with 401.
    pub expected_bearer: Option<String>,
    /// `User-Id` header value expected. Same rejection behavior as above.
    pub expected_user_id: Option<String>,
    /// Frames the server sends to the client right after a successful handshake.
    pub frames_to_send: Vec<Message>,
    /// Number of frames to read from the client and capture before finishing.
    pub read_frames: usize,
    /// If set, the server sends this WS close frame (code, reason) once done.
    pub close: Option<(u16, String)>,
}

/// What the fake server observed on the one connection it served.
#[derive(Debug, Default, Clone)]
pub struct FakeWsCapture {
    pub path: String,
    /// The query of the handshake's URL, if it had one.
    pub query: Option<String>,
    /// Header names are lower-cased (as `http::HeaderMap` stores them).
    pub headers: HashMap<String, String>,
    pub received: Vec<Message>,
}

pub struct FakeWsServer {
    /// Base URL of the server, e.g. `ws://127.0.0.1:PORT`. Join a path onto
    /// this the same way `TplusWsClient` does (`Self::ws_url(base).join(...)`).
    pub url: Url,
    handle: JoinHandle<anyhow::Result<FakeWsCapture>>,
}

impl FakeWsServer {
    /// Bind an ephemeral localhost port and accept exactly one WS connection
    /// per `script`, in a background task.
    pub async fn start(script: FakeWsScript) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind ephemeral port");
        let addr = listener.local_addr().expect("local_addr");
        let url = Url::parse(&format!("ws://{addr}")).expect("valid ws url");

        let handle = tokio::spawn(Self::serve_one(listener, script));

        Self { url, handle }
    }

    async fn serve_one(
        listener: TcpListener,
        script: FakeWsScript,
    ) -> anyhow::Result<FakeWsCapture> {
        let (stream, _peer) = listener.accept().await?;

        let captured: Mutex<(String, Option<String>, HashMap<String, String>)> =
            Mutex::new(Default::default());
        let callback = |req: &Request, mut response: Response| {
            let path = req.uri().path().trim_start_matches('/').to_string();
            let headers = req
                .headers()
                .iter()
                .map(|(name, value)| {
                    (
                        name.as_str().to_ascii_lowercase(),
                        value.to_str().unwrap_or_default().to_string(),
                    )
                })
                .collect::<HashMap<_, _>>();

            if let Some(expected) = &script.expected_path
                && &path != expected
            {
                return Err(reject(StatusCode::NOT_FOUND));
            }
            if let Some(expected) = &script.expected_bearer
                && headers.get("authorization") != Some(expected)
            {
                return Err(reject(StatusCode::UNAUTHORIZED));
            }
            if let Some(expected) = &script.expected_user_id
                && headers.get("user-id") != Some(expected)
            {
                return Err(reject(StatusCode::UNAUTHORIZED));
            }

            // Accept an offered subprotocol (`tplus.ws.v1`), as the OMS does.
            if let Some(protocol) = req.headers().get("sec-websocket-protocol") {
                response
                    .headers_mut()
                    .insert("sec-websocket-protocol", protocol.clone());
            }
            *captured.lock().unwrap() = (path, req.uri().query().map(str::to_string), headers);
            Ok(response)
        };

        let mut ws_stream = tokio_tungstenite::accept_hdr_async(stream, callback).await?;
        let (path, query, headers) = captured.into_inner().unwrap();

        for frame in script.frames_to_send {
            ws_stream.send(frame).await?;
        }

        let mut received = Vec::with_capacity(script.read_frames);
        for _ in 0..script.read_frames {
            match ws_stream.next().await {
                Some(Ok(msg)) => received.push(msg),
                Some(Err(e)) => return Err(e.into()),
                None => break,
            }
        }

        if let Some((code, reason)) = script.close {
            ws_stream
                .send(Message::Close(Some(CloseFrame {
                    code: CloseCode::from(code),
                    reason: reason.into(),
                })))
                .await?;
        }

        Ok(FakeWsCapture {
            path,
            query,
            headers,
            received,
        })
    }

    /// Wait for the scripted connection to finish and return what it observed.
    pub async fn finish(self) -> anyhow::Result<FakeWsCapture> {
        self.handle.await?
    }
}

/// The stream type every `TplusWsClient::subscribe_*` method hands back.
pub type TplusStream =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// `TplusWsClient::local` builds a rustls config, which needs a process-wide
/// `CryptoProvider`. Install ring explicitly in case a transitive dep links
/// in a second provider and defeats auto-selection (ring is the only
/// backend this workspace compiles - see the workspace rustls entry).
pub fn ensure_crypto_provider() {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

/// The never-expiring token the fake servers below are scripted to demand as
/// `Authorization: Bearer test-token`.
pub fn test_auth_token() -> AuthToken {
    AuthToken {
        token: "test-token".to_string(),
        expiry_ns: u64::MAX,
    }
}

/// Start a fake server for `script` and return an authenticated client for it.
/// Subscribing is left to the caller: the `subscribe_*` methods differ in path
/// and in what the test then does with the stream, and most scripts embed the
/// user's hex id, so the caller owns the `User` too.
pub async fn authed_ws(script: FakeWsScript) -> (FakeWsServer, TplusWsClient) {
    ensure_crypto_provider();
    let server = FakeWsServer::start(script).await;
    let mut client = TplusWsClient::local(server.url.clone());
    client.set_auth_token(test_auth_token());
    (server, client)
}

/// The preamble every `/stream` test shares: a fake server scripted on the `stream`
/// path with the standard bearer, an authenticated client, and the connected
/// `StreamSocket` opened with `connect_stream`. `user` is the caller's
/// because several tests build their `frames_to_send` out of orders signed by it.
/// The OMS sends [`stream_welcome`] first; scripts that read it include it.
pub async fn stream_socket(
    user: &User,
    frames_to_send: Vec<Message>,
    read_frames: usize,
) -> (FakeWsServer, TplusWsClient, StreamSocket) {
    let (server, client) = authed_ws(FakeWsScript {
        expected_path: Some("stream".to_string()),
        expected_bearer: Some("Bearer test-token".to_string()),
        frames_to_send,
        read_frames,
        ..Default::default()
    })
    .await;
    let stream = client
        .connect_stream(user)
        .await
        .expect("connect_stream should connect through the fake WS server");
    (server, client, stream)
}

/// The welcome frame the OMS sends first on `/stream`.
pub fn stream_welcome() -> Message {
    envelope(
        "welcome",
        Some("control"),
        None,
        Some(
            serde_json::json!({"type": "stream", "channels": [{"name": "control"}], "errors": null}),
        ),
        None,
    )
}

/// A `tplus.ws.v1` reply envelope on `/stream`'s `control` channel.
pub fn control_envelope(
    kind: &str,
    request_id: Option<&str>,
    data: Option<serde_json::Value>,
    error: Option<serde_json::Value>,
) -> Message {
    envelope(kind, Some("control"), request_id, data, error)
}

/// A `tplus.ws.v1` envelope on `channel`.
pub fn envelope(
    kind: &str,
    channel: Option<&str>,
    request_id: Option<&str>,
    data: Option<serde_json::Value>,
    error: Option<serde_json::Value>,
) -> Message {
    Message::Text(
        serde_json::json!({
            "type": kind, "channel": channel, "request_id": request_id,
            "timestamp_ns": 1, "data": data, "error": error
        })
        .to_string()
        .into(),
    )
}

/// The path + `Authorization` + `User-Id` triple every authenticated
/// `subscribe_*` handshake must carry.
pub fn assert_bearer_and_user_id(capture: &FakeWsCapture, expected_path: &str, user_id_hex: &str) {
    assert_eq!(capture.path, expected_path);
    assert_eq!(
        capture.headers.get("authorization").map(String::as_str),
        Some("Bearer test-token")
    );
    assert_eq!(
        capture.headers.get("user-id").map(String::as_str),
        Some(user_id_hex)
    );
}

pub fn sample_order(user: &User, order_id: &str, asset: AssetIdentifier) -> UserOrder {
    tplus_client::UserOrderBuilder::new(user.inner, asset, OrderSide::Buy, 2, 4)
        .order_id(UserOrderId::from_str(order_id).expect("order id"))
        .limit(10_050, 2, TimeInForce::GoodTilCancel { post_only: false })
        .build()
        .expect("valid order")
}

pub fn create_order_response_frame(
    order_id: UserOrderId,
    asset_id: AssetIdentifier,
    status: CreateOrderStatus,
    reason: Option<OrderFailureReason>,
    code: Option<&str>,
    retryable: Option<bool>,
) -> Message {
    let response = ObResponse::CreateOrderResponse {
        response: CreateOrderResponse {
            order_id,
            status,
            reason,
            processed_at_ns: 1_750_146_943_779_456_128,
            trace_id: None,
            span_id: None,
            details: None,
            code: code.map(str::to_string),
            retryable,
            tplus_order_id: None,
        },
        asset_id,
        initial_receive_timestamp_ns: None,
    };
    Message::Text(serde_json::to_string(&response).unwrap().into())
}

fn reject(status: StatusCode) -> ErrorResponse {
    Response::builder()
        .status(status)
        .body(None::<String>)
        .expect("valid error response")
}

pub fn build_mock_client(server: &MockServer) -> TplusWsClient {
    ensure_crypto_provider();
    TplusWsClient::local(Url::parse(&server.uri()).expect("mock server URI"))
}

/// Mount the nonce and auth endpoints and return a client authenticated as `user`.
pub async fn build_authed_client(
    server: &MockServer,
    user: &dyn tplus_client::AccountSigner,
) -> TplusWsClient {
    Mock::given(method("GET"))
        .and(path_regex("^/nonce/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(Nonce {
            value: "nonce-value".into(),
            expiry_ns: u64::MAX,
        }))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/auth"))
        .respond_with(ResponseTemplate::new(200).set_body_json(AuthToken {
            token: "tok".into(),
            expiry_ns: u64::MAX,
        }))
        .mount(server)
        .await;

    let mut client = build_mock_client(server);
    client
        .authenticate(user)
        .await
        .expect("login against the mock server");
    client
}

/// A mock of the `verb` requests to `route`.
pub fn match_route(verb: &str, route: impl Into<String>) -> MockBuilder {
    Mock::given(method(verb)).and(path(route))
}

/// A mock of the `verb` requests to `route` carrying the bearer token.
pub fn match_bearer_route(verb: &str, route: impl Into<String>) -> MockBuilder {
    match_route(verb, route).and(header("Authorization", "Bearer tok"))
}

/// A mock OMS with a client for a random user.
pub struct MockOms {
    pub server: MockServer,
    pub client: TplusWsClient,
    pub user: User,
}

impl MockOms {
    /// Start the server with the client authenticated as the user.
    pub async fn start() -> Self {
        let server = MockServer::start().await;
        let user = User::random();
        let client = build_authed_client(&server, &user).await;
        Self {
            server,
            client,
            user,
        }
    }

    /// Start the server with the client unauthenticated.
    pub async fn start_unauthenticated() -> Self {
        let server = MockServer::start().await;
        let client = build_mock_client(&server);
        Self {
            server,
            client,
            user: User::random(),
        }
    }

    /// The user's hex public key, as OMS routes take it.
    pub fn user_id(&self) -> String {
        hex::encode(self.user.inner.0)
    }

    /// A mock of the `verb` requests to `route` carrying the user's bearer token and id.
    pub fn match_user_route(&self, verb: &str, route: impl Into<String>) -> MockBuilder {
        match_bearer_route(verb, route).and(header("User-Id", self.user_id()))
    }

    /// Answer the requests `mock` matches with `response`, expecting `times` of them.
    pub async fn respond(
        &self,
        mock: MockBuilder,
        response: ResponseTemplate,
        times: impl Into<Times>,
    ) {
        mock.respond_with(response)
            .expect(times)
            .mount(&self.server)
            .await;
    }

    /// Answer every `verb` request to `route` with `status` and the JSON `body`.
    pub async fn answer(
        &self,
        verb: &str,
        route: impl Into<String>,
        status: u16,
        body: impl Serialize,
    ) {
        let response = ResponseTemplate::new(status).set_body_json(body);
        self.respond(match_route(verb, route), response, ..).await;
    }

    /// Answer the one request `mock` matches with `status` and the JSON `body`.
    pub async fn answer_once(&self, mock: MockBuilder, status: u16, body: impl Serialize) {
        let response = ResponseTemplate::new(status).set_body_json(body);
        self.respond(mock, response, 1).await;
    }

    /// The number of requests the server received.
    pub async fn count_requests(&self) -> usize {
        self.server
            .received_requests()
            .await
            .expect("request recording is on")
            .len()
    }

    /// The JSON bodies of the `verb` requests the server received at `route`, in order.
    pub async fn read_request_bodies(&self, verb: &str, route: &str) -> Vec<Value> {
        self.server
            .received_requests()
            .await
            .expect("request recording is on")
            .iter()
            .filter(|request| request.method.as_str() == verb && request.url.path() == route)
            .map(|request| serde_json::from_slice(&request.body).unwrap_or(Value::Null))
            .collect()
    }
}

pub fn build_usd_token() -> AssetAddress {
    AssetAddress::from_evm(USD_TOKEN_EVM_ADDRESS, EvmChain::ArbitrumOne as u64)
}

/// One `HistoricalUserOrder` row of an MDS order-history page.
pub fn historical_order_value(order_id: &str) -> serde_json::Value {
    serde_json::json!({
        "order_id": order_id,
        "base_asset": serde_json::to_value(AssetIdentifier::Index(1)).unwrap(),
        "account_index": 1,
        "is_spot": false,
        "side": "Buy",
        "limit_price": "100.5",
        "quantity": "2",
        "amount": null,
        "finalized_filled_quantity": "0",
        "finalized_filled_amount": "0",
        "finalized_trading_fees_amount": "0",
        "good_until_timestamp_ns": null,
        "timestamp_ns": 10,
        "canceled": false,
        "status": "Open",
        "trigger_above_price": null,
        "trigger_below_price": null,
        "trigger_touched": null,
        "trigger_enabled_quantity": null,
        "parent_id": null,
        "last_update_timestamp_ns": 10,
        "is_immediate_or_cancel": false,
        "is_fill_or_kill": false,
        "is_liquidation": false,
        "is_auto_deleverage": false,
        "is_reduce_only": false
    })
}

/// A signer whose signing service answers as the OMS does to an expired session.
#[derive(Clone)]
pub struct RefusingSigner(pub UserPublicKey);

impl tplus_client::AccountSigner for RefusingSigner {
    fn account(&self) -> UserPublicKey {
        self.0
    }

    fn signing_parts(
        &self,
        _: &[u8],
    ) -> anyhow::Result<(Vec<u8>, Vec<orderbook_messages::multisig::AdditionalSigner>)> {
        let body =
            r#"{"error": {"code": "TOKEN_EXPIRED", "message": "the wallet refused to sign"}}"#;
        Err(tplus_client::RestError::from_response(reqwest::StatusCode::UNAUTHORIZED, body).into())
    }

    fn to_shared(&self) -> std::sync::Arc<dyn tplus_client::AccountSigner> {
        std::sync::Arc::new(self.clone())
    }
}
