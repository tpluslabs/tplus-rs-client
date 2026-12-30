//! HTTP-level tests for the REST surface of [`TplusWsClient`], driven by a
//! `wiremock` mock OMS. Exercises request shaping (method, path, headers, body)
//! and response parsing without a live server.

#![allow(clippy::disallowed_methods)]

mod support;

use alloy_primitives::{U256, address};
use ed25519_dalek::Verifier;
use oms_messages::auth::{AuthRequest, AuthToken, LogoutRequest, Nonce};
use oms_messages::{CancelAllOrdersStatus, CreateSyncBookStatus};
use orderbook_messages::account_index::{AccountIndex, TradingAccountIndex};
use orderbook_messages::accounting_operation::{TokenAccount, TokenLiabilityRepayment};
use orderbook_messages::actions::{
    AmendOrder, AmendOrderRequest, AmendSource, CancelOrderRequest, CreateOrderRequest,
    ReplaceOrder, ReplaceOrderRequest, TradeTarget, UserOrder,
};
use orderbook_messages::events::OrderFailureReason;
use orderbook_messages::interval::Interval;
use orderbook_messages::market::{MarketResponse, MarketsPage};
use orderbook_messages::market_data::TimebarQuery;
use orderbook_messages::multisig::{
    AdditionalSigner, MultisigConfig, MultisigPermission, MultisigPermissionLevel,
    MultisigThresholds, SignerEntry, SignerKey,
};
use orderbook_messages::order_side::OrderSide;
use orderbook_messages::user::{User, UserPublicKey};
use orderbook_messages::user_order_id::UserOrderId;
use orderbook_messages::user_requests::{
    AddSingleSignerRequest, InnerCancelTransferRequest, InnerResumeWithdrawalsRequest,
    InnerTokenLiabilityRepaymentRequest, InnerWithdrawalRequest, TransferQueueStatusView,
    UpdateMultisigConfigRequest, WithdrawalQueueStatusView,
};
use orderbook_messages::{AssetAddress, AssetIdentifier, TradeStatus, ViewOrderStatus};
use rust_decimal::Decimal;
use shared_messages::SignableMessage;
use shared_messages::{ChainId, PROTOCOL_VERSION, PageMeta};
use std::collections::{BTreeMap, HashMap};
use std::str::FromStr;
use support::{
    MockOms, USD_TOKEN_EVM_ADDRESS, build_authed_client, build_mock_client, build_usd_token,
    historical_order_value, match_bearer_route, match_route, sample_order,
};
use tplus_client::{
    AccountSigner, AddSignerTerms, ApiErrorCode, BatchCancelRequest, BatchCancelResponse,
    EvmDelegatedUser, FundingRateHistoryQuery, MarginPositionSideJson, MarketTypeFilter,
    PositionSide, RebalancingBackingEntry, RebalancingFeeQuoteRequest, RebalancingFeeQuoteResponse,
    ReservedInventoryJson, RestError, RestErrorPayload, SettlementLockJson, TplusClient,
    TplusWsClient, UserOrdersQuery, UserTradesQuery, delegated_user, sign_cancel_transfer_request,
    sign_resume_withdrawals_request, sign_withdrawal_request, signing_payload,
};
use url::Url;
use wiremock::matchers::{
    body_json, header, method, path, path_regex, query_param, query_param_is_missing,
};
use wiremock::{Match, Mock, MockServer, Request, ResponseTemplate};

fn sample_market_response() -> MarketResponse {
    MarketResponse {
        asset_id: AssetIdentifier::Index(1),
        book_price_decimals: 2,
        book_quantity_decimals: 4,
        max_leverage: Some("3.77".to_string()),
        current_long_max_leverage: None,
        current_short_max_leverage: None,
        is_spot_enabled: true,
        is_margin_enabled: true,
        isolated_only: false,
        min_order_size: None,
        min_order_value: Decimal::from(5),
        tick_size: None,
        fee_schedule: None,
        taker_speed_bump_ns: None,
        asset: Default::default(),
    }
}

fn markets_page(markets: Vec<MarketResponse>) -> serde_json::Value {
    let total_markets = markets.len();
    serde_json::to_value(MarketsPage {
        meta: PageMeta::new(total_markets, 0, 1000, total_markets),
        markets,
        total_markets,
    })
    .unwrap()
}

fn order_value(order_id: &str) -> serde_json::Value {
    let mut order = historical_order_value(order_id);
    let fields = order.as_object_mut().expect("order fixture is an object");
    fields.insert("max_sellable_amount".into(), serde_json::Value::Null);
    fields.insert("max_sellable_quantity".into(), serde_json::Value::Null);
    fields.insert("confirmed_filled_quantity".into(), "0".into());
    fields.insert("confirmed_filled_amount".into(), "0".into());
    fields.insert("confirmed_trading_fees_amount".into(), "0".into());
    fields.insert("in_flight".into(), false.into());
    fields.insert("max_trading_fees_rate".into(), 50_000.into());
    order
}

fn historical_trade_value(order_id: &str) -> serde_json::Value {
    serde_json::json!({
        "asset_id": serde_json::to_value(AssetIdentifier::Index(1)).unwrap(),
        "order_id": order_id,
        "price": "100.5",
        "quantity": "2",
        "timestamp_ns": 10,
        "is_maker": false,
        "is_buyer": true,
        "status": "Finalized",
        "rollback_reason": null,
        "is_liquidation": false,
        "is_auto_deleverage": false,
        "sub_account": 1,
        "trading_fee": "0.25"
    })
}

fn orders_page(
    orders: Vec<serde_json::Value>,
    _page: usize,
    next_page: Option<usize>,
) -> serde_json::Value {
    serde_json::json!({
        "orders": orders,
        "has_next_page": next_page.is_some(),
        "next_page": next_page
    })
}

