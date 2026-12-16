use super::actions::{OrderedBatchStep, TradingAction, TransferAmount};
use super::balance::FullBalanceReader;
use super::limits::{ORDERED_BATCH_MIN_POLL_INTERVAL, OrderedBatchLimits};
use super::report::{ActionOutcome, ActionResult, OrderedBatchReport};
use super::results::{
    DEADLINE_REASON, StepAnswer, StepIdentity, UNANSWERED_REASON, acceptance_result,
    batch_cancel_result, describe_error, preparation_failure, read_answer, transfer_result,
};
use super::validate::validate_ordered_batch;
use crate::requests::{
    resolve_user_action_nonce, sign_clear_position_request, sign_transfer_request,
};
use crate::signer::AccountSigner;
use crate::{AmendOrderStatus, CancelOrderStatus, ReplaceOrderStatus, TplusWsClient};
use orderbook_messages::AssetIdentifier;
use orderbook_messages::account_index::AccountIndex;
use orderbook_messages::account_index::TradingAccountIndex;
use orderbook_messages::actions::{AmendOrder, ReplaceOrder, TradeTarget};
use orderbook_messages::events::OrderFailureReason;
use orderbook_messages::user_order_id::UserOrderId;
use orderbook_messages::user_requests::{ClearPositionRequestInner, InnerTransferRequest};
use shared_messages::Nonce;
use std::collections::HashMap;
use std::time::Duration;
use tokio::time::{Instant, sleep, timeout_at};

impl TplusWsClient {
    /// Run `steps` one at a time, each only after the previous one completed.
    ///
    /// # Errors
    ///
    /// The batch or `limits` is invalid, and nothing was sent.
    pub async fn execute_ordered_batch(
        &self,
        steps: &[OrderedBatchStep],
        user: &dyn AccountSigner,
        limits: OrderedBatchLimits,
    ) -> anyhow::Result<OrderedBatchReport> {
        validate_ordered_batch(steps)?;
        validate_limits(&limits)?;
        let mut batch_run = OrderedBatchRun::new(self, user, limits);
        let mut results = batch_run.run_until_stopped(steps).await;
        let unexecuted = build_unexecuted_result(steps, &results);
        results.resize(steps.len(), unexecuted);
        Ok(OrderedBatchReport { results })
    }
}

/// One run of an ordered batch.
pub(super) struct OrderedBatchRun<'a> {
    pub(super) client: &'a TplusWsClient,
    pub(super) user: &'a dyn AccountSigner,
    pub(super) limits: OrderedBatchLimits,
    revisions: HashMap<(AssetIdentifier, UserOrderId), u64>,
}

impl<'a> OrderedBatchRun<'a> {
    fn new(
        client: &'a TplusWsClient,
        user: &'a dyn AccountSigner,
        limits: OrderedBatchLimits,
    ) -> Self {
        Self {
            client,
            user,
            limits,
            revisions: HashMap::new(),
        }
    }

    /// The first value `read_value` gives that `is_done` accepts, read every poll interval.
    pub(super) async fn poll_until<Value, Read>(
        &self,
        mut read_value: impl FnMut() -> Read,
        is_done: impl Fn(&Value) -> bool,
    ) -> Value
    where
        Read: Future<Output = Option<Value>>,
    {
        loop {
            if let Some(value) = read_value().await
                && is_done(&value)
            {
                return value;
            }
            sleep(self.limits.poll_interval).await;
        }
    }

    /// Results of the actions run so far.
    async fn run_until_stopped(&mut self, steps: &[OrderedBatchStep]) -> Vec<ActionResult> {
        let batch_deadline = Instant::now() + self.limits.batch_timeout;
        let mut results = Vec::with_capacity(steps.len());
        for step in steps {
            let Some(action_timeout) =
                remaining_action_timeout(batch_deadline, self.limits.action_timeout)
            else {
                break;
            };
            let result = self.run_action(&step.action, action_timeout).await;
            let step_stops_batch = stops_batch(&result, step.allow_failure);
            results.push(result);
            if step_stops_batch {
                break;
            }
        }
        results
    }

    async fn run_action(
        &mut self,
        action: &TradingAction,
        action_timeout: Duration,
    ) -> ActionResult {
        let deadline = Instant::now() + action_timeout;
        let identity = match timeout_at(deadline, self.identify(action)).await {
            Ok(Ok(identity)) => identity,
            Ok(Err(error)) => return preparation_failure(describe_error(&error)),
            Err(_) => return preparation_failure(UNANSWERED_REASON),
        };
        let answer = timeout_at(deadline, self.submit_action(action, &identity)).await;
        match read_answer(&identity, answer) {
            Ok(StepAnswer::Outcome(result)) => result,
            Err(failure) => *failure,
            Ok(StepAnswer::OrderOnBook {
                order,
                tplus_order_id,
            }) => {
                self.await_fill_or_cancel(&order, tplus_order_id.as_ref(), &identity, deadline)
                    .await
            }
            Ok(StepAnswer::CancelsDispatched {
                asset_id,
                created_before_ns,
            }) => {
                self.await_cancels(asset_id, created_before_ns, deadline)
                    .await
            }
        }
    }

