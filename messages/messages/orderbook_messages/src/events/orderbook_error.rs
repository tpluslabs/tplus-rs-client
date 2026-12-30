use serde::de::{self, DeserializeSeed, Deserializer, EnumAccess, VariantAccess, Visitor};
use serde::{Deserialize, Serialize};
use std::fmt;
use utoipa::ToSchema;

/// Structured reason for order creation, replacement, or cancellation failure, returned to the user via the API.
///
/// A reason this build does not know, added by a newer build, decodes as [`Self::Unknown`]:
/// add new reasons at the end, so each keeps its index.
#[messages_common::wire_codec]
#[derive(
    Clone,
    Debug,
    Serialize,
    ToSchema,
    PartialEq,
    strum_macros::FromRepr,
    strum_macros::IntoStaticStr,
)]
pub enum OrderFailureReason {
    /// JSON payload could not be parsed.
    #[musli(name = 0)]
    InvalidJson,
    /// The order ID exceeds the maximum allowed length.
    #[musli(name = 1)]
    OrderIdTooLong,
    /// An order with this ID already exists in the book. NB: only the ID collides, the existing order may be unrelated.
    #[musli(name = 2)]
    OrderIdAlreadyExists,
    /// The auth token is missing or does not match the signer.
    #[musli(name = 3)]
    InvalidAuthToken,
    /// The order was not found in the OMS or orderbook.
    #[musli(name = 4)]
    OrderNotFound,
    /// Margin requirements not met for this order.
    #[musli(name = 5)]
    InsufficientMargin,
    /// Insufficient spot inventory to place this order.
    #[musli(name = 6)]
    InsufficientInventory,
    /// Sub-account inventory not found for the given account index.
    #[musli(name = 7)]
    InventoryNotFound,
    /// Reduce-only order would increase position, not reduce it.
    #[musli(name = 8)]
    ReduceOnlyWouldIncrease,
    /// No response received from the orderbook within the deadline.
    #[musli(name = 9)]
    Timeout,
    /// The order was already cancelled before the orderbook processed it.
    #[musli(name = 10)]
    AlreadyCancelled,
    /// Market not configured or stopped.
    #[musli(name = 11)]
    InvalidBookConfiguration,
    /// The order parameters are structurally invalid (e.g. zero quantity, missing required fields).
    #[musli(name = 12)]
    InvalidOrder,
    /// Parent order validation failed.
    #[musli(name = 13)]
    InvalidParentOrder,
    /// Attached TP/SL line quantity exceeds remaining executable budget for the parent.
    #[musli(name = 14)]
    AttachedBracketQuantityExceedsRemaining,
    /// Post-only order would cross the spread.
    #[musli(name = 15)]
    WouldCross,
    /// The order's expiry timestamp has already passed.
    #[musli(name = 16)]
    Expired,
    /// An IOC or market order could not be filled (fully or partially, depending on order type).
    #[musli(name = 17)]
    CouldNotFill,
    /// Market orders cannot be replaced; cancel and re-create instead.
    #[musli(name = 18)]
    CantReplaceMarketOrder,
    /// The signer of the replace/cancel request does not match the original order's signer.
    #[musli(name = 19)]
    WrongAuthorization,
    /// An amendment was computed against an authorization revision the order has since moved
    /// off — a replace or another amendment landed first. The sender must re-read and retry.
    #[musli(name = 20)]
    StaleAuthorizationRevision,
    /// An amendment tried to raise the order's quantity. Amendments may only reduce: raising
    /// increases exposure, and an amend carries no new user signature to authorize it.
    #[musli(name = 21)]
    AmendWouldIncreaseQuantity,
    /// Cannot replace a trigger order with a non-trigger order, or vice versa.
    #[musli(name = 22)]
    InvalidTriggerCondition,
    /// Required `book_price_decimals`/`book_quantity_decimals` missing or mismatched.
    #[musli(name = 23)]
    MissingBookDecimals,
    /// A newer replace has already been applied.
    #[musli(name = 24)]
    RequestTooOld,
    /// An unexpected internal error occurred.
    #[musli(name = 25)]
    InternalError,
    /// An unknown error occurred, or a reason this build does not know.
    #[musli(name = 26, default)]
    Unknown,
    /// No sync book exists for the signer on this market
    #[musli(name = 27)]
    SyncBookNotFound,
    /// The sync order cannot settle on this market: its base asset is listed, so the market
    /// id names no single token and chain. Applies to sync quotes and sync takers.
    #[musli(name = 28)]
    InvalidSettlementRequest,
    /// The order type must spend the spot balance (sync takers: spot only).
    #[musli(name = 29)]
    SpotTradeRequired,
    /// The order type cannot carry a trigger (sync takers take liquidity immediately).
    #[musli(name = 30)]
    TriggerNotAllowed,
    /// The orderbook is still bootstrapping (waiting for CE snapshot) and cannot process the request yet.
    #[musli(name = 31)]
    ObNotReady,
    /// The sub-account may not take on risk right now. Reducing risk is still open to it.
    #[musli(name = 32)]
    RiskIncreaseForbidden,
    /// The user's withdrawals are suspended for a review, so their book is reduce-only as a
    /// whole, and this order would add exposure.
    #[musli(name = 33)]
    WithdrawalsSuspended,
    /// The margin buy would grow a long position beyond the room left under the asset's
    /// total open interest cap.
    #[musli(name = 34)]
    TotalOiLongCapReached,
    /// The margin sell would grow a short position beyond the room left under the asset's
    /// total open interest cap.
    #[musli(name = 35)]
    TotalOiShortCapReached,
    /// The resting order, or the quantity a replace or amend would leave resting, is worth
    /// less than the market's minimum order size in the quote asset.
    #[musli(name = 36)]
    OrderBelowMinimumSize,
    /// The sub-account already holds the most open orders it may hold in this market.
    #[musli(name = 37)]
    OpenOrderLimitReached,
    /// The parent order already has the most dormant child orders it may have.
    #[musli(name = 38)]
    ChildOrderLimitReached,
    /// The margin buy would grow a long position beyond the room left under the asset's
    /// spot OI cap.
    #[musli(name = 39)]
    SpotOiLongCapReached,
    /// The margin sell would grow a short position beyond the room left under the asset's
    /// spot OI cap.
    #[musli(name = 40)]
    SpotOiShortCapReached,
    /// The asset's price state is warm-up: only post-only orders are accepted.
    #[musli(name = 41)]
    MarketWarmingUp,
    /// The asset's price state is Degraded: a margin order must reduce a position, and a
    /// trading account with a liability may only sell spot it holds.
    #[musli(name = 42)]
    MarketDegraded,
    /// The asset's price state is circuit breaker: no order is accepted in the asset.
    #[musli(name = 43)]
    MarketCircuitBreaker,
}