/// The market-data service mints its own token, so per-user reads must
/// authenticate against the MDS client rather than reuse the OMS one.
#[tokio::test]
async fn test_get_user_trades_uses_market_data_token() {
    let server = MockServer::start().await;
    let user = User::random();
    let user_id = hex::encode(user.inner.0);

    Mock::given(method("GET"))
        .and(path_regex("^/nonce/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(Nonce {
            value: "mds-nonce".into(),
            expiry_ns: u64::MAX,
        }))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/auth"))
        .respond_with(ResponseTemplate::new(200).set_body_json(AuthToken {
            token: "mds-tok".into(),
            expiry_ns: u64::MAX,
        }))
        .mount(&server)
        .await;
    match_route("GET", format!("/trades/user/{user_id}"))
        .and(header("Authorization", "Bearer mds-tok"))
        .and(header("User-Id", user_id.clone()))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({ "trades": [] })))
        .expect(1)
        .mount(&server)
        .await;

    let mut mds = TplusWsClient::plain_http(Url::parse(&server.uri()).unwrap());
    mds.authenticate(&user).await.unwrap();
    let requests = server.received_requests().await.unwrap();
    let auth: AuthRequest = requests
        .iter()
        .find(|r| r.url.path() == "/auth")
        .unwrap()
        .body_json()
        .unwrap();
    auth.user_id
        .verify(b"mds.login.v1:mds-nonce", &auth.signature)
        .unwrap();
    assert!(
        mds.get_user_trades(&user_id, None, UserTradesQuery::default(), None, &user)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn test_authenticate_sets_token() {
    let oms = MockOms::start().await;
    assert!(oms.client.authenticated());
}

#[tokio::test]
async fn test_get_market_parses_response() {
    let oms = MockOms::start_unauthenticated().await;
    let market = sample_market_response();
    let route = format!("/market/{}", market.asset_id);
    oms.answer_once(match_route("GET", route), 200, &market)
        .await;

    let got = oms.client.get_market(market.asset_id).await.unwrap();
    assert_eq!(got, market);
    assert_eq!(got.min_order_value, Decimal::from(5));
}

#[tokio::test]
async fn test_get_market_surfaces_error_status() {
    let oms = MockOms::start_unauthenticated().await;
    let asset = AssetIdentifier::Index(1);
    let response = ResponseTemplate::new(500).set_body_string("boom");
    oms.respond(match_route("GET", format!("/market/{asset}")), response, ..)
        .await;

    assert!(oms.client.get_market(asset).await.is_err());
}

#[tokio::test]
async fn test_get_asset_parses_index_response_with_chain_config_and_market() {
    let oms = MockOms::start_unauthenticated().await;
    let asset_id = AssetIdentifier::Index(1);
    let market = sample_market_response();
    let mut asset_configs = BTreeMap::new();
    asset_configs.insert(
        build_usd_token().to_string(),
        tplus_client::ChainAssetConfig {
            address: hex::encode(USD_TOKEN_EVM_ADDRESS),
            admission_cap: "1000000".to_string(),
            admission_cap_1hr: "50000".to_string(),
        },
    );
    let response = tplus_client::AssetResponse {
        asset_id,
        asset_configs: asset_configs.into_iter().collect(),
        markets: vec![market],
    };
    oms.answer_once(
        match_route("GET", format!("/asset/{asset_id}")),
        200,
        &response,
    )
    .await;

    let got = oms.client.get_asset(asset_id).await.unwrap().unwrap();
    assert_eq!(got, response);
}

#[tokio::test]
async fn test_get_asset_parses_address_response_with_empty_chain_configs() {
    let oms = MockOms::start_unauthenticated().await;
    let asset_id = AssetIdentifier::Address(sample_asset());
    let market = sample_market_response();
    let response = tplus_client::AssetResponse {
        asset_id,
        asset_configs: HashMap::new(),
        markets: vec![market],
    };
    oms.answer_once(
        match_route("GET", format!("/asset/{asset_id}")),
        200,
        &response,
    )
    .await;

    let got = oms.client.get_asset(asset_id).await.unwrap().unwrap();
    assert_eq!(got, response);
    assert!(got.asset_configs.is_empty());
}

#[tokio::test]
async fn test_get_asset_maps_404_to_none() {
    let oms = MockOms::start_unauthenticated().await;
    let asset_id = AssetIdentifier::Index(999);
    let body = serde_json::json!({
        "error": { "code": "AssetNotFound", "message": "Asset not found" }
    });
    oms.answer_once(match_route("GET", format!("/asset/{asset_id}")), 404, body)
        .await;

    assert!(oms.client.get_asset(asset_id).await.unwrap().is_none());
}

#[tokio::test]
async fn test_get_registry_assets_groups_tokens_by_asset_index() {
    let oms = MockOms::start_unauthenticated().await;
    let token = build_usd_token();
    let body = serde_json::json!({
        "0": {
            token.to_string(): {
                "address": hex::encode(token.address),
                "admission_cap": "0",
                "admission_cap_1hr": "0"
            }
        }
    });
    oms.answer_once(match_route("GET", "/registry/assets"), 200, body)
        .await;

    let assets = oms
        .client
        .get_registry_assets()
        .await
        .expect("registry assets load");

    assert_eq!(assets.len(), 1);
    assert!(assets["0"].contains_key(&token.to_string()));
}

/// Amounts cross the wire as base-10 strings, and a token the clearing engine cannot price
/// reports its three backing amounts as `null`.
#[tokio::test]
async fn test_get_rebalancing_backing_parses_priced_and_unpriced_tokens() {
    let oms = MockOms::start_unauthenticated().await;
    let body = serde_json::json!([
        {
            "token": build_usd_token(),
            "anchor": "1000000000000000000000",
            "ingested": "900000000000000000000",
            "approved_outflows": "50000000000000000000",
            "available": "850000000000000000000",
            "admitted_balance": "850000000000000000000",
            "locked_admitted_balance": "50000000000000000000"
        },
        {
            "token": build_usd_token(),
            "anchor": null,
            "ingested": null,
            "approved_outflows": null,
            "available": null,
            "admitted_balance": "7",
            "locked_admitted_balance": "0"
        }
    ]);
    oms.answer_once(
        match_route("GET", "/registry/rebalancing-backing"),
        200,
        body,
    )
    .await;

    let got: Vec<RebalancingBackingEntry> = oms.client.get_rebalancing_backing().await.unwrap();

    assert_eq!(got.len(), 2);
    assert_eq!(got[0].token, build_usd_token());
    assert_eq!(
        got[0].anchor.map(|anchor| anchor.into_inner()),
        Some(U256::from(1_000_000_000_000_000_000_000u128))
    );
    assert_eq!(got[1].anchor, None);
    assert_eq!(got[1].available, None);
    assert_eq!(got[1].admitted_balance.into_inner(), U256::from(7u64));
}

/// The snapshot's rows decode, their optional fields `null` where the OMS cannot fill them.
#[tokio::test]
async fn test_get_protocol_values_parses_the_snapshot() {
    use oms_messages::protocol_values::ProtocolValuesKind;

    let oms = MockOms::start_unauthenticated().await;
    let token =
        "82af49447d8a07e3bd95bd0d56f35241523fbab1000000000000000000000000@00000000000000a4b1";
    let body = serde_json::json!({
        "kind": "snapshot",
        "stream_id": "7-1",
        "sequence": 1,
        "previous_sequence": null,
        "ce_view": 3,
        "timestamp_ns": 10,
        "state_timestamp_ns": 9,
        "valid_until_ns": 2_000_000_010u64,
        "assets": {
            "0": {
                "total_collateralized": "5",
                "total_trading_spot": "6",
                "spot_margin_exposure": "-1",
                "spot_oi": "1",
                "total_oi": "2",
                "long_oi": "2",
                "short_oi": "1",
                "quote_credits": "0",
                "quote_liabilities": "0",
                "total_oi_notional": null,
                "reward_haircut": 250000,
                "reward_balance": "4"
            }
        },
        "tokens": {
            token: {
                "asset_index": 0,
                "vault": null,
                "admission_cap": "100",
                "admission_cap_1hr": "10",
                "one_hour_admissions": "3",
                "min_weight": null,
                "anchor": null,
                "ingested": null,
                "approved_outflows": null,
                "available": null,
                "admitted_balance": "8",
                "locked_admitted_balance": "0",
                "canonical_per_representation": "1000000000000000000"
            }
        },
        "netting_offset_usage": {"1": "12"},
        "risk_parameters": {},
        "deficit_value_divisor": 1000000,
        "reward_haircut_scale": 1000000,
        "rebalancing_fee_account": null
    });
    oms.answer_once(match_route("GET", "/protocol/values"), 200, body)
        .await;

    let got = oms.client.get_protocol_values().await.unwrap();
    assert_eq!(got.kind, ProtocolValuesKind::Snapshot);
    assert_eq!(got.sequence, 1);
    let asset = got.assets["0"].as_ref().unwrap();
    assert_eq!(asset.reward_haircut, 250_000);
    assert_eq!(asset.total_oi_notional, None);
    let token_values = got.tokens[token].as_ref().unwrap();
    assert_eq!(token_values.asset_index, Some(0));
    assert_eq!(token_values.one_hour_admissions.as_deref(), Some("3"));
    assert_eq!(got.netting_offset_usage["1"].as_deref(), Some("12"));
}

#[tokio::test]
async fn test_get_rebalancing_fee_quote_posts_the_token_amount_and_parses_the_quote() {
    let oms = MockOms::start_unauthenticated().await;
    let mock =
        match_route("POST", "/registry/rebalancing-fee-quote").and(body_json(serde_json::json!({
            "token": build_usd_token(),
            "amount": "100000000000000000000"
        })));
    let body = serde_json::json!({
        "token": build_usd_token(),
        "amount": "100000000000000000000",
        "fee": "2500000000000000000",
        "reward": "0",
        "canonical_amount_in": "100000000000000000000",
        "canonical_amount_out": "102500000000000000000"
    });
    oms.answer_once(mock, 200, body).await;

    let request: RebalancingFeeQuoteRequest = serde_json::from_value(serde_json::json!({
        "token": build_usd_token(),
        "amount": "100000000000000000000"
    }))
    .unwrap();
    let got: RebalancingFeeQuoteResponse = oms
        .client
        .get_rebalancing_fee_quote(&request)
        .await
        .unwrap();

    assert_eq!(got.token, request.token);
    assert_eq!(got.amount, request.amount);
    assert_eq!(
        got.fee.into_inner(),
        U256::from(2_500_000_000_000_000_000u64)
    );
    assert!(got.reward.is_zero());
    assert_eq!(
        got.canonical_amount_in.into_inner(),
        U256::from(100_000_000_000_000_000_000u128)
    );
    assert_eq!(
        got.canonical_amount_out.into_inner(),
        U256::from(102_500_000_000_000_000_000u128)
    );
}

/// A refused quote is a `RestError` carrying the status and the API error code: `400` for a token
/// no asset index configures, `503` while the OMS holds no backing to price on.
#[tokio::test]
async fn test_get_rebalancing_fee_quote_surfaces_the_status_and_error_code() {
    let request: RebalancingFeeQuoteRequest = serde_json::from_value(serde_json::json!({
        "token": build_usd_token(),
        "amount": "1"
    }))
    .unwrap();
    for (status, code) in [
        (reqwest::StatusCode::BAD_REQUEST, "INVALID_REQUEST"),
        (
            reqwest::StatusCode::SERVICE_UNAVAILABLE,
            "REBALANCING_BACKING_UNAVAILABLE",
        ),
    ] {
        let oms = MockOms::start_unauthenticated().await;
        let mock = match_route("POST", "/registry/rebalancing-fee-quote");
        oms.answer_once(mock, status.as_u16(), error_envelope(code, "refused"))
            .await;

        let err = oms
            .client
            .get_rebalancing_fee_quote(&request)
            .await
            .unwrap_err();

        assert_rest_error(err, status, code);
    }
}

fn sample_funding_rate_response(
    asset_id: AssetIdentifier,
    timestamp_ns: u64,
    previous: Option<(Decimal, u64)>,
) -> tplus_client::FundingRateResponse {
    tplus_client::FundingRateResponse {
        asset_id,
        rate: Decimal::new(125, 5),
        borrow_rate: Decimal::new(75, 5),
        quote_borrow_rate: Decimal::new(25, 5),
        lending_rate: Some(Decimal::new(37, 5)),
        quote_lending_rate: Some(Decimal::new(12, 5)),
        timestamp_ns,
        next_funding_timestamp_ns: timestamp_ns + 1_000,
        previous_funding_rate: previous.map(|(rate, _)| rate),
        previous_timestamp_ns: previous.map(|(_, ts)| ts),
        mark_price_at_funding: Some(Decimal::new(10125, 2)),
    }
}

/// Matches only requests with no query string at all.
struct NoQueryString;

impl Match for NoQueryString {
    fn matches(&self, request: &Request) -> bool {
        request.url.query().is_none()
    }
}

#[tokio::test]
async fn test_get_funding_rate_parses_fully_populated_response() {
    let oms = MockOms::start_unauthenticated().await;
    let asset_id = AssetIdentifier::Index(9);
    let response = sample_funding_rate_response(asset_id, 1_000, Some((Decimal::new(100, 5), 500)));
    let mock = match_route("GET", format!("/funding-rate/{asset_id}"));
    oms.answer_once(mock, 200, &response).await;

    let got = oms
        .client
        .get_funding_rate(asset_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got, response);
}

#[tokio::test]
async fn test_get_funding_rate_maps_404_to_none() {
    let oms = MockOms::start_unauthenticated().await;
    let asset_id = AssetIdentifier::Index(999);
    let body = serde_json::json!({
        "error": { "code": "MarketNotFound", "message": "Market not found" }
    });
    let mock = match_route("GET", format!("/funding-rate/{asset_id}"));
    oms.answer_once(mock, 404, body).await;

    assert!(
        oms.client
            .get_funding_rate(asset_id)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn test_get_funding_rate_history_sends_all_filters_and_parses_newest_first_page() {
    let oms = MockOms::start_unauthenticated().await;
    let asset_id = AssetIdentifier::Index(200);
    let newest = sample_funding_rate_response(asset_id, 1_800, Some((Decimal::new(100, 5), 1_200)));
    let mut oldest = sample_funding_rate_response(asset_id, 1_200, None);
    oldest.previous_funding_rate = None;
    oldest.previous_timestamp_ns = None;

    let body = serde_json::json!({
        "items": [newest, oldest],
        "page": 0,
        "limit": 100,
        "total_pages": 1,
        "cursor_size": 2,
        "has_next_page": false,
        "next_page": null,
    });
    let mock = match_route("GET", "/funding-rate/history")
        .and(query_param("asset_id", "200"))
        .and(query_param("start_timestamp_ns", "500"))
        .and(query_param("end_timestamp_ns", "2000"))
        .and(query_param("page", "0"))
        .and(query_param("limit", "100"));
    oms.answer_once(mock, 200, body).await;

    let page = oms
        .client
        .get_funding_rate_history(FundingRateHistoryQuery {
            asset_id: Some(asset_id),
            start_timestamp_ns: Some(500),
            end_timestamp_ns: Some(2000),
            page: Some(0),
            limit: Some(100),
        })
        .await
        .unwrap();

    assert_eq!(page.items.len(), 2);
    assert_eq!(page.items[0].timestamp_ns, 1_800);
    assert_eq!(page.items[0].previous_timestamp_ns, Some(1_200));
    assert_eq!(page.items[1].timestamp_ns, 1_200);
    assert_eq!(page.items[1].previous_funding_rate, None);
    assert_eq!(page.items[1].previous_timestamp_ns, None);
    assert!(!page.meta.has_next_page);
}

#[tokio::test]
async fn test_get_funding_rate_history_with_no_filters_sends_empty_query_string() {
    let oms = MockOms::start_unauthenticated().await;
    let body = serde_json::json!({
        "items": [],
        "page": 0,
        "limit": 100,
        "total_pages": 0,
        "cursor_size": 0,
        "has_next_page": false,
        "next_page": null,
    });
    let mock = match_route("GET", "/funding-rate/history").and(NoQueryString);
    oms.answer_once(mock, 200, body).await;

    let page = oms
        .client
        .get_funding_rate_history(FundingRateHistoryQuery {
            asset_id: None,
            start_timestamp_ns: None,
            end_timestamp_ns: None,
            page: None,
            limit: None,
        })
        .await
        .unwrap();

    assert!(page.items.is_empty());
}

#[tokio::test]
async fn test_get_markets_parses_page() {
    let oms = MockOms::start_unauthenticated().await;
    let market = sample_market_response();
    let mock = match_route("GET", "/markets")
        .and(query_param("page", "0"))
        .and(query_param("limit", "1000"))
        .and(query_param_is_missing("market_type"));
    oms.answer_once(mock, 200, markets_page(vec![market.clone()]))
        .await;

    let page = oms.client.get_markets(None, None, None).await.unwrap();
    assert_eq!(page.markets, vec![market]);
    assert_eq!(page.markets[0].max_leverage.as_deref(), Some("3.77"));
    assert_eq!(page.markets[0].min_order_value, Decimal::from(5));
    assert_eq!(page.total_markets, 1);
    assert!(!page.meta.has_next_page);
}

/// An OMS that predates `min_order_value` still parses; the minimum reads as zero.
#[tokio::test]
async fn test_get_markets_parses_a_market_without_min_order_value() {
    let oms = MockOms::start_unauthenticated().await;
    let mut page = markets_page(vec![sample_market_response()]);
    page["markets"][0]
        .as_object_mut()
        .expect("market fixture is an object")
        .remove("min_order_value");
    oms.answer_once(match_route("GET", "/markets"), 200, page)
        .await;

    let page = oms.client.get_markets(None, None, None).await.unwrap();
    assert_eq!(page.markets[0].min_order_value, Decimal::ZERO);
}

#[tokio::test]
async fn test_get_markets_sends_page_and_limit() {
    let oms = MockOms::start_unauthenticated().await;
    let market = sample_market_response();
    let mock = match_route("GET", "/markets")
        .and(query_param("page", "2"))
        .and(query_param("limit", "50"))
        .and(|request: &Request| request.url.query_pairs().count() == 2);
    oms.answer_once(mock, 200, markets_page(vec![market.clone()]))
        .await;

    let page = oms
        .client
        .get_markets(None, Some(2), Some(50))
        .await
        .unwrap();
    assert_eq!(page.markets, vec![market]);
}

#[tokio::test]
async fn test_get_markets_sends_market_type() {
    let oms = MockOms::start_unauthenticated().await;
    let market = sample_market_response();
    let mock = match_route("GET", "/markets")
        .and(query_param("market_type", "spot"))
        .and(|request: &Request| request.url.query_pairs().count() == 3);
    oms.answer_once(mock, 200, markets_page(vec![market.clone()]))
        .await;

    let page = oms
        .client
        .get_markets(Some(MarketTypeFilter::Spot), None, None)
        .await
        .unwrap();
    assert_eq!(page.markets, vec![market]);
}

/// The OMS serves `/orders/lookup` as a GET with an `order_id` query param; the
/// user comes from the `User-Id` header, not a body.
#[tokio::test]
async fn test_get_order_gets_with_query_and_auth() {
    let oms = MockOms::start().await;
    let mock = oms
        .match_user_route("GET", "/orders/lookup")
        .and(query_param("order_id", "order-123"))
        .and(query_param_is_missing("asset_id"));
    let response = ResponseTemplate::new(500).set_body_string("err");
    oms.respond(mock, response, 1).await;

    assert!(oms.client.get_order("order-123", &oms.user).await.is_err());
}

/// One order of a lookup answer, under `tplus_order_id` (`None`: no id in the answer).
fn looked_up_order_value(tplus_order_id: Option<&str>, status: &str) -> serde_json::Value {
    let mut order = order_value("order-123");
    let fields = order.as_object_mut().expect("order fixture is an object");
    fields.insert("tplus_order_id".into(), tplus_order_id.into());
    fields.insert("status".into(), status.into());
    order
}

/// `/orders/lookup/all` answers every order held under the client order id; the
/// client keeps the server's order and forwards the asset filter.
#[tokio::test]
async fn test_get_orders_sends_asset_and_keeps_the_list_order() {
    let oms = MockOms::start().await;
    let mock = oms
        .match_user_route("GET", "/orders/lookup/all")
        .and(query_param("order_id", "order-123"))
        .and(query_param("asset_id", "1"));
    let body = serde_json::json!([
        looked_up_order_value(Some("0xa1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1"), "Completed"),
        looked_up_order_value(Some("0xb2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2"), "Open"),
    ]);
    oms.answer_once(mock, 200, body).await;

    let orders = oms
        .client
        .get_orders("order-123", Some(AssetIdentifier::Index(1)), &oms.user)
        .await
        .unwrap();

    let ids: Vec<String> = orders
        .iter()
        .map(|order| {
            order
                .tplus_order_id
                .expect("fixture carries an id")
                .to_string()
        })
        .collect();
    assert_eq!(
        ids,
        [
            "0xa1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1",
            "0xb2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2"
        ]
    );
}

/// `get_order` reads the one order `/orders/lookup` answers, the live or newest
/// incarnation, with its `tplus_order_id`.
#[tokio::test]
async fn test_get_order_reads_the_one_order_of_the_lookup() {
    let oms = MockOms::start().await;
    let mock = match_route("GET", "/orders/lookup")
        .and(query_param("order_id", "order-123"))
        .and(query_param_is_missing("asset_id"));
    let body = looked_up_order_value(Some("0xb2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2"), "Open");
    oms.answer_once(mock, 200, body).await;

    let order = oms.client.get_order("order-123", &oms.user).await.unwrap();

    assert_eq!(
        order.tplus_order_id.map(|id| id.to_string()).as_deref(),
        Some("0xb2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2")
    );
    assert_eq!(order.status, ViewOrderStatus::Open);
}

/// An id the OMS does not hold: `/orders/lookup/all` answers an empty list, which
/// `get_orders` returns; `/orders/lookup` answers `404 ORDER_NOT_FOUND`, which
/// `get_order` reports.
#[tokio::test]
async fn test_get_order_reports_an_unknown_id_as_not_found() {
    let oms = MockOms::start().await;
    let mock = match_route("GET", "/orders/lookup/all").and(query_param("order_id", "order-123"));
    oms.answer_once(mock, 200, serde_json::json!([])).await;
    let mock = match_route("GET", "/orders/lookup").and(query_param("order_id", "order-123"));
    let body = serde_json::json!({
        "error": {"code": "ORDER_NOT_FOUND", "message": "Order not found"}
    });
    oms.answer_once(mock, 404, body).await;

    assert!(
        oms.client
            .get_orders("order-123", None, &oms.user)
            .await
            .unwrap()
            .is_empty()
    );
    let error = oms
        .client
        .get_order("order-123", &oms.user)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("ORDER_NOT_FOUND"), "{error}");
}

#[tokio::test]
async fn test_get_open_orders_rejects_mutable_second_page() {
    let oms = MockOms::start().await;
    let user_id = oms.user_id();
    let mock = oms
        .match_user_route("GET", format!("/orders/user/{user_id}"))
        .and(query_param("page", "0"))
        .and(query_param("limit", "1000"))
        .and(query_param("open_only", "true"));
    let body = orders_page(vec![order_value("order-1")], 0, Some(1));
    oms.answer_once(mock, 200, body).await;
    let mock = match_route("GET", format!("/orders/user/{user_id}"))
        .and(query_param("page", "1"))
        .and(query_param("limit", "1000"))
        .and(query_param("open_only", "true"));
    let body = orders_page(vec![order_value("order-2")], 1, None);
    oms.respond(mock, ResponseTemplate::new(200).set_body_json(body), 0)
        .await;

    let error = oms
        .client
        .get_open_orders(&user_id, &oms.user)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("safe snapshot limit"), "{error}");
    assert!(error.to_string().contains("cancel_all_orders"), "{error}");
}

#[tokio::test]
async fn test_get_user_orders_fetches_every_page() {
    let oms = MockOms::start().await;
    let user_id = oms.user_id();

    for (page, order_id, next_page) in [(0, "order-1", Some(1)), (1, "order-2", None)] {
        let mock = match_route("GET", format!("/orders/user/{user_id}"))
            .and(query_param("page", page.to_string()))
            .and(query_param("limit", "1000"))
            .and(query_param("open_only", "false"));
        let body = orders_page(vec![historical_order_value(order_id)], page, next_page);
        oms.answer_once(mock, 200, body).await;
    }

    let orders = oms
        .client
        .get_user_orders(&user_id, &oms.user)
        .await
        .unwrap();
    assert_eq!(orders.len(), 2);
    assert_eq!(orders[0].order_id.as_ref(), "order-1");
    assert_eq!(orders[1].order_id.as_ref(), "order-2");
}

#[tokio::test]
async fn test_get_user_orders_discards_partial_pages_on_rate_limit() {
    let oms = MockOms::start().await;
    let user_id = oms.user_id();
    let mock = match_route("GET", format!("/orders/user/{user_id}"))
        .and(query_param("page", "0"))
        .and(query_param("limit", "1000"))
        .and(query_param("open_only", "false"));
    let body = orders_page(vec![historical_order_value("order-1")], 0, Some(1));
    oms.answer_once(mock, 200, body).await;
    let mock = match_route("GET", format!("/orders/user/{user_id}"))
        .and(query_param("page", "1"))
        .and(query_param("limit", "1000"))
        .and(query_param("open_only", "false"));
    let body = serde_json::json!({ "error": "rate limit exceeded" });
    oms.answer_once(mock, 429, body).await;

    let error = oms
        .client
        .get_user_orders(&user_id, &oms.user)
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("429 Too Many Requests"), "{error}");
    assert!(error.contains("rate limit exceeded"), "{error}");
}

