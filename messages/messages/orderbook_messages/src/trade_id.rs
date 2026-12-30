use derive_more::Display;
use serde::{Deserialize, Serialize};

#[messages_common::wire_codec(transparent)]
#[derive(
    Clone, Copy, Display, Debug, Hash, Serialize, Deserialize, PartialEq, Eq, Ord, PartialOrd,
)]
pub struct TradeId(u64);

impl TradeId {
    #[inline]
    pub fn new(trade_id: u64) -> Self {
        Self(trade_id)
    }

    #[inline]
    pub fn inner(&self) -> u64 {
        self.0
    }
}

impl From<u64> for TradeId {
    fn from(value: u64) -> TradeId {
        TradeId::new(value)
    }
}
