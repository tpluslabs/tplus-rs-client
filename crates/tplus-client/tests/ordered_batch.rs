mod support;

use alloy_primitives::U256;
use oms_messages::JsonBookOrder;
use orderbook_messages::account_index::{AccountIndex, TradingAccountIndex};
use orderbook_messages::actions::{AmendOrder, AmendSource, ReplaceOrder, UserOrder};
use orderbook_messages::order_side::OrderSide;
use orderbook_messages::order_trigger::{OrderTrigger, PriceTrigger};
use orderbook_messages::order_type::OrderType;
use orderbook_messages::user::User;
use orderbook_messages::user_order_id::UserOrderId;
use orderbook_messages::{AssetIdentifier, ViewOrderStatus};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use shared_messages::PROTOCOL_VERSION;
use std::str::FromStr;
use std::time::Duration;
use support::{MockOms, RefusingSigner, build_usd_token, sample_order};
use tplus_client::{
    ActionOutcome, OrderedBatchLimits, OrderedBatchReport, OrderedBatchStep, TradingAction,
    TransferAmount, UserOrderBuilder, validate_ordered_batch,
};
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

const ORDER_ID: &str = "order-1";
const RESTING_ORDER_ID: &str = "order-9";
const TRANSFER_NONCE: u64 = 21;
const MATURES_AT_NS: u64 = 1_700_000_000_500_000_000;
const BOOK_PRICE_DECIMALS: i8 = 2;
const BOOK_QUANTITY_DECIMALS: i8 = 4;
const TRIGGER_PRICE: u64 = 105;
const BUY_QUOTE_QUANTITY: &str = "250.5";
const BUY_FILL_PRICE: &str = "25.07";
const NONCE_AHEAD_OF_CLOCK: u64 = 1_000_000_000_000_000;
const ADMITTED_TPLUS_ORDER_ID: &str = "0x00000003000000020000011f71fb04cb";
const REUSING_TPLUS_ORDER_ID: &str = "0x00000003000000020000011f71fb04cc";

async fn run_batch(oms: &MockOms, steps: &[OrderedBatchStep]) -> OrderedBatchReport {
    oms.client
        .execute_ordered_batch(steps, &oms.user, build_test_limits())
        .await
        .expect("a valid batch")
}

fn build_test_limits() -> OrderedBatchLimits {
    OrderedBatchLimits {
        action_timeout: Duration::from_millis(300),
        poll_interval: Duration::from_millis(10),
        ..OrderedBatchLimits::default()
    }
}

fn build_received(order_id: &str) -> Value {
    json!({"order_id": order_id, "status": "Received", "reason": null, "processed_at_ns": 0})
}

fn build_book_order(status: ViewOrderStatus, finalized_filled_quantity: Decimal) -> Value {
    json!([JsonBookOrder {
        order_id: parse_order_id(ORDER_ID),
        base_asset: AssetIdentifier::USD,
        account_index: TradingAccountIndex::DEFAULT,
        is_spot: false,
        side: OrderSide::Sell,
        limit_price: Some(Decimal::ONE_HUNDRED),
        quantity: Some(Decimal::from(5)),
        amount: None,
        max_sellable_amount: None,
        max_sellable_quantity: None,
        finalized_filled_quantity,
        confirmed_filled_quantity: Decimal::ZERO,
        finalized_filled_amount: Decimal::ZERO,
        confirmed_filled_amount: Decimal::ZERO,
        finalized_trading_fees_amount: Decimal::ZERO,
        confirmed_trading_fees_amount: Decimal::ZERO,
        good_until_timestamp_ns: None,
        timestamp_ns: 10,
        in_flight: false,
        canceled: status == ViewOrderStatus::Closed,
        status,
        trigger_above_price: None,
        trigger_below_price: None,
        trigger_touched: None,
        trigger_enabled_quantity: None,
        parent_id: None,
        last_update_timestamp_ns: 10,
        is_immediate_or_cancel: false,
        is_fill_or_kill: false,
        is_liquidation: false,
        is_auto_deleverage: false,
        is_reduce_only: false,
        is_post_only: false,
        is_sync_order: false,
        max_trading_fees_rate: 50_000,
        authorization_revision: None,
        tplus_order_id: None,
        removal_reason: None,
        parent_tplus_order_id: None,
        finalized_avg_fill_price: None,
    }])
}