/// A `404` on a later page is an error, never the pages before it passed off as
/// the whole history.
#[tokio::test]
async fn test_get_user_orders_fails_on_a_404_after_the_first_page() {
    let oms = MockOms::start().await;
    let user_id = oms.user_id();
    let page = |page: &str| {
        match_route("GET", format!("/orders/user/{user_id}")).and(query_param("page", page))
    };
    let body = orders_page(vec![historical_order_value("order-1")], 0, Some(1));
    oms.answer_once(page("0"), 200, body).await;
    let body = serde_json::json!({"error": {"code": "NOT_FOUND", "message": "Not found"}});
    oms.answer_once(page("1"), 404, body).await;

    let error = oms
        .client
        .get_user_orders(&user_id, &oms.user)
        .await
        .unwrap_err();
    let error = error.downcast_ref::<RestError>().expect("a RestError");
    assert_eq!(error.status, 404);
}

/// The market-data service answers a user with no orders with an empty page, so a
/// `404` on the first page is an error too: the gateway's own routing miss
/// (`{"error": "not found"}`, no code), a bare one, or the MDS's `NOT_FOUND` for
/// an unmatched path.
#[tokio::test]
async fn test_get_user_orders_reports_a_404_on_the_first_page() {
    for body in [
        Some(serde_json::json!({"error": "not found"})),
        None,
        Some(serde_json::json!({"error": {"code": "NOT_FOUND", "message": "Not found"}})),
    ] {
        let oms = MockOms::start().await;
        let user_id = oms.user_id();
        let mut response = ResponseTemplate::new(404);
        if let Some(body) = &body {
            response = response.set_body_json(body);
        }
        oms.respond(
            match_route("GET", format!("/orders/user/{user_id}")),
            response,
            1,
        )
        .await;

        let error = oms
            .client
            .get_user_orders(&user_id, &oms.user)
            .await
            .unwrap_err();
        let error = error.downcast_ref::<RestError>().expect("a RestError");
        assert_eq!(error.status, 404, "{body:?}");
    }
}

#[tokio::test]
async fn test_get_user_orders_matching_sends_the_client_order_id_filter() {
    let oms = MockOms::start().await;
    let user_id = oms.user_id();
    let incarnation = |tplus_order_id: &str| {
        let mut row = historical_order_value("reused");
        row["tplus_order_id"] = serde_json::json!(tplus_order_id);
        row
    };
    let mock = oms
        .match_user_route("GET", format!("/orders/user/{user_id}"))
        .and(query_param("page", "0"))
        .and(query_param("limit", "1000"))
        .and(query_param("open_only", "false"))
        .and(query_param("order_id", "reused"))
        .and(|request: &Request| request.url.query_pairs().count() == 4);
    let body = orders_page(
        vec![
            incarnation("0xc3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3"),
            incarnation("0xa1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1"),
        ],
        0,
        None,
    );
    oms.answer_once(mock, 200, body).await;

    let filters = UserOrdersQuery {
        order_id: Some(UserOrderId::from_str("reused").unwrap()),
        ..UserOrdersQuery::default()
    };
    let orders = oms
        .client
        .get_user_orders_matching(&user_id, &filters, &oms.user)
        .await
        .unwrap();
    assert_eq!(
        orders
            .iter()
            .map(|order| (
                order.order_id.as_ref(),
                order.tplus_order_id.map(|id| id.to_string())
            ))
            .collect::<Vec<_>>(),
        vec![
            (
                "reused",
                Some("0xc3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3".to_owned())
            ),
            (
                "reused",
                Some("0xa1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1".to_owned())
            ),
        ]
    );
}

#[tokio::test]
async fn test_get_user_inventory_decodes_public_response_shape() {
    let oms = MockOms::start().await;
    let user_id = oms.user_id();
    let body = serde_json::json!({
        "accounts": {
            "1": {
                "name": "Margin",
                "kind": "cross_margin",
                "spot_token_balances": {},
                "token_liabilities": {},
                "spot_canonical_balances": { "0": "12.5", "9": null },
                "margin_positions": {
                    "1": {
                        "base": { "credits": "2", "liabilities": "0.25" },
                        "quote": { "credits": "0", "liabilities": "10" }
                    }
                },
                "settlement_locks": [
                    {
                        "chain_id": "000000000000000001",
                        "nonce": 3,
                        "expiry_ns": 1700000000000000000u64,
                        "reserved": {
                            "type": "token",
                            "token": "0707@000000000000000001",
                            "amount": "1.5"
                        }
                    },
                    {
                        "chain_id": "000000000000007a69",
                        "nonce": 1,
                        "expiry_ns": 1700000000000000001u64,
                        "reserved": { "type": "spot", "asset": "9", "amount": null }
                    },
                    {
                        "chain_id": "000000000000007a69",
                        "nonce": 2,
                        "expiry_ns": 1700000000000000002u64,
                        "reserved": {
                            "type": "margin",
                            "asset": "1",
                            "base": { "credits": "100", "liabilities": "0" },
                            "quote": { "credits": "0", "liabilities": null }
                        }
                    }
                ]
            },
            "0": {
                "name": "Funding",
                "kind": "funding",
                "spot_token_balances": {},
                "token_liabilities": {}
            }
        },
        "is_mm": true
    });
    let mock = oms.match_user_route("GET", format!("/inventory/user/{user_id}"));
    oms.answer_once(mock, 200, body).await;

    let inventory = oms
        .client
        .get_user_inventory(&user_id, &oms.user)
        .await
        .unwrap()
        .unwrap();
    let margin = &inventory.accounts["1"];
    assert_eq!(margin.name, "Margin");
    assert!(margin.spot_token_balances.0.is_empty());
    assert_eq!(margin.kind, "cross_margin");
    assert_eq!(
        margin.spot_canonical_balances.as_ref().unwrap()["0"]
            .unwrap()
            .to_string(),
        "12.5"
    );
    assert_eq!(margin.spot_canonical_balances.as_ref().unwrap()["9"], None);
    assert_eq!(
        margin.margin_positions.as_ref().unwrap()["1"]
            .base
            .liabilities
            .unwrap()
            .to_string(),
        "0.25"
    );
    assert_eq!(
        margin.settlement_locks,
        Some(vec![
            SettlementLockJson {
                chain_id: "000000000000000001".to_owned(),
                nonce: 3,
                expiry_ns: 1_700_000_000_000_000_000,
                reserved: ReservedInventoryJson::Token {
                    token: "0707@000000000000000001".to_owned(),
                    amount: Some("1.5".parse().unwrap()),
                },
            },
            SettlementLockJson {
                chain_id: "000000000000007a69".to_owned(),
                nonce: 1,
                expiry_ns: 1_700_000_000_000_000_001,
                reserved: ReservedInventoryJson::Spot {
                    asset: "9".to_owned(),
                    amount: None,
                },
            },
            SettlementLockJson {
                chain_id: "000000000000007a69".to_owned(),
                nonce: 2,
                expiry_ns: 1_700_000_000_000_000_002,
                reserved: ReservedInventoryJson::Margin {
                    asset: "1".to_owned(),
                    base: MarginPositionSideJson {
                        credits: Some(Decimal::from(100)),
                        liabilities: Some(Decimal::ZERO),
                    },
                    quote: MarginPositionSideJson {
                        credits: Some(Decimal::ZERO),
                        liabilities: None,
                    },
                },
            },
        ])
    );
    // The Funding account has no `settlement_locks` key.
    assert_eq!(inventory.accounts["0"].settlement_locks, None);
    assert!(inventory.is_mm);
}

/// The OMS route is `DELETE /orders/cancel-all` (auth headers identify the user);
/// sending a POST with a `user_id` body got a 405 from a real OMS.
#[tokio::test]
async fn test_cancel_all_orders_sends_delete() {
    let oms = MockOms::start().await;
    let mock = match_bearer_route("DELETE", "/orders/cancel-all");
    oms.answer_once(mock, 202, serde_json::json!({"status": "accepted"}))
        .await;

    oms.client.cancel_all_orders(&oms.user).await.unwrap();
}

/// Same route scoped to one market: `DELETE /orders/cancel-all/{asset_id}`.
#[tokio::test]
async fn test_cancel_all_orders_for_asset_sends_delete() {
    let oms = MockOms::start().await;
    let mock = match_bearer_route("DELETE", "/orders/cancel-all/7");
    oms.answer_once(mock, 202, serde_json::json!({"status": "accepted"}))
        .await;

    oms.client
        .cancel_all_orders_for_asset(AssetIdentifier::Index(7), &oms.user)
        .await
        .unwrap();
}

/// One sub-account's cancel-all names it in the `sub_account` query, on both routes.
#[tokio::test]
async fn test_cancel_all_sub_account_orders_names_the_sub_account() {
    let oms = MockOms::start().await;
    for route in ["/orders/cancel-all", "/orders/cancel-all/7"] {
        let mock = match_bearer_route("DELETE", route).and(query_param("sub_account", "2"));
        oms.answer_once(mock, 202, serde_json::json!({"status": "accepted"}))
            .await;
    }

    oms.client
        .cancel_all_sub_account_orders(2, &oms.user)
        .await
        .unwrap();
    oms.client
        .cancel_all_sub_account_orders_for_asset(AssetIdentifier::Index(7), 2, &oms.user)
        .await
        .unwrap();
}

/// The countdown is armed with a POST naming the sub-account and the timeout,
/// and its reply says when it runs out.
#[tokio::test]
async fn test_cancel_all_after_posts_the_countdown() {
    let oms = MockOms::start().await;
    let mock = match_bearer_route("POST", "/orders/cancel-all/after").and(body_json(
        serde_json::json!({"sub_account": 2, "timeout_ms": 30000}),
    ));
    oms.answer_once(mock, 200, serde_json::json!({"deadline_ms": 1234}))
        .await;

    let response = oms
        .client
        .cancel_all_after(2, 30_000, &oms.user)
        .await
        .unwrap();
    assert_eq!(response.deadline_ms, Some(1234));
}

#[tokio::test]
async fn test_authed_method_errors_without_token() {
    let oms = MockOms::start_unauthenticated().await;

    let err = oms.client.cancel_all_orders(&oms.user).await.unwrap_err();
    assert!(err.to_string().contains("Must authenticate"));
}

#[tokio::test]
async fn test_logout_sends_request_and_clears_token() {
    let mut oms = MockOms::start().await;
    let request = LogoutRequest {
        user_id: oms.user.inner,
    };
    let mock = oms
        .match_user_route("POST", "/logout")
        .and(body_json(&request));
    oms.answer_once(mock, 200, serde_json::json!({"status": "success"}))
        .await;

    oms.client.logout(&oms.user).await.unwrap();
    assert!(!oms.client.authenticated());
}

#[tokio::test]
async fn test_report_intent_posts_the_report_and_parses_the_accepted_body() {
    let oms = MockOms::start().await;
    let report = oms_messages::IntentReport {
        asset_id: AssetIdentifier::Index(1),
        watching: true,
        quantity: Decimal::from_str("1.5").unwrap(),
    };
    let mock = oms
        .match_user_route("POST", "/intent")
        .and(body_json(&report));
    oms.answer_once(mock, 202, serde_json::json!({})).await;

    let response = oms.client.report_intent(&report, &oms.user).await.unwrap();
    assert_eq!(response, oms_messages::IntentReportResponse {});
}

/// A non-2xx OMS response (e.g. a 401 for an expired/invalid token) must
/// surface as an error carrying the status and body, and must leave the
/// locally stored token untouched.
#[tokio::test]
async fn test_logout_surfaces_oms_error_and_keeps_token() {
    let mut oms = MockOms::start().await;
    let body = serde_json::json!({
        "error": {"code": "UNAUTHORIZED", "message": "Invalid or missing auth token"}
    });
    oms.answer_once(match_route("POST", "/logout"), 401, body)
        .await;

    let err = oms.client.logout(&oms.user).await.unwrap_err();
    assert!(err.to_string().contains("401"));
    assert!(oms.client.authenticated());
}

#[tokio::test]
async fn test_logout_without_token_errors_before_sending_request() {
    let mut oms = MockOms::start_unauthenticated().await;

    let err = oms.client.logout(&oms.user).await.unwrap_err();
    assert!(err.to_string().contains("Must authenticate"));
}

#[tokio::test]
async fn test_get_user_trades_accepts_wrapped_envelope() {
    let oms = MockOms::start().await;
    let user_id = oms.user_id();
    let body = serde_json::json!({ "trades": [historical_trade_value("order-1")] });
    oms.answer("GET", format!("/trades/user/{user_id}"), 200, body)
        .await;

    let trades = oms
        .client
        .get_user_trades(&user_id, None, UserTradesQuery::default(), None, &oms.user)
        .await
        .unwrap();
    assert_eq!(trades.len(), 1);
    assert_eq!(trades[0].order_id.as_ref(), "order-1");
    assert_eq!(trades[0].quantity.to_string(), "2");
}

