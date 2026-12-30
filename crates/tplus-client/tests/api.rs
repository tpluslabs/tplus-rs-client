//! One gateway origin, distinct service sessions, and opt-in bounded auth refresh.
mod support;

use ed25519_dalek::Verifier;
use oms_messages::auth::{AuthRequest, AuthToken, Nonce};
use orderbook_messages::{AssetIdentifier, user::User};
use rustls::ServerConfig;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use support::{
    FakeWsScript, FakeWsServer, MockOms, RefusingSigner, historical_order_value, match_route,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tplus_client::{
    AccountSigner, RestError, TplusApiClient, TplusClient, TplusWsClient, UserOrdersQuery,
    UserTradesQuery,
};
use url::Url;
use wiremock::ResponseTemplate;
use wiremock::matchers::{body_partial_json, header, query_param};

fn token(value: &str) -> AuthToken {
    AuthToken {
        token: value.into(),
        expiry_ns: u64::MAX,
    }
}

fn gateway(origin: &MockOms) -> TplusApiClient {
    TplusApiClient::new(Url::parse(&origin.server.uri()).unwrap()).unwrap()
}

async fn auth_endpoints(origin: &MockOms, user: &User, prefix: &str, value: &str) {
    let nonce = Nonce {
        value: format!("{value}-nonce"),
        expiry_ns: u64::MAX,
    };
    let route = format!("/{prefix}nonce/{}", hex::encode(user.inner.0));
    origin
        .answer_once(match_route("GET", route), 200, nonce)
        .await;
    let mock = match_route("POST", format!("/{prefix}auth")).and(body_partial_json(
        serde_json::json!({"user_id": user.inner}),
    ));
    origin.answer_once(mock, 200, token(value)).await;
}

fn auth_failure() -> ResponseTemplate {
    ResponseTemplate::new(401).set_body_json(serde_json::json!({
        "error": {"code": "UNAUTHORIZED", "message": "Invalid or missing auth token"}
    }))
}

fn received_order() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(serde_json::json!({
        "order_id": "gateway-order", "status": "Received", "reason": null,
        "processed_at_ns": 42, "trace_id": null, "span_id": null, "details": null
    }))
}

async fn private_history(origin: &MockOms, user: &User, oms_token: &str, mds_token: &str) {
    let mock = match_route("GET", format!("/trades/user/{}", hex::encode(user.inner.0)))
        .and(header("Authorization", format!("Bearer {mds_token}")))
        .and(header("oms-Authorization", format!("Bearer {oms_token}")))
        .and(header("mds-Authorization", format!("Bearer {mds_token}")))
        .and(header("User-Id", hex::encode(user.inner.0)));
    origin
        .answer_once(mock, 200, serde_json::json!({"trades": []}))
        .await;
}

#[tokio::test]
async fn one_origin_authenticates_both_service_sessions_for_each_shards_user() {
    let origin = MockOms::start_unauthenticated().await;
    for shard in [1, 2] {
        let user = User::random();
        let oms_token = format!("oms-{shard}");
        let mds_token = format!("mds-{shard}");
        auth_endpoints(&origin, &user, "", &oms_token).await;
        auth_endpoints(&origin, &user, "market-data/", &mds_token).await;
        private_history(&origin, &user, &oms_token, &mds_token).await;
        let mock = match_route("GET", format!("/orders/user/{}", hex::encode(user.inner.0)))
            .and(header("Authorization", format!("Bearer {oms_token}")))
            .and(header("oms-Authorization", format!("Bearer {oms_token}")))
            .and(header("mds-Authorization", format!("Bearer {mds_token}")))
            .and(header("User-Id", hex::encode(user.inner.0)));
        let body = serde_json::json!({ "orders": [], "has_next_page": false, "next_page": null });
        origin.answer_once(mock, 200, body).await;
        let mut api = gateway(&origin);
        api.authenticate(&user).await.unwrap();
        assert!(
            api.oms
                .get_open_orders(&hex::encode(user.inner.0), &user)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            api.mds
                .get_user_trades(
                    &hex::encode(user.inner.0),
                    None,
                    UserTradesQuery::default(),
                    None,
                    &user
                )
                .await
                .unwrap()
                .is_empty()
        );
    }
    for request in origin.server.received_requests().await.unwrap() {
        if request.url.path().ends_with("/auth") {
            let auth: AuthRequest = request.body_json().unwrap();
            let service = if request.url.path().starts_with("/market-data/") {
                "mds"
            } else {
                "oms"
            };
            let expected = format!("{service}.login.v1:{}", auth.nonce);
            auth.user_id
                .verify(expected.as_bytes(), &auth.signature)
                .unwrap();
        }
    }
}