fn build_inventory(canonical_balance: &str) -> Value {
    json!({
        "accounts": {"1": {
            "name": "1",
            "kind": "cross_margin",
            "spot_token_balances": {},
            "spot_canonical_balances": {"0": canonical_balance},
            "margin_positions": {}
        }},
        "is_mm": false
    })
}

fn build_registry() -> Value {
    let token = build_usd_token();
    let address = hex::encode(token.address);
    json!({"0": {token.to_string(): {"address": address, "admission_cap": "0", "admission_cap_1hr": "0"}}})
}

fn parse_order_id(order_id: &str) -> UserOrderId {
    UserOrderId::from_str(order_id).expect("an order ID")
}

fn build_clear_position() -> TradingAction {
    TradingAction::ClearPosition {
        account: TradingAccountIndex::DEFAULT,
        asset_index: 0,
        nonce: Some(1),
    }
}

fn build_transfer(
    target_index: u64,
    asset: AssetIdentifier,
    amount: TransferAmount,
) -> TradingAction {
    TradingAction::Transfer {
        source_index: AccountIndex::MARGIN,
        target_index: AccountIndex::new(target_index),
        asset,
        amount,
        nonce: Some(TRANSFER_NONCE),
    }
}

fn build_price_trigger() -> PriceTrigger {
    PriceTrigger::PriceAbove {
        price: TRIGGER_PRICE,
    }
}

fn build_trigger_order(user: &User) -> UserOrder {
    UserOrder {
        trigger: Some(OrderTrigger {
            parent_order_id: None,
            condition: build_price_trigger(),
        }),
        ..sample_order(user, ORDER_ID, AssetIdentifier::USD)
    }
}

fn build_usd_token_asset() -> AssetIdentifier {
    AssetIdentifier::Address(build_usd_token())
}

#[tokio::test]
async fn test_execute_ordered_batch_amend_after_replace_expects_its_revision() {
    let oms = MockOms::start().await;
    oms.answer(
        "PATCH",
        "/orders/replace",
        200,
        build_received(RESTING_ORDER_ID),
    )
    .await;
    oms.answer(
        "PATCH",
        "/orders/amend",
        200,
        build_received(RESTING_ORDER_ID),
    )
    .await;
    let trigger = build_price_trigger();
    let replace = TradingAction::ReplaceOrder(ReplaceOrder {
        order_id: parse_order_id(RESTING_ORDER_ID),
        base_asset: AssetIdentifier::USD,
        timestamp_ns: 1,
        new_price_limit: 101,
        new_quantity: 4,
        new_trigger: Some(trigger),
        book_quantity_decimals: BOOK_QUANTITY_DECIMALS,
        book_price_decimals: BOOK_PRICE_DECIMALS,
        protocol_version: PROTOCOL_VERSION,
    });
    let amend = TradingAction::AmendOrder(AmendOrder {
        order_id: parse_order_id(RESTING_ORDER_ID),
        base_asset: AssetIdentifier::USD,
        new_quantity: 3,
        book_quantity_decimals: BOOK_QUANTITY_DECIMALS,
        expected_authorization_revision: None,
        timestamp_ns: 2,
        source: AmendSource::User,
    });
    let other_market_amend = TradingAction::AmendOrder(AmendOrder {
        order_id: parse_order_id(RESTING_ORDER_ID),
        base_asset: build_usd_token_asset(),
        new_quantity: 3,
        book_quantity_decimals: BOOK_QUANTITY_DECIMALS,
        expected_authorization_revision: None,
        timestamp_ns: 3,
        source: AmendSource::User,
    });

    let report = run_batch(
        &oms,
        &[replace.into(), amend.into(), other_market_amend.into()],
    )
    .await;

    let replace_bodies = oms.read_request_bodies("PATCH", "/orders/replace").await;
    let amend_bodies = oms.read_request_bodies("PATCH", "/orders/amend").await;
    assert_eq!(report.results[1].outcome, ActionOutcome::Completed);
    assert_eq!(report.results[0].revision, Some(1));
    assert_eq!(
        replace_bodies[0].pointer("/request/new_trigger"),
        Some(&json!({"PriceAbove": {"price": TRIGGER_PRICE}}))
    );
    assert_eq!(
        amend_bodies[0].pointer("/request/expected_authorization_revision"),
        Some(&json!(1))
    );
    assert_eq!(
        amend_bodies[1].pointer("/request/expected_authorization_revision"),
        Some(&Value::Null)
    );
}