#[tokio::test]
async fn test_get_user_trades_count_cap_and_manual_page() {
    for (count, limit) in [(1, 1), (999, 999), (1000, 1000), (2500, 1000)] {
        let oms = MockOms::start().await;
        let user_id = oms.user_id();
        let rows: Vec<_> = (0..limit)
            .map(|i| historical_trade_value(&format!("order-{i}")))
            .collect();
        let mock = oms
            .match_user_route("GET", format!("/trades/user/{user_id}"))
            .and(query_param("limit", limit.to_string()))
            .and(query_param("page", "0"));
        let body = serde_json::json!({ "trades": rows, "has_next_page": true, "next_page": 1 });
        oms.answer_once(mock, 200, body).await;
        let mock = match_route("GET", format!("/trades/user/{user_id}"))
            .and(query_param("limit", limit.to_string()))
            .and(query_param("page", "1"));
        let body = serde_json::json!({ "trades": [], "has_next_page": false, "next_page": null });
        oms.answer_once(mock, 200, body).await;

        let rows = oms
            .client
            .get_user_trades(
                &user_id,
                Some(count),
                UserTradesQuery::default(),
                None,
                &oms.user,
            )
            .await
            .unwrap();
        assert_eq!(rows.len(), limit);
        // Continuation is requested by the caller, never by the SDK.
        let rest = oms
            .client
            .get_user_trades(
                &user_id,
                Some(limit),
                UserTradesQuery::default(),
                Some(1),
                &oms.user,
            )
            .await
            .unwrap();
        assert!(rest.is_empty());
    }
}

#[tokio::test]
async fn test_get_user_trades_omits_limit_for_mds_default() {
    let oms = MockOms::start().await;
    let user_id = oms.user_id();
    let mock = match_route("GET", format!("/trades/user/{user_id}"))
        .and(query_param("page", "0"))
        .and(|request: &Request| !request.url.query_pairs().any(|(key, _)| key == "limit"));
    let body = serde_json::json!({
        "trades": [historical_trade_value("server-default-row")],
        "has_next_page": true, "next_page": 1
    });
    oms.answer_once(mock, 200, body).await;

    let trades = oms
        .client
        .get_user_trades(&user_id, None, UserTradesQuery::default(), None, &oms.user)
        .await
        .unwrap();
    assert_eq!(trades.len(), 1);
    assert_eq!(trades[0].order_id.as_ref(), "server-default-row");
}

#[tokio::test]
async fn test_get_user_trades_rejects_zero_before_auth_or_request() {
    let oms = MockOms::start_unauthenticated().await;
    let error = oms
        .client
        .get_user_trades("user", Some(0), UserTradesQuery::default(), None, &oms.user)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("positive integer"));
    assert_eq!(oms.count_requests().await, 0);
}

#[tokio::test]
async fn test_get_user_trades_sends_all_filters_with_capped_count_and_page() {
    let oms = MockOms::start().await;
    let user_id = oms.user_id();
    let filters = UserTradesQuery {
        start_time_ns: Some(1_750_000_000_000_000_000),
        end_time_ns: Some(1_750_086_400_000_000_000),
        side: Some(OrderSide::Buy),
        status: Some(TradeStatus::Finalized),
        sub_account: Some(AccountIndex::MAIN),
    };
    let mut row = historical_trade_value("matching-order");
    row["sub_account"] = serde_json::json!(1);
    row["timestamp_ns"] = serde_json::json!(1_750_000_000_000_000_000u64);
    let mock = oms
        .match_user_route("GET", format!("/trades/user/{user_id}"))
        .and(query_param("limit", "1000"))
        .and(query_param("page", "1"))
        .and(query_param("start_time", "1750000000000000000"))
        .and(query_param("end_time", "1750086400000000000"))
        .and(query_param("side", "Buy"))
        .and(query_param("status", "Finalized"))
        .and(query_param("sub_account", "0"))
        .and(|request: &Request| request.url.query_pairs().count() == 7);
    let body = serde_json::json!({ "trades": [row], "has_next_page": true, "next_page": 2 });
    oms.answer_once(mock, 200, body).await;

    let trades = oms
        .client
        .get_user_trades(&user_id, Some(2500), filters, Some(1), &oms.user)
        .await
        .unwrap();
    assert_eq!(trades.len(), 1);
    assert_eq!(trades[0].order_id.as_ref(), "matching-order");
}

#[tokio::test]
async fn test_get_user_trades_sends_open_time_bounds_and_preserves_zero() {
    for (start, end, parameter) in [(Some(0), None, "start_time"), (None, Some(0), "end_time")] {
        let oms = MockOms::start().await;
        let user_id = oms.user_id();
        let mock = match_route("GET", format!("/trades/user/{user_id}"))
            .and(query_param("limit", "50"))
            .and(query_param("page", "0"))
            .and(query_param(parameter, "0"))
            .and(|request: &Request| request.url.query_pairs().count() == 3);
        let body = serde_json::json!({ "trades": [], "has_next_page": false, "next_page": null });
        oms.answer_once(mock, 200, body).await;

        let trades = oms
            .client
            .get_user_trades(
                &user_id,
                Some(50),
                UserTradesQuery {
                    start_time_ns: start,
                    end_time_ns: end,
                    ..Default::default()
                },
                None,
                &oms.user,
            )
            .await
            .unwrap();
        assert!(trades.is_empty());
    }
}

#[tokio::test]
async fn test_get_user_trades_propagates_mds_filter_validation_error() {
    let oms = MockOms::start().await;
    let user_id = oms.user_id();
    let mock = match_route("GET", format!("/trades/user/{user_id}"))
        .and(query_param("start_time", "200"))
        .and(query_param("end_time", "100"));
    let body = serde_json::json!({
        "error": {"code": "INVALID_QUERY", "message": "start_time 200 is after end_time 100"}
    });
    oms.answer_once(mock, 400, body).await;

    let error = oms
        .client
        .get_user_trades(
            &user_id,
            Some(100),
            UserTradesQuery {
                start_time_ns: Some(200),
                end_time_ns: Some(100),
                ..Default::default()
            },
            None,
            &oms.user,
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("INVALID_QUERY"));
}

#[tokio::test]
async fn test_get_user_trades_all_reuses_paged_reads_and_propagates_failures() {
    for final_status in [200, 503] {
        let oms = MockOms::start().await;
        let user_id = oms.user_id();
        let first: Vec<_> = (0..1000)
            .map(|i| historical_trade_value(&format!("order-{i}")))
            .collect();
        let mock = oms
            .match_user_route("GET", format!("/trades/user/{user_id}"))
            .and(query_param("limit", "1000"))
            .and(query_param("page", "0"));
        let body = serde_json::json!({ "trades": first, "has_next_page": true, "next_page": 1 });
        oms.answer_once(mock, 200, body).await;
        let mock = match_bearer_route("GET", format!("/trades/user/{user_id}"))
            .and(query_param("limit", "1000"))
            .and(query_param("page", "1"));
        let body = serde_json::json!({
            "trades": [historical_trade_value("last")],
            "has_next_page": false, "next_page": null
        });
        oms.answer_once(mock, final_status, body).await;

        let result = oms.client.get_user_trades_all(&user_id, &oms.user).await;
        if final_status == 200 {
            let rows = result.unwrap();
            assert_eq!(rows.len(), 1001);
            assert_eq!(rows[0].order_id.as_ref(), "order-0");
            assert_eq!(rows[1000].order_id.as_ref(), "last");
        } else {
            assert!(result.unwrap_err().to_string().contains("503"));
        }
    }
}

fn sample_asset() -> AssetAddress {
    AssetAddress::from_evm(address!("62622E77D1349Face943C6e7D5c01C61465FE1dc"), 42161)
}

fn signed_withdrawal(user: &User, nonce: Option<u64>) -> impl serde::Serialize {
    sign_withdrawal_request(
        InnerWithdrawalRequest {
            tplus_user: user.inner,
            asset: sample_asset(),
            amount: U256::from(100u64),
            nonce,
            target: [0u8; 32],
            max_fee: None,
        },
        user,
    )
    .unwrap()
}

#[tokio::test]
async fn test_init_withdrawal_posts_signed_request() {
    let oms = MockOms::start().await;
    let request = signed_withdrawal(&oms.user, Some(7));
    let mock = oms
        .match_user_route("POST", "/withdrawal/init")
        .and(body_json(&request));
    oms.answer_once(mock, 200, serde_json::json!({"success": true}))
        .await;

    let nonce = oms
        .client
        .init_withdrawal(&request, &oms.user)
        .await
        .unwrap();
    assert_eq!(nonce, None);
}

/// The reply names the nonce the clearing engine resolved for a request that omitted it.
#[tokio::test]
async fn test_init_withdrawal_returns_the_assigned_nonce() {
    let oms = MockOms::start().await;
    let body = serde_json::json!({ "success": true, "nonce": 5 });
    oms.answer("POST", "/withdrawal/init", 200, body).await;

    let nonce = oms
        .client
        .init_withdrawal(&signed_withdrawal(&oms.user, None), &oms.user)
        .await
        .unwrap();
    assert_eq!(nonce, Some(5));
}

/// A 200 carrying `success: false` is a failure, and the reason must surface.
#[tokio::test]
async fn test_init_withdrawal_surfaces_failure_details() {
    let oms = MockOms::start().await;
    let body = serde_json::json!({ "success": false, "details": "nonce mismatch" });
    oms.answer("POST", "/withdrawal/init", 200, body).await;

    let err = oms
        .client
        .init_withdrawal(&signed_withdrawal(&oms.user, None), &oms.user)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("nonce mismatch"));
}

/// The withdrawal may exist, so such a reply is neither a success nor a refusal.
#[tokio::test]
async fn test_init_withdrawal_refuses_a_reply_it_cannot_read() {
    for body in [
        serde_json::json!({}),
        serde_json::json!([]),
        serde_json::json!({ "nonce": 5 }),
        serde_json::json!({ "success": 1, "nonce": 5 }),
        serde_json::json!({ "success": true, "nonce": true }),
        serde_json::json!({ "success": true, "nonce": 4.0 }),
        serde_json::json!({ "success": true, "nonce": -1 }),
    ] {
        let oms = MockOms::start().await;
        oms.answer("POST", "/withdrawal/init", 200, body.clone())
            .await;

        let err = oms
            .client
            .init_withdrawal(&signed_withdrawal(&oms.user, None), &oms.user)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("outcome unknown"), "{body}: {err}");
    }
}

#[tokio::test]
async fn test_init_withdrawal_surfaces_error_status() {
    let oms = MockOms::start().await;
    let response = ResponseTemplate::new(500).set_body_string("boom");
    oms.respond(match_route("POST", "/withdrawal/init"), response, ..)
        .await;

    assert!(
        oms.client
            .init_withdrawal(&signed_withdrawal(&oms.user, None), &oms.user)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn test_cancel_transfer_posts_signed_request() {
    let oms = MockOms::start().await;
    let request = sign_cancel_transfer_request(
        InnerCancelTransferRequest {
            user: oms.user.inner,
            source: TradingAccountIndex::DEFAULT,
            token: sample_asset(),
            nonce: 3,
        },
        &oms.user,
    )
    .unwrap();

    assert_eq!(request.permission_level(), MultisigPermissionLevel::Low);
    let reply = serde_json::json!({"success": true, "progress": {"filled_principal": "4", "remaining_principal": "6"}});
    let mock = match_bearer_route("POST", "/account/transfer/cancel").and(body_json(&request));
    oms.answer_once(mock, 200, &reply).await;

    assert_eq!(
        oms.client
            .cancel_transfer(&request, &oms.user)
            .await
            .unwrap(),
        reply
    );
}

#[tokio::test]
async fn token_liability_repayment_posts_the_signed_request_and_returns_token_amounts() {
    let oms = MockOms::start().await;
    let request = tplus_client::sign_token_liability_repayment_request(
        InnerTokenLiabilityRepaymentRequest {
            user: oms.user.inner,
            repayment: TokenLiabilityRepayment {
                source: TokenAccount::Funding,
                asset: sample_asset(),
                amount: shared_messages::RepresentationAmount::new(U256::from(12)),
            },
            nonce: 42,
        },
        &oms.user,
    )
    .unwrap();
    let reply = serde_json::json!({"success":true,"repaid":"12","remaining_liability":"3"});
    let mock = match_bearer_route("POST", "/account/transfer/token-liability-repayment")
        .and(body_json(&request));
    oms.answer_once(mock, 200, &reply).await;
    assert_eq!(
        oms.client
            .request_token_liability_repayment(&request, &oms.user)
            .await
            .unwrap(),
        reply
    );
}

#[tokio::test]
async fn test_resume_withdrawals_posts_signed_request() {
    let oms = MockOms::start().await;
    let target = User::random();
    let request = sign_resume_withdrawals_request(
        InnerResumeWithdrawalsRequest {
            user: oms.user.inner,
            target_user: target.inner,
            nonce: 3,
        },
        &oms.user,
    )
    .unwrap();
    let mock = match_bearer_route("POST", "/withdrawal/resume").and(body_json(&request));
    let response = ResponseTemplate::new(200).set_body_string(r#"{"success":true,"details":null}"#);
    oms.respond(mock, response, 1).await;

    oms.client
        .resume_withdrawals(&request, &oms.user)
        .await
        .unwrap();
}

#[tokio::test]
async fn test_resume_withdrawals_surfaces_ce_rejection() {
    let oms = MockOms::start().await;
    let request = sign_resume_withdrawals_request(
        InnerResumeWithdrawalsRequest {
            user: oms.user.inner,
            target_user: oms.user.inner,
            nonce: 4,
        },
        &oms.user,
    )
    .unwrap();
    let response = ResponseTemplate::new(200).set_body_string(
        r#"{"success":false,"details":"nonce replay for ResumeWithdrawals: got 4, last used was 4"}"#,
    );
    oms.respond(match_route("POST", "/withdrawal/resume"), response, 1)
        .await;

    let err = oms
        .client
        .resume_withdrawals(&request, &oms.user)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("nonce replay"), "{err}");
}

#[tokio::test]
async fn test_get_withdrawal_status_returns_entries() {
    let oms = MockOms::start().await;
    let user_id = oms.user_id();
    let asset =
        "62622e77d1349face943c6e7d5c01c61465fe1dc000000000000000000000000@000000000000007a69";
    let target = "00000000000000000000000000000000000000000000000000000000000000aa";
    let queued = serde_json::json!([{
        "user": user_id,
        "asset": asset,
        "amount": "1000000",
        "nonce": 7,
        "target": target,
        "status": { "type": "awaiting_signature" },
    }]);
    let mock = match_bearer_route("GET", format!("/withdrawal/status/{user_id}"));
    oms.answer_once(mock, 200, &queued).await;

    let got = oms
        .client
        .get_withdrawal_status(&user_id, &oms.user)
        .await
        .unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].user, oms.user.inner);
    assert_eq!(got[0].asset, AssetAddress::from_str(asset).unwrap());
    assert_eq!(got[0].amount, U256::from(1_000_000u64));
    assert_eq!(got[0].nonce, 7);
    assert_eq!(got[0].target[31], 0xaa);
    assert!(matches!(
        got[0].status,
        WithdrawalQueueStatusView::AwaitingSignature
    ));
    // The typed rows re-serialize to the JSON the OMS sent.
    assert_eq!(serde_json::to_value(&got).unwrap(), queued);
}

