//! Public response models for `GET /inventory/user/{user_id}`.
//!
//! The OMS deliberately serves human-readable, string-encoded decimal
//! balances rather than its internal fixed-point
//! [`orderbook_messages::UserInventory`] state. These types are also consumed
//! by the OMS producer so the public response has one source of truth.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use utoipa::ToSchema;

#[messages_common::response_schema_fields]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct MarginPositionSideJson {
    /// Amount of the asset owned (the credit side of the ledger), in human-readable
    /// units. `null` if the raw value cannot be represented as a decimal.
    #[serde(with = "string_decimal_option")]
    #[schema(value_type = Option<String>, example = "1000.0")]
    pub credits: Option<Decimal>,
    /// Amount of the asset owed (the debit/borrowed side of the ledger), in
    /// human-readable units. `null` if the raw value cannot be represented as a decimal.
    #[serde(with = "string_decimal_option")]
    #[schema(value_type = Option<String>, example = "0.0")]
    pub liabilities: Option<Decimal>,
}

#[messages_common::response_schema_fields]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct MarginPositionJson {
    /// Base-asset (traded asset) side of the margin position.
    pub base: MarginPositionSideJson,
    /// Quote-asset (settlement currency) side of the margin position.
    pub quote: MarginPositionSideJson,
}

/// Token quantities keyed by concrete token address, in normalized token units.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(transparent)]
#[schema(value_type = BTreeMap<String, Option<String>>)]
pub struct TokenBalancesJson(
    #[serde(with = "string_decimal_option_map")] pub BTreeMap<String, Option<Decimal>>,
);

/// The inventory a settlement lock holds.
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ReservedInventoryJson {
    /// A token amount taken from `spot_token_balances`.
    Token {
        /// Chain-qualified token address, on the chain the settlement lock names.
        #[schema(
            example = "62622e77d1349face943c6e7d5c01c61465fe1dc000000000000000000000000@000000000000007a69"
        )]
        token: String,
        /// Amount in normalized token units. `null` if the raw value cannot be
        /// represented as a decimal.
        #[serde(with = "string_decimal_option")]
        #[schema(value_type = Option<String>, example = "100.0")]
        amount: Option<Decimal>,
    },
    /// A spot amount taken from `spot_canonical_balances`.
    Spot {
        /// Asset id of the reserved asset.
        #[schema(example = "200")]
        asset: String,
        /// Amount in human-readable units. `null` if the raw value cannot be
        /// represented as a decimal.
        #[serde(with = "string_decimal_option")]
        #[schema(value_type = Option<String>, example = "100.0")]
        amount: Option<Decimal>,
    },
    /// A margin position taken from `margin_positions`.
    Margin {
        /// Asset id of the market whose margin position is reserved.
        #[schema(example = "200")]
        asset: String,
        /// Base-asset side of the reserved margin position.
        base: MarginPositionSideJson,
        /// Quote-asset side of the reserved margin position.
        quote: MarginPositionSideJson,
    },
}

/// A settlement lock: the inventory reserved for one approved settlement.
#[messages_common::response_schema_fields]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct SettlementLockJson {
    /// Hex-encoded id of the chain the settlement executes on.
    #[schema(example = "000000000000007a69")]
    pub chain_id: String,
    /// Settlement nonce of the approval on that chain.
    pub nonce: u64,
    /// When the settlement lock expires (nanoseconds since Unix epoch).
    pub expiry_ns: u64,
    /// The inventory the settlement lock holds.
    pub reserved: ReservedInventoryJson,
}

#[messages_common::response_schema_fields]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct SubAccountJson {
    /// Human-readable sub-account name
    pub name: String,
    /// Sub-account kind: `"funding"`, `"cross_margin"`, or `"isolated:<asset_id>"`.
    pub kind: String,
    /// Spot token balances keyed by chain-qualified token address.
    pub spot_token_balances: TokenBalancesJson,
    /// Token liabilities: address-denominated recovery debt on funding; absent for trading accounts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token_liabilities: Option<TokenBalancesJson>,
    /// Spot canonical balances: asset_id -> balance (`null` when the raw inventory
    /// amount cannot be represented as a decimal); absent for funding.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "string_decimal_option_map::option"
    )]
    #[schema(value_type = Option<BTreeMap<String, Option<String>>>)]
    pub spot_canonical_balances: Option<BTreeMap<String, Option<Decimal>>>,
    /// The part of each spot canonical balance over the asset's collateral cap: held and
    /// tradable, but no margin value. Only assets with such a part; absent for funding.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "string_decimal_option_map::option"
    )]
    #[schema(value_type = Option<BTreeMap<String, Option<String>>>)]
    pub noncollateralized_balances: Option<BTreeMap<String, Option<Decimal>>>,
    /// Margin positions: asset_id -> margin position (base + quote); absent for funding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin_positions: Option<BTreeMap<String, MarginPositionJson>>,
    /// Settlement locks of the account, in ascending order of chain id, then nonce;
    /// absent for funding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settlement_locks: Option<Vec<SettlementLockJson>>,
}

#[messages_common::response_schema_fields]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct UserInventoryJson {
    /// Sub-accounts indexed by account index (0 = funding, 1 = default cross margin, other nonzero accounts = trading)
    pub accounts: BTreeMap<String, SubAccountJson>,
    /// `true` if this user is a registered market maker (affects fee tiers and sync-book access).
    pub is_mm: bool,
}

// Preserve the response-oriented names introduced by the client while the
// OMS-facing `*Json` names become the shared source of truth.
pub type MarginPositionSideResponse = MarginPositionSideJson;
pub type MarginPositionResponse = MarginPositionJson;
pub type SubAccountInventoryResponse = SubAccountJson;
pub type UserInventoryResponse = UserInventoryJson;

