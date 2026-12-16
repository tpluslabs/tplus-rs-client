//! Request timeout, `SERVER_BUSY` retries and proactive token renewal.
mod support;

use oms_messages::auth::{AuthToken, Nonce};
use orderbook_messages::AssetIdentifier;
use orderbook_messages::user::User;
use std::time::{Duration, Instant};
use support::{MockOms, match_route, sample_order};
use tplus_client::{
    RENEWAL_TIMEOUT, RequestTimeoutError, RestError, RestErrorPayload, ServerBusyRetry, TplusClient,
};
use wiremock::ResponseTemplate;
use wiremock::matchers::header;

fn now_ns() -> u64 {
    u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
    )
    .unwrap()
}

fn server_time() -> serde_json::Value {
    serde_json::json!({"server_time_ns": 1_000_000, "server_time_ms": 1})
}

fn busy(retry_after: &str) -> ResponseTemplate {
    ResponseTemplate::new(503)
        .insert_header("Retry-After", retry_after)
        .set_body_json(serde_json::json!({
            "error": {"code": "SERVER_BUSY", "message": "OMS is temporarily overloaded"}
        }))
}

fn received_order() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(serde_json::json!({
        "order_id": "busy-order", "status": "Received", "reason": null,
        "processed_at_ns": 42, "trace_id": null, "span_id": null, "details": null
    }))
}

#[tokio::test]
async fn requests_time_out_after_the_configured_timeout_and_not_without_one() {
    let oms = MockOms::start_unauthenticated().await;
    oms.respond(
        match_route("GET", "/time"),
        ResponseTemplate::new(200)
            .set_body_json(server_time())
            .set_delay(Duration::from_millis(400)),
        2,
    )
    .await;

    let error = oms
        .client
        .clone()
        .with_request_timeout(Some(Duration::from_millis(50)))
        .get_server_time()
        .await
        .unwrap_err();
    let timeout = error.downcast_ref::<RequestTimeoutError>().unwrap();
    assert_eq!(timeout.method, reqwest::Method::GET);
    assert_eq!(timeout.path, "/time");
    assert_eq!(timeout.timeout, Some(Duration::from_millis(50)));
    assert!(!timeout.outcome_unknown);

    oms.client
        .clone()
        .with_request_timeout(None)
        .get_server_time()
        .await
        .unwrap();
}

/// A write whose deadline passes may have been applied: it fails with a typed
/// error saying so, and is not sent again, `SERVER_BUSY` retries on or not.
#[tokio::test]
async fn a_timed_out_write_has_an_unknown_outcome_and_is_not_resent() {
    let oms = MockOms::start().await;
    let order = sample_order(&oms.user, "slow-order", AssetIdentifier::Index(1));
    oms.respond(
        match_route("POST", "/orders/create"),
        received_order().set_delay(Duration::from_millis(400)),
        1,
    )
    .await;

    let error = oms
        .client
        .clone()
        .with_request_timeout(Some(Duration::from_millis(50)))
        .create_order_rest(&order, &oms.user)
        .await
        .unwrap_err();
    let timeout = error.downcast_ref::<RequestTimeoutError>().unwrap();
    assert_eq!(timeout.method, reqwest::Method::POST);
    assert_eq!(timeout.path, "/orders/create");
    assert!(timeout.outcome_unknown, "{timeout}");
}

/// The opt-out turns off busy retries, the timeout and renewal together.
#[tokio::test]
async fn without_transport_defaults_sends_once_and_never_renews() {
    let mut oms = MockOms::start_unauthenticated().await;
    oms.respond(match_route("GET", "/time"), busy("0"), 1).await;
    login(&mut oms, "expiring", now_ns() + 30_000_000_000).await;
    let route = format!("/withdrawal/status/{}", oms.user_id());
    oms.respond(
        match_route("GET", route).and(header("Authorization", "Bearer expiring")),
        ResponseTemplate::new(200).set_body_json(serde_json::json!([])),
        1,
    )
    .await;

    let client = oms.client.clone().without_transport_defaults();
    let error = client.get_server_time().await.unwrap_err();
    assert_eq!(error.downcast_ref::<RestError>().unwrap().status, 503);
    client
        .get_withdrawal_status(&oms.user_id(), &oms.user)
        .await
        .unwrap();
}