/// The queue endpoint must return a list; an object is a protocol violation.
#[tokio::test]
async fn test_get_withdrawal_status_rejects_non_array() {
    let oms = MockOms::start().await;
    let user_id = oms.user_id();
    let route = format!("/withdrawal/status/{user_id}");
    oms.answer("GET", route, 200, serde_json::json!({"nope": 1}))
        .await;

    assert!(
        oms.client
            .get_withdrawal_status(&user_id, &oms.user)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn test_init_settlement_returns_approval() {
    let oms = MockOms::start().await;
    let approval = serde_json::json!({
        "inner": { "signature": "abcd", "nonce": 4 },
        "expiry": 4_000_000_000u64,
        "chain_id": serde_json::to_value(ChainId::evm(42161)).unwrap(),
        "amount_in": "3000000",
        "amount_out": "2000000000000000000",
        "conversion": {
            "canonical_per_representation": "1000000000000000000",
            "state_id": "0x0000000000000000000000000000000000000000000000000000000000000000",
            "canonical_amount": "2000000000000000000",
            "representation_amount": "2000000000000000000",
            "chain_amount": "2000000000000000000",
            "representation_remainder": "0",
        },
        "tplus_user": oms.user.inner.to_string(),
        "sub_account_index": 1,
        "settler": oms.user.inner.to_string(),
        "mode": "spot",
        "asset_in": "01".repeat(20) + &"00".repeat(12),
        "asset_out": "02".repeat(20) + &"00".repeat(12),
        "vault": "03".repeat(20) + &"00".repeat(12),
    });

    let body = serde_json::json!({ "success": true, "approval": approval });
    oms.answer_once(match_bearer_route("POST", "/settlement/init"), 200, body)
        .await;

    let got = oms
        .client
        .init_settlement(&serde_json::json!({}), &oms.user)
        .await
        .unwrap();
    assert_eq!(got.inner.nonce, 4);
    assert_eq!(got.inner.signature, vec![0xab, 0xcd]);
    assert_eq!(got.amount_in, U256::from(3_000_000u64));
}

#[tokio::test]
async fn price_history_keeps_the_stale_index_and_absent_mark_together() {
    let mds = MockOms::start_unauthenticated().await;
    let route = match_route("GET", "/prices/7/history")
        .and(query_param("interval", "1M"))
        .and(query_param("start_timestamp_ns", "0"))
        .and(query_param("end_timestamp_ns", "6000000000000000"))
        .and(query_param("limit", "1"));
    mds.answer_once(
        route,
        200,
        serde_json::json!({
            "items": [{"asset_id":"7","mark_price":null,"index_price":"0.000000000000000001",
            "timestamp_ns":2678400000000001u64,"price_state":"circuit_breaker"}],
            "has_next_page":true, "next_end_timestamp_ns":2678400000000000u64
        }),
    )
    .await;
    let result = mds
        .client
        .get_price_history(
            AssetIdentifier::Index(7),
            tplus_client::PriceHistoryQuery {
                interval: Some(Interval::Month1),
                start_timestamp_ns: Some(0),
                end_timestamp_ns: Some(6000000000000000),
                limit: Some(1),
            },
        )
        .await
        .unwrap();
    assert_eq!(result.next_end_timestamp_ns, Some(2678400000000000));
    assert_eq!(result.items[0].index_price, Some(Decimal::new(1, 18)));
    assert_eq!(result.items[0].mark_price, None);
    assert_eq!(
        result.items[0].price_state,
        orderbook_messages::ticker::TickerPriceState::CircuitBreaker
    );
}

#[tokio::test]
async fn open_interest_history_preserves_side_precision_and_page_metadata() {
    let mds = MockOms::start_unauthenticated().await;
    let route = match_route("GET", "/openinterest/7/history")
        .and(query_param("start_timestamp_ns", "0"))
        .and(query_param("end_timestamp_ns", "120000000000"))
        .and(query_param("limit", "1"));
    mds.answer_once(route, 200, serde_json::json!({
        "items": [{"asset_id":"7","long":"0.000000000000000001","short":"0","timestamp_ns":60000000001u64}],
        "has_next_page":true, "next_end_timestamp_ns":60_000_000_000u64
    })).await;
    let result = mds
        .client
        .get_open_interest_history(
            AssetIdentifier::Index(7),
            tplus_client::OpenInterestHistoryQuery {
                start_timestamp_ns: Some(0),
                end_timestamp_ns: Some(120_000_000_000),
                limit: Some(1),
            },
        )
        .await
        .unwrap();
    assert!(result.has_next_page);
    assert_eq!(result.next_end_timestamp_ns, Some(60_000_000_000));
    assert_eq!(result.items[0].long, Some(Decimal::new(1, 18)));
    assert_eq!(result.items[0].short, Some(Decimal::ZERO));
    assert_eq!(result.items[0].timestamp_ns, Some(60_000_000_001));
}

#[tokio::test]
async fn test_get_klines_keeps_the_continuation_envelope() {
    let oms = MockOms::start_unauthenticated().await;
    let body = serde_json::json!({
        "items": [],
        "has_next_page": true,
        "next_page": 1,
    });
    let mock = match_route("GET", "/klines/1").and(query_param("interval", "1D"));
    oms.respond(mock, ResponseTemplate::new(200).set_body_json(body), ..)
        .await;

    let page = oms
        .client
        .get_klines(AssetIdentifier::Index(1), TimebarQuery::at(Interval::Day1))
        .await
        .unwrap();

    assert!(page.has_next_page);
    assert_eq!(page.next_page, Some(1));
    assert!(page.items.is_empty(), "a short page is not the last page");
}

// -----------------------------------------------------------------------
// REST order mutation: create/cancel/replace/amend/batch-create/batch-cancel.
// -----------------------------------------------------------------------

#[tokio::test]
async fn public_market_data_reads_expose_millisecond_fields() {
    let oms = MockOms::start_unauthenticated().await;
    let ns = 1_750_146_943_779_456_128u64;
    let klines = serde_json::json!({
        "items":[{"open":"1","close":"2","low":"1","high":"2","volume":"10",
            "open_timestamp_ns":ns,"close_timestamp_ns":ns,
            "open_timestamp_ms":ns/1_000_000,"close_timestamp_ms":ns/1_000_000}],
        "has_next_page":false,"next_page":null,"truncated_before_ns":ns,
        "truncated_before_ms":ns/1_000_000
    });
    oms.answer_once(match_route("GET", "/klines/1"), 200, klines)
        .await;
    let ticker_body = serde_json::json!({
        "asset_id":"1","last_price":null,"mark_price":null,"index_price":null,
        "price_state":"warming_up","best_bid":null,"best_ask":null,
        "open_interest":{"long":"10","short":null,"timestamp_ns":999_999,"timestamp_ms":0},
        "volume_24h":"0","high_24h":null,"low_24h":null,
        "price_change_24h":null,"price_change_pct_24h":null,"timestamp_ns":ns,"timestamp_ms":ns/1_000_000
    });
    oms.answer_once(match_route("GET", "/ticker/1"), 200, ticker_body)
        .await;
    let page = oms
        .client
        .get_klines(AssetIdentifier::Index(1), TimebarQuery::default())
        .await
        .unwrap();
    assert_eq!(page.items[0].open_timestamp_ns, ns);
    assert_eq!(page.items[0].open_timestamp_ms, ns / 1_000_000);
    assert_eq!(page.truncated_before_ms, Some(ns / 1_000_000));
    let ticker = oms
        .client
        .get_ticker(AssetIdentifier::Index(1))
        .await
        .unwrap();
    assert_eq!(ticker.timestamp_ms, ns / 1_000_000);
    assert_eq!(ticker.open_interest.unwrap().timestamp_ms, 0);
}

#[tokio::test]
async fn sync_book_depth_is_read_under_the_market_and_its_market_maker() {
    use orderbook_messages::user::UserPublicKey;

    let server = MockServer::start().await;
    let mm_hex = "a1".repeat(32);
    Mock::given(method("GET"))
        .and(path(format!("/internal/syncdepth/7/{mm_hex}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "asks": [["101", "6"]], "bids": [], "sequence_number": 4, "stale": true
        })))
        .expect(1)
        .mount(&server)
        .await;
    let client = build_mock_client(&server);

    let depth = client
        .get_sync_book_depth(AssetIdentifier::Index(7), &UserPublicKey([0xa1; 32]))
        .await
        .unwrap();

    assert!(depth.stale);
    assert_eq!(depth.sequence_number, 4);
    assert!(depth.bids.is_empty());
    assert_eq!(depth.asks.len(), 1);
}

fn error_envelope(code: &str, message: &str) -> serde_json::Value {
    serde_json::json!({ "error": { "code": code, "message": message, "retryable": false } })
}

fn assert_rest_error(
    err: anyhow::Error,
    expected_status: reqwest::StatusCode,
    expected_code: &str,
) {
    let rest_err = err
        .downcast_ref::<RestError>()
        .unwrap_or_else(|| panic!("expected a RestError, got: {err}"));
    assert_eq!(rest_err.status, expected_status);
    match &rest_err.payload {
        RestErrorPayload::Api(body) => assert_eq!(body.code, expected_code),
        RestErrorPayload::Raw(text) => panic!("expected the error envelope, got raw body: {text}"),
    }
}

/// A create request is signed exactly like the WS control-channel `create_order`:
/// same order, no additional signers, no receive timestamp yet.
fn create_request_is_signed_for(req: &CreateOrderRequest, order: &UserOrder) -> bool {
    let Ok(payload) = order.signable_part() else {
        return false;
    };
    req.order == *order
        && req.receive_timestamp_ns.is_none()
        && req.additional_signers.is_empty()
        && order.signer.verify(&payload, &req.signature).is_ok()
}

/// Matches a `POST /orders/create` body.
struct SignedCreateOrderMatch {
    order: UserOrder,
}

impl Match for SignedCreateOrderMatch {
    fn matches(&self, request: &Request) -> bool {
        request
            .body_json::<CreateOrderRequest>()
            .is_ok_and(|parsed| create_request_is_signed_for(&parsed, &self.order))
    }
}

#[tokio::test]
async fn test_create_order_rest_sends_signed_request_and_parses_response() {
    let oms = MockOms::start().await;
    let order = sample_order(&oms.user, "create-1", AssetIdentifier::Index(1));
    let response = serde_json::json!({
        "order_id": "create-1",
        "status": "Received",
        "reason": null,
        "processed_at_ns": 42,
    });
    let mock = oms
        .match_user_route("POST", "/orders/create")
        .and(SignedCreateOrderMatch {
            order: order.clone(),
        });
    oms.answer_once(mock, 200, response).await;

    let got = oms
        .client
        .create_order_rest(&order, &oms.user)
        .await
        .unwrap();
    assert_eq!(got.order_id, order.order_id);
    assert_eq!(got.status, tplus_client::CreateOrderStatus::Received);
}

/// Matches a `DELETE /orders/cancel` body built exactly like the WS control-channel
/// `cancel_order`.
struct CancelOrderMatch {
    signer: UserPublicKey,
    order_id: UserOrderId,
    asset_id: AssetIdentifier,
}

impl Match for CancelOrderMatch {
    fn matches(&self, request: &Request) -> bool {
        let Ok(body) = request.body_json::<serde_json::Value>() else {
            return false;
        };
        let Ok(parsed) = serde_json::from_value::<CancelOrderRequest>(body.clone()) else {
            return false;
        };
        parsed.cancel.signer == self.signer
            && parsed.cancel.order_id == self.order_id
            && parsed.cancel.asset_id == self.asset_id
            && body.get("signature").is_none()
            && body.get("receive_timestamp_ns").is_none()
    }
}

#[tokio::test]
async fn test_cancel_order_rest_sends_delete_with_body() {
    let oms = MockOms::start().await;
    let order_id = UserOrderId::from_str("cancel-1").unwrap();
    let asset_id = AssetIdentifier::Index(1);
    let response = serde_json::json!({
        "order_id": "cancel-1",
        "status": "Received",
        "reason": null,
    });
    let mock = oms
        .match_user_route("DELETE", "/orders/cancel")
        .and(CancelOrderMatch {
            signer: oms.user.inner,
            order_id: order_id.clone(),
            asset_id,
        });
    oms.answer_once(mock, 200, response).await;

    let got = oms
        .client
        .cancel_order_rest(order_id.clone(), asset_id, &oms.user)
        .await
        .unwrap();
    assert_eq!(got.order_id, order_id);
    assert_eq!(got.status, tplus_client::CancelOrderStatus::Received);
}

/// Matches a `PATCH /orders/replace` body signed exactly like the WS control-channel
/// `replace_order` (no additional signers).
struct SignedReplaceOrderMatch {
    signer: UserPublicKey,
    replace: ReplaceOrder,
}

impl Match for SignedReplaceOrderMatch {
    fn matches(&self, request: &Request) -> bool {
        let Ok(parsed) = request.body_json::<ReplaceOrderRequest>() else {
            return false;
        };
        let Ok(payload) = self.replace.signable_part() else {
            return false;
        };
        parsed.signer == self.signer
            && parsed.request == self.replace
            && parsed.additional_signers.is_empty()
            && parsed.receive_timestamp_ns.is_none()
            && self.signer.verify(&payload, &parsed.signature).is_ok()
    }
}

fn sample_replace(order_id: &str) -> ReplaceOrder {
    ReplaceOrder {
        order_id: UserOrderId::from_str(order_id).unwrap(),
        base_asset: AssetIdentifier::Index(1),
        timestamp_ns: 1_000,
        new_price_limit: 10_100,
        new_quantity: 3,
        new_trigger: None,
        book_quantity_decimals: 4,
        book_price_decimals: 2,
        protocol_version: PROTOCOL_VERSION,
    }
}

#[tokio::test]
async fn test_replace_order_rest_sends_signed_patch() {
    let oms = MockOms::start().await;
    let replace = sample_replace("replace-1");
    let response = serde_json::json!({
        "order_id": "replace-1",
        "status": "Received",
        "reason": null,
    });
    let mock = oms
        .match_user_route("PATCH", "/orders/replace")
        .and(SignedReplaceOrderMatch {
            signer: oms.user.inner,
            replace: replace.clone(),
        });
    oms.answer_once(mock, 200, response).await;

    let got = oms
        .client
        .replace_order_rest(replace.clone(), &oms.user)
        .await
        .unwrap();
    assert_eq!(got.order_id, replace.order_id);
    assert_eq!(got.status, tplus_client::ReplaceOrderStatus::Received);
}

fn sample_amend(order_id: &str) -> AmendOrder {
    AmendOrder {
        order_id: UserOrderId::from_str(order_id).unwrap(),
        base_asset: AssetIdentifier::Index(1),
        new_quantity: 1,
        book_quantity_decimals: 4,
        expected_authorization_revision: None,
        timestamp_ns: 2_000,
        source: AmendSource::User,
    }
}

#[tokio::test]
async fn test_amend_order_rest_sends_unsigned_patch_with_exact_body() {
    let oms = MockOms::start().await;
    let amend = sample_amend("amend-1");
    let target = TradeTarget::margin_account_spot_trade();
    let expected_request = AmendOrderRequest {
        request: amend.clone(),
        user_id: oms.user.inner,
        target: target.clone(),
        oms_operator_pubkey: String::new(),
        receive_timestamp_ns: None,
    };
    let response = serde_json::json!({
        "order_id": "amend-1",
        "status": "Received",
        "reason": null,
    });
    let mock = oms
        .match_user_route("PATCH", "/orders/amend")
        .and(body_json(&expected_request));
    oms.answer_once(mock, 200, response).await;

    let got = oms
        .client
        .amend_order_rest(amend.clone(), target, &oms.user)
        .await
        .unwrap();
    assert_eq!(got.order_id, amend.order_id);
    assert_eq!(got.status, tplus_client::AmendOrderStatus::Received);
}

/// Matches a `POST /orders/batch-create` body: `{"orders": [...]}` where each
/// element is signed exactly like a single `create_order_rest` call.
struct SignedBatchCreateMatch {
    orders: Vec<UserOrder>,
}

impl Match for SignedBatchCreateMatch {
    fn matches(&self, request: &Request) -> bool {
        #[derive(serde::Deserialize)]
        struct Body {
            orders: Vec<CreateOrderRequest>,
        }
        let Ok(parsed) = request.body_json::<Body>() else {
            return false;
        };
        parsed.orders.len() == self.orders.len()
            && std::iter::zip(&parsed.orders, &self.orders)
                .all(|(req, order)| create_request_is_signed_for(req, order))
    }
}

#[tokio::test]
async fn test_batch_create_orders_rest_sends_signed_batch_and_parses_response() {
    let oms = MockOms::start().await;
    let orders = vec![
        sample_order(&oms.user, "batch-1", AssetIdentifier::Index(1)),
        sample_order(&oms.user, "batch-2", AssetIdentifier::Index(2)),
        sample_order(&oms.user, "batch-3", AssetIdentifier::Index(3)),
    ];
    // batch-3 carries a reason added by a newer server.
    let response = serde_json::json!({
        "results": [
            { "order_id": "batch-1", "status": "Received", "reason": null },
            { "order_id": "batch-2", "status": "Rejected", "reason": "WouldCross" },
            { "order_id": "batch-3", "status": "Rejected", "reason": "SomeReasonAddedLater" },
        ]
    });
    let mock = oms
        .match_user_route("POST", "/orders/batch-create")
        .and(SignedBatchCreateMatch {
            orders: orders.clone(),
        });
    oms.answer_once(mock, 200, response).await;

    let got = oms
        .client
        .batch_create_orders_rest(&orders, &oms.user)
        .await
        .unwrap();
    assert_eq!(got.results.len(), 3);
    assert_eq!(got.results[0].order_id, orders[0].order_id);
    assert_eq!(
        got.results[0].status,
        tplus_client::CreateOrderStatus::Received
    );
    assert_eq!(
        got.results[1].status,
        tplus_client::CreateOrderStatus::Rejected
    );
    assert_eq!(got.results[1].reason, Some(OrderFailureReason::WouldCross));
    assert_eq!(got.results[2].reason, Some(OrderFailureReason::Unknown));
}

#[tokio::test]
async fn test_batch_cancel_orders_rest_sends_signed_batch_and_parses_response() {
    let oms = MockOms::start().await;
    let order_ids = vec![
        UserOrderId::from_str("cancel-a").unwrap(),
        UserOrderId::from_str("cancel-b").unwrap(),
    ];
    let expected_request = BatchCancelRequest {
        order_ids: order_ids.clone(),
    };
    let mock = oms
        .match_user_route("DELETE", "/orders/cancel-batch")
        .and(body_json(&expected_request));
    let body = serde_json::json!({
        "status": "accepted",
        "dispatched": 2,
    });
    oms.answer_once(mock, 202, body).await;

    let got = oms
        .client
        .batch_cancel_orders_rest(&order_ids, &oms.user)
        .await
        .unwrap();
    assert_eq!(got.status, CancelAllOrdersStatus::Accepted);
    assert_eq!(got.dispatched, 2);
    assert!(got.failures.is_none());
}

#[tokio::test]
async fn test_batch_cancel_orders_rest_parses_partial_dispatch() {
    let oms = MockOms::start().await;
    let order_ids = vec![UserOrderId::from_str("cancel-c").unwrap()];
    let body = serde_json::json!({
        "status": "partial",
        "dispatched": 1,
        "failures": ["7"],
    });
    oms.answer_once(match_route("DELETE", "/orders/cancel-batch"), 202, body)
        .await;

    let got: BatchCancelResponse = oms
        .client
        .batch_cancel_orders_rest(&order_ids, &oms.user)
        .await
        .unwrap();
    assert_eq!(got.status, CancelAllOrdersStatus::Partial);
    assert_eq!(got.failures, Some(vec!["7".to_string()]));
}

/// Every REST order-mutation route surfaces the OMS `{"error": {...}}` envelope as a
/// `RestError` carrying the HTTP status and the API error code.
#[tokio::test]
async fn test_rest_order_routes_surface_rest_error_from_envelope() {
    let oms = MockOms::start().await;
    let user = &oms.user;

    for (route, status, code) in [
        ("POST /orders/create", 400, "INSUFFICIENT_MARGIN"),
        ("DELETE /orders/cancel", 404, "ORDER_NOT_FOUND"),
        ("PATCH /orders/replace", 400, "WOULD_CROSS"),
        ("PATCH /orders/amend", 409, "STALE_AUTHORIZATION_REVISION"),
        ("POST /orders/batch-create", 400, "BATCH_TOO_LARGE"),
        ("DELETE /orders/cancel-batch", 401, "UNAUTHORIZED"),
    ] {
        let (verb, route) = route.split_once(' ').unwrap();
        oms.answer_once(
            match_route(verb, route),
            status,
            error_envelope(code, "rejected"),
        )
        .await;
    }

    let create = sample_order(user, "create-2", AssetIdentifier::Index(1));
    assert_rest_error(
        oms.client
            .create_order_rest(&create, user)
            .await
            .unwrap_err(),
        reqwest::StatusCode::BAD_REQUEST,
        "INSUFFICIENT_MARGIN",
    );
    assert_rest_error(
        oms.client
            .cancel_order_rest(
                UserOrderId::from_str("missing").unwrap(),
                AssetIdentifier::Index(1),
                user,
            )
            .await
            .unwrap_err(),
        reqwest::StatusCode::NOT_FOUND,
        "ORDER_NOT_FOUND",
    );
    assert_rest_error(
        oms.client
            .replace_order_rest(sample_replace("replace-2"), user)
            .await
            .unwrap_err(),
        reqwest::StatusCode::BAD_REQUEST,
        "WOULD_CROSS",
    );
    assert_rest_error(
        oms.client
            .amend_order_rest(
                sample_amend("amend-2"),
                TradeTarget::margin_account_spot_trade(),
                user,
            )
            .await
            .unwrap_err(),
        reqwest::StatusCode::CONFLICT,
        "STALE_AUTHORIZATION_REVISION",
    );
    assert_rest_error(
        oms.client
            .batch_create_orders_rest(
                &[sample_order(user, "batch-err", AssetIdentifier::Index(1))],
                user,
            )
            .await
            .unwrap_err(),
        reqwest::StatusCode::BAD_REQUEST,
        "BATCH_TOO_LARGE",
    );
    assert_rest_error(
        oms.client
            .batch_cancel_orders_rest(&[UserOrderId::from_str("x").unwrap()], user)
            .await
            .unwrap_err(),
        reqwest::StatusCode::UNAUTHORIZED,
        "UNAUTHORIZED",
    );
}

#[tokio::test]
async fn test_batch_create_orders_rest_rejects_bad_batches_before_sending_request() {
    let oms = MockOms::start_unauthenticated().await;

    let err = oms
        .client
        .batch_create_orders_rest(&[], &oms.user)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("at least one order"), "{err}");

    let too_many: Vec<UserOrder> = (0..51)
        .map(|i| sample_order(&oms.user, &format!("order-{i}"), AssetIdentifier::Index(1)))
        .collect();
    let err = oms
        .client
        .batch_create_orders_rest(&too_many, &oms.user)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("at most 50"), "{err}");

    let duplicated = vec![
        sample_order(&oms.user, "dup", AssetIdentifier::Index(1)),
        sample_order(&oms.user, "dup", AssetIdentifier::Index(1)),
    ];
    let err = oms
        .client
        .batch_create_orders_rest(&duplicated, &oms.user)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("duplicate"), "{err}");
}