/// A decimal string, or `null`. Unlike `rust_decimal::serde::str_option` it also
/// decodes a `null` that serde buffered, as it does inside an internally tagged enum.
mod string_decimal_option {
    use super::*;
    use serde::{Deserializer, Serializer};

    pub fn serialize<S>(value: &Option<Decimal>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        rust_decimal::serde::str_option::serialize(value, serializer)
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Option<Decimal>, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct Text(#[serde(with = "rust_decimal::serde::str")] Decimal);

        Ok(Option::<Text>::deserialize(deserializer)?.map(|text| text.0))
    }
}

pub(crate) mod string_decimal_option_map {
    use super::*;
    use serde::de::Error;
    use serde::ser::SerializeMap;
    use serde::{Deserializer, Serializer};

    pub fn serialize<S>(
        values: &BTreeMap<String, Option<Decimal>>,
        serializer: S,
    ) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut map = serializer.serialize_map(Some(values.len()))?;
        for (key, value) in values {
            map.serialize_entry(key, &value.map(|decimal| decimal.to_string()))?;
        }
        map.end()
    }

    pub fn deserialize<'de, D>(
        deserializer: D,
    ) -> Result<BTreeMap<String, Option<Decimal>>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let encoded = BTreeMap::<String, Option<String>>::deserialize(deserializer)?;
        encoded
            .into_iter()
            .map(|(key, value)| {
                value
                    .map(|text| text.parse::<Decimal>().map_err(D::Error::custom))
                    .transpose()
                    .map(|value| (key, value))
            })
            .collect()
    }

    /// The same encoding for a map that is absent on some accounts.
    pub mod option {
        use super::*;

        pub fn serialize<S>(
            values: &Option<BTreeMap<String, Option<Decimal>>>,
            serializer: S,
        ) -> Result<S::Ok, S::Error>
        where
            S: Serializer,
        {
            match values {
                Some(values) => super::serialize(values, serializer),
                None => serializer.serialize_none(),
            }
        }

        pub fn deserialize<'de, D>(
            deserializer: D,
        ) -> Result<Option<BTreeMap<String, Option<Decimal>>>, D::Error>
        where
            D: Deserializer<'de>,
        {
            super::deserialize(deserializer).map(Some)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn preserves_full_precision_string_balances() {
        let inventory: UserInventoryJson = serde_json::from_value(json!({
            "accounts": {
                "10": {
                    "name": "ten",
                    "kind": "funding", "spot_token_balances": {},
                    "spot_canonical_balances": {"2": "1234567890.123456789012345678"},
                    "margin_positions": {}
                },
                "2": {
                    "name": "two",
                    "kind": "cross_margin", "spot_token_balances": {},
                    "spot_canonical_balances": {},
                    "margin_positions": {
                        "7": {
                            "base": {
                                "credits": "0.123456789012345678",
                                "liabilities": null
                            },
                            "quote": {
                                "credits": null,
                                "liabilities": "9876543210.123456789012345678"
                            }
                        }
                    }
                }
            },
            "is_mm": false
        }))
        .unwrap();

        assert_eq!(
            inventory.accounts["10"]
                .spot_canonical_balances
                .as_ref()
                .unwrap()["2"],
            Some("1234567890.123456789012345678".parse().unwrap())
        );
        assert_eq!(
            inventory.accounts["2"].margin_positions.as_ref().unwrap()["7"]
                .base
                .credits,
            Some("0.123456789012345678".parse().unwrap())
        );
        assert_eq!(
            inventory.accounts["2"].margin_positions.as_ref().unwrap()["7"]
                .quote
                .liabilities,
            Some("9876543210.123456789012345678".parse().unwrap())
        );

        let encoded = serde_json::to_string(&inventory).unwrap();
        assert!(encoded.find("\"10\"").unwrap() < encoded.find("\"2\"").unwrap());
        assert!(encoded.contains("\"1234567890.123456789012345678\""));
    }

    #[test]
    fn funding_omits_the_trading_maps_and_an_empty_trading_account_keeps_them() {
        let wire = json!({
            "accounts": {
                "0": {
                    "name": "zero",
                    "kind": "funding",
                    "spot_token_balances": {},
                    "token_liabilities": {}
                },
                "1": {
                    "name": "one",
                    "kind": "cross_margin",
                    "spot_token_balances": {},
                    "spot_canonical_balances": {},
                    "margin_positions": {}
                }
            },
            "is_mm": false
        });
        let inventory: UserInventoryJson = serde_json::from_value(wire.clone()).unwrap();
        assert!(inventory.accounts["0"].spot_canonical_balances.is_none());
        assert!(inventory.accounts["0"].margin_positions.is_none());
        assert_eq!(
            inventory.accounts["1"].spot_canonical_balances,
            Some(BTreeMap::new())
        );
        assert_eq!(
            inventory.accounts["1"].margin_positions,
            Some(BTreeMap::new())
        );
        assert_eq!(serde_json::to_value(&inventory).unwrap(), wire);
    }

    #[test]
    fn rejects_numeric_decimal_wire_values() {
        let numeric_spot = json!({
            "accounts": {
                "1": {"name": "one", "kind": "funding", "spot_token_balances": {}, "spot_canonical_balances": {"2": 0.1}, "margin_positions": {}}
            },
            "is_mm": false
        });
        assert!(serde_json::from_value::<UserInventoryJson>(numeric_spot).is_err());

        let numeric_margin = json!({"credits": 0.1, "liabilities": null});
        assert!(serde_json::from_value::<MarginPositionSideJson>(numeric_margin).is_err());
    }
}