#[tokio::test]
async fn rejected_oms_session_refreshes_once_and_updates_mds_scoped_headers() {
    let origin = MockOms::start_unauthenticated().await;
    let user = &origin.user;
    let order = support::sample_order(user, "gateway-order", AssetIdentifier::Index(1));
    auth_endpoints(&origin, user, "", "new-oms").await;
    private_history(&origin, user, "new-oms", "mds-token").await;
    for (bearer, response) in [
        ("Bearer stale-oms", auth_failure()),
        ("Bearer new-oms", received_order()),
    ] {
        let mock = match_route("POST", "/orders/create")
            .and(header("Authorization", bearer))
            .and(header("mds-Authorization", "Bearer mds-token"));
        origin.respond(mock, response, 1).await;
    }
    let mut api = gateway(&origin);
    api.oms.set_auth_token(token("stale-oms"));
    api.mds.set_auth_token(token("mds-token"));
    let signer: &dyn AccountSigner = user;
    let response = api
        .with_oms_auth_retry(signer, async |oms, user| {
            oms.create_order_rest(&order, user).await
        })
        .await
        .unwrap();
    assert_eq!(response.order_id.as_ref(), "gateway-order");
    api.mds
        .get_user_trades(
            &hex::encode(user.inner.0),
            None,
            UserTradesQuery::default(),
            None,
            user,
        )
        .await
        .unwrap();
    assert_eq!(origin.count_requests().await, 5);
}

#[tokio::test]
async fn a_signer_refusal_reaches_the_caller_and_nothing_signed_is_sent() {
    let origin = MockOms::start_unauthenticated().await;
    let order = support::sample_order(&origin.user, "refused", AssetIdentifier::Index(1));
    let signer = RefusingSigner(origin.user.inner);
    let nonce = Nonce {
        value: "nonce".into(),
        expiry_ns: u64::MAX,
    };
    let route = format!("/nonce/{}", hex::encode(signer.0.0));
    origin
        .answer_once(match_route("GET", route), 200, nonce)
        .await;
    let mut api = gateway(&origin);

    let login = api.oms.authenticate(&signer).await.unwrap_err();
    assert!(format!("{login:#}").contains("the wallet refused to sign"));
    api.oms.set_auth_token(token("oms"));
    let create = api
        .oms
        .create_order_rest(&order, &signer)
        .await
        .unwrap_err();
    assert!(format!("{create:#}").contains("the wallet refused to sign"));
    assert_eq!(origin.count_requests().await, 1, "only the login nonce");
}

#[tokio::test]
async fn a_signers_own_session_error_is_not_retried_as_a_rejected_oms_session() {
    let origin = MockOms::start_unauthenticated().await;
    let order = support::sample_order(&origin.user, "refused", AssetIdentifier::Index(1));
    let signer = RefusingSigner(origin.user.inner);
    let mut api = gateway(&origin);
    api.oms.set_auth_token(token("oms"));

    let error = api
        .with_oms_auth_retry(&signer, async |oms, user| {
            oms.create_order_rest(&order, user).await
        })
        .await
        .unwrap_err();

    let message = format!("{error:#}");
    assert!(message.contains("the wallet refused to sign"), "{message}");
    assert_eq!(message.matches("signing failed").count(), 1, "{message}");
    assert_eq!(origin.count_requests().await, 0, "no login is attempted");
}

/// Refuses its first signature as [`RefusingSigner`] does, then signs as `user`.
struct RefusesOnce {
    user: User,
    calls: AtomicUsize,
}

impl AccountSigner for RefusesOnce {
    fn account(&self) -> orderbook_messages::user::UserPublicKey {
        self.user.inner
    }

    fn signing_parts(
        &self,
        payload: &[u8],
    ) -> anyhow::Result<(Vec<u8>, Vec<orderbook_messages::multisig::AdditionalSigner>)> {
        if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
            return RefusingSigner(self.user.inner).signing_parts(payload);
        }
        self.user.signing_parts(payload)
    }

    fn to_shared(&self) -> Arc<dyn AccountSigner> {
        Arc::new(self.user.clone())
    }
}

#[tokio::test]
async fn a_signers_own_session_error_is_not_retried_when_the_callback_signs_directly() {
    let origin = MockOms::start_unauthenticated().await;
    let signer = RefusesOnce {
        user: origin.user.clone(),
        calls: AtomicUsize::new(0),
    };
    let mut api = gateway(&origin);
    api.oms.set_auth_token(token("oms"));

    let error = api
        .with_oms_auth_retry(&signer, async |_, user| user.signing_parts(b"payload"))
        .await
        .unwrap_err();

    assert!(format!("{error:#}").contains("the wallet refused to sign"));
    assert_eq!(signer.calls.load(Ordering::SeqCst), 1, "signed once");
    assert_eq!(origin.count_requests().await, 0, "no login is attempted");
}