#[tokio::test]
async fn test_batch_cancel_orders_rest_rejects_bad_batches_before_sending_request() {
    let oms = MockOms::start_unauthenticated().await;

    let err = oms
        .client
        .batch_cancel_orders_rest(&[], &oms.user)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("at least one order id"), "{err}");

    let id = UserOrderId::from_str("dup-cancel").unwrap();
    let err = oms
        .client
        .batch_cancel_orders_rest(&[id.clone(), id], &oms.user)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("duplicate"), "{err}");
}

#[tokio::test]
async fn test_ensure_sync_book_posts_asset_and_parses_response() {
    for (wire, expected) in [
        ("Created", CreateSyncBookStatus::Created),
        ("AlreadyExisted", CreateSyncBookStatus::AlreadyExisted),
    ] {
        let oms = MockOms::start().await;
        let asset_id = AssetIdentifier::Index(3);
        let mock = oms
            .match_user_route("POST", "/sync_book/create")
            .and(body_json(serde_json::json!({ "asset_id": asset_id })));
        let body = serde_json::json!({
            "asset_id": asset_id,
            "mm_pubkey": oms.user.inner,
            "status": wire,
        });
        oms.answer_once(mock, 200, body).await;

        let got = oms
            .client
            .ensure_sync_book(asset_id, &oms.user)
            .await
            .unwrap();
        assert_eq!(got.asset_id, asset_id);
        assert_eq!(got.mm_pubkey, oms.user.inner);
        assert_eq!(got.status, expected);
    }
}

#[tokio::test]
async fn test_ensure_sync_book_surfaces_forbidden_for_non_mm() {
    let oms = MockOms::start().await;
    let asset_id = AssetIdentifier::Index(3);
    let body = serde_json::json!({
        "error": { "code": "WRONG_AUTHORIZATION", "message": "Caller is not registered as a market maker" }
    });
    oms.answer("POST", "/sync_book/create", 403, body).await;

    let err = oms
        .client
        .ensure_sync_book(asset_id, &oms.user)
        .await
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("Caller is not registered as a market maker")
    );
}

// ---------------------------------------------------------------------------
// Operating an account as an additional signer, and adding signers.
// ---------------------------------------------------------------------------

/// The one co-signature a delegated request carries, checked to be `signer`'s over `payload`
/// and not the account master's.
fn assert_cosigned_by_additional_signer_only(
    signature: &[u8],
    additional_signers: &[AdditionalSigner],
    payload: &[u8],
    account: &User,
    signer: &User,
) {
    assert!(signature.is_empty(), "no master signature is sent");
    assert_eq!(additional_signers.len(), 1);
    let cosignature = &additional_signers[0];
    assert_eq!(cosignature.signer, SignerKey::Ed25519(signer.inner.0));
    let SignerKey::Ed25519(signer_key) = &cosignature.signer else {
        panic!("the additional signer is an Ed25519 key");
    };
    ed25519_dalek::VerifyingKey::from_bytes(signer_key)
        .expect("valid Ed25519 key")
        .verify(
            payload,
            &ed25519_dalek::Signature::from_slice(&cosignature.signature)
                .expect("64-byte Ed25519 signature"),
        )
        .expect("signed by the additional signer");
    assert!(
        account
            .inner
            .verify(payload, &cosignature.signature)
            .is_err(),
        "not signed by the master signer"
    );
}

#[tokio::test]
async fn test_delegated_user_authenticates_and_trades_as_the_additional_signer() {
    let server = MockServer::start().await;
    let account = User::random();
    let signer = User::random();
    let delegated = delegated_user(account.inner, signer.signing_key.clone());
    let account_id = hex::encode(account.inner.0);

    let client = build_authed_client(&server, &delegated).await;
    let order = sample_order(&delegated, "delegated-1", AssetIdentifier::Index(1));
    assert_eq!(order.signer, account.inner);

    match_bearer_route("POST", "/orders/create")
        .and(header("User-Id", account_id.as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "order_id": "delegated-1",
            "status": "Received",
            "reason": null,
            "processed_at_ns": 42,
        })))
        .expect(1)
        .mount(&server)
        .await;
    client.create_order_rest(&order, &delegated).await.unwrap();

    let requests = server.received_requests().await.unwrap();
    let nonce_request = requests
        .iter()
        .find(|r| r.url.path().starts_with("/nonce/"))
        .unwrap();
    assert_eq!(nonce_request.url.path(), format!("/nonce/{account_id}"));

    let auth: AuthRequest = requests
        .iter()
        .find(|r| r.url.path() == "/auth")
        .unwrap()
        .body_json()
        .unwrap();
    assert_eq!(auth.user_id, account.inner);
    let login_msg = format!("oms.login.v1:{}", auth.nonce);
    assert_cosigned_by_additional_signer_only(
        &auth.signature,
        &auth.additional_signers,
        login_msg.as_bytes(),
        &account,
        &signer,
    );

    let create: CreateOrderRequest = requests
        .iter()
        .find(|r| r.url.path() == "/orders/create")
        .unwrap()
        .body_json()
        .unwrap();
    assert_eq!(create.order.signer, account.inner);
    assert_cosigned_by_additional_signer_only(
        &create.signature,
        &create.additional_signers,
        &create.order.signable_part().unwrap(),
        &account,
        &signer,
    );
}

#[tokio::test]
async fn test_evm_wallet_authenticates_and_trades_as_the_additional_signer() {
    let server = MockServer::start().await;
    let account = User::random().inner;
    let wallet = EvmDelegatedUser::new(account, &[7; 32]).unwrap();
    let account_id = hex::encode(account.0);

    let client = build_authed_client(&server, &wallet).await;
    let mut order = sample_order(&User::random(), "wallet-1", AssetIdentifier::Index(1));
    order.signer = account;
    match_bearer_route("POST", "/orders/create")
        .and(header("User-Id", account_id.as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "order_id": "wallet-1",
            "status": "Received",
            "reason": null,
            "processed_at_ns": 42,
        })))
        .expect(1)
        .mount(&server)
        .await;
    client.create_order_rest(&order, &wallet).await.unwrap();

    let requests = server.received_requests().await.unwrap();
    let sent = |path: &str| requests.iter().find(|r| r.url.path() == path).unwrap();
    let auth: AuthRequest = sent("/auth").body_json().unwrap();
    assert_eq!(auth.user_id, account);
    assert_eq!(
        (auth.signature, auth.additional_signers),
        wallet
            .signing_parts(format!("oms.login.v1:{}", auth.nonce).as_bytes())
            .unwrap()
    );
    let create: CreateOrderRequest = sent("/orders/create").body_json().unwrap();
    assert_eq!(
        (create.signature, create.additional_signers),
        wallet
            .signing_parts(&create.order.signable_part().unwrap())
            .unwrap()
    );
}

