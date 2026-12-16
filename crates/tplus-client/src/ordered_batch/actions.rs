use alloy_primitives::U256;
use orderbook_messages::AssetIdentifier;
use orderbook_messages::account_index::{AccountIndex, TradingAccountIndex};
use orderbook_messages::actions::{AmendOrder, ReplaceOrder, UserOrder};
use orderbook_messages::user_order_id::UserOrderId;
use shared_messages::Nonce;

/// How much a [`TradingAction::Transfer`] moves.
#[derive(Clone, Debug)]
pub enum TransferAmount {
    /// This many inventory units (1e18).
    Exact(U256),
    /// The source account's whole balance of the asset, read when the step runs.
    FullBalance,
}

/// One trading action of an ordered batch.
#[derive(Clone, Debug)]
pub enum TradingAction {
    /// Place an order from `UserOrder::target`'s sub-account.
    CreateOrder {
        order: UserOrder,
        /// Whether the step waits for the order to fill. Defaults to waiting unless it has a trigger.
        wait_for_fill: Option<bool>,
    },
    /// Lower a resting order's quantity.
    AmendOrder(AmendOrder),
    /// Replace a resting order's quantity, price and trigger.
    ReplaceOrder(ReplaceOrder),
    /// Cancel one order.
    CancelOrder {
        order_id: UserOrderId,
        asset_id: AssetIdentifier,
    },
    /// Cancel several orders in one request.
    CancelOrders { order_ids: Vec<UserOrderId> },
    /// Cancel every open order in every market and every sub-account.
    CancelAllOrders,
    /// Cancel every open order in one market, in every sub-account.
    CancelAllOrdersForAsset { asset_id: AssetIdentifier },
    /// Clear a sub-account's position in an asset index.
    ClearPosition {
        account: TradingAccountIndex,
        asset_index: u64,
        /// The signed nonce, generated when the step is sent if `None`.
        nonce: Option<Nonce>,
    },
    /// Move a balance between two of the user's sub-accounts, account `0` being funding.
    Transfer {
        source_index: AccountIndex,
        target_index: AccountIndex,
        asset: AssetIdentifier,
        amount: TransferAmount,
        /// The signed nonce, generated when the step is sent if `None`.
        nonce: Option<Nonce>,
    },
}

impl TradingAction {
    /// Place `order` with the default `wait_for_fill`.
    pub fn create_order(order: UserOrder) -> Self {
        Self::CreateOrder {
            order,
            wait_for_fill: None,
        }
    }
}

/// One action of an ordered batch and whether the batch may run past its failure.
#[derive(Clone, Debug)]
pub struct OrderedBatchStep {
    pub action: TradingAction,
    /// Run the rest of the batch when this step fails without leaving anything uncertain.
    pub allow_failure: bool,
}

impl OrderedBatchStep {
    /// Steps that let the batch run past a step that left nothing uncertain.
    pub fn allow_all_failures(actions: impl IntoIterator<Item = TradingAction>) -> Vec<Self> {
        Self::set_allow_failure(actions, true)
    }

    /// Steps that each end the batch when they do not complete.
    pub fn allow_no_failures(actions: impl IntoIterator<Item = TradingAction>) -> Vec<Self> {
        Self::set_allow_failure(actions, false)
    }

    fn set_allow_failure(
        actions: impl IntoIterator<Item = TradingAction>,
        allow_failure: bool,
    ) -> Vec<Self> {
        actions
            .into_iter()
            .map(|action| Self {
                action,
                allow_failure,
            })
            .collect()
    }
}

impl From<TradingAction> for OrderedBatchStep {
    fn from(action: TradingAction) -> Self {
        Self {
            action,
            allow_failure: false,
        }
    }
}

pub(super) fn waits_for_fill(order: &UserOrder, wait_for_fill: Option<bool>) -> bool {
    let can_fill_on_creation = order.trigger.is_none();
    wait_for_fill.unwrap_or(can_fill_on_creation)
}