#[tokio::test]
async fn a_signers_own_session_error_is_not_retried_when_the_callback_signs_on_a_shared_handle() {
    let origin = MockOms::start_unauthenticated().await;
    let signer = RefusingSigner(origin.user.inner);
    let mut api = gateway(&origin);
    api.oms.set_auth_token(token("oms"));

    let error = api
        .with_oms_auth_retry(&signer, async |_, user| {
            let shared = user.to_shared();
            tokio::task::spawn_blocking(move || shared.signing_parts(b"payload")).await?
        })
        .await
        .unwrap_err();

    assert!(format!("{error:#}").contains("the wallet refused to sign"));
    assert_eq!(origin.count_requests().await, 0, "no login is attempted");
}

#[tokio::test]
async fn a_login_nonce_that_is_an_action_payload_is_not_signed() {
    let origin = MockOms::start_unauthenticated().await;
    let nonce = Nonce {
        value: r#"{"tplus_user":"00","amount":"1"}"#.into(),
        expiry_ns: u64::MAX,
    };
    let route = format!("/nonce/{}", hex::encode(origin.user.inner.0));
    origin
        .answer_once(match_route("GET", route), 200, nonce)
        .await;

    let error = gateway(&origin)
        .oms
        .authenticate(&origin.user)
        .await
        .unwrap_err();

    assert!(error.to_string().contains("login nonce"), "{error}");
    assert_eq!(origin.count_requests().await, 1, "no /auth is sent");
}

#[tokio::test]
async fn repeated_auth_rejection_is_returned_after_two_operation_requests() {
    let origin = MockOms::start_unauthenticated().await;
    let user = &origin.user;
    let order = support::sample_order(user, "gateway-order", AssetIdentifier::Index(1));
    auth_endpoints(&origin, user, "", "new-oms").await;
    origin
        .respond(match_route("POST", "/orders/create"), auth_failure(), 2)
        .await;
    let mut api = gateway(&origin);
    api.oms.set_auth_token(token("stale-oms"));
    let error = api
        .with_oms_auth_retry(user, async |oms, user| {
            oms.create_order_rest(&order, user).await
        })
        .await
        .unwrap_err();
    assert_eq!(error.downcast_ref::<RestError>().unwrap().status, 401);
    assert_eq!(origin.count_requests().await, 4);
}

#[tokio::test]
async fn a_single_service_client_presents_only_its_own_token() {
    let origin = MockOms::start_unauthenticated().await;
    let user = &origin.user;
    let order = support::sample_order(user, "oms-order", AssetIdentifier::Index(1));
    auth_endpoints(&origin, user, "", "oms").await;
    let mock = match_route("POST", "/orders/create")
        .and(header("Authorization", "Bearer oms"))
        .and(|request: &wiremock::Request| {
            !request
                .headers
                .keys()
                .any(|name| name.as_str().ends_with("-authorization"))
        });
    origin.respond(mock, received_order(), 1).await;

    let mut oms = TplusWsClient::verified_tls(Url::parse(&origin.server.uri()).unwrap()).unwrap();
    oms.authenticate(user).await.unwrap();
    oms.create_order_rest(&order, user).await.unwrap();
}

#[tokio::test]
async fn expired_and_evicted_tokens_refresh_the_session_once() {
    for code in ["TOKEN_EXPIRED", "TOKEN_EVICTED", "TOKEN_REVOKED"] {
        let origin = MockOms::start_unauthenticated().await;
        let user = &origin.user;
        let order = support::sample_order(user, "gateway-order", AssetIdentifier::Index(1));
        auth_endpoints(&origin, user, "", "new-oms").await;
        for (bearer, response) in [
            (
                "Bearer stale-oms",
                ResponseTemplate::new(401).set_body_json(serde_json::json!({
                    "error": {
                        "code": code,
                        "message": "Session token expired or was evicted"
                    }
                })),
            ),
            ("Bearer new-oms", received_order()),
        ] {
            let mock = match_route("POST", "/orders/create").and(header("Authorization", bearer));
            origin.respond(mock, response, 1).await;
        }
        let mut api = gateway(&origin);
        api.oms.set_auth_token(token("stale-oms"));
        let response = api
            .with_oms_auth_retry(user, async |oms, user| {
                oms.create_order_rest(&order, user).await
            })
            .await
            .unwrap();
        assert_eq!(response.order_id.as_ref(), "gateway-order", "{code}");
    }
}

