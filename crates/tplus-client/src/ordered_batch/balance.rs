use crate::signer::AccountSigner;
use crate::{SubAccountJson, TplusWsClient};
use alloy_primitives::U256;
use anyhow::Context;
use orderbook_messages::AssetIdentifier;
use orderbook_messages::account_index::AccountIndex;
use orderbook_messages::asset_config::AssetConfigJSON;
use rust_decimal::Decimal;
use std::cmp::Reverse;
use std::collections::BTreeMap;

const INVENTORY_DECIMALS: u32 = 18;

type Balances = BTreeMap<String, Option<Decimal>>;

/// Reads the amount a transfer of an account's whole balance sends.
pub(super) struct FullBalanceReader<'a> {
    client: &'a TplusWsClient,
    user: &'a dyn AccountSigner,
}

impl<'a> FullBalanceReader<'a> {
    pub(super) fn new(client: &'a TplusWsClient, user: &'a dyn AccountSigner) -> Self {
        Self { client, user }
    }

    /// The account's whole balance of `asset` a transfer to `target_index` moves.
    pub(super) async fn read(
        &self,
        account_index: AccountIndex,
        target_index: AccountIndex,
        asset: AssetIdentifier,
    ) -> anyhow::Result<U256> {
        let account = self.read_account(account_index).await?;
        let asset_key = asset.to_string();
        if matches!(asset, AssetIdentifier::Index(_)) {
            return read_balance(account.spot_canonical_balances.as_ref(), &asset_key);
        }
        let token_balance = read_balance(Some(&account.spot_token_balances.0), &asset_key)?;
        let redeems_into_funding = target_index == AccountIndex::MAIN;
        if !token_balance.is_zero() || !redeems_into_funding {
            return Ok(token_balance);
        }
        self.read_redeemable_balance(&account, &asset_key).await
    }

    async fn read_account(&self, account_index: AccountIndex) -> anyhow::Result<SubAccountJson> {
        let inventory = self
            .client
            .get_user_inventory(&hex::encode(self.user.account().0), self.user)
            .await?
            .ok_or_else(|| anyhow::anyhow!("the OMS does not list this user"))?;
        Ok(inventory
            .accounts
            .get(&account_index.inner().to_string())
            .cloned()
            .unwrap_or_default())
    }

    async fn read_redeemable_balance(
        &self,
        account: &SubAccountJson,
        token: &str,
    ) -> anyhow::Result<U256> {
        let registry = self.client.get_registry_assets().await?;
        match find_asset_index(&registry, token)? {
            Some(asset_index) => {
                read_balance(account.spot_canonical_balances.as_ref(), asset_index)
            }
            None => Ok(U256::ZERO),
        }
    }
}

/// The index the clearing engine resolves `token` to: highest admission cap, then lowest index.
fn find_asset_index<'a>(
    registry: &'a BTreeMap<String, BTreeMap<String, AssetConfigJSON>>,
    token: &str,
) -> anyhow::Result<Option<&'a str>> {
    let listings = registry
        .iter()
        .filter_map(|(asset_index, tokens)| Some((asset_index, tokens.get(token)?)))
        .map(|(asset_index, config)| RegistryListing::parse(asset_index, config))
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(listings
        .into_iter()
        .max_by_key(|listing| (listing.admission_cap, Reverse(listing.index)))
        .map(|listing| listing.key))
}

/// A token's listing at one registry index.
struct RegistryListing<'a> {
    admission_cap: U256,
    index: u64,
    key: &'a str,
}

impl<'a> RegistryListing<'a> {
    fn parse(key: &'a str, config: &AssetConfigJSON) -> anyhow::Result<Self> {
        let admission_cap = U256::from_str_radix(&config.admission_cap, 10)
            .with_context(|| format!("asset {key} has an unreadable admission cap"))?;
        let index = key
            .parse()
            .with_context(|| format!("unreadable asset index {key}"))?;
        Ok(Self {
            admission_cap,
            index,
            key,
        })
    }
}

