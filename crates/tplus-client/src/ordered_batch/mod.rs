//! Ordered batches of trading actions, run one at a time against the OMS from the client.
//!
//! | Step | Completed when |
//! | --- | --- |
//! | `CreateOrder { order, wait_for_fill }`, from `UserOrder::target` | the order filled completely, or a quote-sized one once its unfilled quote is short of one quantity step at its average fill price, or the book accepted it when the step does not wait |
//! | `AmendOrder(AmendOrder)` | the book applied it |
//! | `ReplaceOrder(ReplaceOrder)` | the book applied it |
//! | `CancelOrder { order_id, asset_id }` | the book removed the order |
//! | `CancelOrders { order_ids }` | never: `Queued` once dispatched, `NoEffect` when none is open |
//! | `CancelAllOrders`, every market and sub-account | no order created before the step is open; `Queued` when a market was not dispatched |
//! | `CancelAllOrdersForAsset { asset_id }`, every sub-account | no order in the market created before the step is open; `Queued` when the market was not dispatched |
//! | `ClearPosition { account, asset_index, nonce }` | the clearing engine applied it |
//! | `Transfer { source_index, target_index, asset, amount, nonce }` | the destination was credited |
//!
//! `wait_for_fill` chooses whether a create step waits for its order to fill; a trigger order does
//! not wait by default, any other order does.
//!
//! A batch is refused before anything is sent when it is empty or over 50 steps, creates one order
//! twice or targets an order it creates, cancels no order or one order twice, or transfers zero,
//! within one account, or an asset index into or out of funding (account 0, which takes a token).
//! `TransferAmount::FullBalance` moves the balance read when its step runs, to 18 decimals. An
//! amend with no expected revision uses the one an earlier step moved the order to. A refused
//! transfer or position clear may or may not have used its signed nonce.
//!
//! | Outcome | Meaning | Batch runs on |
//! | --- | --- | --- |
//! | `Completed` | the server confirmed the effect | yes |
//! | `Queued` | accepted, the effect lands later | with `allow_failure` |
//! | `PartialFill` | the book canceled the order after a partial fill | with `allow_failure` |
//! | `Incomplete` | not filled by the step deadline nor ended by the end of the wait after its remainder cancel (`remainder_cancel` is that cancel's outcome), or orders a cancel-all dispatched still open at the step deadline | no |
//! | `NoEffect` | nothing to act on | with `allow_failure` |
//! | `Failed` | refused (a `Rejected` answer, HTTP 4xx, or a 503 `WARMING_UP`, `SERVER_BUSY` or `RISK_PARAMS_UNAVAILABLE`), not sent, or a created order canceled before any fill | with `allow_failure` |
//! | `Uncertain` | no clear answer (other 5xx, transport error, timeout); may have taken effect | no |
//! | `Unexecuted` | not sent: an earlier step stopped the batch, or the batch deadline passed | |
//!
//! A step gets `action_timeout` within what is left of `batch_timeout`, and an unfilled order's
//! remainder cancel and the wait for it to end get `action_timeout` each more.

mod actions;
mod balance;
mod cancel_all;
mod execute;
mod limits;
mod order_fill;
mod report;
mod results;
mod validate;

pub use actions::{OrderedBatchStep, TradingAction, TransferAmount};
pub use limits::{
    ORDERED_BATCH_ACTION_TIMEOUT, ORDERED_BATCH_MAX_ACTIONS, ORDERED_BATCH_MIN_POLL_INTERVAL,
    ORDERED_BATCH_POLL_INTERVAL, ORDERED_BATCH_TIMEOUT, OrderedBatchLimits,
};
pub use report::{ActionOutcome, ActionResult, OrderedBatchReport};
pub use validate::validate_ordered_batch;
