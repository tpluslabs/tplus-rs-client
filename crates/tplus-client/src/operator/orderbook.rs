use crate::http::PublicHttp;
use serde_json::Value;
use url::Url;

/// Client for an orderbook's operator port.
#[derive(Clone, Debug)]
pub struct OrderbookOperatorClient {
    http: PublicHttp,
}

impl OrderbookOperatorClient {
    pub fn new(base: Url) -> anyhow::Result<Self> {
        Ok(Self {
            http: PublicHttp::new(base)?,
        })
    }

    /// The orderbook's own whitelist, blacklist, fee tiers and taker speed bump in force.
    pub async fn get_book_settings(&self) -> anyhow::Result<Value> {
        self.http.get_json("admin/book-settings").await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::tests::mock_public_get;
    use serde_json::json;

    #[tokio::test]
    async fn test_get_book_settings_path_and_value() {
        let body = json!({"taker_speed_bump_ns": 0});
        let (_server, base) = mock_public_get("/admin/book-settings", body.clone()).await;
        let client = OrderbookOperatorClient::new(base).expect("a plain HTTP client builds");
        assert_eq!(
            client
                .get_book_settings()
                .await
                .expect("the mock answers the read"),
            body
        );
    }
}
