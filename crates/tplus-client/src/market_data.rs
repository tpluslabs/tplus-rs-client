//! REST reads against the `market-data-service`, not the OMS base URL.

use crate::TplusClient;
use crate::rest_error::RestError;
use crate::signer::AccountSigner;
use crate::ws::TplusWsClient;
use orderbook_messages::asset_index::AssetIdentifier;
use orderbook_messages::market_data::{MarketDepthSnapshot, TimebarQuery};
use orderbook_messages::open_interest::OpenInterestResponse;
use orderbook_messages::sub_account::SubAccountNamesResponse;
use orderbook_messages::user::UserPublicKey;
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

impl TplusWsClient {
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

        let response = self.send(self.client.get(url.clone())).await?;
        let status = response.status();
        let text = response.text().await?;
        if !status.is_success() {
            return Err(RestError::from_response(status, &text).into());
        }

        serde_json::from_str(&text)
            .map_err(|err| anyhow::anyhow!("Failed to parse klines page: {err}. Raw: {text}"))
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
        self.read_json(request, "sub-account names").await
    }

    /// 24h ticker for `asset_id`. Its `book_timestamp_ns` is when the orderbook
    /// last changed a level of the book its best bid and ask are read from.
    /// Public read.
    pub async fn get_ticker(&self, asset_id: AssetIdentifier) -> anyhow::Result<PublicTicker> {
        self.get_json(&format!("ticker/{}", asset_id), "ticker")
            .await
    }

    /// 24h tickers for every market. Public read.
    pub async fn get_tickers(&self) -> anyhow::Result<Vec<PublicTicker>> {
        self.get_json("tickers", "tickers").await
    }

    /// Open interest for `asset_id`, `None` until the market first reports it. Public read.
    pub async fn get_open_interest(
        &self,
        asset_id: AssetIdentifier,
    ) -> anyhow::Result<OpenInterestResponse> {
        self.get_json(&format!("openinterest/{}", asset_id), "open interest")
            .await
    }

    /// Open interest for every market. Public read.
    pub async fn get_all_open_interest(&self) -> anyhow::Result<Vec<OpenInterestResponse>> {
        self.get_json("openinterest", "open interest").await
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
        self.get_json(
            &format!("internal/syncdepth/{asset_id}/{mm_pubkey}"),
            "sync book depth",
        )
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
        self.read_json(self.client.get(url), "market depth").await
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
        self.read_json(self.client.get(url), "trades").await
    }

    /// [`Self::get_trades`] for one market (`GET /trades/{asset_id}`).
    pub async fn get_trades_for_asset(
        &self,
        asset_id: AssetIdentifier,
        page: Option<usize>,
        limit: Option<usize>,
    ) -> anyhow::Result<Vec<PublicTrade>> {
        let url = page_url(self.base.join(&format!("trades/{asset_id}"))?, page, limit);
        self.read_json(self.client.get(url), "trades").await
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
        self.read_json(request, "position basis").await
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

    async fn get_json<T: DeserializeOwned>(&self, path: &str, what: &str) -> anyhow::Result<T> {
        let url = self.base.join(path)?;
        self.read_json(self.client.get(url), what).await
    }

    async fn read_json<T: DeserializeOwned>(
        &self,
        request: reqwest::RequestBuilder,
        what: &str,
    ) -> anyhow::Result<T> {
        let response = self.send(request).await?;
        let status = response.status();
        let text = response.text().await?;
        if !status.is_success() {
            return Err(RestError::from_response(status, &text).into());
        }

        serde_json::from_str(&text)
            .map_err(|err| anyhow::anyhow!("Failed to parse {what}: {err}. Raw: {text}"))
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
