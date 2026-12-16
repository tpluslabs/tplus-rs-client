use super::execute::OrderedBatchRun;
use super::report::{ActionOutcome, ActionResult};
use super::results::{OPEN_AFTER_CANCEL_REASON, StepAnswer, partial_cancel_all_result};
use crate::TplusClient;
use oms_messages::JsonBookOrder;
use orderbook_messages::AssetIdentifier;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::time::{Instant, timeout_at};

impl OrderedBatchRun<'_> {
    pub(super) async fn submit_cancel_all(
        &self,
        asset_id: Option<AssetIdentifier>,
    ) -> anyhow::Result<StepAnswer> {
        let created_before_ns =
            u64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos())?;
        let response = match asset_id {
            Some(asset_id) => {
                self.client
                    .cancel_all_orders_for_asset(asset_id, self.user)
                    .await?
            }
            None => self.client.cancel_all_orders(self.user).await?,
        };
        if response
            .failures
            .as_ref()
            .is_some_and(|failures| !failures.is_empty())
        {
            return Ok(StepAnswer::Outcome(partial_cancel_all_result(&response)));
        }
        Ok(StepAnswer::CancelsDispatched {
            asset_id,
            created_before_ns,
        })
    }

    /// `Completed` once no order created before the cancel is open, `Incomplete` at `deadline`.
    pub(super) async fn await_cancels(
        &self,
        asset_id: Option<AssetIdentifier>,
        created_before_ns: u64,
        deadline: Instant,
    ) -> ActionResult {
        let orders_gone = self.poll_until(
            || self.read_open_orders(asset_id),
            |orders| {
                orders
                    .iter()
                    .all(|order| order.timestamp_ns >= created_before_ns)
            },
        );
        match timeout_at(deadline, orders_gone).await {
            Ok(_) => ActionResult::new(ActionOutcome::Completed, None),
            Err(_) => ActionResult::new(
                ActionOutcome::Incomplete,
                Some(OPEN_AFTER_CANCEL_REASON.to_string()),
            ),
        }
    }

    /// The user's open orders, in `asset_id`'s market or every market.
    async fn read_open_orders(
        &self,
        asset_id: Option<AssetIdentifier>,
    ) -> Option<Vec<JsonBookOrder>> {
        let orders = self
            .client
            .get_open_orders(&hex::encode(self.user.account().0), self.user)
            .await
            .inspect_err(|error| tracing::warn!("open order read failed: {error:#}"))
            .ok()?;
        Some(
            orders
                .into_iter()
                .filter(|order| asset_id.is_none_or(|asset_id| order.base_asset == asset_id))
                .collect(),
        )
    }
}
