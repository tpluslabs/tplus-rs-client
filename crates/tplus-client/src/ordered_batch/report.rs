use alloy_primitives::U256;
use orderbook_messages::user_facing_u256;
use orderbook_messages::user_order_id::UserOrderId;
use rust_decimal::Decimal;
use serde::Serialize;
use shared_messages::Nonce;

/// What happened to one step of an ordered batch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionOutcome {
    /// The server confirmed the step's effect.
    Completed,
    /// The server accepted the step, and its effect lands later.
    Queued,
    /// A created order ended with only part of it filled.
    PartialFill,
    /// A created order, or the orders a cancel-all dispatched, had not ended by the step deadline.
    Incomplete,
    /// There was nothing to act on.
    NoEffect,
    /// The step took no effect.
    Failed,
    /// No clear answer arrived. The step may have taken effect.
    Uncertain,
    /// Not sent: an earlier step stopped the batch, or the batch deadline passed.
    Unexecuted,
}

/// The outcome of one step, with what is needed to reconcile it by hand.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ActionResult {
    pub outcome: ActionOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The order a create, amend, replace or cancel acted on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order_id: Option<UserOrderId>,
    /// The authorization revision an amend or replace moves the order to when it applies.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    /// Everything a partly filled order filled, in the book's quantity units.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filled_quantity: Option<Decimal>,
    /// The signed nonce a transfer or position clear was sent with.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nonce: Option<Nonce>,
    /// The amount a transfer was sent with, in inventory units (1e18).
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "user_facing_u256::option::serialize"
    )]
    pub amount: Option<U256>,
    /// For a [`Queued`](ActionOutcome::Queued) transfer, the earliest time its remainder can fill.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matures_at_ns: Option<u64>,
    /// For a cancel of several orders, how many the OMS dispatched to the book.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dispatched: Option<usize>,
    /// The outcome of canceling the remainder of an order unfilled at the step deadline.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remainder_cancel: Option<ActionOutcome>,
}

impl ActionResult {
    pub(crate) fn new(outcome: ActionOutcome, reason: Option<String>) -> Self {
        Self {
            outcome,
            reason,
            order_id: None,
            revision: None,
            filled_quantity: None,
            nonce: None,
            amount: None,
            matures_at_ns: None,
            dispatched: None,
            remainder_cancel: None,
        }
    }

    /// Whether the step did not fully take effect and left nothing to reconcile.
    pub fn leaves_nothing_uncertain(&self) -> bool {
        match self.outcome {
            ActionOutcome::Failed
            | ActionOutcome::NoEffect
            | ActionOutcome::Queued
            | ActionOutcome::PartialFill => true,
            ActionOutcome::Completed
            | ActionOutcome::Incomplete
            | ActionOutcome::Uncertain
            | ActionOutcome::Unexecuted => false,
        }
    }
}

/// One [`ActionResult`] per action of the batch, in the order given.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct OrderedBatchReport {
    pub results: Vec<ActionResult>,
}
