//! The public market-data WebSockets, read as typed frames.
//!
//! Every such socket sends a [`WsWelcome`] first, then bare JSON payloads of one type
//! each (no envelope): a [`PublicTrade`] per trade, a [`DepthUpdate`] per depth change, a
//! [`DepthTop`] per change of the best prices, a [`PublicTimebar`] per closed bar, a
//! [`PublicTicker`] per ticker change, or a `Vec<PublicTicker>` of the markets that
//! changed in a tick. The server closes with `1013 resync_required` when the reader lags,
//! and a per-market socket with `1000 market_delisted` when its market is delisted.

use crate::TplusClient;
use crate::market_data::{DepthTop, PublicTicker, PublicTimebar, PublicTrade};
use crate::ws::TplusWsClient;
use futures::SinkExt;
use futures_util::StreamExt;
use orderbook_messages::asset_index::AssetIdentifier;
use orderbook_messages::events::JsonPriceLevelUpdated;
use orderbook_messages::market_data::MarketDepthSnapshot;
use serde::Deserialize;
use serde::de::{DeserializeOwned, Deserializer, Error as _};
use shared_messages::WsWelcome;
use std::marker::PhantomData;
use tokio_tungstenite::tungstenite::Message;

/// One frame of a market-data socket, decoded.
#[derive(Debug, Clone)]
pub enum MarketDataMessage<T> {
    /// The first frame: the channel the socket is subscribed to.
    Welcome(WsWelcome),
    /// A payload of the socket's channel.
    Data(T),
    /// A ping from the server, with its payload. It is already answered.
    Ping(Vec<u8>),
    /// The server closed the socket: `1013` (`resync_required`) when the reader fell
    /// behind, `1000` (`market_delisted`) when a per-market socket's market was
    /// delisted. The last message; reconnect to read on.
    Closed { code: u16, reason: String },
    /// A text frame this client cannot decode, such as one of a newer server. It is
    /// handed out unchanged. On a depth socket it may be a change this client failed to
    /// read: the depth held is no longer known whole, so read it again (reconnect).
    Unknown(String),
}

/// A frame of [`TplusWsClient::connect_market_depth_from_snapshot`].
#[derive(Debug, Clone)]
pub enum DepthUpdate {
    /// The whole depth, to hold in place of any held before (`"snapshot": true`): the
    /// first frame after the welcome, and every replacement of the book.
    Snapshot(MarketDepthSnapshot),
    /// Changed levels numbered the depth's `sequence_number` plus one or, with no levels
    /// at the depth's own number, a change of `stale` alone. Any other number means a
    /// change was lost: read the depth again.
    Diff(JsonPriceLevelUpdated),
}

impl<'de> Deserialize<'de> for DepthUpdate {
    // Both frames carry `bids`, `asks` and `sequence_number`: only the `snapshot` key
    // tells them apart, so an untagged derive would take every frame for the first.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        if value.get("snapshot").and_then(serde_json::Value::as_bool) == Some(true) {
            MarketDepthSnapshot::deserialize(value)
                .map(Self::Snapshot)
                .map_err(D::Error::custom)
        } else {
            JsonPriceLevelUpdated::deserialize(value)
                .map(Self::Diff)
                .map_err(D::Error::custom)
        }
    }
}

/// An open market-data socket whose frames are read as `T`.
pub struct MarketDataSocket<T> {
    socket: <TplusWsClient as TplusClient>::Stream,
    closed: bool,
    payload: PhantomData<fn() -> T>,
}

impl<T: DeserializeOwned> MarketDataSocket<T> {
    /// Read `socket`, a market-data socket opened by one of the client's raw
    /// `subscribe_*` methods, as frames of `T`.
    pub fn new(socket: <TplusWsClient as TplusClient>::Stream) -> Self {
        Self {
            socket,
            closed: false,
            payload: PhantomData,
        }
    }

    /// The next frame. A server ping is answered before it is handed out as
    /// [`MarketDataMessage::Ping`]. `None` after [`MarketDataMessage::Closed`], or once the
    /// connection ended without a close frame.
    pub async fn next_message(&mut self) -> Option<anyhow::Result<MarketDataMessage<T>>> {
        if self.closed {
            return None;
        }
        while let Some(message) = self.socket.next().await {
            let message = match message {
                Ok(message) => message,
                Err(error) => return Some(Err(error.into())),
            };
            match message {
                Message::Text(text) => return Some(Ok(decode(text.as_str()))),
                Message::Ping(payload) => {
                    // Tungstenite queued the pong on reading the ping; send it now.
                    if let Err(error) = self.socket.flush().await {
                        return Some(Err(error.into()));
                    }
                    return Some(Ok(MarketDataMessage::Ping(payload.to_vec())));
                }
                Message::Close(frame) => {
                    self.closed = true;
                    let (code, reason) = frame
                        .map(|frame| (u16::from(frame.code), frame.reason.to_string()))
                        .unwrap_or((1005, String::new()));
                    return Some(Ok(MarketDataMessage::Closed { code, reason }));
                }
                _ => {}
            }
        }
        self.closed = true;
        None
    }