/// A write refused by the admission gate is sent again after `Retry-After`.
#[tokio::test]
async fn server_busy_is_retried_after_retry_after_even_for_a_write() {
    let oms = MockOms::start().await;
    let order = sample_order(&oms.user, "busy-order", AssetIdentifier::Index(1));
    match_route("POST", "/orders/create")
        .respond_with(busy("0"))
        .up_to_n_times(2)
        .expect(2)
        .mount(&oms.server)
        .await;
    oms.respond(match_route("POST", "/orders/create"), received_order(), 1)
        .await;

    let response = oms
        .client
        .create_order_rest(&order, &oms.user)
        .await
        .unwrap();
    assert_eq!(response.order_id.as_ref(), "busy-order");
}

#[tokio::test]
async fn server_busy_retries_stop_at_max_attempts() {
    let oms = MockOms::start_unauthenticated().await;
    oms.respond(match_route("GET", "/time"), busy("0"), 4).await;

    let error = oms.client.get_server_time().await.unwrap_err();
    assert_eq!(error.downcast_ref::<RestError>().unwrap().status, 503);
}

#[tokio::test]
async fn server_busy_is_returned_at_once_when_retries_are_off_or_the_wait_is_too_long() {
    let oms = MockOms::start_unauthenticated().await;
    oms.respond(match_route("GET", "/time"), busy("0"), 1).await;
    let error = oms
        .client
        .clone()
        .with_server_busy_retry(None)
        .get_server_time()
        .await
        .unwrap_err();
    assert_eq!(error.downcast_ref::<RestError>().unwrap().status, 503);

    let oms = MockOms::start_unauthenticated().await;
    oms.respond(match_route("GET", "/time"), busy("2"), 1).await;
    let retry = ServerBusyRetry {
        max_attempts: 4,
        max_delay: Duration::from_secs(1),
    };
    oms.client
        .clone()
        .with_server_busy_retry(Some(retry))
        .get_server_time()
        .await
        .unwrap_err();
}

/// Only `SERVER_BUSY` is retried: another 503 keeps its status and error envelope.
#[tokio::test]
async fn other_service_unavailable_errors_are_not_retried() {
    let oms = MockOms::start_unauthenticated().await;
    oms.respond(
        match_route("GET", "/time"),
        ResponseTemplate::new(503)
            .insert_header("Retry-After", "0")
            .set_body_json(serde_json::json!({
                "error": {"code": "WARMING_UP", "message": "OMS is starting"}
            })),
        1,
    )
    .await;

    let error = oms.client.get_server_time().await.unwrap_err();
    let rest = error.downcast_ref::<RestError>().unwrap();
    assert_eq!(rest.status, 503);
    assert!(matches!(&rest.payload, RestErrorPayload::Api(body) if body.code == "WARMING_UP"));
}

async fn mount_handshake(oms: &MockOms, expected: u64) {
    oms.respond(
        match_route("GET", format!("/nonce/{}", oms.user_id())),
        ResponseTemplate::new(200).set_body_json(Nonce {
            value: "renew-nonce".into(),
            expiry_ns: u64::MAX,
        }),
        expected,
    )
    .await;
    oms.respond(
        match_route("POST", "/auth"),
        ResponseTemplate::new(200).set_body_json(AuthToken {
            token: "renewed".into(),
            expiry_ns: u64::MAX,
        }),
        expected,
    )
    .await;
}

