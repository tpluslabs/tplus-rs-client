use super::ClearingEngineClient;
use alloy_primitives::U256;
use orderbook_messages::XmVenueClass;
use orderbook_messages::operator_settings::{VenueLimit, XmAllowlistMembership};
use orderbook_messages::user::UserPublicKey;

impl ClearingEngineClient {
    /// The limit the (user, venue) pair is on, or would be created with, in 1e18 units.
    pub async fn get_venue_limit(&self, venue: u64, user: UserPublicKey) -> anyhow::Result<U256> {
        let response: VenueLimit = self
            .http
            .get_json(&format!("xm/venue-limit/{venue}/{user}"))
            .await?;
        Ok(response.limit)
    }

    /// Whether the risk council's allowlist for the venue admits `user`.
    pub async fn is_xm_user_allowed(
        &self,
        venue_class: XmVenueClass,
        venue: u64,
        user: UserPublicKey,
    ) -> anyhow::Result<bool> {
        let path = format!("xm/user-allowlist/{venue_class}/{venue}/{user}");
        let response: XmAllowlistMembership = self.http.get_json(&path).await?;
        Ok(response.allowed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::tests::mock_public_get;
    use serde_json::json;

    const USER: UserPublicKey = UserPublicKey([4; 32]);

    #[tokio::test]
    async fn test_get_venue_limit_path_and_value() {
        let (_server, base) = mock_public_get(
            &format!("/xm/venue-limit/5/{USER}"),
            json!({"limit": "250000000000000000000"}),
        )
        .await;
        let client = ClearingEngineClient::new(base).expect("a plain HTTP client builds");
        assert_eq!(
            client
                .get_venue_limit(5, USER)
                .await
                .expect("the mock answers the read"),
            U256::from(250_000_000_000_000_000_000u128)
        );
    }

    #[tokio::test]
    async fn test_is_xm_user_allowed_path_and_value() {
        let (_server, base) = mock_public_get(
            &format!("/xm/user-allowlist/cex/5/{USER}"),
            json!({"allowed": true}),
        )
        .await;
        let client = ClearingEngineClient::new(base).expect("a plain HTTP client builds");
        assert!(
            client
                .is_xm_user_allowed(XmVenueClass::Cex, 5, USER)
                .await
                .expect("the mock answers the read")
        );
    }
}