#[tokio::test]
async fn routing_permission_and_raw_signature_errors_are_never_retried() {
    for (status, body) in [
        (
            503,
            serde_json::json!({"error": "invalid ownership rejection"}),
        ),
        (
            403,
            serde_json::json!({"error": {
                "code": "WRONG_AUTHORIZATION",
                "message": "Wrong authorization",
                "details": {"order_id": "gateway-order"},
                "retryable": false
            }}),
        ),
        (
            401,
            serde_json::json!({"status": "Rejected", "reason": "InvalidSignature"}),
        ),
        (
            401,
            serde_json::json!({"error": {
                "code": "GATEWAY_ROUTE_CHANGED",
                "message": "owner route changed; reauthenticate before retrying"
            }}),
        ),
        (
            401,
            serde_json::json!({"error": {
                "code": "GATEWAY_ROUTE_CHANGED",
                "message": "owner route changed; reauthenticate before retrying",
                "details": {"request_executed": true}
            }}),
        ),
        (
            401,
            serde_json::json!({"error": {
                "code": "GATEWAY_ROUTE_CHANGED",
                "message": "owner route changed; reauthenticate before retrying",
                "details": {"request_executed": "false"}
            }}),
        ),
    ] {
        let origin = MockOms::start_unauthenticated().await;
        let user = &origin.user;
        let order = support::sample_order(user, "gateway-order", AssetIdentifier::Index(1));
        origin
            .answer_once(match_route("POST", "/orders/create"), status, body)
            .await;
        let mut api = gateway(&origin);
        api.oms.set_auth_token(token("oms-token"));
        let error = api
            .with_oms_auth_retry(user, async |oms, user| {
                oms.create_order_rest(&order, user).await
            })
            .await
            .unwrap_err();
        assert_eq!(
            error.downcast_ref::<RestError>().unwrap().status.as_u16(),
            status
        );
        assert_eq!(origin.count_requests().await, 1);
    }
}

#[tokio::test]
async fn failed_reauthentication_stops_before_replaying_the_request() {
    let origin = MockOms::start_unauthenticated().await;
    let user = &origin.user;
    let order = support::sample_order(user, "gateway-order", AssetIdentifier::Index(1));
    origin
        .respond(match_route("POST", "/orders/create"), auth_failure(), 1)
        .await;
    let mock = match_route("GET", format!("/nonce/{}", origin.user_id()));
    origin.respond(mock, ResponseTemplate::new(503), 1).await;
    let mut api = gateway(&origin);
    api.oms.set_auth_token(token("stale-oms"));
    let error = api
        .with_oms_auth_retry(user, async |oms, user| {
            oms.create_order_rest(&order, user).await
        })
        .await
        .unwrap_err();
    assert!(error.to_string().contains("nonce request failed"));
    assert_eq!(origin.count_requests().await, 2);
}

#[tokio::test]
async fn gateway_websocket_upgrades_present_paired_service_tokens() {
    for channel in ["stream", "intent"] {
        let user = User::random();
        let user_id = hex::encode(user.inner.0);
        let path = match channel {
            "stream" => "stream",
            _ => "intent/ws",
        };
        let server = FakeWsServer::start(FakeWsScript {
            expected_path: Some(path.to_string()),
            expected_bearer: Some("Bearer oms-token".to_string()),
            expected_user_id: Some(user_id.clone()),
            ..Default::default()
        })
        .await;
        let mut api = TplusApiClient::plain_http(server.url.clone()).unwrap();
        api.oms.set_auth_token(token("oms-token"));
        api.mds.set_auth_token(token("mds-token"));
        let stream = match channel {
            "stream" => api.oms.subscribe_stream(&user).await,
            _ => api.oms.subscribe_intent(&user).await,
        }
        .unwrap();
        drop(stream);
        let captured = server.finish().await.unwrap();
        assert_eq!(captured.headers["oms-authorization"], "Bearer oms-token");
        assert_eq!(captured.headers["mds-authorization"], "Bearer mds-token");
    }
}