/// Authenticate `oms.client` as `oms.user`, receiving `token` valid until `expiry_ns`.
async fn login(oms: &mut MockOms, token: &str, expiry_ns: u64) {
    match_route("GET", format!("/nonce/{}", oms.user_id()))
        .respond_with(ResponseTemplate::new(200).set_body_json(Nonce {
            value: "login-nonce".into(),
            expiry_ns: u64::MAX,
        }))
        .up_to_n_times(1)
        .expect(1)
        .mount(&oms.server)
        .await;
    match_route("POST", "/auth")
        .respond_with(ResponseTemplate::new(200).set_body_json(AuthToken {
            token: token.into(),
            expiry_ns,
        }))
        .up_to_n_times(1)
        .expect(1)
        .mount(&oms.server)
        .await;
    let user = oms.user.clone();
    oms.client.authenticate(&user).await.unwrap();
}

/// Answer `times` withdrawal-status reads for `user_id` that carry `token`.
async fn expect_status_reads(oms: &MockOms, user_id: &str, token: &str, times: u64) {
    oms.respond(
        match_route("GET", format!("/withdrawal/status/{user_id}"))
            .and(header("Authorization", format!("Bearer {token}"))),
        ResponseTemplate::new(200).set_body_json(serde_json::json!([])),
        times,
    )
    .await;
}

/// A token within the margin of expiry is renewed once before the call, and the
/// call carries the renewed token.
#[tokio::test]
async fn a_token_near_expiry_is_renewed_before_the_call() {
    let mut oms = MockOms::start_unauthenticated().await;
    login(&mut oms, "expiring", now_ns() + 30_000_000_000).await;
    mount_handshake(&oms, 1).await;
    let route = format!("/withdrawal/status/{}", oms.user_id());
    oms.respond(
        match_route("GET", route).and(header("Authorization", "Bearer renewed")),
        ResponseTemplate::new(200).set_body_json(serde_json::json!([])),
        2,
    )
    .await;

    for _ in 0..2 {
        oms.client
            .get_withdrawal_status(&oms.user_id(), &oms.user)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn renewal_can_be_turned_off_and_a_failed_renewal_keeps_a_live_token() {
    let mut oms = MockOms::start_unauthenticated().await;
    login(&mut oms, "expiring", now_ns() + 30_000_000_000).await;
    let route = format!("/withdrawal/status/{}", oms.user_id());
    oms.respond(
        match_route("GET", route).and(header("Authorization", "Bearer expiring")),
        ResponseTemplate::new(200).set_body_json(serde_json::json!([])),
        2,
    )
    .await;
    // The handshake fails: the nonce route answers 404.
    oms.respond(
        match_route("GET", format!("/nonce/{}", oms.user_id())),
        ResponseTemplate::new(404),
        1,
    )
    .await;

    let off = oms.client.clone().with_token_refresh_margin(None);
    off.get_withdrawal_status(&oms.user_id(), &oms.user)
        .await
        .unwrap();

    oms.client
        .get_withdrawal_status(&oms.user_id(), &oms.user)
        .await
        .unwrap();
}

/// A token set by hand is bound to no user, so it is never renewed.
#[tokio::test]
async fn a_token_set_by_hand_is_not_renewed() {
    let mut oms = MockOms::start_unauthenticated().await;
    mount_handshake(&oms, 0).await;
    expect_status_reads(&oms, &oms.user_id(), "expiring", 1).await;
    oms.client.set_auth_token(AuthToken {
        token: "expiring".into(),
        expiry_ns: now_ns() + 30_000_000_000,
    });
    oms.client
        .get_withdrawal_status(&oms.user_id(), &oms.user)
        .await
        .unwrap();
}

/// A call made for another user presents the stored token unchanged: it neither
/// renews it for that user nor replaces it, so the owner's next call renews it.
#[tokio::test]
async fn a_call_for_another_user_presents_the_token_without_renewing_it() {
    let mut oms = MockOms::start_unauthenticated().await;
    login(&mut oms, "expiring", now_ns() + 30_000_000_000).await;
    let other = User::random();
    let other_id = hex::encode(other.inner.0);
    expect_status_reads(&oms, &other_id, "expiring", 1).await;
    oms.client
        .get_withdrawal_status(&other_id, &other)
        .await
        .unwrap();
    // Login plus the one read: no handshake ran for `other`.
    assert_eq!(oms.count_requests().await, 3);

    mount_handshake(&oms, 1).await;
    expect_status_reads(&oms, &oms.user_id(), "renewed", 1).await;
    oms.client
        .get_withdrawal_status(&oms.user_id(), &oms.user)
        .await
        .unwrap();
}

/// While one call renews, another presents the still-valid token at once instead
/// of waiting for the handshake.
#[tokio::test]
async fn a_call_does_not_wait_for_a_renewal_while_the_token_is_valid() {
    let mut oms = MockOms::start_unauthenticated().await;
    login(&mut oms, "expiring", now_ns() + 30_000_000_000).await;
    oms.respond(
        match_route("GET", format!("/nonce/{}", oms.user_id())),
        ResponseTemplate::new(200)
            .set_body_json(Nonce {
                value: "renew-nonce".into(),
                expiry_ns: u64::MAX,
            })
            .set_delay(Duration::from_millis(1_000)),
        1,
    )
    .await;
    oms.respond(
        match_route("POST", "/auth"),
        ResponseTemplate::new(200).set_body_json(AuthToken {
            token: "renewed".into(),
            expiry_ns: u64::MAX,
        }),
        1,
    )
    .await;
    expect_status_reads(&oms, &oms.user_id(), "expiring", 1).await;
    expect_status_reads(&oms, &oms.user_id(), "renewed", 1).await;

    let user_id = oms.user_id();
    let renewing = oms.client.get_withdrawal_status(&user_id, &oms.user);
    let waiting = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        let start = Instant::now();
        oms.client
            .get_withdrawal_status(&user_id, &oms.user)
            .await
            .unwrap();
        start.elapsed()
    };
    let (renewed, waited) = tokio::join!(renewing, waiting);
    renewed.unwrap();
    assert!(waited < Duration::from_millis(500), "{waited:?}");
}

/// An expired token is not presented while a renewal is in flight: the call waits
/// for that renewal and carries its token, and the handshake runs once.
#[tokio::test]
async fn an_expired_token_waits_for_the_renewal_in_flight() {
    let mut oms = MockOms::start_unauthenticated().await;
    login(&mut oms, "expired", now_ns() - 1).await;
    oms.respond(
        match_route("GET", format!("/nonce/{}", oms.user_id())),
        ResponseTemplate::new(200)
            .set_body_json(Nonce {
                value: "renew-nonce".into(),
                expiry_ns: u64::MAX,
            })
            .set_delay(Duration::from_millis(300)),
        1,
    )
    .await;
    oms.respond(
        match_route("POST", "/auth"),
        ResponseTemplate::new(200).set_body_json(AuthToken {
            token: "renewed".into(),
            expiry_ns: u64::MAX,
        }),
        1,
    )
    .await;
    expect_status_reads(&oms, &oms.user_id(), "renewed", 2).await;

    let user_id = oms.user_id();
    let first = oms.client.get_withdrawal_status(&user_id, &oms.user);
    let second = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        oms.client.get_withdrawal_status(&user_id, &oms.user).await
    };
    let (first, second) = tokio::join!(first, second);
    first.unwrap();
    second.unwrap();
}