impl OrderFailureReason {
    /// The reason named `name`, or at `index` in declaration order; [`Self::Unknown`] for
    /// one this build does not know.
    fn from_variant(variant: VariantId<'_>) -> Self {
        let known = match variant {
            VariantId::Index(index) => usize::try_from(index).ok().and_then(Self::from_repr),
            VariantId::Name(name) => (0..)
                .map_while(Self::from_repr)
                .find(|reason| <&'static str>::from(reason) == name),
        };
        known.unwrap_or(Self::Unknown)
    }
}

/// How a format names an enum variant: by name (JSON) or by index (bitcode, bincode).
enum VariantId<'a> {
    Index(u64),
    Name(&'a str),
}

impl<'de> Deserialize<'de> for OrderFailureReason {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // The variant list only feeds "unknown variant" errors, which this never raises.
        deserializer.deserialize_enum("OrderFailureReason", &[], ReasonVisitor)
    }
}

struct ReasonVisitor;

impl<'de> Visitor<'de> for ReasonVisitor {
    type Value = OrderFailureReason;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an order failure reason")
    }

    fn visit_enum<A: EnumAccess<'de>>(self, data: A) -> Result<Self::Value, A::Error> {
        let (reason, variant) = data.variant_seed(ReasonIdSeed)?;
        variant.unit_variant()?;
        Ok(reason)
    }
}

/// Reads the variant identifier straight into the reason it names.
struct ReasonIdSeed;

impl<'de> DeserializeSeed<'de> for ReasonIdSeed {
    type Value = OrderFailureReason;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_identifier(self)
    }
}