#[tokio::test]
async fn websocket_auth_refresh_is_bounded_and_scoped_to_the_rejected_service() {
    for channel in ["stream", "intent"] {
        let auth = MockOms::start_unauthenticated().await;
        let user = &auth.user;
        let user_id = auth.user_id();
        let ws_path = match channel {
            "stream" => "/stream",
            _ => "/intent/ws",
        };
        auth_endpoints(&auth, user, "", "fresh").await;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let auth_origin = auth.server.uri();
        // A tiny gateway fixture handles WS upgrades on the same origin as auth.
        // Auth routes redirect to wiremock so nonce signatures are exercised normally.
        let fixture = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let error =
                tokio_tungstenite::accept_hdr_async(stream, |request: &Request, _: Response| {
                    assert_eq!(request.uri().path(), ws_path);
                    assert_eq!(request.headers()["authorization"], "Bearer stale");
                    Err(Response::builder()
                        .status(401)
                        .body(None::<String>)
                        .unwrap())
                })
                .await
                .unwrap_err();
            assert!(matches!(
                error,
                tokio_tungstenite::tungstenite::Error::Http(_)
            ));

            for expected in [format!("/nonce/{user_id}"), "/auth".to_string()] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut bytes = Vec::new();
                while !bytes.ends_with(b"\r\n\r\n") {
                    bytes.push(stream.read_u8().await.unwrap());
                    assert!(bytes.len() < 8192);
                }
                let head = String::from_utf8(bytes).unwrap();
                assert_eq!(
                    head.lines()
                        .next()
                        .unwrap()
                        .split_whitespace()
                        .nth(1)
                        .unwrap(),
                    expected
                );
                let length = head
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|value| value.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                let mut body = vec![0; length];
                stream.read_exact(&mut body).await.unwrap();
                stream.write_all(format!(
                    "HTTP/1.1 307 Temporary Redirect\r\nLocation: {auth_origin}{expected}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                ).as_bytes()).await.unwrap();
                stream.shutdown().await.unwrap();
            }
            let (stream, _) = listener.accept().await.unwrap();
            let ws = tokio_tungstenite::accept_hdr_async(
                stream,
                |request: &Request, response: Response| {
                    assert_eq!(request.uri().path(), ws_path);
                    assert_eq!(request.headers()["authorization"], "Bearer fresh");
                    assert_eq!(request.headers()["oms-authorization"], "Bearer fresh");
                    assert_eq!(request.headers()["mds-authorization"], "Bearer untouched");
                    Ok(response)
                },
            )
            .await
            .unwrap();
            drop(ws);
        });
        let mut api = TplusApiClient::plain_http(base).unwrap();
        api.oms.set_auth_token(token("stale"));
        api.mds.set_auth_token(token("untouched"));
        drop(
            api.with_oms_auth_retry(user, async |oms, user| match channel {
                "stream" => oms.subscribe_stream(user).await,
                _ => oms.subscribe_intent(user).await,
            })
            .await
            .unwrap(),
        );
        tokio::time::timeout(std::time::Duration::from_secs(5), fixture)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(auth.count_requests().await, 2);
    }
}

#[tokio::test]
async fn private_history_refreshes_only_mds_and_returns_a_second_rejection() {
    for succeeds in [true, false] {
        let origin = MockOms::start_unauthenticated().await;
        let user = &origin.user;
        let user_id = origin.user_id();
        auth_endpoints(&origin, user, "market-data/", "fresh-mds").await;
        let mock = match_route("GET", format!("/trades/user/{user_id}"))
            .and(header("Authorization", "Bearer stale-mds"))
            .and(header("oms-Authorization", "Bearer untouched-oms"))
            .and(header("mds-Authorization", "Bearer stale-mds"));
        origin.respond(mock, auth_failure(), 1).await;
        if succeeds {
            private_history(&origin, user, "untouched-oms", "fresh-mds").await;
        } else {
            let mock = match_route("GET", format!("/trades/user/{user_id}"))
                .and(header("Authorization", "Bearer fresh-mds"))
                .and(header("oms-Authorization", "Bearer untouched-oms"))
                .and(header("mds-Authorization", "Bearer fresh-mds"));
            origin.respond(mock, auth_failure(), 1).await;
        }
        let mut api = gateway(&origin);
        api.oms.set_auth_token(token("untouched-oms"));
        api.mds.set_auth_token(token("stale-mds"));
        let result = api
            .with_mds_auth_retry(user, async |mds, user| {
                mds.get_user_trades(&user_id, None, UserTradesQuery::default(), None, user)
                    .await
            })
            .await;
        if succeeds {
            assert!(result.unwrap().is_empty());
        } else {
            assert_eq!(
                result
                    .unwrap_err()
                    .downcast_ref::<RestError>()
                    .unwrap()
                    .status,
                401
            );
        }
        assert_eq!(origin.count_requests().await, 4);
    }
}