/// The renewal handshake is sent once: a `SERVER_BUSY` nonce answer fails the
/// renewal instead of being waited out, and the call goes on with its token.
#[tokio::test]
async fn renewal_is_not_retried_on_server_busy() {
    let mut oms = MockOms::start_unauthenticated().await;
    login(&mut oms, "expiring", now_ns() + 30_000_000_000).await;
    oms.respond(
        match_route("GET", format!("/nonce/{}", oms.user_id())),
        busy("0"),
        1,
    )
    .await;
    expect_status_reads(&oms, &oms.user_id(), "expiring", 1).await;
    oms.client
        .get_withdrawal_status(&oms.user_id(), &oms.user)
        .await
        .unwrap();
}

/// The renewal has its own deadline, even when the client's requests have none.
#[tokio::test]
async fn renewal_gives_up_after_its_own_deadline() {
    let mut oms = MockOms::start_unauthenticated().await;
    login(&mut oms, "expiring", now_ns() + 30_000_000_000).await;
    oms.respond(
        match_route("GET", format!("/nonce/{}", oms.user_id())),
        ResponseTemplate::new(200)
            .set_body_json(Nonce {
                value: "renew-nonce".into(),
                expiry_ns: u64::MAX,
            })
            .set_delay(RENEWAL_TIMEOUT + Duration::from_secs(5)),
        1,
    )
    .await;
    expect_status_reads(&oms, &oms.user_id(), "expiring", 1).await;
    let client = oms.client.clone().with_request_timeout(None);
    let start = Instant::now();
    client
        .get_withdrawal_status(&oms.user_id(), &oms.user)
        .await
        .unwrap();
    let elapsed = start.elapsed();
    assert!(
        elapsed >= RENEWAL_TIMEOUT && elapsed < RENEWAL_TIMEOUT + Duration::from_secs(2),
        "{elapsed:?}"
    );
}

