use super::actions::{OrderedBatchStep, TradingAction, TransferAmount};
use super::limits::ORDERED_BATCH_MAX_ACTIONS;
use orderbook_messages::AssetIdentifier;
use orderbook_messages::account_index::AccountIndex;
use orderbook_messages::actions::UserOrder;
use orderbook_messages::order_type::OrderType;
use orderbook_messages::user_order_id::UserOrderId;
use std::collections::HashSet;

/// Refuse a batch that cannot run as written, before any request is sent.
///
/// # Errors
///
/// The batch is empty, too long, or has a step that cannot run as written.
pub fn validate_ordered_batch(steps: &[OrderedBatchStep]) -> anyhow::Result<()> {
    anyhow::ensure!(
        !steps.is_empty(),
        "an ordered batch needs at least one action"
    );
    anyhow::ensure!(
        steps.len() <= ORDERED_BATCH_MAX_ACTIONS,
        "an ordered batch takes at most {ORDERED_BATCH_MAX_ACTIONS} actions, got {}",
        steps.len()
    );
    let created_orders = collect_created_orders(steps)?;
    for OrderedBatchStep { action, .. } in steps {
        validate_action(action, &created_orders)?;
    }
    Ok(())
}

fn validate_create_order(order: &UserOrder) -> anyhow::Result<()> {
    anyhow::ensure!(
        !is_sync_order(order),
        "order {} is a sync order; sync orders settle after matching, place them outside a batch",
        order.order_id
    );
    Ok(())
}

fn is_sync_order(order: &UserOrder) -> bool {
    matches!(
        order.details,
        OrderType::SyncTaker { .. } | OrderType::SyncQuote { .. }
    )
}

/// The market and client order ID of every order the batch creates.
fn collect_created_orders(
    steps: &[OrderedBatchStep],
) -> anyhow::Result<HashSet<(AssetIdentifier, &UserOrderId)>> {
    let mut created_orders = HashSet::new();
    for OrderedBatchStep { action, .. } in steps {
        if let TradingAction::CreateOrder { order, .. } = action {
            anyhow::ensure!(
                created_orders.insert((order.base_asset, &order.order_id)),
                "order {} is created twice",
                order.order_id
            );
        }
    }
    Ok(created_orders)
}

fn validate_action(
    action: &TradingAction,
    created_orders: &HashSet<(AssetIdentifier, &UserOrderId)>,
) -> anyhow::Result<()> {
    for (market, order_id) in targeted_orders(action) {
        let created_in_batch = created_orders.iter().any(|(created_market, created_id)| {
            *created_id == order_id && market.is_none_or(|market| market == *created_market)
        });
        anyhow::ensure!(
            !created_in_batch,
            "order {order_id} is created in the batch; target only orders that exist before the batch starts"
        );
    }
    match action {
        TradingAction::Transfer {
            source_index,
            target_index,
            asset,
            amount,
            ..
        } => validate_transfer(*source_index, *target_index, asset, amount),
        TradingAction::CancelOrders { order_ids } => validate_cancel_orders(order_ids),
        TradingAction::CreateOrder { order, .. } => validate_create_order(order),
        _ => Ok(()),
    }
}

fn validate_cancel_orders(order_ids: &[UserOrderId]) -> anyhow::Result<()> {
    anyhow::ensure!(
        !order_ids.is_empty(),
        "list at least one order in `order_ids`"
    );
    anyhow::ensure!(
        order_ids.iter().collect::<HashSet<_>>().len() == order_ids.len(),
        "list each order once in `order_ids`"
    );
    Ok(())
}

fn validate_transfer(
    source_index: AccountIndex,
    target_index: AccountIndex,
    asset: &AssetIdentifier,
    amount: &TransferAmount,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        source_index != target_index,
        "a transfer needs two different accounts"
    );
    anyhow::ensure!(
        !matches!(amount, TransferAmount::Exact(exact) if exact.is_zero()),
        "give a transfer amount above zero"
    );
    let touches_funding = source_index == AccountIndex::MAIN || target_index == AccountIndex::MAIN;
    anyhow::ensure!(
        !(touches_funding && matches!(asset, AssetIdentifier::Index(_))),
        "a transfer into or out of funding (account 0) needs the token address as asset, not an asset index"
    );
    Ok(())
}

/// The orders `action` targets, each with its market when the action names one.
fn targeted_orders(action: &TradingAction) -> Vec<(Option<AssetIdentifier>, &UserOrderId)> {
    match action {
        TradingAction::AmendOrder(amend) => vec![(Some(amend.base_asset), &amend.order_id)],
        TradingAction::ReplaceOrder(replace) => {
            vec![(Some(replace.base_asset), &replace.order_id)]
        }
        TradingAction::CancelOrder { order_id, asset_id } => vec![(Some(*asset_id), order_id)],
        TradingAction::CancelOrders { order_ids } => {
            order_ids.iter().map(|order_id| (None, order_id)).collect()
        }
        TradingAction::CreateOrder { .. }
        | TradingAction::CancelAllOrders
        | TradingAction::CancelAllOrdersForAsset { .. }
        | TradingAction::ClearPosition { .. }
        | TradingAction::Transfer { .. } => Vec::new(),
    }
}