#[tokio::test]
async fn validated_gateway_route_correction_refreshes_before_one_resubmission() {
    for service in ["oms", "mds"] {
        let origin = MockOms::start_unauthenticated().await;
        let user = &origin.user;
        let user_id = origin.user_id();
        let order = support::sample_order(user, "gateway-order", AssetIdentifier::Index(1));
        let (prefix, verb, endpoint, response) = if service == "oms" {
            ("", "POST", "/orders/create".to_string(), received_order())
        } else {
            (
                "market-data/",
                "GET",
                format!("/trades/user/{user_id}"),
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"trades": []})),
            )
        };
        auth_endpoints(&origin, user, prefix, "fresh").await;
        let correction = ResponseTemplate::new(401).set_body_json(serde_json::json!({
            "error": {
                "code": "GATEWAY_ROUTE_CHANGED",
                "message": "owner route changed; reauthenticate before retrying",
                "details": {"request_executed": false},
                "retryable": false
            }
        }));
        let other = if service == "oms" { "mds" } else { "oms" };
        for (bearer, response) in [("stale", correction), ("fresh", response)] {
            let mock = match_route(verb, &endpoint)
                .and(header("Authorization", format!("Bearer {bearer}")))
                .and(header(
                    format!("{service}-Authorization"),
                    format!("Bearer {bearer}"),
                ))
                .and(header(format!("{other}-Authorization"), "Bearer untouched"));
            origin.respond(mock, response, 1).await;
        }
        let mut api = gateway(&origin);
        if service == "oms" {
            api.oms.set_auth_token(token("stale"));
            api.mds.set_auth_token(token("untouched"));
            api.with_oms_auth_retry(user, async |oms, user| {
                oms.create_order_rest(&order, user).await
            })
            .await
            .unwrap();
        } else {
            api.mds.set_auth_token(token("stale"));
            api.oms.set_auth_token(token("untouched"));
            api.with_mds_auth_retry(user, async |mds, user| {
                mds.get_user_trades(&user_id, None, UserTradesQuery::default(), None, user)
                    .await
            })
            .await
            .unwrap();
        }
        assert_eq!(origin.count_requests().await, 4);
    }
}

/// A self-signed certificate for `localhost` and its key. No root vouches for it.
const UNTRUSTED_CERT: &str = "-----BEGIN CERTIFICATE-----
MIIBdDCCARqgAwIBAgIUKr9pPFRzlmTerw5k4SDuUVCTLagwCgYIKoZIzj0EAwIw
FDESMBAGA1UEAwwJbG9jYWxob3N0MCAXDTI2MTExODE5MjMyOVoYDzIxMjYxMDI1
MTkyMzI5WjAUMRIwEAYDVQQDDAlsb2NhbGhvc3QwWTATBgcqhkjOPQIBBggqhkjO
PQMBBwNCAAR3WPTyjscHkp7zaIpUNzG9BUkfSC3wI/tWatR70DwjxAyK5n7RReDi
enoHib6StiF/rGTNdLszkwGpdplGdhgso0gwRjAdBgNVHQ4EFgQUIcWw2/dGHR35
n8AR5l6F+DpxXcYwDwYDVR0TAQH/BAUwAwEB/zAUBgNVHREEDTALgglsb2NhbGhv
c3QwCgYIKoZIzj0EAwIDSAAwRQIgQ1l5eyvmweRWZAAv1XqsiZquG1OIlvw/MBsf
T9b7kdICIQDewVDgiGLPV8GDNCsPw1he/vG9xVADKv+F3VNTpgo8Qg==
-----END CERTIFICATE-----";
const UNTRUSTED_KEY: &str = "-----BEGIN PRIVATE KEY-----
MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgTDFEY0SZUh8NEeEX
dbNJzhW364uq3yX8shNxFIm+s5GhRANCAAR3WPTyjscHkp7zaIpUNzG9BUkfSC3w
I/tWatR70DwjxAyK5n7RReDienoHib6StiF/rGTNdLszkwGpdplGdhgs
-----END PRIVATE KEY-----";

#[tokio::test]
async fn a_certificate_no_root_vouches_for_is_refused_over_http_and_websocket() {
    let user = User::random();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let base = Url::parse(&format!("https://localhost:{port}")).unwrap();
    // Building a client also selects the crypto provider the server needs.
    let mut verifying = TplusApiClient::new(base.clone()).unwrap();
    let mut trusting = TplusApiClient::local(base).unwrap();

    let config = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from_pem_slice(UNTRUSTED_CERT.as_bytes()).unwrap()],
            PrivateKeyDer::from_pem_slice(UNTRUSTED_KEY.as_bytes()).unwrap(),
        )
        .unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let handshakes = Arc::new(AtomicUsize::new(0));
    let completed = handshakes.clone();
    tokio::spawn(async move {
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            let (acceptor, completed) = (acceptor.clone(), completed.clone());
            tokio::spawn(async move {
                if let Ok(mut stream) = acceptor.accept(socket).await {
                    completed.fetch_add(1, Ordering::SeqCst);
                    let _ = stream
                        .write_all(b"HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\n\r\n")
                        .await;
                }
            });
        }
    });

    assert!(verifying.authenticate(&user).await.is_err());
    verifying.oms.set_auth_token(token("oms-token"));
    assert!(verifying.oms.subscribe_stream(&user).await.is_err());
    assert_eq!(
        handshakes.load(Ordering::SeqCst),
        0,
        "the verifying client must not finish a handshake with this server"
    );

    // The server itself works: a client that skips verification gets through
    // to its answer, so the refusals above were about trust.
    assert!(trusting.authenticate(&user).await.is_err());
    assert!(handshakes.load(Ordering::SeqCst) > 0);
}

