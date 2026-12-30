use crate::DEFAULT_CROSS_MARGIN;
use serde::{Deserialize, Serialize};
use std::num::NonZeroU64;
use utoipa::ToSchema;

#[messages_common::wire_codec(transparent)]
#[derive(
    Serialize, Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, ToSchema, Hash,
)]
pub struct AccountIndex(u64);

impl Default for AccountIndex {
    fn default() -> Self {
        Self::MARGIN
    }
}

impl AccountIndex {
    pub const MAIN: Self = Self(0);
    pub const MARGIN: Self = Self(DEFAULT_CROSS_MARGIN);

    pub fn new(idx: u64) -> Self {
        Self(idx)
    }

    pub fn inner(&self) -> u64 {
        self.0
    }
}

/// Trading account number, 1 or more. Account 0 is the Funding account, which does not trade.
#[messages_common::wire_codec(transparent)]
#[derive(
    Serialize, Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash, ToSchema,
)]
#[serde(transparent)]
#[schema(value_type = u64, minimum = 1)]
pub struct TradingAccountIndex(NonZeroU64);

impl TradingAccountIndex {
    pub const DEFAULT: Self = Self(NonZeroU64::MIN);

    pub fn new(index: u64) -> anyhow::Result<Self> {
        NonZeroU64::new(index)
            .map(Self)
            .ok_or_else(|| anyhow::anyhow!("account zero is the Funding account and cannot trade"))
    }

    pub const fn inner(self) -> u64 {
        self.0.get()
    }
}

impl TryFrom<AccountIndex> for TradingAccountIndex {
    type Error = anyhow::Error;

    fn try_from(index: AccountIndex) -> Result<Self, Self::Error> {
        Self::new(index.inner())
    }
}

impl From<TradingAccountIndex> for AccountIndex {
    fn from(index: TradingAccountIndex) -> Self {
        Self::new(index.inner())
    }
}
