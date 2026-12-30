//! REST reads against the `market-data-service`, not the OMS base URL.

use crate::TplusClient;
use crate::signer::AccountSigner;
use crate::ws::TplusWsClient;
use orderbook_messages::asset_index::AssetIdentifier;
use orderbook_messages::interval::Interval;
use orderbook_messages::market_data::{MarketDepthSnapshot, TimebarQuery};
use orderbook_messages::open_interest::OpenInterestResponse;
use orderbook_messages::order_side::OrderSide;
use orderbook_messages::sub_account::SubAccountNamesResponse;
use orderbook_messages::ticker::TickerPriceState;
use orderbook_messages::user::UserPublicKey;
use rust_decimal::Decimal;
use serde::de::DeserializeOwned;
use std::time::{SystemTime, UNIX_EPOCH};
use url::Url;

pub use orderbook_messages::market_data::{
    PublicKlinesPage as KlinesPage, PublicTicker, PublicTickerOpenInterest, PublicTimebar,
    PublicTrade,
};
/// The best bid and ask of a depth the market data service holds, as its top-of-book streams
/// send it: the service's own type.
pub use orderbook_messages::ticker::DepthTop;

/// Select the last observed ticker prices in each UTC interval (minimum one minute).
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct PriceHistoryQuery {
    pub interval: Option<Interval>,
    pub start_timestamp_ns: Option<u64>,
    pub end_timestamp_ns: Option<u64>,
    pub limit: Option<usize>,
}

/// An index can be displayed while stale. Check the state recorded with it.
#[derive(Clone, Debug, serde::Deserialize, PartialEq, Eq)]
pub struct PriceSample {
    pub asset_id: AssetIdentifier,
    pub timestamp_ns: u64,
    pub mark_price: Option<Decimal>,
    pub index_price: Option<Decimal>,
    pub price_state: TickerPriceState,
}

#[derive(Clone, Debug, serde::Deserialize)]
pub struct PriceHistoryPage {
    pub items: Vec<PriceSample>,
    pub has_next_page: bool,
    pub next_end_timestamp_ns: Option<u64>,
}

/// Filter measurement times in a half-open interval. Use next_end_timestamp_ns as the next exclusive end.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct OpenInterestHistoryQuery {
    pub start_timestamp_ns: Option<u64>,
    pub end_timestamp_ns: Option<u64>,
    pub limit: Option<usize>,
}

#[derive(Clone, Debug, serde::Deserialize)]
pub struct OpenInterestHistoryPage {
    pub items: Vec<OpenInterestResponse>,
    pub has_next_page: bool,
    pub next_end_timestamp_ns: Option<u64>,
}

/// Omit both times for cumulative totals or provide up to 31 whole UTC days in hours.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct PaymentTotalsQuery {
    pub asset_id: Option<u64>,
    pub sub_account: Option<u64>,
    pub start_timestamp_ns: Option<u64>,
    pub end_timestamp_ns: Option<u64>,
    pub cursor: Option<String>,
    pub limit: Option<usize>,
}

/// USD amounts stay in exact decimal strings even when a sum exceeds Decimal capacity.
#[derive(Clone, Debug, serde::Deserialize, PartialEq, Eq)]
pub struct PaymentTotal {
    pub asset_id: AssetIdentifier,
    pub sub_account: u64,
    pub bucket_start_ns: Option<u64>,
    pub receipt_count: u64,
    pub gross_receipt_count: u64,
    pub funding_amount: String,
    pub borrow_interest_amount: String,
    pub quote_borrow_interest_amount: String,
    /// Absent if any receipt in this group lacked a gross breakdown.
    pub gross: Option<GrossPaymentTotals>,
}

#[derive(Clone, Debug, serde::Deserialize, PartialEq, Eq)]
pub struct GrossPaymentTotals {
    pub funding_paid: String,
    pub funding_received: String,
    /// Included in funding_received.
    pub protocol_funding_credit: String,
    pub borrow_interest_paid: String,
    pub borrow_interest_received: String,
    pub quote_borrow_interest_paid: String,
    pub quote_borrow_interest_received: String,
}

