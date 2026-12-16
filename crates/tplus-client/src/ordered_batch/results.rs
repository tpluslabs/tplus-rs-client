use super::report::{ActionOutcome, ActionResult};
use crate::BatchCancelResponse;
use crate::decimals::to_book_units;
use crate::rest_error::{RestError, RestErrorPayload};
use crate::signer::SigningFailed;
use alloy_primitives::U256;
use oms_messages::{CancelAllOrdersResponse, JsonBookOrder};
use orderbook_messages::actions::UserOrder;
use orderbook_messages::events::OrderFailureReason;
use orderbook_messages::tplus_order_id::TplusOrderId;
use orderbook_messages::user_order_id::UserOrderId;
use orderbook_messages::{AssetIdentifier, ViewOrderStatus};
use reqwest::StatusCode;
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::Value;
use shared_messages::ApiErrorBody;
use shared_messages::Nonce;
use std::fmt::Display;
use tokio::time::error::Elapsed;

/// The reason of a step without an answer by its deadline.
pub(super) const UNANSWERED_REASON: &str = "no response before the action deadline";
const UNEXPLAINED_REFUSAL_REASON: &str = "refused without a reason";
/// The reason of a step the batch deadline cut.
pub(super) const DEADLINE_REASON: &str = "the batch deadline passed before this step was sent";
/// The reason of a cancel-all whose orders outlived the step deadline.
pub(super) const OPEN_AFTER_CANCEL_REASON: &str =
    "orders the cancel dispatched were still open at the step deadline";
/// 503 codes the OMS answers before acting.
const REFUSAL_503_CODES: [&str; 3] = ["WARMING_UP", "SERVER_BUSY", "RISK_PARAMS_UNAVAILABLE"];

/// What a step's request produced.
pub(super) enum StepAnswer {
    /// The step's result.
    Outcome(ActionResult),
    /// The book accepted a created order, whose fill is still to come.
    OrderOnBook {
        order: UserOrder,
        tplus_order_id: Option<TplusOrderId>,
    },
    /// The OMS dispatched a cancel of the orders open before `created_before_ns`, in `asset_id`'s market or all.
    CancelsDispatched {
        asset_id: Option<AssetIdentifier>,
        created_before_ns: u64,
    },
}

/// What one step is sent with, carried into its result whatever the outcome.
#[derive(Clone, Debug, Default)]
pub(super) struct StepIdentity {
    pub(super) order_id: Option<UserOrderId>,
    pub(super) revision: Option<u64>,
    pub(super) nonce: Option<Nonce>,
    pub(super) amount: Option<U256>,
}

impl StepIdentity {
    pub(super) fn for_order(order_id: &UserOrderId, revision: Option<u64>) -> Self {
        Self {
            order_id: Some(order_id.clone()),
            revision,
            ..Self::default()
        }
    }

    pub(super) fn for_nonce(nonce: Nonce) -> Self {
        Self {
            nonce: Some(nonce),
            ..Self::default()
        }
    }

    pub(super) fn result(&self, outcome: ActionOutcome, reason: Option<String>) -> ActionResult {
        ActionResult {
            order_id: self.order_id.clone(),
            revision: self.revision,
            nonce: self.nonce,
            amount: self.amount,
            ..ActionResult::new(outcome, reason)
        }
    }
}

