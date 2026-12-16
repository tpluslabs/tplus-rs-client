//! Positions paging.
mod support;

use orderbook_messages::AssetIdentifier;
use support::MockOms;
use wiremock::matchers::{query_param, query_param_is_missing};

fn position(asset: u64) -> serde_json::Value {
    serde_json::json!({
        "asset_id": asset.to_string(), "sub_account_index": 1, "name": "Margin",
        "side": "long", "kind": "margin", "size": "1.0",
        "entry_price": null, "mark_price": null, "unrealized_pnl": null, "margin": null,
        "leverage": null, "liquidation_price": null, "base_credits": "1.0",
        "base_liabilities": "0.0", "quote_credits": "0.0", "quote_liabilities": "100.0"
    })
}

fn positions_page(assets: &[u64], page: usize, limit: usize, total: usize) -> serde_json::Value {
    let total_pages = total.div_ceil(limit);
    let has_next_page = page + 1 < total_pages;
    serde_json::json!({
        "positions": assets.iter().map(|asset| position(*asset)).collect::<Vec<_>>(),
        "page": page, "limit": limit, "total_positions": total, "total_pages": total_pages,
        "cursor_size": assets.len(), "has_next_page": has_next_page,
        "next_page": has_next_page.then_some(page + 1),
    })
}

#[tokio::test]
async fn positions_are_read_by_page_and_all_pages_are_followed() {
    let oms = MockOms::start().await;
    let route = format!("/positions/{}", oms.user_id());
    oms.answer_once(
        oms.match_user_route("GET", route.clone())
            .and(query_param("sub_account", "1"))
            .and(query_param("page", "1"))
            .and(query_param("limit", "2")),
        200,
        positions_page(&[3], 1, 2, 3),
    )
    .await;
    let page = oms
        .client
        .get_user_positions(&oms.user_id(), Some(1), Some(1), Some(2), &oms.user)
        .await
        .unwrap();
    assert_eq!(
        (page.page, page.total_positions, page.cursor_size),
        (1, 3, 1)
    );
    assert!(!page.has_next_page && page.next_page.is_none());
    assert_eq!(page.positions[0].asset_id, AssetIdentifier::Index(3));

    for (number, assets) in [(0, &[1u64, 2][..]), (1, &[3][..])] {
        oms.answer_once(
            oms.match_user_route("GET", route.clone())
                .and(query_param_is_missing("sub_account"))
                .and(query_param("page", number.to_string()))
                .and(query_param("limit", "1000")),
            200,
            // The server's own page size is what the mock pretends, to make two pages.
            positions_page(assets, number, 2, 3),
        )
        .await;
    }
    let all = oms
        .client
        .get_all_user_positions(&oms.user_id(), None, &oms.user)
        .await
        .unwrap();
    let assets: Vec<_> = all.iter().map(|position| position.asset_id).collect();
    assert_eq!(assets, [1, 2, 3].map(AssetIdentifier::Index).to_vec());
}