#[derive(Clone, Debug, serde::Deserialize, PartialEq, Eq)]
pub struct PaymentTotalsPage {
    pub totals: Vec<PaymentTotal>,
    pub has_next_page: bool,
    pub next_cursor: Option<String>,
}

/// Omit the range for cumulative totals or supply up to 31 days of whole UTC hours, end exclusive.
#[derive(Clone, Debug, Default)]
pub struct TradeTotalsQuery {
    pub asset_id: Option<AssetIdentifier>,
    pub sub_account: Option<u64>,
    pub side: Option<OrderSide>,
    pub hours_ns: Option<std::ops::Range<u64>>,
    /// Use the previous response’s next_cursor with the same filters.
    pub cursor: Option<String>,
    pub limit: Option<usize>,
}

/// Amounts stay in exact decimal strings, including products with more than 28 fractional digits.
#[derive(Clone, Debug, serde::Deserialize, PartialEq, Eq)]
pub struct TradeTotal {
    pub sub_account: u64,
    pub asset_id: AssetIdentifier,
    pub side: OrderSide,
    pub is_liquidation: bool,
    pub is_auto_deleverage: bool,
    pub bucket_start_ns: Option<u64>,
    pub quantity: String,
    pub amount: String,
    pub fees_paid: String,
    pub rebates_received: String,
}

#[derive(Clone, Debug, serde::Deserialize, PartialEq, Eq)]
pub struct TradeTotalsPage {
    pub totals: Vec<TradeTotal>,
    pub has_next_page: bool,
    pub next_cursor: Option<String>,
}