#[tokio::test]
async fn test_execute_ordered_batch_server_error_without_envelope_is_uncertain() {
    let oms = MockOms::start().await;
    Mock::given(method("POST"))
        .and(path("/orders/create"))
        .respond_with(
            ResponseTemplate::new(502).set_body_string("<html><body>502 Bad Gateway</body></html>"),
        )
        .mount(&oms.server)
        .await;
    let steps = OrderedBatchStep::allow_all_failures([
        TradingAction::create_order(sample_order(&oms.user, ORDER_ID, AssetIdentifier::USD)),
        build_clear_position(),
    ]);

    let report = run_batch(&oms, &steps).await;

    let outcomes: Vec<ActionOutcome> = report.results.iter().map(|result| result.outcome).collect();
    assert_eq!(
        outcomes,
        [ActionOutcome::Uncertain, ActionOutcome::Unexecuted]
    );
    assert_eq!(report.results[0].order_id, Some(parse_order_id(ORDER_ID)));
    assert!(
        oms.read_request_bodies("POST", "/account/transfer/clear-position")
            .await
            .is_empty()
    );
}

#[test]
fn test_validate_ordered_batch_refuses_an_index_asset_into_funding() {
    let transfer = build_transfer(0, AssetIdentifier::USD, TransferAmount::FullBalance);

    let error = validate_ordered_batch(&[transfer.into()]).expect_err("funding takes a token");

    assert!(error.to_string().contains("token"), "{error}");
}

#[test]
fn test_validate_ordered_batch_refuses_a_sync_order() {
    let order = UserOrder {
        details: OrderType::SyncTaker {
            limit_price: 10_050,
            quantity: 1,
        },
        ..sample_order(&User::random(), ORDER_ID, build_usd_token_asset())
    };
    let create = TradingAction::create_order(order);

    let error = validate_ordered_batch(&[create.into()]).expect_err("sync orders settle later");

    assert!(error.to_string().contains("sync order"), "{error}");
}

#[tokio::test]
async fn test_execute_ordered_batch_queued_transfer_is_queued() {
    let oms = MockOms::start().await;
    let queued = json!({
        "success": true,
        "state": "queued",
        "queued": {"progress": {"filled_principal": "0", "remaining_principal": "10"}, "matures_at_ns": MATURES_AT_NS}
    });
    oms.answer("POST", "/account/transfer/sub-account", 200, queued)
        .await;
    let amount = U256::from(5_000_000_000_000_000_000_u128);
    let transfer = build_transfer(2, AssetIdentifier::USD, TransferAmount::Exact(amount));

    let report = run_batch(&oms, &[transfer.into()]).await;

    let result = &report.results[0];
    assert_eq!(result.outcome, ActionOutcome::Queued);
    assert_eq!(result.matures_at_ns, Some(MATURES_AT_NS));
    assert_eq!(result.nonce, Some(TRANSFER_NONCE));
    assert_eq!(result.amount, Some(amount));
}