impl<'de> Visitor<'de> for ReasonIdSeed {
    type Value = OrderFailureReason;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an order failure reason name or index")
    }

    fn visit_u64<E: de::Error>(self, index: u64) -> Result<Self::Value, E> {
        Ok(OrderFailureReason::from_variant(VariantId::Index(index)))
    }

    fn visit_str<E: de::Error>(self, name: &str) -> Result<Self::Value, E> {
        Ok(OrderFailureReason::from_variant(VariantId::Name(name)))
    }

    fn visit_bytes<E: de::Error>(self, name: &[u8]) -> Result<Self::Value, E> {
        Ok(std::str::from_utf8(name)
            .map(|name| OrderFailureReason::from_variant(VariantId::Name(name)))
            .unwrap_or(OrderFailureReason::Unknown))
    }
}

impl fmt::Display for OrderFailureReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OrderFailureReason::InvalidJson => write!(f, "Invalid JSON"),
            OrderFailureReason::OrderIdTooLong => write!(f, "Order ID too long"),
            OrderFailureReason::OrderIdAlreadyExists => {
                write!(f, "An order with this ID already exists in the book")
            }
            OrderFailureReason::InvalidAuthToken => write!(f, "Invalid or missing auth token"),
            OrderFailureReason::OrderNotFound => write!(f, "Order not found"),
            OrderFailureReason::InsufficientMargin => write!(f, "Insufficient margin"),
            OrderFailureReason::InsufficientInventory => write!(f, "Insufficient inventory"),
            OrderFailureReason::InventoryNotFound => write!(f, "Inventory not found"),
            OrderFailureReason::ReduceOnlyWouldIncrease => {
                write!(f, "Reduce-only order would increase position")
            }
            OrderFailureReason::Timeout => write!(f, "Timeout"),
            OrderFailureReason::AlreadyCancelled => write!(f, "Already cancelled"),
            OrderFailureReason::InvalidBookConfiguration => {
                write!(f, "Invalid book configuration")
            }
            OrderFailureReason::InvalidOrder => write!(f, "Invalid order"),
            OrderFailureReason::InvalidParentOrder => write!(f, "Invalid parent order"),
            OrderFailureReason::AttachedBracketQuantityExceedsRemaining => write!(
                f,
                "Attached TP/SL quantity exceeds remaining executable budget for the parent"
            ),
            OrderFailureReason::WouldCross => write!(f, "Order would cross"),
            OrderFailureReason::Expired => write!(f, "Order expired"),
            OrderFailureReason::CouldNotFill => write!(f, "Could not fill order"),
            OrderFailureReason::CantReplaceMarketOrder => write!(f, "Cannot replace market order"),
            OrderFailureReason::WrongAuthorization => write!(f, "Wrong authorization"),
            OrderFailureReason::StaleAuthorizationRevision => {
                write!(f, "Stale authorization revision")
            }
            OrderFailureReason::AmendWouldIncreaseQuantity => {
                write!(f, "Amend would increase quantity")
            }
            OrderFailureReason::InvalidTriggerCondition => write!(f, "Invalid trigger condition"),
            OrderFailureReason::MissingBookDecimals => {
                write!(f, "Missing book price or quantity decimals")
            }
            OrderFailureReason::RequestTooOld => write!(f, "Request too old"),
            OrderFailureReason::InternalError => write!(f, "Internal error"),
            OrderFailureReason::Unknown => write!(f, "Unknown error"),
            OrderFailureReason::RiskIncreaseForbidden => {
                write!(f, "Sub-account may not take on risk right now")
            }
            OrderFailureReason::WithdrawalsSuspended => write!(
                f,
                "Withdrawals are suspended for this user; only orders that reduce a position are accepted"
            ),
            OrderFailureReason::TotalOiLongCapReached => write!(
                f,
                "Total open interest cap reached on the long side of this market"
            ),
            OrderFailureReason::TotalOiShortCapReached => write!(
                f,
                "Total open interest cap reached on the short side of this market"
            ),
            OrderFailureReason::OrderBelowMinimumSize => {
                write!(f, "The order is worth less than the minimum order size")
            }
            OrderFailureReason::OpenOrderLimitReached => {
                write!(f, "Open order limit reached for this sub-account in this market")
            }
            OrderFailureReason::ChildOrderLimitReached => {
                write!(f, "Child order limit reached for this parent order")
            }
            OrderFailureReason::SpotOiLongCapReached => write!(
                f,
                "Spot OI cap reached on the long side of this market"
            ),
            OrderFailureReason::SpotOiShortCapReached => write!(
                f,
                "Spot OI cap reached on the short side of this market"
            ),
            OrderFailureReason::MarketWarmingUp => write!(
                f,
                "The asset's oracle price is warming up; only post-only orders are accepted"
            ),
            OrderFailureReason::MarketDegraded => write!(
                f,
                "The asset's oracle price is stale; a margin order must reduce a position, and an \
                 account with a liability may only sell spot it holds"
            ),
            OrderFailureReason::MarketCircuitBreaker => write!(
                f,
                "The asset is in circuit breaker; no order is accepted in it"
            ),
            OrderFailureReason::SyncBookNotFound => {
                write!(f, "No sync book exists for this signer on this market")
            }
            OrderFailureReason::InvalidSettlementRequest => {
                write!(f, "Sync quotes and sync taker orders require a token market")
            }
            OrderFailureReason::SpotTradeRequired => {
                write!(f, "This order type must spend the spot balance")
            }
            OrderFailureReason::TriggerNotAllowed => {
                write!(f, "This order type cannot carry a trigger")
            }
            OrderFailureReason::ObNotReady => {
                write!(f, "Orderbook is bootstrapping; retry shortly")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reasons as they stood before the price state reasons were added.
    #[messages_common::wire_codec(encode)]
    #[derive(Clone, Copy, Debug, Serialize)]
    enum ReasonBeforePriceStates {
        #[musli(name = 0)]
        InvalidJson,
        #[musli(name = 1)]
        OrderIdTooLong,
        #[musli(name = 2)]
        OrderIdAlreadyExists,
        #[musli(name = 3)]
        InvalidAuthToken,
        #[musli(name = 4)]
        OrderNotFound,
        #[musli(name = 5)]
        InsufficientMargin,
        #[musli(name = 6)]
        InsufficientInventory,
        #[musli(name = 7)]
        InventoryNotFound,
        #[musli(name = 8)]
        ReduceOnlyWouldIncrease,
        #[musli(name = 9)]
        Timeout,
        #[musli(name = 10)]
        AlreadyCancelled,
        #[musli(name = 11)]
        InvalidBookConfiguration,
        #[musli(name = 12)]
        InvalidOrder,
        #[musli(name = 13)]
        InvalidParentOrder,
        #[musli(name = 14)]
        AttachedBracketQuantityExceedsRemaining,
        #[musli(name = 15)]
        WouldCross,
        #[musli(name = 16)]
        Expired,
        #[musli(name = 17)]
        CouldNotFill,
        #[musli(name = 18)]
        CantReplaceMarketOrder,
        #[musli(name = 19)]
        WrongAuthorization,
        #[musli(name = 20)]
        StaleAuthorizationRevision,
        #[musli(name = 21)]
        AmendWouldIncreaseQuantity,
        #[musli(name = 22)]
        InvalidTriggerCondition,
        #[musli(name = 23)]
        MissingBookDecimals,
        #[musli(name = 24)]
        RequestTooOld,
        #[musli(name = 25)]
        InternalError,
        #[musli(name = 26)]
        Unknown,
        #[musli(name = 27)]
        SyncBookNotFound,
        #[musli(name = 28)]
        InvalidSettlementRequest,
        #[musli(name = 29)]
        SpotTradeRequired,
        #[musli(name = 30)]
        TriggerNotAllowed,
        #[musli(name = 31)]
        ObNotReady,
        #[musli(name = 32)]
        RiskIncreaseForbidden,
        #[musli(name = 33)]
        WithdrawalsSuspended,
        #[musli(name = 34)]
        TotalOiLongCapReached,
        #[musli(name = 35)]
        TotalOiShortCapReached,
        #[musli(name = 36)]
        OrderBelowMinimumSize,
        #[musli(name = 37)]
        OpenOrderLimitReached,
        #[musli(name = 38)]
        ChildOrderLimitReached,
        #[musli(name = 39)]
        SpotOiLongCapReached,
        #[musli(name = 40)]
        SpotOiShortCapReached,
    }

    /// A reason of a newer build: the variant at `index`, named `name`.
    struct ReasonFromNewerBuild {
        index: u32,
        name: &'static str,
    }

    impl Serialize for ReasonFromNewerBuild {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            serializer.serialize_unit_variant("OrderFailureReason", self.index, self.name)
        }
    }

    /// One past the last reason of this build, where the next reason is added.
    const NEXT_REASON: u32 = OrderFailureReason::MarketCircuitBreaker as u32 + 1;

    #[test]
    fn every_reason_decodes_as_itself() {
        let reasons: Vec<_> = (0..).map_while(OrderFailureReason::from_repr).collect();
        assert_eq!(reasons.len(), NEXT_REASON as usize);
        for reason in reasons {
            let json = serde_json::to_string(&reason).expect("encode");
            let decoded: OrderFailureReason = serde_json::from_str(&json).expect("decode");
            assert_eq!(decoded, reason, "json {json}");
            let bytes = messages_common::musli_wire::to_vec(&reason).expect("encode");
            let decoded: OrderFailureReason =
                messages_common::musli_wire::from_slice(&bytes).expect("decode");
            assert_eq!(decoded, reason);
            let bytes = bincode::serialize(&reason).expect("encode");
            let decoded: OrderFailureReason = bincode::deserialize(&bytes).expect("decode");
            assert_eq!(decoded, reason);
        }
    }

    #[test]
    fn a_reason_this_build_does_not_know_decodes_as_unknown_in_json() {
        let newer = ReasonFromNewerBuild {
            index: NEXT_REASON,
            name: "SomeReasonAddedLater",
        };
        let json = serde_json::to_string(&newer).expect("encode");
        let decoded: OrderFailureReason = serde_json::from_str(&json).expect("decode");
        assert_eq!(decoded, OrderFailureReason::Unknown);
        let decoded: Option<OrderFailureReason> =
            serde_json::from_str(r#""WouldCross""#).expect("decode");
        assert_eq!(decoded, Some(OrderFailureReason::WouldCross));
    }

    #[test]
    fn a_reason_this_build_does_not_know_decodes_as_unknown_in_musli() {
        #[messages_common::wire_codec(encode)]
        enum FutureReasons {
            #[musli(name = 44)]
            Next,
            #[musli(name = 45)]
            NextPlusOne,
            #[musli(name = 255)]
            FarFuture,
        }
        assert_eq!(NEXT_REASON, 44);
        for newer in [
            FutureReasons::Next,
            FutureReasons::NextPlusOne,
            FutureReasons::FarFuture,
        ] {
            let bytes = messages_common::musli_wire::to_vec(&newer).expect("encode");
            let decoded: OrderFailureReason =
                messages_common::musli_wire::from_slice(&bytes).expect("decode");
            assert_eq!(decoded, OrderFailureReason::Unknown);
        }
        let bytes =
            messages_common::musli_wire::to_vec(&OrderFailureReason::WouldCross).expect("encode");
        let decoded: OrderFailureReason =
            messages_common::musli_wire::from_slice(&bytes).expect("decode");
        assert_eq!(decoded, OrderFailureReason::WouldCross);
    }

    #[test]
    fn price_state_reasons_leave_existing_reason_encoding_unchanged() {
        use ReasonBeforePriceStates::*;
        let before = [
            InvalidJson,
            OrderIdTooLong,
            OrderIdAlreadyExists,
            InvalidAuthToken,
            OrderNotFound,
            InsufficientMargin,
            InsufficientInventory,
            InventoryNotFound,
            ReduceOnlyWouldIncrease,
            Timeout,
            AlreadyCancelled,
            InvalidBookConfiguration,
            InvalidOrder,
            InvalidParentOrder,
            AttachedBracketQuantityExceedsRemaining,
            WouldCross,
            Expired,
            CouldNotFill,
            CantReplaceMarketOrder,
            WrongAuthorization,
            StaleAuthorizationRevision,
            AmendWouldIncreaseQuantity,
            InvalidTriggerCondition,
            MissingBookDecimals,
            RequestTooOld,
            InternalError,
            Unknown,
            SyncBookNotFound,
            InvalidSettlementRequest,
            SpotTradeRequired,
            TriggerNotAllowed,
            ObNotReady,
            RiskIncreaseForbidden,
            WithdrawalsSuspended,
            TotalOiLongCapReached,
            TotalOiShortCapReached,
            OrderBelowMinimumSize,
            OpenOrderLimitReached,
            ChildOrderLimitReached,
            SpotOiLongCapReached,
            SpotOiShortCapReached,
        ];
        for old in before {
            let bytes = messages_common::musli_wire::to_vec(&old).expect("encode");
            let decoded: OrderFailureReason =
                messages_common::musli_wire::from_slice(&bytes).expect("decode");
            assert_eq!(format!("{decoded:?}"), format!("{old:?}"));
        }
    }
}