impl TplusWsClient {
    /// Read committed interest and funding payments from MDS, newest hour first.
    pub async fn get_user_payment_totals(
        &self,
        query: PaymentTotalsQuery,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<PaymentTotalsPage> {
        let path = format!("payment-totals/user/{}", hex::encode(user.account().0));
        let url = self.base.join(&path)?;
        let request = self
            .with_auth(self.client.get(url).query(&query), user)
            .await?;
        self.send_json(request).await
    }

    /// Only committed exports since collection began are included.
    /// Amounts can change between requests. Restart without a cursor to refresh earlier rows.
    pub async fn get_user_trade_totals(
        &self,
        query: TradeTotalsQuery,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<TradeTotalsPage> {
        let path = format!("trade-totals/user/{}", hex::encode(user.account().0));
        let mut url = page_url(self.base.join(&path)?, None, query.limit);
        {
            let mut params = url.query_pairs_mut();
            if let Some(cursor) = query.cursor {
                params.append_pair("cursor", &cursor);
            }
            if let Some(asset) = query.asset_id {
                params.append_pair("asset_id", &asset.to_string());
            }
            if let Some(account) = query.sub_account {
                params.append_pair("sub_account", &account.to_string());
            }
            if let Some(side) = query.side {
                params.append_pair("side", &side.to_string());
            }
            if let Some(range) = query.hours_ns {
                params.append_pair("start_timestamp_ns", &range.start.to_string());
                params.append_pair("end_timestamp_ns", &range.end.to_string());
            }
        }
        let request = self.with_auth(self.client.get(url), user).await?;
        self.send_json(request).await
    }

    /// Klines for `asset_id`, newest first. Public read.
    pub async fn get_klines(
        &self,
        asset_id: AssetIdentifier,
        query: TimebarQuery,
    ) -> anyhow::Result<KlinesPage> {
        let mut url = self.base.join(&format!("klines/{}", asset_id))?;
        {
            let mut params = url.query_pairs_mut();
            if let Some(end_timestamp_ns) = query.end_timestamp_ns {
                params.append_pair("end_timestamp_ns", &end_timestamp_ns.to_string());
            }
            if let Some(page) = query.page {
                params.append_pair("page", &page.to_string());
            }
            if let Some(limit) = query.limit {
                params.append_pair("limit", &limit.to_string());
            }
            if let Some(interval) = query.interval {
                params.append_pair("interval", interval.as_str());
            }
        }

        self.send_json(self.client.get(url)).await
    }

    /// Every kline `query` covers, newest first; pins `end_timestamp_ns` so pages cannot slide.
    /// `max_pages` bounds reads taken, not history reached: a clamped window resumes at its cutoff.
    pub async fn get_all_klines(
        &self,
        asset_id: AssetIdentifier,
        mut query: TimebarQuery,
        max_pages: usize,
    ) -> anyhow::Result<Vec<PublicTimebar>> {
        if query.end_timestamp_ns.is_none() {
            let since_epoch = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or_default();
            query.end_timestamp_ns = Some(u64::try_from(since_epoch).unwrap_or(u64::MAX));
        }

        let mut bars = Vec::new();
        let mut page = 0;
        for _ in 0..max_pages {
            query.page = Some(page);
            let result = self.get_klines(asset_id, query).await?;
            let truncated_before_ns = result.truncated_before_ns;
            bars.extend(result.items);
            if result.has_next_page {
                page += 1;
                continue;
            }

            // The clamped end of a window too wide to read whole; the rest is older still.
            let (Some(cutoff), Some(end)) = (truncated_before_ns, query.end_timestamp_ns) else {
                break;
            };
            // A cutoff that does not move the window back would re-read the same page.
            if cutoff == 0 || cutoff > end {
                break;
            }

            query.end_timestamp_ns = Some(cutoff - 1);
            page = 0;
        }

        Ok(bars)
    }

    /// Names `user_id` gave their sub-accounts, lowest index first.
    pub async fn get_sub_account_names(
        &self,
        user_id: &str,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<SubAccountNamesResponse> {
        let url = self.base.join(&format!("sub-accounts/user/{user_id}"))?;
        let request = self.with_auth(self.client.get(url), user).await?;
        self.send_json(request).await
    }

    /// 24h ticker for `asset_id`. Its `book_timestamp_ns` is when the orderbook
    /// last changed a level of the book its best bid and ask are read from.
    /// Public read.
    pub async fn get_ticker(&self, asset_id: AssetIdentifier) -> anyhow::Result<PublicTicker> {
        self.get_json(&format!("ticker/{}", asset_id)).await
    }

    /// 24h tickers for every market. Public read.
    pub async fn get_tickers(&self) -> anyhow::Result<Vec<PublicTicker>> {
        self.get_json("tickers").await
    }

    /// Open interest for `asset_id`, `None` until the market first reports it. Public read.
    pub async fn get_open_interest(
        &self,
        asset_id: AssetIdentifier,
    ) -> anyhow::Result<OpenInterestResponse> {
        self.get_json(&format!("openinterest/{}", asset_id)).await
    }

    /// Mark and index prices, newest first. Pass next_end_timestamp_ns as the next exclusive end.
    pub async fn get_price_history(
        &self,
        asset_id: AssetIdentifier,
        query: PriceHistoryQuery,
    ) -> anyhow::Result<PriceHistoryPage> {
        let url = self.base.join(&format!("prices/{asset_id}/history"))?;
        self.send_json(self.client.get(url).query(&query)).await
    }

    /// Last reported open interest per UTC minute, newest first. Empty minutes are omitted.
    pub async fn get_open_interest_history(
        &self,
        asset_id: AssetIdentifier,
        query: OpenInterestHistoryQuery,
    ) -> anyhow::Result<OpenInterestHistoryPage> {
        let url = self
            .base
            .join(&format!("openinterest/{asset_id}/history"))?;
        self.send_json(self.client.get(url).query(&query)).await
    }

    /// Open interest for every market. Public read.
    pub async fn get_all_open_interest(&self) -> anyhow::Result<Vec<OpenInterestResponse>> {
        self.get_json("openinterest").await
    }

    /// The depth of `mm_pubkey`'s sync book on `asset_id`, apart from the
    /// market's own depth and from every other market maker's. Empty with
    /// `stale: true` until the orderbook has published that sync book.
    ///
    /// Cluster-internal, as the two streams below: the market data service
    /// serves it directly and the API gateway does not route it. Keep
    /// `mm_pubkey` away from end users.
    pub async fn get_sync_book_depth(
        &self,
        asset_id: AssetIdentifier,
        mm_pubkey: &UserPublicKey,
    ) -> anyhow::Result<MarketDepthSnapshot> {
        self.get_json(&format!("internal/syncdepth/{asset_id}/{mm_pubkey}"))
            .await
    }

    /// The depth changes of `mm_pubkey`'s sync book on `asset_id`: parse each
    /// frame after the welcome as
    /// [`orderbook_messages::events::JsonPriceLevelUpdated`]. Subscribe, then
    /// fetch [`Self::get_sync_book_depth`] and apply the frames numbered past it.
    pub async fn subscribe_sync_book_depth(
        &self,
        asset_id: AssetIdentifier,
        mm_pubkey: &UserPublicKey,
    ) -> anyhow::Result<<Self as TplusClient>::Stream> {
        self.connect_public_stream(&format!("internal/syncdepth/diff/{asset_id}/{mm_pubkey}"))
            .await
    }

    /// The top of `mm_pubkey`'s sync book on `asset_id`, then each change of
    /// it: parse each frame after the welcome as [`DepthTop`]. Both sides are
    /// `None` once the sync book stops.
    pub async fn subscribe_sync_book_depth_top(
        &self,
        asset_id: AssetIdentifier,
        mm_pubkey: &UserPublicKey,
    ) -> anyhow::Result<<Self as TplusClient>::Stream> {
        self.connect_public_stream(&format!("internal/syncdepth/top/{asset_id}/{mm_pubkey}"))
            .await
    }

    /// Depth snapshot of `asset_id` (`GET /marketdepth/{asset_id}`). `limit` is
    /// the maximum number of levels per side; `None` (or `-1`) returns the whole
    /// book, `0` one level. Its `timestamp_ns` and `timestamp_ms` are when the
    /// orderbook last changed a level of the book served, on the orderbook's
    /// clock, not when the reply was made. Public read.
    pub async fn get_market_depth(
        &self,
        asset_id: AssetIdentifier,
        limit: Option<i64>,
    ) -> anyhow::Result<MarketDepthSnapshot> {
        let mut url = self.base.join(&format!("marketdepth/{asset_id}"))?;
        if let Some(limit) = limit {
            url.query_pairs_mut()
                .append_pair("limit", &limit.to_string());
        }
        self.send_json(self.client.get(url)).await
    }

    /// One page of finalized public trades across every market, newest first
    /// (`GET /trades`). `page` is zero-based; `limit` defaults to 100 and is
    /// capped at 1,000 by the server. Public read.
    pub async fn get_trades(
        &self,
        page: Option<usize>,
        limit: Option<usize>,
    ) -> anyhow::Result<Vec<PublicTrade>> {
        let url = page_url(self.base.join("trades")?, page, limit);
        self.send_json(self.client.get(url)).await
    }

    /// [`Self::get_trades`] for one market (`GET /trades/{asset_id}`).
    pub async fn get_trades_for_asset(
        &self,
        asset_id: AssetIdentifier,
        page: Option<usize>,
        limit: Option<usize>,
    ) -> anyhow::Result<Vec<PublicTrade>> {
        let url = page_url(self.base.join(&format!("trades/{asset_id}"))?, page, limit);
        self.send_json(self.client.get(url)).await
    }

    /// Trade-derived position-basis estimates for `user_id`
    /// (`GET /positions/user/{user_id}/basis`), optionally one sub-account's.
    /// Not authoritative inventory: deposits, transfers, settlements and fees
    /// are not included. The rows are returned as JSON: their type,
    /// `PositionBasisResponse`, is not in the public message crates.
    pub async fn get_user_position_basis(
        &self,
        user_id: &str,
        sub_account: Option<u64>,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Vec<serde_json::Value>> {
        self.read_position_basis(
            &format!("positions/user/{user_id}/basis"),
            sub_account,
            user,
        )
        .await
    }

    /// [`Self::get_user_position_basis`] for one market
    /// (`GET /positions/user/{user_id}/basis/{asset_id}`).
    pub async fn get_user_position_basis_for_asset(
        &self,
        user_id: &str,
        asset_id: AssetIdentifier,
        sub_account: Option<u64>,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Vec<serde_json::Value>> {
        self.read_position_basis(
            &format!("positions/user/{user_id}/basis/{asset_id}"),
            sub_account,
            user,
        )
        .await
    }

    async fn read_position_basis(
        &self,
        path: &str,
        sub_account: Option<u64>,
        user: &dyn AccountSigner,
    ) -> anyhow::Result<Vec<serde_json::Value>> {
        let mut url = self.base.join(path)?;
        if let Some(sub_account) = sub_account {
            url.query_pairs_mut()
                .append_pair("sub_account", &sub_account.to_string());
        }
        let request = self.with_auth(self.client.get(url), user).await?;
        self.send_json(request).await
    }

    /// The best bid and ask of `asset_id`, then each change of them
    /// (`/marketdepth/top/{asset_id}`): parse each frame after the welcome as
    /// [`DepthTop`]. Its `book_timestamp_ns` is when the orderbook last changed
    /// a level of the book the top is read from. Public stream.
    pub async fn subscribe_market_depth_top(
        &self,
        asset_id: AssetIdentifier,
    ) -> anyhow::Result<<Self as TplusClient>::Stream> {
        self.connect_public_stream(&format!("marketdepth/top/{asset_id}"))
            .await
    }

    /// 24h ticker updates of `asset_id` (`/ticker/ws/{asset_id}`): parse each
    /// frame after the welcome as [`PublicTicker`]. Public stream.
    pub async fn subscribe_ticker(
        &self,
        asset_id: AssetIdentifier,
    ) -> anyhow::Result<<Self as TplusClient>::Stream> {
        self.connect_public_stream(&format!("ticker/ws/{asset_id}"))
            .await
    }

    /// 24h ticker updates of every market (`/tickers/ws`): parse each frame
    /// after the welcome as a `Vec<PublicTicker>` holding the markets that
    /// changed in that tick (not a snapshot of every market). Public stream.
    pub async fn subscribe_tickers(&self) -> anyhow::Result<<Self as TplusClient>::Stream> {
        self.connect_public_stream("tickers/ws").await
    }

    /// Finalized public trades of `asset_id` (`/trades/ws/{asset_id}`): parse
    /// each frame after the welcome as [`PublicTrade`]. Public stream; see
    /// [`TplusClient::subscribe_trades`] for every market.
    pub async fn subscribe_trades_for_asset(
        &self,
        asset_id: AssetIdentifier,
    ) -> anyhow::Result<<Self as TplusClient>::Stream> {
        self.connect_public_stream(&format!("trades/ws/{asset_id}"))
            .await
    }

    async fn get_json<T: DeserializeOwned>(&self, path: &str) -> anyhow::Result<T> {
        let url = self.base.join(path)?;
        self.send_json(self.client.get(url)).await
    }
}

/// `url` with the optional `page` and `limit` query parameters.
fn page_url(mut url: Url, page: Option<usize>, limit: Option<usize>) -> Url {
    {
        let mut params = url.query_pairs_mut();
        if let Some(page) = page {
            params.append_pair("page", &page.to_string());
        }
        if let Some(limit) = limit {
            params.append_pair("limit", &limit.to_string());
        }
    }
    // An empty `query_pairs_mut` still leaves a bare `?`.
    if url.query() == Some("") {
        url.set_query(None);
    }
    url
}
