//! The settings a clearing engine replica applies, through its unsigned `GET` routes.

mod cross_venue;
mod settings;

use crate::http::PublicHttp;
use url::Url;

/// Client for a clearing engine's operator port.
#[derive(Clone, Debug)]
pub struct ClearingEngineClient {
    http: PublicHttp,
}

impl ClearingEngineClient {
    pub fn new(base: Url) -> anyhow::Result<Self> {
        Ok(Self {
            http: PublicHttp::new(base)?,
        })
    }
}
