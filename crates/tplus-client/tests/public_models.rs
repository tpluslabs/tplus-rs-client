use serde_json::{Value, json};
use tplus_client::{KlinesPage as PublicKlinesPage, PublicTicker, PublicTimebar, PublicTrade};

const NOW: u64 = 1_750_146_943_779_456_128;

#[test]
fn public_models_decode_current_and_nanosecond_only_payloads() {
    fn assert_eq_impl<T: Eq>() {}
    assert_eq_impl::<PublicTimebar>();

    for ns in [0, 999_999, 1_000_000, NOW, u64::MAX] {
        for aliases_present in [false, true] {
            let mut trade = json!({
                "asset_id":"1", "trade_id":u64::MAX, "price":"1", "quantity":"2",
                "timestamp_ns":ns, "buyer_is_maker":true, "status":"Finalized",
                "is_liquidation":false, "is_auto_deleverage":false
            });
            let mut bar = json!({
                "open":"1", "close":"2", "low":"1", "high":"2", "volume":"10",
                "open_timestamp_ns":ns, "close_timestamp_ns":ns
            });
            if aliases_present {
                trade["timestamp_ms"] = (ns / 1_000_000).into();
                bar["open_timestamp_ms"] = (ns / 1_000_000).into();
                bar["close_timestamp_ms"] = (ns / 1_000_000).into();
            }
            let trade: PublicTrade = serde_json::from_value(trade).unwrap();
            assert_eq!(trade.trade_id.inner(), u64::MAX);
            assert_eq!(trade.timestamp_ns, ns);
            assert_eq!(trade.timestamp_ms, ns / 1_000_000);
            let decoded: PublicTimebar = serde_json::from_value(bar.clone()).unwrap();
            assert_eq!(decoded.open_timestamp_ms, ns / 1_000_000);
            assert_eq!(decoded.close_timestamp_ms, ns / 1_000_000);
            for boundary in [None, Some(0), Some(ns)] {
                let mut page = json!({"items":[bar], "has_next_page":false, "next_page":null});
                if let Some(boundary) = boundary {
                    page["truncated_before_ns"] = boundary.into();
                    if aliases_present {
                        page["truncated_before_ms"] = (boundary / 1_000_000).into();
                    }
                }
                let page: PublicKlinesPage = serde_json::from_value(page).unwrap();
                assert_eq!(page.items, std::slice::from_ref(&decoded));
                assert_eq!(page.truncated_before_ms, boundary.map(|ns| ns / 1_000_000));
                let json = serde_json::to_value(page).unwrap();
                assert!(json["next_page"].is_null());
                assert_eq!(
                    json.get("truncated_before_ms").is_some(),
                    boundary.is_some()
                );
            }
        }
    }
}

#[test]
fn ticker_preserves_nullable_fields_and_the_interest_measurement_time() {
    for aliases_present in [false, true] {
        for with_interest in [false, true] {
            let mut ticker = json!({
                "asset_id":"1", "last_price":"2", "mark_price":null, "index_price":"2",
                "price_state":"degraded", "best_bid":{"price":"1","size":"2"}, "best_ask":null,
                "open_interest":null, "volume_24h":"10", "high_24h":"2", "low_24h":"1",
                "price_change_24h":null, "price_change_pct_24h":null, "timestamp_ns":NOW,
                "book_timestamp_ns":NOW-1_000_001
            });
            if with_interest {
                ticker["open_interest"] =
                    json!({"long":"10", "short":null, "timestamp_ns":NOW-2_000_001});
            }
            if aliases_present {
                ticker["timestamp_ms"] = (NOW / 1_000_000).into();
                if with_interest {
                    ticker["open_interest"]["timestamp_ms"] =
                        ((NOW - 2_000_001) / 1_000_000).into();
                }
            }
            let decoded: PublicTicker = serde_json::from_value(ticker.clone()).unwrap();
            assert_eq!(decoded.timestamp_ms, NOW / 1_000_000);
            assert_eq!(
                decoded.book_timestamp_ms,
                Some((NOW - 1_000_001) / 1_000_000)
            );
            if let Some(interest) = &decoded.open_interest {
                assert_eq!(interest.timestamp_ms, (NOW - 2_000_001) / 1_000_000);
                assert!(interest.short.is_none());
            }
            let mut encoded = serde_json::to_value(decoded).unwrap();
            for alias in ["timestamp_ms", "book_timestamp_ms"] {
                encoded.as_object_mut().unwrap().remove(alias);
                ticker.as_object_mut().unwrap().remove(alias);
            }
            for value in [&mut encoded, &mut ticker] {
                if let Some(interest) = value
                    .get_mut("open_interest")
                    .and_then(Value::as_object_mut)
                {
                    interest.remove("timestamp_ms");
                }
            }
            assert_eq!(encoded, ticker);
        }
    }
}