/// An authenticated read whose session is rejected refreshes once, like a mutation.
#[tokio::test]
async fn rejected_session_on_an_authenticated_read_refreshes_once() {
    let origin = MockOms::start_unauthenticated().await;
    let user = &origin.user;
    let user_id = hex::encode(user.inner.0);
    auth_endpoints(&origin, user, "", "new-oms").await;
    for (bearer, response) in [
        ("Bearer stale-oms", auth_failure()),
        (
            "Bearer new-oms",
            ResponseTemplate::new(200).set_body_json(serde_json::json!([])),
        ),
    ] {
        let mock = match_route("GET", format!("/withdrawal/status/{user_id}"))
            .and(header("Authorization", bearer));
        origin.respond(mock, response, 1).await;
    }
    let mut api = gateway(&origin);
    api.oms.set_auth_token(token("stale-oms"));
    let status = api
        .with_oms_auth_retry(user, async |oms, user| {
            oms.get_withdrawal_status(&hex::encode(user.account().0), user)
                .await
        })
        .await
        .unwrap();
    assert!(status.is_empty());
}

/// The gateway's unprefixed `/orders/user/...` is the OMS's open-orders read, which
/// ignores the history filters and has no continuation past one page; the MDS
/// handle reads order history under `/market-data`, where the MDS serves it.
#[tokio::test]
async fn mds_order_history_goes_to_the_gateways_market_data_prefix_with_its_filters() {
    let origin = MockOms::start_unauthenticated().await;
    let user = &origin.user;
    let user_id = origin.user_id();
    let mut api = gateway(&origin);
    api.oms.set_auth_token(token("oms"));
    api.mds.set_auth_token(token("mds"));
    let filters: UserOrdersQuery = serde_json::from_value(serde_json::json!({
        "start_time": 5,
        "end_time": 9,
        "side": "Sell",
        "status": "Completed",
        "order_id": "reused",
    }))
    .unwrap();

    for (path, next_page) in [
        (format!("/market-data/orders/user/{user_id}"), None),
        (format!("/market-data/orders/user/{user_id}/7"), Some(1)),
    ] {
        let page = |page: &str| {
            match_route("GET", path.clone())
                .and(header("Authorization", "Bearer mds"))
                .and(query_param("page", page))
                .and(query_param("limit", "1000"))
                .and(query_param("start_time", "5"))
                .and(query_param("end_time", "9"))
                .and(query_param("side", "Sell"))
                .and(query_param("status", "Completed"))
                .and(query_param("order_id", "reused"))
        };
        let body = serde_json::json!({
            "orders": [historical_order_value("reused")],
            "has_next_page": next_page.is_some(),
            "next_page": next_page,
        });
        origin.answer_once(page("0"), 200, body).await;
        if next_page.is_some() {
            let body = serde_json::json!({
                "orders": [historical_order_value("reused")],
                "has_next_page": false,
                "next_page": null,
            });
            origin.answer_once(page("1"), 200, body).await;
        }
    }

    let all = api
        .mds
        .get_user_orders_matching(&user_id, &filters, user)
        .await
        .unwrap();
    assert_eq!(all.len(), 1);
    let one_market = api
        .mds
        .get_user_orders_for_asset(&user_id, AssetIdentifier::Index(7), &filters, user)
        .await
        .unwrap();
    assert_eq!(
        one_market.len(),
        2,
        "the second page past the first is read"
    );

    // The unfiltered read takes the same route.
    origin
        .answer_once(
            match_route("GET", format!("/market-data/orders/user/{user_id}"))
                .and(query_param("page", "0")),
            200,
            serde_json::json!({"orders": [], "next_page": null}),
        )
        .await;
    assert!(
        api.mds
            .get_user_orders(&user_id, user)
            .await
            .unwrap()
            .is_empty()
    );
    // MDS trade history is not remapped: the gateway routes `/trades/user/...` to the MDS.
    private_history(&origin, user, "oms", "mds").await;
    assert!(
        api.mds
            .get_user_trades(&user_id, None, UserTradesQuery::default(), None, user)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(origin.count_requests().await, 5);
}

#[tokio::test]
async fn trade_totals_use_the_mds_session_and_preserve_exact_amounts() {
    use orderbook_messages::order_side::OrderSide;
    use tplus_client::TradeTotalsQuery;
    let origin = MockOms::start_unauthenticated().await;
    let user_id = origin.user_id();
    let mut api = gateway(&origin);
    api.oms.set_auth_token(token("oms"));
    api.mds.set_auth_token(token("mds"));
    let request = match_route("GET", format!("/trade-totals/user/{user_id}"))
        .and(header("Authorization", "Bearer mds"))
        .and(header("User-Id", user_id))
        .and(query_param("asset_id", "10"))
        .and(query_param("sub_account", "1"))
        .and(query_param("side", "BUY"))
        .and(query_param("start_timestamp_ns", "0"))
        .and(query_param("end_timestamp_ns", "3600000000000"))
        .and(query_param("cursor", "first_key-1"))
        .and(query_param("limit", "1"));
    let amount = "0.000000000000000000000000000000000001";
    origin
        .answer_once(
            request,
            200,
            serde_json::json!({
                "totals": [{
                    "asset_id": "10", "sub_account": 1, "side": "Buy",
                    "is_liquidation":false, "is_auto_deleverage":false, "bucket_start_ns":0,
                    "quantity":"0.000000000000000001", "amount":amount,
                    "fees_paid":"0.001", "rebates_received":"0"
                }],
                "has_next_page":true, "next_cursor":"second_key-2"
            }),
        )
        .await;
    let query = TradeTotalsQuery {
        asset_id: Some(AssetIdentifier::Index(10)),
        sub_account: Some(1),
        side: Some(OrderSide::Buy),
        hours_ns: Some(0..3_600_000_000_000),
        cursor: Some("first_key-1".into()),
        limit: Some(1),
    };
    let page = api
        .mds
        .get_user_trade_totals(query, &origin.user)
        .await
        .unwrap();
    assert!(page.has_next_page);
    assert_eq!(page.next_cursor.as_deref(), Some("second_key-2"));
    assert_eq!(page.totals[0].amount, amount);
    assert_eq!(page.totals[0].bucket_start_ns, Some(0));
}

#[tokio::test]
async fn payment_totals_use_mds_auth_and_preserve_missing_gross() {
    let origin = MockOms::start_unauthenticated().await;
    let user_id = origin.user_id();
    let mut api = gateway(&origin);
    api.oms.set_auth_token(token("oms"));
    api.mds.set_auth_token(token("mds"));
    let request = match_route("GET", format!("/payment-totals/user/{user_id}"))
        .and(header("Authorization", "Bearer mds"))
        .and(header("User-Id", user_id))
        .and(query_param("asset_id", "7"))
        .and(query_param("sub_account", "0"))
        .and(query_param("start_timestamp_ns", "0"))
        .and(query_param("end_timestamp_ns", "3600000000000"))
        .and(query_param("cursor", "first_key-1"))
        .and(query_param("limit", "1"));
    let amount = "-10000000000000000000000000000.000000000000000001";
    origin.answer_once(request,200,serde_json::json!({
        "totals":[{"asset_id":"7","sub_account":0,"bucket_start_ns":0,"receipt_count":2,"gross_receipt_count":1,
            "funding_amount":amount,"borrow_interest_amount":"0","quote_borrow_interest_amount":"0","gross":null}],
        "has_next_page":true,"next_cursor":"second_key-2"
    })).await;
    let page = api
        .mds
        .get_user_payment_totals(
            tplus_client::PaymentTotalsQuery {
                asset_id: Some(7),
                sub_account: Some(0),
                start_timestamp_ns: Some(0),
                end_timestamp_ns: Some(3_600_000_000_000),
                cursor: Some("first_key-1".into()),
                limit: Some(1),
            },
            &origin.user,
        )
        .await
        .unwrap();
    assert_eq!(page.next_cursor.as_deref(), Some("second_key-2"));
    assert_eq!(page.totals[0].funding_amount, amount);
    assert_eq!(page.totals[0].gross, None);
}

#[tokio::test]
async fn cumulative_payment_totals_omit_unset_query_fields() {
    let origin = MockOms::start().await;
    let path = format!("/payment-totals/user/{}", origin.user_id());
    for (asset_id, expected) in [(None, ""), (Some(7), "asset_id=7")] {
        let request = match_route("GET", &path).and(move |request: &wiremock::Request| {
            request.url.query().unwrap_or_default() == expected
        });
        origin
            .answer_once(
                request,
                200,
                serde_json::json!({"totals": [], "has_next_page": false, "next_cursor": null}),
            )
            .await;
        let query = tplus_client::PaymentTotalsQuery {
            asset_id,
            ..Default::default()
        };
        let page = origin
            .client
            .get_user_payment_totals(query, &origin.user)
            .await
            .unwrap();
        assert!(page.totals.is_empty());
    }
}