    async fn identify(&self, action: &TradingAction) -> anyhow::Result<StepIdentity> {
        match action {
            TradingAction::CreateOrder { order, .. } => {
                Ok(StepIdentity::for_order(&order.order_id, None))
            }
            TradingAction::AmendOrder(amend) => Ok(StepIdentity::for_order(
                &amend.order_id,
                Some(amend.timestamp_ns),
            )),
            TradingAction::ReplaceOrder(replace) => Ok(StepIdentity::for_order(
                &replace.order_id,
                Some(replace.timestamp_ns),
            )),
            TradingAction::CancelOrder { order_id, .. } => {
                Ok(StepIdentity::for_order(order_id, None))
            }
            TradingAction::ClearPosition { nonce, .. } => {
                Ok(StepIdentity::for_nonce(resolve_user_action_nonce(*nonce)))
            }
            TradingAction::Transfer {
                source_index,
                target_index,
                asset,
                amount,
                nonce,
            } => {
                self.identify_transfer(*source_index, *target_index, *asset, amount, *nonce)
                    .await
            }
            TradingAction::CancelOrders { .. }
            | TradingAction::CancelAllOrders
            | TradingAction::CancelAllOrdersForAsset { .. } => Ok(StepIdentity::default()),
        }
    }

    async fn identify_transfer(
        &self,
        source_index: AccountIndex,
        target_index: AccountIndex,
        asset: AssetIdentifier,
        amount: &TransferAmount,
        nonce: Option<Nonce>,
    ) -> anyhow::Result<StepIdentity> {
        let amount = match amount {
            TransferAmount::Exact(exact) => *exact,
            TransferAmount::FullBalance => {
                FullBalanceReader::new(self.client, self.user)
                    .read(source_index, target_index, asset)
                    .await?
            }
        };
        Ok(StepIdentity {
            amount: Some(amount),
            nonce: (!amount.is_zero()).then(|| resolve_user_action_nonce(nonce)),
            ..StepIdentity::default()
        })
    }

    async fn submit_action(
        &mut self,
        action: &TradingAction,
        identity: &StepIdentity,
    ) -> anyhow::Result<StepAnswer> {
        match action {
            TradingAction::CreateOrder {
                order,
                wait_for_fill,
            } => {
                self.submit_create_order(order, *wait_for_fill, identity)
                    .await
            }
            TradingAction::AmendOrder(amend) => self
                .submit_amend_order(amend, identity)
                .await
                .map(StepAnswer::Outcome),
            TradingAction::ReplaceOrder(replace) => self
                .submit_replace_order(replace, identity)
                .await
                .map(StepAnswer::Outcome),
            TradingAction::CancelOrder { order_id, asset_id } => self
                .submit_cancel_order(order_id, *asset_id, identity)
                .await
                .map(StepAnswer::Outcome),
            TradingAction::CancelOrders { order_ids } => self
                .submit_cancel_orders(order_ids)
                .await
                .map(StepAnswer::Outcome),
            TradingAction::CancelAllOrders => self.submit_cancel_all(None).await,
            TradingAction::CancelAllOrdersForAsset { asset_id } => {
                self.submit_cancel_all(Some(*asset_id)).await
            }
            TradingAction::ClearPosition {
                account,
                asset_index,
                ..
            } => self
                .submit_clear_position(*account, *asset_index, identity)
                .await
                .map(StepAnswer::Outcome),
            TradingAction::Transfer {
                source_index,
                target_index,
                asset,
                ..
            } => self
                .submit_transfer(*source_index, *target_index, *asset, identity)
                .await
                .map(StepAnswer::Outcome),
        }
    }

    async fn submit_amend_order(
        &mut self,
        amend: &AmendOrder,
        identity: &StepIdentity,
    ) -> anyhow::Result<ActionResult> {
        let response = self
            .client
            .amend_order_rest(
                self.amend_with_expected_revision(amend),
                TradeTarget::default(),
                self.user,
            )
            .await?;
        Ok(self.record_order_change(
            response.status == AmendOrderStatus::Received,
            response.reason,
            amend.base_asset,
            identity,
        ))
    }

    /// `amend`, expecting the revision an earlier step moved its order to when it names none.
    fn amend_with_expected_revision(&self, amend: &AmendOrder) -> AmendOrder {
        AmendOrder {
            expected_authorization_revision: amend.expected_authorization_revision.or_else(|| {
                self.revisions
                    .get(&(amend.base_asset, amend.order_id.clone()))
                    .copied()
            }),
            ..amend.clone()
        }
    }