#[test]
fn test_delegated_user_requests_are_cosigned_by_the_additional_signer() {
    let account = User::random();
    let signer = User::random();
    let delegated = delegated_user(account.inner, signer.signing_key.clone());

    let inner = InnerWithdrawalRequest {
        tplus_user: account.inner,
        asset: AssetAddress::from_evm(address!("62622E77D1349Face943C6e7D5c01C61465FE1dc"), 42161),
        amount: U256::from(1u64),
        nonce: None,
        target: [0u8; 32],
        max_fee: None,
    };
    let request = sign_withdrawal_request(inner, &delegated).unwrap();
    assert_cosigned_by_additional_signer_only(
        &request.signature,
        &request.additional_signers,
        &signing_payload(&request.inner).unwrap(),
        &account,
        &signer,
    );

    let resume = sign_resume_withdrawals_request(
        InnerResumeWithdrawalsRequest {
            user: account.inner,
            target_user: account.inner,
            nonce: 1,
        },
        &delegated,
    )
    .unwrap();
    assert_cosigned_by_additional_signer_only(
        &resume.signature,
        &resume.additional_signers,
        &signing_payload(&resume.inner).unwrap(),
        &account,
        &signer,
    );

    // The master key still signs alone.
    let inner = request.inner.clone();
    let request = sign_withdrawal_request(inner, &account).unwrap();
    assert!(request.additional_signers.is_empty());
    account
        .inner
        .verify(
            &signing_payload(&request.inner).unwrap(),
            &request.signature,
        )
        .unwrap();
}

/// Mount the nonce (with `ce_nonce`) and auth mocks `add_multisig_signer` needs.
async fn build_authed_client_with_ce_nonce(server: &MockServer, user: &User) -> TplusWsClient {
    Mock::given(method("GET"))
        .and(path_regex("^/nonce/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "value": "nonce-value",
            "expiry_ns": u64::MAX,
            "ce_nonce": 7,
        })))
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
    client.authenticate(user).await.unwrap();
    client
}

#[tokio::test]
async fn test_add_multisig_signer_signs_max_multisig_permission_level_only_when_given() {
    for (max_multisig_permission_level, level_name) in [
        (None, None),
        (Some(MultisigPermissionLevel::ReadOnly), Some("read_only")),
        (Some(MultisigPermissionLevel::Low), Some("low")),
        (Some(MultisigPermissionLevel::High), Some("high")),
    ] {
        let server = MockServer::start().await;
        let user = User::random();
        let new_signer = SignerKey::Ed25519(User::random().inner.0);
        let client = build_authed_client_with_ce_nonce(&server, &user).await;

        match_bearer_route("POST", "/multisig/add-signer")
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "success": true,
                "result": "succeeded",
            })))
            .expect(1)
            .mount(&server)
            .await;

        let got = client
            .add_multisig_signer(
                new_signer.clone(),
                3,
                10_000_000_000,
                max_multisig_permission_level,
                &user,
            )
            .await
            .unwrap();
        assert_eq!(got["success"], serde_json::json!(true));

        let requests = server.received_requests().await.unwrap();
        let add = requests
            .iter()
            .find(|r| r.url.path() == "/multisig/add-signer")
            .unwrap();
        let body = String::from_utf8(add.body.clone()).unwrap();
        let request: AddSingleSignerRequest = add.body_json().unwrap();

        assert_eq!(request.inner.user, user.inner);
        assert_eq!(request.inner.oms_nonce, "nonce-value");
        assert_eq!(request.inner.ce_nonce, 7);
        assert_eq!(request.inner.signer, new_signer);
        assert_eq!(request.inner.weight, 3);
        assert_eq!(request.inner.session_duration_ns, 10_000_000_000);
        assert_eq!(
            request.inner.max_multisig_permission_level,
            max_multisig_permission_level
        );
        match level_name {
            None => assert!(!body.contains("max_multisig_permission_level"), "{body}"),
            Some(name) => assert!(
                body.contains(&format!(r#""max_multisig_permission_level":"{name}""#)),
                "{body}"
            ),
        }

        // Signed by the master over exactly the payload that was sent.
        assert!(request.additional_signers.is_empty());
        let payload = signing_payload(&request.inner).unwrap();
        assert_eq!(
            String::from_utf8(payload.clone())
                .unwrap()
                .contains("max_multisig_permission_level"),
            max_multisig_permission_level.is_some()
        );
        user.inner.verify(&payload, &request.signature).unwrap();
    }
}

/// One master signature logs in and then registers the signer: the login sends the signed
/// add-signer request without a token, keeps the token it mints, and the same request then
/// goes to `/multisig/add-signer` under that token.
#[tokio::test]
async fn test_authenticate_with_signer_logs_in_with_a_request_it_can_then_register() {
    let server = MockServer::start().await;
    let user = User::random();
    let user_id = hex::encode(user.inner.0);
    let terms = AddSignerTerms {
        signer: SignerKey::Ed25519(User::random().inner.0),
        weight: 2,
        session_duration_ns: 10_000_000_000,
        max_multisig_permission_level: Some(MultisigPermissionLevel::Low),
    };
    Mock::given(method("GET"))
        .and(path(format!("/nonce/{user_id}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "value": "nonce-value",
            "expiry_ns": u64::MAX,
            "ce_nonce": 7,
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/auth/with-signer"))
        .respond_with(ResponseTemplate::new(200).set_body_json(AuthToken {
            token: "signer-tok".into(),
            expiry_ns: u64::MAX,
        }))
        .expect(1)
        .mount(&server)
        .await;
    match_route("POST", "/multisig/add-signer")
        .and(header("Authorization", "Bearer signer-tok"))
        .and(header("User-Id", user_id.as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "success": true,
            "result": "succeeded",
        })))
        .expect(1)
        .mount(&server)
        .await;

    let mut client = build_mock_client(&server);
    let login = client
        .authenticate_with_signer(&user, terms.clone())
        .await
        .unwrap();
    assert_eq!(login.token.token, "signer-tok");
    assert!(client.authenticated());

    let request = &login.request;
    assert_eq!(request.inner.user, user.inner);
    assert_eq!(request.inner.oms_nonce, "nonce-value");
    assert_eq!(request.inner.ce_nonce, 7);
    assert_eq!(request.inner.signer, terms.signer);
    assert_eq!(request.inner.weight, terms.weight);
    assert_eq!(request.inner.session_duration_ns, terms.session_duration_ns);
    assert_eq!(
        request.inner.max_multisig_permission_level,
        terms.max_multisig_permission_level
    );
    assert!(request.additional_signers.is_empty());
    user.inner
        .verify(
            &signing_payload(&request.inner).unwrap(),
            &request.signature,
        )
        .unwrap();

    client
        .add_signed_multisig_signer(request, &user)
        .await
        .unwrap();

    let requests = server.received_requests().await.unwrap();
    assert!(requests.iter().all(|r| r.url.path() != "/auth"));
    let login_request = requests
        .iter()
        .find(|r| r.url.path() == "/auth/with-signer")
        .unwrap();
    assert!(!login_request.headers.contains_key("Authorization"));
    let sent: AddSingleSignerRequest = login_request.body_json().unwrap();
    let registered: AddSingleSignerRequest = requests
        .iter()
        .find(|r| r.url.path() == "/multisig/add-signer")
        .unwrap()
        .body_json()
        .unwrap();
    assert_eq!(sent, *request);
    assert_eq!(registered, *request);
}

#[tokio::test]
async fn test_add_multisig_signer_as_capped_signer_is_cosigned_by_that_signer() {
    let server = MockServer::start().await;
    let account = User::random();
    let capped = User::random();
    let delegated = delegated_user(account.inner, capped.signing_key.clone());
    let client = build_authed_client_with_ce_nonce(&server, &delegated).await;

    match_route("POST", "/multisig/add-signer")
        .and(header("User-Id", hex::encode(account.inner.0).as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "success": true,
            "result": "succeeded",
        })))
        .expect(1)
        .mount(&server)
        .await;

    client
        .add_multisig_signer(
            SignerKey::Ed25519(User::random().inner.0),
            1,
            10_000_000_000,
            Some(MultisigPermissionLevel::Low),
            &delegated,
        )
        .await
        .unwrap();

    let requests = server.received_requests().await.unwrap();
    let request: AddSingleSignerRequest = requests
        .iter()
        .find(|r| r.url.path() == "/multisig/add-signer")
        .unwrap()
        .body_json()
        .unwrap();
    assert_eq!(request.inner.user, account.inner);
    assert_cosigned_by_additional_signer_only(
        &request.signature,
        &request.additional_signers,
        &signing_payload(&request.inner).unwrap(),
        &account,
        &capped,
    );
}

#[tokio::test]
async fn test_get_queued_transfers_preserves_sources_and_progress() {
    let oms = MockOms::start().await;
    let user = oms.user.inner.to_string();
    let token =
        "62622e77d1349face943c6e7d5c01c61465fe1dc000000000000000000000000@000000000000007a69";
    let rows = serde_json::json!([
        {"user": user, "source_index": 1, "token": token, "nonce": 3, "requested_principal": "10", "filled_principal": "4", "status": {"type": "filling", "fillable_since_ns": 1}},
        {"user": user, "source_index": 2, "token": token, "nonce": 3, "requested_principal": "10", "filled_principal": "0", "status": {"type": "delayed", "execution_time_ns": 5}}
    ]);
    let mock = match_bearer_route("GET", format!("/account/transfer/queue/{}", oms.user.inner));
    oms.answer_once(mock, 200, &rows).await;
    let got = oms
        .client
        .get_queued_transfers(&oms.user.inner.to_string(), &oms.user)
        .await
        .unwrap();
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].user, oms.user.inner);
    assert_eq!(got[0].source_index, TradingAccountIndex::new(1).unwrap());
    assert_eq!(got[0].remaining_principal().unwrap().to_string(), "6");
    assert!(matches!(
        got[1].status,
        TransferQueueStatusView::Delayed {
            execution_time_ns: 5
        }
    ));
    assert_eq!(serde_json::to_value(&got).unwrap(), rows);
}

/// `GET /multisig/config/{user_id}` parses into the typed `MultisigConfig`.
#[tokio::test]
async fn test_get_multisig_config_is_typed() {
    let oms = MockOms::start().await;
    let user_id = oms.user_id();
    let signer = User::random();
    let config = MultisigConfig {
        master_weight: 1,
        signers: vec![SignerEntry {
            key: SignerKey::from_master(&signer.inner),
            weight: 2,
            created_at_ns: 5,
            expires_at_ns: None,
            max_signing_window_ns: Some(10),
            max_multisig_permission_level: Some(MultisigPermissionLevel::Low),
        }],
        thresholds: MultisigThresholds {
            low: 1,
            medium: 2,
            high: 3,
        },
    };
    let body = serde_json::to_value(&config).unwrap();
    let mock = match_bearer_route("GET", format!("/multisig/config/{user_id}"));
    oms.answer_once(mock, 200, &body).await;

    let got = oms
        .client
        .get_multisig_config(&user_id, &oms.user)
        .await
        .unwrap();
    assert_eq!(got, config);
}

/// `GET /positions/{user_id}/{asset_id}` parses into typed `PositionResponse` rows, with the
/// nullable price fields left `None`.
#[tokio::test]
async fn test_get_user_position_for_asset_is_typed() {
    let oms = MockOms::start().await;
    let user_id = oms.user_id();
    let rows = serde_json::json!([{
        "asset_id": "200",
        "sub_account_index": 1,
        "name": "Margin",
        "side": "short",
        "kind": "margin",
        "size": "2.0",
        "entry_price": null,
        "mark_price": null,
        "unrealized_pnl": null,
        "margin": null,
        "leverage": null,
        "liquidation_price": null,
        "base_credits": "0.0",
        "base_liabilities": "2.0",
        "quote_credits": "210000.0",
        "quote_liabilities": "0.0"
    }]);
    let mock = match_bearer_route("GET", format!("/positions/{user_id}/200"))
        .and(wiremock::matchers::query_param("sub_account", "1"));
    oms.answer_once(mock, 200, &rows).await;

    let got = oms
        .client
        .get_user_position_for_asset(&user_id, AssetIdentifier::Index(200), Some(1), &oms.user)
        .await
        .unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].asset_id, AssetIdentifier::Index(200));
    assert_eq!(got[0].side, PositionSide::Short);
    assert_eq!(got[0].size, Decimal::from_str("2.0").unwrap());
    assert!(got[0].entry_price.is_none());
    assert_eq!(serde_json::to_value(&got).unwrap(), rows);
}

#[tokio::test]
async fn test_transfer_results_and_refusal_are_preserved() {
    let oms = MockOms::start().await;
    let request = serde_json::json!({"inner": {"transfer_amount": "10"}});
    for result in [
        serde_json::json!({"success": true, "state": "queued", "queued": {"progress": {"filled_principal": "0", "remaining_principal": "10"}}}),
        serde_json::json!({"success": true, "state": "completed", "debited": {"Token": {"amount": "10"}}, "credited": {"Canonical": {"amount": "30"}}}),
    ] {
        let mock = match_route("POST", "/account/transfer/sub-account").and(body_json(&request));
        oms.respond(mock, ResponseTemplate::new(200).set_body_json(&result), ..)
            .await;
        assert_eq!(
            oms.client
                .request_transfer(&request, &oms.user)
                .await
                .unwrap(),
            result
        );
        oms.server.reset().await;
    }
    let body = serde_json::json!({"error": {
        "code": "CE_REJECTED",
        "message": "Transfer rejected by clearing engine",
        "details": {"reason": "insufficient balance"},
        "retryable": false
    }});
    oms.answer("POST", "/account/transfer/sub-account", 400, body)
        .await;
    let error = oms
        .client
        .request_transfer(&request, &oms.user)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("insufficient balance"));
}