/// Reads the OMS holds open while it waits on the clearing engine get a longer timeout.
#[tokio::test]
async fn clearing_engine_queue_reads_outlast_a_short_request_timeout() {
    let oms = MockOms::start().await;
    oms.respond(
        oms.match_user_route("GET", format!("/withdrawal/status/{}", oms.user_id())),
        ResponseTemplate::new(200)
            .set_body_json(serde_json::json!([]))
            .set_delay(Duration::from_millis(300)),
        1,
    )
    .await;

    oms.client
        .clone()
        .with_request_timeout(Some(Duration::from_millis(50)))
        .get_withdrawal_status(&oms.user_id(), &oms.user)
        .await
        .unwrap();
}

fn busy_body_only(retry_after_ms: u64) -> ResponseTemplate {
    ResponseTemplate::new(503).set_body_json(serde_json::json!({
        "error": {
            "code": "SERVER_BUSY",
            "message": "orderbook for this market is temporarily overloaded",
            "details": {"retry_after_ms": retry_after_ms}
        }
    }))
}

/// The orderbook gate names its wait only in the body; that wait is honoured too.
#[tokio::test]
async fn server_busy_without_retry_after_uses_the_bodys_wait() {
    let oms = MockOms::start().await;
    let order = sample_order(&oms.user, "busy-order", AssetIdentifier::Index(1));
    match_route("POST", "/orders/create")
        .respond_with(busy_body_only(1))
        .up_to_n_times(1)
        .expect(1)
        .mount(&oms.server)
        .await;
    oms.respond(match_route("POST", "/orders/create"), received_order(), 1)
        .await;
    oms.client
        .create_order_rest(&order, &oms.user)
        .await
        .unwrap();

    let oms = MockOms::start_unauthenticated().await;
    oms.respond(match_route("GET", "/time"), busy_body_only(6_000), 1)
        .await;
    let error = oms.client.get_server_time().await.unwrap_err();
    assert_eq!(error.downcast_ref::<RestError>().unwrap().status, 503);
}

/// An expired token whose renewal fails is still presented, so the server's `401`
/// decides, and the renewal is not tried again on the next call.
#[tokio::test]
async fn a_failed_renewal_presents_the_current_token_and_backs_off() {
    let mut oms = MockOms::start_unauthenticated().await;
    login(&mut oms, "expired", now_ns() - 1).await;
    oms.respond(
        match_route("GET", format!("/nonce/{}", oms.user_id())),
        ResponseTemplate::new(404),
        1,
    )
    .await;
    oms.respond(
        match_route("GET", format!("/withdrawal/status/{}", oms.user_id()))
            .and(header("Authorization", "Bearer expired")),
        ResponseTemplate::new(401).set_body_json(serde_json::json!({
            "error": {"code": "TOKEN_EXPIRED", "message": "expired"}
        })),
        2,
    )
    .await;

    for _ in 0..2 {
        let error = oms
            .client
            .get_withdrawal_status(&oms.user_id(), &oms.user)
            .await
            .unwrap_err();
        assert_eq!(error.downcast_ref::<RestError>().unwrap().status, 401);
    }
}
