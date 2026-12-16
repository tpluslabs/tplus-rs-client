use super::actions::waits_for_fill;
use super::execute::OrderedBatchRun;
use super::report::{ActionOutcome, ActionResult};
use super::results::{StepAnswer, StepIdentity, fill_result, read_answer, refusal_result};
use crate::{CreateOrderStatus, TplusClient};
use oms_messages::JsonBookOrder;
use orderbook_messages::ViewOrderStatus;
use orderbook_messages::actions::UserOrder;
use orderbook_messages::tplus_order_id::TplusOrderId;
use orderbook_messages::user_order_id::UserOrderId;
use tokio::time::{Instant, timeout, timeout_at};

impl OrderedBatchRun<'_> {
    pub(super) async fn submit_create_order(
        &self,
        order: &UserOrder,
        wait_for_fill: Option<bool>,
        identity: &StepIdentity,
    ) -> anyhow::Result<StepAnswer> {
        let response = self.client.create_order_rest(order, self.user).await?;
        let answer = if response.status != CreateOrderStatus::Received {
            StepAnswer::Outcome(refusal_result(response.reason, identity))
        } else if waits_for_fill(order, wait_for_fill) {
            StepAnswer::OrderOnBook {
                order: order.clone(),
                tplus_order_id: response.tplus_order_id,
            }
        } else {
            StepAnswer::Outcome(accepted_result(&order.order_id, identity))
        };
        Ok(answer)
    }

    pub(super) async fn await_fill_or_cancel(
        &self,
        order: &UserOrder,
        tplus_order_id: Option<&TplusOrderId>,
        identity: &StepIdentity,
        deadline: Instant,
    ) -> ActionResult {
        if let Ok(order_at_end) = timeout_at(deadline, self.await_end(order, tplus_order_id)).await
        {
            return fill_result(&order_at_end, identity, order.book_quantity_decimals);
        }
        let remainder_cancel = self.cancel_remainder(order).await;
        self.resolve_unfilled_order(order, tplus_order_id, identity, remainder_cancel)
            .await
    }

    /// The result of an order unfilled at the deadline, once it ends after its remainder cancel.
    async fn resolve_unfilled_order(
        &self,
        order: &UserOrder,
        tplus_order_id: Option<&TplusOrderId>,
        identity: &StepIdentity,
        remainder_cancel: ActionOutcome,
    ) -> ActionResult {
        let order_at_end = self.await_end(order, tplus_order_id);
        let result = match timeout(self.limits.action_timeout, order_at_end).await {
            Ok(order_at_end) => fill_result(&order_at_end, identity, order.book_quantity_decimals),
            Err(_) => identity.result(
                ActionOutcome::Incomplete,
                Some(describe_unfilled(&order.order_id, remainder_cancel)),
            ),
        };
        ActionResult {
            remainder_cancel: Some(remainder_cancel),
            ..result
        }
    }

    /// The order once the book ended it.
    async fn await_end(
        &self,
        order: &UserOrder,
        tplus_order_id: Option<&TplusOrderId>,
    ) -> JsonBookOrder {
        self.poll_until(|| self.read_order(order, tplus_order_id), has_ended)
            .await
    }

    /// The admitted order, or the newest under its client order ID when the OMS named none.
    async fn read_order(
        &self,
        order: &UserOrder,
        tplus_order_id: Option<&TplusOrderId>,
    ) -> Option<JsonBookOrder> {
        let orders = self
            .client
            .get_orders(order.order_id.as_ref(), Some(order.base_asset), self.user)
            .await
            .inspect_err(|error| {
                tracing::warn!(order_id = %order.order_id, "order read failed: {error:#}");
            })
            .ok()?;
        match tplus_order_id {
            Some(tplus_order_id) => orders
                .into_iter()
                .find(|book_order| book_order.tplus_order_id.as_ref() == Some(tplus_order_id)),
            None => orders.into_iter().last(),
        }
    }

    async fn cancel_remainder(&self, order: &UserOrder) -> ActionOutcome {
        let identity = StepIdentity::for_order(&order.order_id, None);
        let answer = timeout(
            self.limits.action_timeout,
            self.submit_cancel_order(&order.order_id, order.base_asset, &identity),
        )
        .await;
        read_answer(&identity, answer)
            .map_or_else(|failure| failure.outcome, |result| result.outcome)
    }
}

/// Whether the order filled, or was canceled with every fill finalized.
fn has_ended(order: &JsonBookOrder) -> bool {
    if is_canceled(order) {
        return order.confirmed_filled_quantity.is_zero();
    }
    order.status == ViewOrderStatus::Completed
}

fn describe_unfilled(order_id: &UserOrderId, remainder_cancel: ActionOutcome) -> String {
    if remainder_cancel == ActionOutcome::Completed {
        format!("order {order_id} did not fill completely in time")
    } else {
        format!(
            "order {order_id} did not fill completely in time; its remainder may still be on the book"
        )
    }
}

/// Whether the book canceled the order, whatever its fills.
fn is_canceled(order: &JsonBookOrder) -> bool {
    matches!(
        order.status,
        ViewOrderStatus::Cancelled | ViewOrderStatus::Closed
    )
}

/// The result of a created order the step does not wait to fill.
fn accepted_result(order_id: &UserOrderId, identity: &StepIdentity) -> ActionResult {
    identity.result(
        ActionOutcome::Completed,
        Some(format!(
            "order {order_id} was accepted; the step did not wait for its fill"
        )),
    )
}