    async fn submit_replace_order(
        &mut self,
        replace: &ReplaceOrder,
        identity: &StepIdentity,
    ) -> anyhow::Result<ActionResult> {
        let response = self
            .client
            .replace_order_rest(replace.clone(), self.user)
            .await?;
        Ok(self.record_order_change(
            response.status == ReplaceOrderStatus::Received,
            response.reason,
            replace.base_asset,
            identity,
        ))
    }

    /// The amend or replace's result, remembering the revision an applied one moved to.
    fn record_order_change(
        &mut self,
        server_took_request: bool,
        reason: Option<OrderFailureReason>,
        market: AssetIdentifier,
        identity: &StepIdentity,
    ) -> ActionResult {
        if let (true, Some(order_id), Some(revision)) =
            (server_took_request, &identity.order_id, identity.revision)
        {
            self.revisions.insert((market, order_id.clone()), revision);
        }
        acceptance_result(server_took_request, reason, identity)
    }

    pub(super) async fn submit_cancel_order(
        &self,
        order_id: &UserOrderId,
        asset_id: AssetIdentifier,
        identity: &StepIdentity,
    ) -> anyhow::Result<ActionResult> {
        let response = self
            .client
            .cancel_order_rest(order_id.clone(), asset_id, self.user)
            .await?;
        Ok(acceptance_result(
            response.status == CancelOrderStatus::Received,
            response.reason,
            identity,
        ))
    }

    async fn submit_cancel_orders(
        &self,
        order_ids: &[UserOrderId],
    ) -> anyhow::Result<ActionResult> {
        let response = self
            .client
            .batch_cancel_orders_rest(order_ids, self.user)
            .await?;
        Ok(batch_cancel_result(&response))
    }

    async fn submit_clear_position(
        &self,
        account: TradingAccountIndex,
        asset_index: u64,
        identity: &StepIdentity,
    ) -> anyhow::Result<ActionResult> {
        let Some(nonce) = identity.nonce else {
            return Ok(preparation_failure("the step has no nonce"));
        };
        let inner = ClearPositionRequestInner {
            user: self.user.account(),
            account,
            asset: asset_index,
            nonce,
        };
        let request = sign_clear_position_request(inner, self.user)?;
        self.client
            .request_clear_position(&request, self.user)
            .await?;
        Ok(identity.result(ActionOutcome::Completed, None))
    }

    async fn submit_transfer(
        &self,
        source_index: AccountIndex,
        target_index: AccountIndex,
        asset: AssetIdentifier,
        identity: &StepIdentity,
    ) -> anyhow::Result<ActionResult> {
        let (Some(transfer_amount), Some(nonce)) = (
            identity.amount.filter(|amount| !amount.is_zero()),
            identity.nonce,
        ) else {
            return Ok(ActionResult::new(
                ActionOutcome::NoEffect,
                Some(format!(
                    "account {} holds no balance of asset {asset}",
                    source_index.inner()
                )),
            ));
        };
        let inner = InnerTransferRequest {
            user: self.user.account(),
            source_index,
            target_index,
            transfer_asset: asset,
            transfer_amount,
            target_account_type: None,
            nonce,
        };
        let response = self
            .client
            .request_transfer(&sign_transfer_request(inner, self.user)?, self.user)
            .await?;
        Ok(transfer_result(serde_json::from_value(response)?, identity))
    }
}

fn remaining_action_timeout(batch_deadline: Instant, action_timeout: Duration) -> Option<Duration> {
    let remaining = batch_deadline.saturating_duration_since(Instant::now());
    (!remaining.is_zero()).then(|| action_timeout.min(remaining))
}

/// The result of a step the batch did not send.
fn build_unexecuted_result(steps: &[OrderedBatchStep], results: &[ActionResult]) -> ActionResult {
    let batch_stopped_by_step = results
        .last()
        .zip(steps.get(results.len().saturating_sub(1)))
        .is_some_and(|(result, step)| stops_batch(result, step.allow_failure));
    let reason = (!batch_stopped_by_step).then(|| DEADLINE_REASON.to_string());
    ActionResult::new(ActionOutcome::Unexecuted, reason)
}

fn validate_limits(limits: &OrderedBatchLimits) -> anyhow::Result<()> {
    anyhow::ensure!(
        limits.poll_interval >= ORDERED_BATCH_MIN_POLL_INTERVAL,
        "poll at least {ORDERED_BATCH_MIN_POLL_INTERVAL:?} apart"
    );
    anyhow::ensure!(
        !limits.action_timeout.is_zero() && !limits.batch_timeout.is_zero(),
        "give the action and batch timeouts a positive duration"
    );
    Ok(())
}

fn stops_batch(result: &ActionResult, allow_failure: bool) -> bool {
    result.outcome != ActionOutcome::Completed
        && !(allow_failure && result.leaves_nothing_uncertain())
}