/// The OMS answer to a sub-account transfer, as far as the batch reads it.
#[derive(Deserialize)]
pub(super) struct TransferSubAccountResponse {
    state: TransferState,
    queued: Option<QueuedTransferAcceptance>,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum TransferState {
    Completed,
    Queued,
}

/// A transfer accepted whose destination is not credited yet.
#[derive(Deserialize)]
struct QueuedTransferAcceptance {
    matures_at_ns: u64,
}

pub(super) fn preparation_failure(reason: impl Display) -> ActionResult {
    ActionResult::new(
        ActionOutcome::Failed,
        Some(format!(
            "could not prepare the step, nothing was sent: {reason}"
        )),
    )
}

/// The step's result from its request's answer, error or timeout.
pub(super) fn read_answer<T>(
    identity: &StepIdentity,
    answer: Result<anyhow::Result<T>, Elapsed>,
) -> Result<T, Box<ActionResult>> {
    let failure = match answer {
        Ok(Ok(answer)) => return Ok(answer),
        // Nothing went out: no nonce or amount was sent.
        Ok(Err(error)) if error.is::<SigningFailed>() => ActionResult {
            nonce: None,
            amount: None,
            ..identity.result(ActionOutcome::Failed, Some(describe_error(&error)))
        },
        Ok(Err(error)) => identity.result(classify_error(&error), Some(describe_error(&error))),
        Err(_) => identity.result(
            ActionOutcome::Uncertain,
            Some(UNANSWERED_REASON.to_string()),
        ),
    };
    Err(Box::new(failure))
}

pub(super) fn fill_result(
    order: &JsonBookOrder,
    identity: &StepIdentity,
    book_quantity_decimals: i8,
) -> ActionResult {
    let filled_quantity = total_filled_quantity(order);
    if order.status == ViewOrderStatus::Completed
        || has_spent_its_quote(order, book_quantity_decimals)
    {
        identity.result(ActionOutcome::Completed, None)
    } else if !filled_quantity.is_zero() {
        ActionResult {
            filled_quantity: Some(filled_quantity),
            ..identity.result(
                ActionOutcome::PartialFill,
                Some(format!(
                    "order {} was canceled after a partial fill",
                    order.order_id
                )),
            )
        }
    } else {
        identity.result(
            ActionOutcome::Failed,
            Some(format!(
                "order {} was canceled before it filled",
                order.order_id
            )),
        )
    }
}

/// Everything the order filled, finalized or not.
fn total_filled_quantity(order: &JsonBookOrder) -> Decimal {
    order.finalized_filled_quantity + order.confirmed_filled_quantity
}

/// Whether a quote-sized order's unfilled quote is short of one quantity step at its fill price.
fn has_spent_its_quote(order: &JsonBookOrder, book_quantity_decimals: i8) -> bool {
    let (None, Some(amount)) = (order.quantity, order.amount) else {
        return false;
    };
    let filled_amount = order.finalized_filled_amount + order.confirmed_filled_amount;
    to_book_units(
        total_filled_quantity(order),
        book_quantity_decimals,
        "filled quantity",
    )
    .is_ok_and(|filled_book_quantity| {
        let unfilled_book_cost = (amount - filled_amount).checked_mul(filled_book_quantity.into());
        filled_book_quantity > 0 && unfilled_book_cost.is_some_and(|cost| cost < filled_amount)
    })
}

pub(super) fn batch_cancel_result(response: &BatchCancelResponse) -> ActionResult {
    if response.dispatched == 0 {
        return ActionResult {
            dispatched: Some(0),
            ..ActionResult::new(
                ActionOutcome::NoEffect,
                Some("none of the orders is open".to_string()),
            )
        };
    }
    ActionResult {
        dispatched: Some(response.dispatched),
        ..ActionResult::new(
            ActionOutcome::Queued,
            describe_undispatched(response.failures.as_deref()),
        )
    }
}

/// A cancel of every open order that some markets did not dispatch.
pub(super) fn partial_cancel_all_result(response: &CancelAllOrdersResponse) -> ActionResult {
    ActionResult::new(
        ActionOutcome::Queued,
        describe_undispatched(response.failures.as_deref()),
    )
}

fn describe_undispatched(failures: Option<&[String]>) -> Option<String> {
    failures
        .filter(|failures| !failures.is_empty())
        .map(|failures| format!("markets not canceled: {}", failures.join(", ")))
}

pub(super) fn transfer_result(
    response: TransferSubAccountResponse,
    identity: &StepIdentity,
) -> ActionResult {
    if response.state == TransferState::Queued {
        return ActionResult {
            matures_at_ns: response.queued.map(|queued| queued.matures_at_ns),
            ..identity.result(
                ActionOutcome::Queued,
                Some("the transfer was accepted and has a queued remainder".to_string()),
            )
        };
    }
    identity.result(ActionOutcome::Completed, None)
}

/// [`Completed`](ActionOutcome::Completed) when the server took the request, else its refusal.
pub(super) fn acceptance_result(
    server_took_request: bool,
    reason: Option<OrderFailureReason>,
    identity: &StepIdentity,
) -> ActionResult {
    if server_took_request {
        identity.result(ActionOutcome::Completed, None)
    } else {
        refusal_result(reason, identity)
    }
}

/// The reason as the OMS writes it on the wire.
fn name_reason(reason: &OrderFailureReason) -> String {
    match serde_json::to_value(reason) {
        Ok(Value::String(name)) => name,
        _ => reason.to_string(),
    }
}

/// A `Rejected` answer as a failed step, with the server's reason.
pub(super) fn refusal_result(
    reason: Option<OrderFailureReason>,
    identity: &StepIdentity,
) -> ActionResult {
    let reason = reason.map_or_else(
        || UNEXPLAINED_REFUSAL_REASON.to_string(),
        |reason| name_reason(&reason),
    );
    identity.result(ActionOutcome::Failed, Some(reason))
}

/// `Failed` for a request never signed or an answer the server sends before acting, else
/// `Uncertain`.
pub(super) fn classify_error(error: &anyhow::Error) -> ActionOutcome {
    if error.is::<SigningFailed>() || error.downcast_ref::<RestError>().is_some_and(is_refusal) {
        ActionOutcome::Failed
    } else {
        ActionOutcome::Uncertain
    }
}

/// `[code] message: reason` for an OMS error answer, else the error chain.
pub(super) fn describe_error(error: &anyhow::Error) -> String {
    if error.is::<SigningFailed>() {
        return format!("{error:#}");
    }
    match error.downcast_ref::<RestError>() {
        Some(RestError {
            payload: RestErrorPayload::Api(body),
            ..
        }) => describe_api_error(body),
        Some(rest) => rest.status.to_string(),
        None => format!("{error:#}"),
    }
}

/// An answer the server sends before acting: any 4xx, or a 503 that turns away new work.
fn is_refusal(rest: &RestError) -> bool {
    let turns_away_work = matches!(
        &rest.payload,
        RestErrorPayload::Api(body) if REFUSAL_503_CODES.contains(&body.code.as_str())
    );
    rest.status.is_client_error()
        || (rest.status == StatusCode::SERVICE_UNAVAILABLE && turns_away_work)
}

fn describe_api_error(body: &ApiErrorBody) -> String {
    let summary = format!("[{}] {}", body.code, body.message);
    match body
        .details
        .as_ref()
        .and_then(|details| details.get("reason"))
    {
        Some(Value::String(reason)) => format!("{summary}: {reason}"),
        _ => summary,
    }
}