    /// The underlying WebSocket, to send a frame of one's own (a ping, a close).
    pub fn get_mut(&mut self) -> &mut <TplusWsClient as TplusClient>::Stream {
        &mut self.socket
    }
}

fn decode<T: DeserializeOwned>(text: &str) -> MarketDataMessage<T> {
    if let Ok(welcome) = serde_json::from_str::<WsWelcome>(text) {
        return MarketDataMessage::Welcome(welcome);
    }
    match serde_json::from_str::<T>(text) {
        Ok(payload) => MarketDataMessage::Data(payload),
        Err(error) => {
            tracing::debug!(%error, "no typed decoding for a market-data frame");
            MarketDataMessage::Unknown(text.to_string())
        }
    }
}

impl TplusWsClient {
    /// Finalized public trades of every market (`/trades/ws`), typed.
    pub async fn connect_trades(&self) -> anyhow::Result<MarketDataSocket<PublicTrade>> {
        Ok(MarketDataSocket::new(self.subscribe_trades().await?))
    }

    /// Finalized public trades of `asset_id` (`/trades/ws/{asset_id}`), typed.
    pub async fn connect_trades_for_asset(
        &self,
        asset_id: AssetIdentifier,
    ) -> anyhow::Result<MarketDataSocket<PublicTrade>> {
        Ok(MarketDataSocket::new(
            self.subscribe_trades_for_asset(asset_id).await?,
        ))
    }

    /// The depth changes of `asset_id` (`/marketdepth/diff/{asset_id}`), typed. The depth
    /// to apply them to is read over REST; [`Self::connect_market_depth_from_snapshot`]
    /// sends it on the socket instead. A `reset` diff replaces the depth: drop every level
    /// and read it again.
    pub async fn connect_market_depth(
        &self,
        asset_id: AssetIdentifier,
    ) -> anyhow::Result<MarketDataSocket<JsonPriceLevelUpdated>> {
        Ok(MarketDataSocket::new(
            self.subscribe_market_depth(asset_id).await?,
        ))
    }

    /// The depth of `asset_id` started from its snapshot
    /// (`/marketdepth/diff/{asset_id}?snapshot=true`), typed: after the welcome, a
    /// [`DepthUpdate::Snapshot`], then [`DepthUpdate::Diff`]s as
    /// [`TplusClient::subscribe_market_depth_from_snapshot`] describes. A market with no
    /// book yet starts with an empty stale snapshot numbered 0, and its first book comes
    /// as a new snapshot.
    pub async fn connect_market_depth_from_snapshot(
        &self,
        asset_id: AssetIdentifier,
    ) -> anyhow::Result<MarketDataSocket<DepthUpdate>> {
        Ok(MarketDataSocket::new(
            self.subscribe_market_depth_from_snapshot(asset_id).await?,
        ))
    }

    /// The best bid and ask of `asset_id`, then each change of them
    /// (`/marketdepth/top/{asset_id}`), typed.
    pub async fn connect_market_depth_top(
        &self,
        asset_id: AssetIdentifier,
    ) -> anyhow::Result<MarketDataSocket<DepthTop>> {
        Ok(MarketDataSocket::new(
            self.subscribe_market_depth_top(asset_id).await?,
        ))
    }

    /// Each bar of `asset_id` as it closes (`/klines/diff/{asset_id}`), typed.
    pub async fn connect_klines(
        &self,
        asset_id: AssetIdentifier,
    ) -> anyhow::Result<MarketDataSocket<PublicTimebar>> {
        Ok(MarketDataSocket::new(
            self.subscribe_klines(asset_id).await?,
        ))
    }

    /// 24h ticker updates of `asset_id` (`/ticker/ws/{asset_id}`), typed.
    pub async fn connect_ticker(
        &self,
        asset_id: AssetIdentifier,
    ) -> anyhow::Result<MarketDataSocket<PublicTicker>> {
        Ok(MarketDataSocket::new(
            self.subscribe_ticker(asset_id).await?,
        ))
    }

    /// 24h ticker updates of every market (`/tickers/ws`), typed: each frame holds the
    /// markets that changed in that tick, in no order.
    pub async fn connect_tickers(&self) -> anyhow::Result<MarketDataSocket<Vec<PublicTicker>>> {
        Ok(MarketDataSocket::new(self.subscribe_tickers().await?))
    }
}
