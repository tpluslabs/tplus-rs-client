use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Market order specific quantity
#[messages_common::wire_codec]
#[derive(Debug, PartialEq, Eq, Clone, Copy, Serialize, Deserialize, ToSchema)]
pub enum MarketQuantity {
    /// Buy or Sell a given `quantity` of an asset
    /// For Buys, `max_sellable_amount` is the maximal amount of QUOTE_ASSET (USD) paid to execute the order
    ///
    /// - quantity is in `book_quantity_decimals`
    /// - max_sellable_amount is in `book_price_decimals`
    #[musli(name = 0)]
    BaseAsset {
        #[musli(name = 0)]
        quantity: u64,
        #[musli(name = 1, default, skip_encoding_if = Option::is_none)]
        #[schema(required)]
        max_sellable_amount: Option<u64>,
    },
    /// Buy or Sell a given `amount` of an asset (which is quote quantity)
    /// For Sells, `max_sellable_quantity` is the maximal amount of BASE_ASSET paid to execute the order
    ///
    /// - quantity is in `book_price_decimals`
    /// - max_sellable_quantity is in `book_quantity_decimals`
    #[musli(name = 1)]
    QuoteAsset {
        #[musli(name = 0)]
        quantity: u64,
        #[musli(name = 1, default, skip_encoding_if = Option::is_none)]
        #[schema(required)]
        max_sellable_quantity: Option<u64>,
    },
}
