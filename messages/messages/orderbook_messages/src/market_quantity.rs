use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Market order specific quantity
#[derive(Debug, PartialEq, Eq, Clone, Copy, Serialize, Deserialize, ToSchema)]
pub enum MarketQuantity {
    /// Buy or Sell a given `quantity` of an asset
    /// For Buys, `max_sellable_amount` is the maximal amount of QUOTE_ASSET (USD) paid to execute the order
    ///
    /// - quantity is in `book_quantity_decimals`
    /// - max_sellable_amount is in `book_price_decimals`
    BaseAsset {
        quantity: u64,
        #[schema(required)]
        max_sellable_amount: Option<u64>,
    },
    /// Buy or Sell a given `amount` of an asset (which is quote quantity)
    /// For Sells, `max_sellable_quantity` is the maximal amount of BASE_ASSET paid to execute the order
    ///
    /// - quantity is in `book_price_decimals`
    /// - max_sellable_quantity is in `book_quantity_decimals`
    QuoteAsset {
        quantity: u64,
        #[schema(required)]
        max_sellable_quantity: Option<u64>,
    },
}