/// A balance in inventory units; an asset the account does not list holds none.
fn read_balance(balances: Option<&Balances>, asset_key: &str) -> anyhow::Result<U256> {
    match balances.and_then(|balances| balances.get(asset_key)) {
        None => Ok(U256::ZERO),
        Some(None) => {
            anyhow::bail!("the OMS returned no value for the balance of asset {asset_key}")
        }
        Some(Some(balance)) if balance.is_sign_negative() => {
            anyhow::bail!("negative balance of asset {asset_key}: {balance}")
        }
        Some(Some(balance)) => Ok(balance_to_inventory_units(*balance)),
    }
}

/// A non-negative token balance in inventory units (1e18).
fn balance_to_inventory_units(balance: Decimal) -> U256 {
    let atomic = U256::from(balance.mantissa().unsigned_abs());
    let scale = balance.scale();
    // A 96-bit mantissa times at most 1e18 stays inside a U256.
    if scale <= INVENTORY_DECIMALS {
        atomic * power_of_ten(INVENTORY_DECIMALS - scale)
    } else {
        atomic / power_of_ten(scale - INVENTORY_DECIMALS)
    }
}

fn power_of_ten(exponent: u32) -> U256 {
    (0..exponent).fold(U256::from(1u8), |power, _| power * U256::from(10u8))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    const TOKEN: &str = "token@chain";
    const ONE_INVENTORY_UNIT: u128 = 1_000_000_000_000_000_000;

    type Listings<'a> = &'a [(&'a str, &'a str)];

    fn build_registry(
        listings: &[(&str, &str)],
    ) -> BTreeMap<String, BTreeMap<String, AssetConfigJSON>> {
        listings
            .iter()
            .map(|(asset_index, admission_cap)| {
                let config = AssetConfigJSON {
                    address: String::new(),
                    admission_cap: admission_cap.to_string(),
                    admission_cap_1hr: "0".to_string(),
                };
                let tokens = BTreeMap::from([(TOKEN.to_string(), config)]);
                (asset_index.to_string(), tokens)
            })
            .collect()
    }

    fn build_balances(balance: Option<&str>) -> Balances {
        let balance = balance.map(|balance| Decimal::from_str(balance).expect("a decimal"));
        BTreeMap::from([("0".to_string(), balance)])
    }

    #[test]
    fn test_find_asset_index_picks_the_clearing_engine_index() {
        let cases: [(Listings, Option<&str>); 4] = [
            (&[("2", "1"), ("3", "9")], Some("3")),
            (&[("10", "9"), ("2", "9")], Some("2")),
            (&[("10", "9"), ("2", "1")], Some("10")),
            (&[], None),
        ];
        for (listings, expected) in cases {
            let registry = build_registry(listings);

            let asset_index = find_asset_index(&registry, TOKEN).expect("a readable registry");

            assert_eq!(asset_index, expected, "{listings:?}");
        }
    }

    #[test]
    fn test_find_asset_index_refuses_an_unreadable_cap() {
        let registry = build_registry(&[("2", "lots")]);

        let error = find_asset_index(&registry, TOKEN).expect_err("an unreadable cap");

        assert!(error.to_string().contains("admission cap"), "{error}");
    }

    #[test]
    fn test_read_balance_in_inventory_units() {
        let cases = [
            ("1", "7.5", U256::ZERO),
            ("0", "7.5", U256::from(ONE_INVENTORY_UNIT * 15 / 2)),
            ("0", "0.0000000000000000019", U256::from(1_u8)),
        ];
        for (asset_key, balance, expected) in cases {
            let balances = build_balances(Some(balance));

            let amount = read_balance(Some(&balances), asset_key).expect("a readable balance");

            assert_eq!(amount, expected, "{asset_key} {balance}");
        }
    }

    #[test]
    fn test_read_balance_refuses_a_missing_or_negative_value() {
        for (balance, reason) in [(None, "no value"), (Some("-1"), "negative")] {
            let balances = build_balances(balance);

            let error = read_balance(Some(&balances), "0").expect_err("an unusable balance");

            assert!(error.to_string().contains(reason), "{error}");
        }
    }
}