#[tokio::test]
async fn test_execute_ordered_batch_full_balance_of_an_empty_balance_has_no_effect() {
    let oms = MockOms::start().await;
    let inventory_route = format!("/inventory/user/{}", oms.user_id());
    oms.answer("GET", &inventory_route, 200, build_inventory("0"))
        .await;
    let transfer = build_transfer(2, AssetIdentifier::USD, TransferAmount::FullBalance);

    let report = run_batch(&oms, &[transfer.into()]).await;

    assert_eq!(report.results[0].outcome, ActionOutcome::NoEffect);
    assert!(
        oms.read_request_bodies("POST", "/account/transfer/sub-account")
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn test_execute_ordered_batch_cancel_orders_none_open_has_no_effect() {
    let oms = MockOms::start().await;
    oms.answer(
        "DELETE",
        "/orders/cancel-batch",
        202,
        json!({"status": "accepted", "dispatched": 0}),
    )
    .await;
    let cancel = TradingAction::CancelOrders {
        order_ids: vec![parse_order_id(RESTING_ORDER_ID)],
    };

    let report = run_batch(&oms, &[cancel.into()]).await;

    assert_eq!(report.results[0].outcome, ActionOutcome::NoEffect);
    assert_eq!(report.results[0].dispatched, Some(0));
}

#[tokio::test]
async fn test_execute_ordered_batch_closed_order_is_a_partial_fill() {
    let oms = MockOms::start().await;
    oms.answer("POST", "/orders/create", 200, build_received(ORDER_ID))
        .await;
    oms.answer(
        "GET",
        "/orders/lookup/all",
        200,
        build_book_order(ViewOrderStatus::Closed, Decimal::TWO),
    )
    .await;
    let create =
        TradingAction::create_order(sample_order(&oms.user, ORDER_ID, AssetIdentifier::USD));

    let report = run_batch(&oms, &[create.into()]).await;

    let result = &report.results[0];
    assert_eq!(result.outcome, ActionOutcome::PartialFill);
    assert_eq!(result.filled_quantity, Some(Decimal::TWO));
    assert_eq!(result.order_id, Some(parse_order_id(ORDER_ID)));
}

#[tokio::test]
async fn test_execute_ordered_batch_trigger_order_completes_on_acceptance() {
    let oms = MockOms::start().await;
    oms.answer("POST", "/orders/create", 200, build_received(ORDER_ID))
        .await;
    let create = TradingAction::create_order(build_trigger_order(&oms.user));

    let report = run_batch(&oms, &[create.into()]).await;

    assert_eq!(report.results[0].outcome, ActionOutcome::Completed);
    assert_eq!(
        report.results[0].reason,
        Some(format!(
            "order {ORDER_ID} was accepted; the step did not wait for its fill"
        ))
    );
    assert!(
        oms.read_request_bodies("GET", "/orders/lookup/all")
            .await
            .is_empty()
    );
    assert!(
        oms.read_request_bodies("DELETE", "/orders/cancel")
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn test_execute_ordered_batch_wait_for_fill_false_advances() {
    let oms = MockOms::start().await;
    oms.answer("POST", "/orders/create", 200, build_received(ORDER_ID))
        .await;
    oms.answer(
        "POST",
        "/account/transfer/clear-position",
        200,
        json!({"success": true}),
    )
    .await;
    let create = TradingAction::CreateOrder {
        order: sample_order(&oms.user, ORDER_ID, AssetIdentifier::USD),
        wait_for_fill: Some(false),
    };

    let report = run_batch(&oms, &[create.into(), build_clear_position().into()]).await;

    let outcomes: Vec<ActionOutcome> = report.results.iter().map(|result| result.outcome).collect();
    assert_eq!(
        outcomes,
        [ActionOutcome::Completed, ActionOutcome::Completed]
    );
}

#[tokio::test]
async fn test_execute_ordered_batch_trigger_order_with_wait_for_fill_waits() {
    let oms = MockOms::start().await;
    oms.answer("POST", "/orders/create", 200, build_received(ORDER_ID))
        .await;
    oms.answer(
        "GET",
        "/orders/lookup/all",
        200,
        build_book_order(ViewOrderStatus::Completed, Decimal::from(5)),
    )
    .await;
    let create = TradingAction::CreateOrder {
        order: build_trigger_order(&oms.user),
        wait_for_fill: Some(true),
    };

    let report = run_batch(&oms, &[create.into()]).await;

    assert_eq!(report.results[0].outcome, ActionOutcome::Completed);
    assert_eq!(report.results[0].reason, None);
}

#[tokio::test]
async fn test_execute_ordered_batch_cancel_all_ignores_a_later_order() {
    let oms = MockOms::start().await;
    oms.answer(
        "DELETE",
        "/orders/cancel-all",
        202,
        json!({"status": "accepted"}),
    )
    .await;
    let mut open_orders = build_book_order(ViewOrderStatus::Open, Decimal::ZERO);
    open_orders[0]["timestamp_ns"] = json!(u64::MAX);
    let orders_route = format!("/orders/user/{}", oms.user_id());
    oms.answer("GET", &orders_route, 200, open_orders).await;
    oms.answer(
        "POST",
        "/account/transfer/clear-position",
        200,
        json!({"success": true}),
    )
    .await;

    let report = run_batch(
        &oms,
        &[
            TradingAction::CancelAllOrders.into(),
            build_clear_position().into(),
        ],
    )
    .await;

    let outcomes: Vec<ActionOutcome> = report.results.iter().map(|result| result.outcome).collect();
    assert_eq!(
        outcomes,
        [ActionOutcome::Completed, ActionOutcome::Completed]
    );
}

#[tokio::test]
async fn test_execute_ordered_batch_cancel_all_for_asset_earlier_order_open() {
    let oms = MockOms::start().await;
    let cancel_route = format!("/orders/cancel-all/{}", AssetIdentifier::USD);
    oms.answer("DELETE", &cancel_route, 202, json!({"status": "accepted"}))
        .await;
    let orders_route = format!("/orders/user/{}", oms.user_id());
    let open_orders = build_book_order(ViewOrderStatus::Open, Decimal::ZERO);
    oms.answer("GET", &orders_route, 200, open_orders).await;
    let cancel_all = TradingAction::CancelAllOrdersForAsset {
        asset_id: AssetIdentifier::USD,
    };

    let report = run_batch(&oms, &[cancel_all.into(), build_clear_position().into()]).await;

    let outcomes: Vec<ActionOutcome> = report.results.iter().map(|result| result.outcome).collect();
    assert_eq!(
        outcomes,
        [ActionOutcome::Incomplete, ActionOutcome::Unexecuted]
    );
}

/// The outcome of a quote-sized buy the book closed after filling `filled_quantity`.
async fn run_closed_quote_sized_order(filled_quantity: &str) -> ActionOutcome {
    let oms = MockOms::start().await;
    oms.answer("POST", "/orders/create", 200, build_received(ORDER_ID))
        .await;
    let quote_quantity = Decimal::from_str(BUY_QUOTE_QUANTITY).expect("a decimal");
    let filled_quantity = Decimal::from_str(filled_quantity).expect("a decimal");
    let fill_price = Decimal::from_str(BUY_FILL_PRICE).expect("a decimal");
    let mut closed_orders = build_book_order(ViewOrderStatus::Closed, filled_quantity);
    closed_orders[0]["quantity"] = Value::Null;
    closed_orders[0]["amount"] = json!(quote_quantity);
    closed_orders[0]["finalized_filled_amount"] = json!(filled_quantity * fill_price);
    oms.answer("GET", "/orders/lookup/all", 200, closed_orders)
        .await;
    let order = UserOrderBuilder::new(
        oms.user.inner,
        AssetIdentifier::USD,
        OrderSide::Buy,
        BOOK_PRICE_DECIMALS,
        BOOK_QUANTITY_DECIMALS,
    )
    .order_id(parse_order_id(ORDER_ID))
    .market_quote_decimal(quote_quantity, None, false)
    .expect("a quote amount")
    .build()
    .expect("a valid order");

    let report = run_batch(&oms, &[TradingAction::create_order(order).into()]).await;
    report.results[0].outcome
}

#[tokio::test]
async fn test_execute_ordered_batch_quote_sized_order_one_step_boundary() {
    let cases = [
        ("9.9920", ActionOutcome::Completed),
        ("9.9910", ActionOutcome::PartialFill),
    ];
    for (filled_quantity, outcome) in cases {
        assert_eq!(
            run_closed_quote_sized_order(filled_quantity).await,
            outcome,
            "{filled_quantity}"
        );
    }
}

#[test]
fn test_validate_ordered_batch_refuses_canceling_an_order_created_later() {
    let create = TradingAction::create_order(sample_order(
        &User::random(),
        ORDER_ID,
        AssetIdentifier::USD,
    ));
    let cancel = TradingAction::CancelOrder {
        order_id: parse_order_id(ORDER_ID),
        asset_id: AssetIdentifier::USD,
    };

    let error = validate_ordered_batch(&[cancel.into(), create.into()])
        .expect_err("the order does not exist before the batch");

    assert!(
        error.to_string().contains("exist before the batch starts"),
        "{error}"
    );
}

#[test]
fn test_validate_ordered_batch_accepts_the_same_order_id_in_another_market() {
    let create = TradingAction::create_order(sample_order(
        &User::random(),
        ORDER_ID,
        AssetIdentifier::USD,
    ));
    let cancel = TradingAction::CancelOrder {
        order_id: parse_order_id(ORDER_ID),
        asset_id: build_usd_token_asset(),
    };

    validate_ordered_batch(&[create.into(), cancel.into()]).expect("an order of another market");
}

#[tokio::test]
async fn test_execute_ordered_batch_incomplete_order_stops_an_allow_failure_batch() {
    let oms = MockOms::start().await;
    oms.answer("POST", "/orders/create", 200, build_received(ORDER_ID))
        .await;
    oms.answer(
        "GET",
        "/orders/lookup/all",
        200,
        build_book_order(ViewOrderStatus::Open, Decimal::ZERO),
    )
    .await;
    oms.answer(
        "DELETE",
        "/orders/cancel",
        200,
        json!({"order_id": ORDER_ID, "status": "Received", "reason": null}),
    )
    .await;
    let steps = OrderedBatchStep::allow_all_failures([
        TradingAction::create_order(sample_order(&oms.user, ORDER_ID, AssetIdentifier::USD)),
        build_clear_position(),
    ]);

    let report = run_batch(&oms, &steps).await;

    let outcomes: Vec<ActionOutcome> = report.results.iter().map(|result| result.outcome).collect();
    assert_eq!(
        outcomes,
        [ActionOutcome::Incomplete, ActionOutcome::Unexecuted]
    );
    assert!(
        oms.read_request_bodies("POST", "/account/transfer/clear-position")
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn test_execute_ordered_batch_reused_order_id() {
    let oms = MockOms::start().await;
    let mut received = build_received(ORDER_ID);
    received["tplus_order_id"] = json!(ADMITTED_TPLUS_ORDER_ID);
    oms.answer("POST", "/orders/create", 200, received).await;
    let mut admitted = build_book_order(ViewOrderStatus::Closed, Decimal::TWO);
    admitted[0]["tplus_order_id"] = json!(ADMITTED_TPLUS_ORDER_ID);
    let mut reusing = build_book_order(ViewOrderStatus::Completed, Decimal::from(5));
    reusing[0]["tplus_order_id"] = json!(REUSING_TPLUS_ORDER_ID);
    let orders = json!([admitted[0], reusing[0]]);
    oms.answer("GET", "/orders/lookup/all", 200, orders).await;
    let create =
        TradingAction::create_order(sample_order(&oms.user, ORDER_ID, AssetIdentifier::USD));

    let report = run_batch(&oms, &[create.into()]).await;

    assert_eq!(report.results[0].outcome, ActionOutcome::PartialFill);
}

#[tokio::test]
async fn test_execute_ordered_batch_generates_a_nonce_above_an_explicit_one() {
    let oms = MockOms::start().await;
    oms.answer(
        "POST",
        "/account/transfer/sub-account",
        200,
        json!({"success": true, "state": "completed"}),
    )
    .await;
    oms.answer(
        "POST",
        "/account/transfer/clear-position",
        200,
        json!({"success": true}),
    )
    .await;
    let transfer = TradingAction::Transfer {
        source_index: AccountIndex::MARGIN,
        target_index: AccountIndex::new(2),
        asset: AssetIdentifier::USD,
        amount: TransferAmount::Exact(U256::from(1_u8)),
        nonce: Some(NONCE_AHEAD_OF_CLOCK),
    };
    let clear = TradingAction::ClearPosition {
        account: TradingAccountIndex::DEFAULT,
        asset_index: 0,
        nonce: None,
    };

    let report = run_batch(&oms, &[transfer.into(), clear.into()]).await;

    assert!(report.results[1].nonce > Some(NONCE_AHEAD_OF_CLOCK));
}

#[tokio::test]
async fn test_execute_ordered_batch_full_balance_between_trading_accounts_skips_canonical() {
    let oms = MockOms::start().await;
    let inventory_route = format!("/inventory/user/{}", oms.user_id());
    oms.answer("GET", &inventory_route, 200, build_inventory("7.5"))
        .await;
    oms.answer("GET", "/registry/assets", 200, build_registry())
        .await;
    let transfer = build_transfer(2, build_usd_token_asset(), TransferAmount::FullBalance);

    let report = run_batch(&oms, &[transfer.into()]).await;

    assert_eq!(report.results[0].outcome, ActionOutcome::NoEffect);
    assert!(
        oms.read_request_bodies("POST", "/account/transfer/sub-account")
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn test_execute_ordered_batch_full_balance_redeem_index() {
    let oms = MockOms::start().await;
    let mut inventory = build_inventory("7.5");
    // The OMS shows all 18 decimals; the transfer moves every one of them.
    inventory["accounts"]["1"]["spot_canonical_balances"] =
        json!({"10": "1", "2": "1.123456789012345678", "3": "1"});
    let inventory_route = format!("/inventory/user/{}", oms.user_id());
    oms.answer("GET", &inventory_route, 200, inventory).await;
    let token = build_usd_token();
    let address = hex::encode(token.address);
    let listing = |admission_cap: &str| json!({token.to_string(): {"address": address, "admission_cap": admission_cap, "admission_cap_1hr": "0"}});
    let registry = json!({"10": listing("1"), "2": listing("9"), "3": listing("9")});
    oms.answer("GET", "/registry/assets", 200, registry).await;
    oms.answer(
        "POST",
        "/account/transfer/sub-account",
        200,
        json!({"success": true, "state": "completed"}),
    )
    .await;
    let transfer = build_transfer(0, build_usd_token_asset(), TransferAmount::FullBalance);

    let report = run_batch(&oms, &[transfer.into()]).await;

    let expected_amount = U256::from(1_123_456_789_012_345_678_u128);
    assert_eq!(report.results[0].outcome, ActionOutcome::Completed);
    assert_eq!(report.results[0].amount, Some(expected_amount));
    assert_eq!(report.results[0].nonce, Some(TRANSFER_NONCE));
}

#[tokio::test]
async fn test_execute_ordered_batch_refused_signature_fails_the_step_and_advances() {
    let oms = MockOms::start().await;
    let exact = TransferAmount::Exact(U256::from(1_u8));
    let step = OrderedBatchStep {
        allow_failure: true,
        ..build_transfer(2, AssetIdentifier::USD, exact).into()
    };
    let signer = RefusingSigner(oms.user.inner);

    let report = oms
        .client
        .execute_ordered_batch(
            &[step, build_clear_position().into()],
            &signer,
            build_test_limits(),
        )
        .await
        .unwrap();

    assert_eq!(report.results[0].outcome, ActionOutcome::Failed);
    assert_eq!(report.results[1].outcome, ActionOutcome::Failed);
    let reason = report.results[0].reason.as_deref().unwrap();
    assert!(reason.starts_with("signing failed"), "{reason}");
    for result in &report.results {
        assert_eq!(
            (result.nonce, result.amount),
            (None, None),
            "nothing was sent"
        );
    }
}