/// Both batch routes send one item per order, each replace signed on its own, and read one
/// result per item.
#[tokio::test]
async fn test_batch_replace_and_amend_orders_rest_patch_their_batches() {
    let oms = MockOms::start().await;
    let replaces = vec![sample_replace("replace-1"), sample_replace("replace-2")];
    let rejected = serde_json::json!({
        "order_id": "replace-2", "status": "Rejected", "reason": "OrderNotFound",
        "code": "ORDER_NOT_FOUND", "retryable": false
    });
    oms.answer_once(
        oms.match_user_route("PATCH", "/orders/batch-replace"),
        200,
        serde_json::json!({"results": [
            {"order_id": "replace-1", "status": "Received", "reason": null, "code": null, "retryable": null},
            rejected,
        ]}),
    )
    .await;
    let got = oms
        .client
        .batch_replace_orders_rest(replaces.clone(), &oms.user)
        .await
        .unwrap();
    assert_eq!(got.results.len(), 2);
    assert_eq!(got.results[1].code, Some(ApiErrorCode::OrderNotFound));
    let body = &oms
        .read_request_bodies("PATCH", "/orders/batch-replace")
        .await[0];
    let sent: Vec<ReplaceOrderRequest> = serde_json::from_value(body["replaces"].clone()).unwrap();
    for (request, replace) in sent.iter().zip(&replaces) {
        assert_eq!(&request.request, replace);
        oms.user
            .inner
            .verify(&replace.signable_part().unwrap(), &request.signature)
            .unwrap();
    }

    let target = TradeTarget::margin_account_spot_trade();
    let amend = sample_amend("amend-1");
    let expected = serde_json::json!({"amends": [AmendOrderRequest {
        request: amend.clone(),
        user_id: oms.user.inner,
        target: target.clone(),
        oms_operator_pubkey: String::new(),
        receive_timestamp_ns: None,
    }]});
    oms.answer_once(
        oms.match_user_route("PATCH", "/orders/batch-amend")
            .and(body_json(expected)),
        200,
        serde_json::json!({"results": [
            {"order_id": "amend-1", "status": "Received", "reason": null, "code": null, "retryable": null}
        ]}),
    )
    .await;
    let got = oms
        .client
        .batch_amend_orders_rest(vec![(amend, target)], &oms.user)
        .await
        .unwrap();
    assert_eq!(
        got.results[0].status,
        tplus_client::AmendOrderStatus::Received
    );
}

#[tokio::test]
async fn test_rename_sub_account_patches_the_name() {
    let oms = MockOms::start().await;
    let route = format!("/account/{}/sub-account/2/name", oms.user_id());
    oms.answer_once(
        oms.match_user_route("PATCH", route)
            .and(body_json(serde_json::json!({"name": "hedge"}))),
        200,
        serde_json::json!({"account_index": 2, "old_name": "Margin 2", "new_name": "hedge"}),
    )
    .await;
    let got = oms
        .client
        .rename_sub_account(&oms.user_id(), 2, "hedge", &oms.user)
        .await
        .unwrap();
    assert_eq!(got.new_name, "hedge");
    assert_eq!(got.account_index, 2);
}

/// The update carries the clearing engine's multisig nonce and is signed over its inner.
#[tokio::test]
async fn test_update_multisig_config_signs_the_config_with_the_ce_nonce() {
    let server = MockServer::start().await;
    let user = User::random();
    let client = build_authed_client_with_ce_nonce(&server, &user).await;
    match_bearer_route("POST", "/multisig/config")
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"success": true, "result": "succeeded"})),
        )
        .expect(1)
        .mount(&server)
        .await;
    let config = MultisigConfig::default_for(&user.inner);

    client
        .update_multisig_config(config.clone(), &user)
        .await
        .unwrap();

    let requests = server.received_requests().await.unwrap();
    let update = requests
        .iter()
        .find(|r| r.url.path() == "/multisig/config")
        .unwrap();
    let request: UpdateMultisigConfigRequest = update.body_json().unwrap();
    assert_eq!(request.inner.user, user.inner);
    assert_eq!(request.inner.nonce, 7);
    assert_eq!(request.inner.new_config, config);
    user.inner
        .verify(
            &signing_payload(&request.inner).unwrap(),
            &request.signature,
        )
        .unwrap();
}

#[tokio::test]
async fn test_get_accounts_for_signer_posts_the_signer_key_unauthenticated() {
    let oms = MockOms::start_unauthenticated().await;
    let signer = SignerKey::Ed25519([3; 32]);
    let master = hex::encode([9u8; 32]);
    oms.answer_once(
        match_route("POST", "/multisig/signers").and(body_json(&signer)),
        200,
        vec![master.clone()],
    )
    .await;
    assert_eq!(
        oms.client.get_accounts_for_signer(&signer).await.unwrap(),
        vec![master]
    );
}

#[tokio::test]
async fn test_get_sub_account_inventory_names_the_sub_account() {
    let oms = MockOms::start().await;
    let route = format!("/inventory/user/{}", oms.user_id());
    oms.respond(
        oms.match_user_route("GET", route)
            .and(query_param("sub_account", "3")),
        ResponseTemplate::new(404),
        1,
    )
    .await;
    assert!(
        oms.client
            .get_sub_account_inventory(&oms.user_id(), 3, &oms.user)
            .await
            .unwrap()
            .is_none()
    );
}

/// The public OMS reads hit their routes without credentials and parse the server's shapes.
#[tokio::test]
async fn test_public_oms_reads_parse_their_responses() {
    let oms = MockOms::start_unauthenticated().await;
    oms.answer(
        "GET",
        "/time",
        200,
        serde_json::json!({"server_time_ns": 5_000_000_123u64, "server_time_ms": 5_000}),
    )
    .await;
    oms.answer(
        "GET",
        "/market/7/ready",
        200,
        serde_json::json!({"ready": false, "reason": "no_serving_book"}),
    )
    .await;
    oms.answer(
        "GET",
        "/registry/vaults",
        200,
        serde_json::json!([{"chainId": 42161, "routingId": 0, "address": "0x01"}]),
    )
    .await;
    oms.answer(
        "GET",
        "/registry/netting-parameters",
        200,
        serde_json::json!([]),
    )
    .await;
    oms.answer(
        "GET",
        "/registry/venue-fade-parameters",
        200,
        serde_json::json!([]),
    )
    .await;
    let token = build_usd_token();
    oms.answer_once(
        match_route("POST", "/registry/decimals")
            .and(body_json(serde_json::json!({"assets": [token]}))),
        200,
        serde_json::json!({ token.to_string(): 6 }),
    )
    .await;

    let client = &oms.client;
    assert_eq!(
        client.get_server_time().await.unwrap().server_time_ms,
        5_000
    );
    let readiness = client
        .get_market_readiness(AssetIdentifier::Index(7))
        .await
        .unwrap();
    assert_eq!(
        readiness.reason,
        Some(tplus_client::MarketNotReadyReason::NoServingBook)
    );
    let vaults = client.get_vaults().await.unwrap();
    assert_eq!((vaults[0].chain_id, vaults[0].routing_id), (42161, 0));
    assert!(client.get_netting_parameters().await.unwrap().is_empty());
    assert!(client.get_venue_fade_parameters().await.unwrap().is_empty());
    let decimals = client.get_asset_decimals(vec![token]).await.unwrap();
    assert_eq!(decimals.0.get(&token), Some(&6));
}

/// An authenticated GET's failure keeps the status and OMS error code, as POSTs do.
#[tokio::test]
async fn test_authed_get_failure_is_a_rest_error() {
    let oms = MockOms::start().await;
    oms.answer(
        "GET",
        format!("/withdrawal/status/{}", oms.user_id()),
        401,
        serde_json::json!({"error": {"code": "TOKEN_EXPIRED", "message": "expired"}}),
    )
    .await;
    let error = oms
        .client
        .get_withdrawal_status(&oms.user_id(), &oms.user)
        .await
        .unwrap_err();
    let rest = error.downcast_ref::<RestError>().unwrap();
    assert_eq!(rest.status, 401);
    assert!(matches!(&rest.payload, RestErrorPayload::Api(body) if body.code == "TOKEN_EXPIRED"));
}

#[tokio::test]
async fn test_market_data_reads_send_their_paths_and_queries() {
    let mds = MockOms::start().await;
    let user_id = mds.user_id();
    let book = serde_json::json!({"asks": [["101", "2"]], "bids": [], "sequence_number": 9});
    mds.answer_once(
        match_route("GET", "/marketdepth/7").and(query_param("limit", "5")),
        200,
        book,
    )
    .await;
    let trade = serde_json::json!({
        "asset_id": "7", "trade_id": 1, "price": "1", "quantity": "2",
        "timestamp_ns": 10, "buyer_is_maker": true, "status": "Finalized",
        "is_liquidation": false, "is_auto_deleverage": false
    });
    mds.answer_once(
        match_route("GET", "/trades")
            .and(query_param("page", "1"))
            .and(query_param("limit", "2")),
        200,
        vec![trade.clone()],
    )
    .await;
    mds.answer_once(
        match_route("GET", "/trades/7").and(query_param_is_missing("page")),
        200,
        vec![trade],
    )
    .await;
    mds.answer_once(
        mds.match_user_route("GET", format!("/trades/user/{user_id}/7"))
            .and(query_param("side", "Sell")),
        200,
        serde_json::json!({"trades": [], "has_next_page": false, "next_page": null}),
    )
    .await;
    mds.answer_once(
        mds.match_user_route("GET", format!("/orders/user/{user_id}/7"))
            .and(query_param("page", "0")),
        200,
        serde_json::json!({"orders": [historical_order_value("o-1")], "has_next_page": false, "next_page": null}),
    )
    .await;
    mds.answer_once(
        mds.match_user_route("GET", format!("/positions/user/{user_id}/basis"))
            .and(query_param("sub_account", "1")),
        200,
        serde_json::json!([{"sub_account": 1}]),
    )
    .await;
    mds.answer_once(
        mds.match_user_route("GET", format!("/positions/user/{user_id}/basis/7"))
            .and(query_param_is_missing("sub_account")),
        200,
        serde_json::json!([]),
    )
    .await;

    let client = &mds.client;
    let asset = AssetIdentifier::Index(7);
    let depth = client.get_market_depth(asset, Some(5)).await.unwrap();
    assert_eq!(depth.sequence_number, 9);
    assert_eq!(client.get_trades(Some(1), Some(2)).await.unwrap().len(), 1);
    assert_eq!(
        client
            .get_trades_for_asset(asset, None, None)
            .await
            .unwrap()
            .len(),
        1
    );
    let filters = UserTradesQuery {
        side: Some(OrderSide::Sell),
        ..Default::default()
    };
    assert!(
        client
            .get_user_trades_for_asset(&user_id, asset, None, filters, None, &mds.user)
            .await
            .unwrap()
            .is_empty()
    );
    let orders = client
        .get_user_orders_for_asset(&user_id, asset, &UserOrdersQuery::default(), &mds.user)
        .await
        .unwrap();
    assert_eq!(orders.len(), 1);
    assert_eq!(
        client
            .get_user_position_basis(&user_id, Some(1), &mds.user)
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(
        client
            .get_user_position_basis_for_asset(&user_id, asset, None, &mds.user)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn test_cancel_all_orders_with_sends_max_ts_sub_account_and_market() {
    let oms = MockOms::start().await;
    oms.answer_once(
        match_bearer_route("DELETE", "/orders/cancel-all/7")
            .and(query_param("sub_account", "2"))
            .and(query_param("max_ts", "123")),
        202,
        serde_json::json!({"status": "accepted"}),
    )
    .await;
    oms.answer_once(
        match_bearer_route("DELETE", "/orders/cancel-all")
            .and(query_param("max_ts", "9"))
            .and(query_param_is_missing("sub_account")),
        202,
        serde_json::json!({"status": "accepted"}),
    )
    .await;

    let options = tplus_client::CancelAllOrdersOptions {
        asset_id: Some(AssetIdentifier::Index(7)),
        sub_account: Some(2),
        max_ts: Some(123),
    };
    oms.client
        .cancel_all_orders_with(&options, &oms.user)
        .await
        .unwrap();
    let options = tplus_client::CancelAllOrdersOptions {
        max_ts: Some(9),
        ..Default::default()
    };
    oms.client
        .cancel_all_orders_with(&options, &oms.user)
        .await
        .unwrap();
}

#[tokio::test]
async fn test_order_lookup_and_book_orders_send_market_and_sub_account() {
    let oms = MockOms::start().await;
    oms.answer_once(
        match_bearer_route("GET", "/orders/lookup")
            .and(query_param("order_id", "order-123"))
            .and(query_param("asset_id", "7")),
        200,
        looked_up_order_value(None, "Open"),
    )
    .await;
    oms.client
        .get_order_for_asset("order-123", AssetIdentifier::Index(7), &oms.user)
        .await
        .unwrap();

    // `in_flight` is OMS-only: the OMS's full row is kept, not a history row.
    let mut row = order_value("live");
    row["in_flight"] = true.into();
    oms.answer_once(
        match_bearer_route("GET", format!("/orders/user/{}/7", oms.user_id()))
            .and(query_param("sub_account", "3"))
            .and(query_param("open_only", "true"))
            .and(query_param_is_missing("page")),
        200,
        serde_json::json!([row]),
    )
    .await;
    let query = tplus_client::OrdersQuery {
        sub_account: Some(3),
        open_only: Some(true),
        ..Default::default()
    };
    let orders = oms
        .client
        .get_user_orders_for_book_with(&oms.user_id(), AssetIdentifier::Index(7), &query, &oms.user)
        .await
        .unwrap();
    assert_eq!(orders.len(), 1);
    assert!(orders[0].in_flight);
}

/// The OMS's order read across every market takes the sub-account and open-only filters
/// and keeps the page's metadata, so a caller can read the next page.
#[tokio::test]
async fn test_live_user_orders_send_sub_account_and_open_only() {
    let oms = MockOms::start().await;
    let mut row = order_value("live");
    row["in_flight"] = true.into();
    oms.answer_once(
        match_bearer_route("GET", format!("/orders/user/{}", oms.user_id()))
            .and(query_param("sub_account", "3"))
            .and(query_param("open_only", "true"))
            .and(query_param("page", "1"))
            .and(query_param("limit", "1")),
        200,
        serde_json::json!({
            "orders": [row], "page": 1, "limit": 1, "total_orders": 3, "total_pages": 3,
            "cursor_size": 1, "has_next_page": true, "next_page": 2
        }),
    )
    .await;
    let query = tplus_client::OrdersQuery {
        sub_account: Some(3),
        open_only: Some(true),
        page: Some(1),
        limit: Some(1),
    };
    let page = oms
        .client
        .get_live_user_orders(&oms.user_id(), &query, &oms.user)
        .await
        .unwrap();
    assert_eq!(page.orders.len(), 1);
    assert!(page.orders[0].in_flight);
    assert!(page.has_next_page);
    assert_eq!(page.next_page, Some(2));
}

/// The per-market OMS read reports a `404` (unknown user or market) as an error
/// rather than an empty list.
#[tokio::test]
async fn test_get_user_orders_for_book_reports_not_found() {
    let oms = MockOms::start().await;
    oms.answer_once(
        oms.match_user_route("GET", format!("/orders/user/{}/8", oms.user_id())),
        404,
        serde_json::json!({"error": {"code": "MARKET_NOT_FOUND", "message": "Market not found"}}),
    )
    .await;
    let error = oms
        .client
        .get_user_orders_for_book(
            &oms.user_id(),
            AssetIdentifier::Index(8),
            None,
            None,
            None,
            &oms.user,
        )
        .await
        .unwrap_err();
    let error = error.downcast_ref::<RestError>().expect("a RestError");
    assert_eq!(error.status, 404);
    match &error.payload {
        RestErrorPayload::Api(body) => assert_eq!(body.code, "MARKET_NOT_FOUND"),
        RestErrorPayload::Raw(text) => panic!("expected the error envelope, got {text}"),
    }
}
