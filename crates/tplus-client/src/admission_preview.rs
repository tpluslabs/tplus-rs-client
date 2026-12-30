//! What a Funding account transfer of a token into a trading account would earn, read from one
//! [`ProtocolValuesFrame`] (`GET /protocol/values`, or a `protocol-values` stream baseline with
//! its diffs applied): the room both admission caps leave, whether the clearing engine would
//! admit the amount, and its rebalancing reward. The formula is in the public docs,
//! <https://docs.tplus.cx/funds/rebalancing#quotes-and-live-state>.
//!
//! The preview reserves neither capacity nor reward: the clearing engine checks and prices again
//! when it acts. It does not know who sends the transfer; the default trading account of the
//! rebalancing fee account earns no reward for its own admissions.

use alloy_primitives::{U256, Uint};
use oms_messages::protocol_values::{ProtocolValuesFrame, ProtocolValuesKind};
use std::fmt;

/// `canonical_per_representation` of a token worth one canonical unit.
const RATE_SCALE: u64 = 1_000_000_000_000_000_000;

/// One token amount's admission room and reward. Token amounts are in the token's own
/// (representation) units and the reward in canonical credits of its native asset, all at
/// 18 decimals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdmissionPreview {
    pub asset_index: u64,
    /// The largest amount admitted now: the lesser of the total and hourly headroom.
    pub headroom: U256,
    pub total_headroom: U256,
    pub hourly_headroom: U256,
    /// The deficit below the token's rebalancing anchor; zero with no anchor open.
    pub deficit: U256,
    /// The canonical units the amount converts to, rounded down as the clearing engine does.
    pub canonical_amount: U256,
    /// Whether the amount fits within `headroom` and converts to at least one canonical unit.
    pub admitted: bool,
    /// The reward after the asset's haircut, capped at the reward balance; zero when the
    /// amount is not admitted.
    pub reward: U256,
    /// Clearing engine view of the observation.
    pub ce_view: Option<u64>,
    /// Latest clearing engine time the observation carries, Unix nanoseconds.
    pub state_timestamp_ns: u64,
    /// The preview must not be acted on after this Unix timestamp.
    pub valid_until_ns: u64,
}

/// Why an observation cannot preview an admission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdmissionPreviewError {
    /// The frame withdraws the baseline, or the OMS has no reward constants.
    Unavailable,
    /// `now_ns` is past the observation's `valid_until_ns`.
    Expired { valid_until_ns: u64, now_ns: u64 },
    /// The observation has no row for the token.
    UnknownToken(String),
    /// The observation has no row for the token's asset index.
    UnknownAsset(u64),
    /// A value the preview needs is null: the token is not admissible, has no vault or
    /// conversion rate, or cannot be priced.
    Missing(&'static str),
    /// The amount is zero; the clearing engine admits only a positive amount.
    ZeroAmount,
    /// A value is not a base-10 integer.
    Invalid { field: &'static str, value: String },
    /// The canonical conversion or the reward does not fit 256 bits.
    Overflow,
}

impl fmt::Display for AdmissionPreviewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable => write!(f, "protocol values are unavailable"),
            Self::Expired {
                valid_until_ns,
                now_ns,
            } => write!(
                f,
                "protocol values expired at {valid_until_ns}, now {now_ns}"
            ),
            Self::UnknownToken(token) => write!(f, "protocol values have no token {token}"),
            Self::UnknownAsset(index) => write!(f, "protocol values have no asset {index}"),
            Self::Missing(field) => write!(f, "protocol values have no {field}"),
            Self::ZeroAmount => write!(f, "the amount is zero"),
            Self::Invalid { field, value } => write!(f, "{field} {value:?} is not an integer"),
            Self::Overflow => write!(f, "the conversion or reward overflows 256 bits"),
        }
    }
}

impl std::error::Error for AdmissionPreviewError {}

/// Preview admitting `amount` of `token` (`<address>@<chain>`, a key of `frame.tokens`) at
/// `now_ns`, Unix nanoseconds.
pub fn admission_preview(
    frame: &ProtocolValuesFrame,
    token: &str,
    amount: U256,
    now_ns: u64,
) -> Result<AdmissionPreview, AdmissionPreviewError> {
    if frame.kind == ProtocolValuesKind::Unavailable
        || frame.deficit_value_divisor == 0
        || frame.reward_haircut_scale == 0
    {
        return Err(AdmissionPreviewError::Unavailable);
    }
    if amount.is_zero() {
        return Err(AdmissionPreviewError::ZeroAmount);
    }
    if now_ns > frame.valid_until_ns {
        return Err(AdmissionPreviewError::Expired {
            valid_until_ns: frame.valid_until_ns,
            now_ns,
        });
    }
    let row = frame
        .tokens
        .get(token)
        .and_then(Option::as_ref)
        .ok_or_else(|| AdmissionPreviewError::UnknownToken(token.to_owned()))?;
    let asset_index = row
        .asset_index
        .ok_or(AdmissionPreviewError::Missing("asset_index"))?;
    row.vault
        .as_ref()
        .ok_or(AdmissionPreviewError::Missing("vault"))?;
    let asset = frame
        .assets
        .get(&asset_index.to_string())
        .and_then(Option::as_ref)
        .ok_or(AdmissionPreviewError::UnknownAsset(asset_index))?;

    let required = |field: &'static str, value: &Option<String>| {
        value
            .as_deref()
            .ok_or(AdmissionPreviewError::Missing(field))
            .and_then(|value| parse(field, value))
    };
    let admission_cap = required("admission_cap", &row.admission_cap)?;
    let admission_cap_1hr = required("admission_cap_1hr", &row.admission_cap_1hr)?;
    let one_hour_admissions = required("one_hour_admissions", &row.one_hour_admissions)?;
    let ingested = required("ingested", &row.ingested)?;
    let rate = required(
        "canonical_per_representation",
        &row.canonical_per_representation,
    )?;
    let anchor = row
        .anchor
        .as_deref()
        .map(|value| parse("anchor", value))
        .transpose()?
        .unwrap_or_default();
    let admitted_balance = parse("admitted_balance", &row.admitted_balance)?;
    let locked_admitted_balance = parse("locked_admitted_balance", &row.locked_admitted_balance)?;
    let reward_balance = parse("reward_balance", &asset.reward_balance)?;

    let total_headroom = admission_cap
        .saturating_sub(admitted_balance)
        .saturating_sub(locked_admitted_balance);
    let hourly_headroom = admission_cap_1hr.saturating_sub(one_hour_admissions);
    let headroom = total_headroom.min(hourly_headroom);
    let deficit = anchor.saturating_sub(ingested);
    let canonical_amount = amount
        .checked_mul(rate)
        .map(|scaled| scaled / U256::from(RATE_SCALE))
        .ok_or(AdmissionPreviewError::Overflow)?;
    let admitted = amount <= headroom && !canonical_amount.is_zero();
    let reward = if admitted && !deficit.is_zero() {
        // A positive deficit implies a positive anchor. The squared deficit times a
        // u32 haircut scale needs up to 544 bits. Round only after the haircut.
        type Wide = Uint<576, 9>;
        let before = Wide::from(deficit);
        let after = Wide::from(deficit.saturating_sub(amount));
        let scale = frame.reward_haircut_scale;
        let retained = Wide::from(scale.saturating_sub(asset.reward_haircut));
        let unit = Wide::from(anchor) * Wide::from(frame.deficit_value_divisor) * Wide::from(scale);
        let reward = (before * before - after * after) * retained / unit;
        reward.to::<U256>().min(reward_balance)
    } else {
        U256::ZERO
    };

    Ok(AdmissionPreview {
        asset_index,
        headroom,
        total_headroom,
        hourly_headroom,
        deficit,
        canonical_amount,
        admitted,
        reward,
        ce_view: frame.ce_view,
        state_timestamp_ns: frame.state_timestamp_ns,
        valid_until_ns: frame.valid_until_ns,
    })
}

fn parse(field: &'static str, value: &str) -> Result<U256, AdmissionPreviewError> {
    U256::from_str_radix(value, 10).map_err(|_| AdmissionPreviewError::Invalid {
        field,
        value: value.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use oms_messages::protocol_values::{ProtocolAssetValues, ProtocolTokenValues};
    use std::collections::BTreeMap;

    const TOKEN: &str = "0xa0b8@1";
    const NOW: u64 = 1_000;

    /// Anchor 1,000 over 600 ingested: a deficit of 400. Total room 5,000, hourly 2,000. No
    /// haircut and a reward balance of 100.
    fn frame() -> ProtocolValuesFrame {
        ProtocolValuesFrame {
            kind: ProtocolValuesKind::Snapshot,
            stream_id: "feed".to_owned(),
            sequence: 1,
            previous_sequence: None,
            ce_view: Some(7),
            timestamp_ns: 900,
            state_timestamp_ns: 800,
            valid_until_ns: 2_000,
            assets: BTreeMap::from([(
                "3".to_owned(),
                Some(ProtocolAssetValues {
                    reward_haircut: 0,
                    reward_balance: "100".to_owned(),
                    ..ProtocolAssetValues::default()
                }),
            )]),
            tokens: BTreeMap::from([(
                TOKEN.to_owned(),
                Some(ProtocolTokenValues {
                    asset_index: Some(3),
                    vault: Some("0xvault@1".to_owned()),
                    admission_cap: Some("10000".to_owned()),
                    admission_cap_1hr: Some("2500".to_owned()),
                    one_hour_admissions: Some("500".to_owned()),
                    min_weight: None,
                    anchor: Some("1000".to_owned()),
                    ingested: Some("600".to_owned()),
                    approved_outflows: Some("0".to_owned()),
                    available: Some("600".to_owned()),
                    admitted_balance: "4000".to_owned(),
                    locked_admitted_balance: "1000".to_owned(),
                    canonical_per_representation: Some("1000000000000000000".to_owned()),
                }),
            )]),
            netting_offset_usage: BTreeMap::new(),
            risk_parameters: BTreeMap::new(),
            deficit_value_divisor: 40,
            reward_haircut_scale: 1_000_000,
            rebalancing_fee_account: None,
        }
    }

    fn token_mut(frame: &mut ProtocolValuesFrame) -> &mut ProtocolTokenValues {
        frame.tokens.get_mut(TOKEN).unwrap().as_mut().unwrap()
    }

    fn asset_mut(frame: &mut ProtocolValuesFrame) -> &mut ProtocolAssetValues {
        frame.assets.get_mut("3").unwrap().as_mut().unwrap()
    }

    fn preview(frame: &ProtocolValuesFrame, amount: u64) -> AdmissionPreview {
        admission_preview(frame, TOKEN, U256::from(amount), NOW).unwrap()
    }

    #[test]
    fn closing_the_deficit_earns_its_full_value() {
        let got = preview(&frame(), 400);
        assert_eq!(got.total_headroom, U256::from(5_000));
        assert_eq!(got.hourly_headroom, U256::from(2_000));
        assert_eq!(got.headroom, U256::from(2_000));
        assert_eq!(got.deficit, U256::from(400));
        assert!(got.admitted);
        assert_eq!(got.canonical_amount, U256::from(400));
        assert_eq!(got.reward, U256::from(4));
        assert_eq!(
            (
                got.asset_index,
                got.ce_view,
                got.state_timestamp_ns,
                got.valid_until_ns
            ),
            (3, Some(7), 800, 2_000)
        );
    }

    #[test]
    fn only_the_deficit_is_rewarded() {
        // (400² − 200²) / 40,000 = 3. Closing the rest adds only 1.
        assert_eq!(preview(&frame(), 200).reward, U256::from(3));
        assert_eq!(preview(&frame(), 1_000).reward, U256::from(4));
    }

    #[test]
    fn the_haircut_and_the_reward_balance_cap_the_reward() {
        let mut halved = frame();
        asset_mut(&mut halved).reward_haircut = 500_000;
        assert_eq!(preview(&halved, 400).reward, U256::from(2));

        asset_mut(&mut halved).reward_balance = "1".to_owned();
        assert_eq!(preview(&halved, 400).reward, U256::ONE);
    }

    #[test]
    fn an_amount_above_either_headroom_is_refused_whole() {
        let hourly = preview(&frame(), 2_001);
        assert!(!hourly.admitted);
        assert_eq!(hourly.reward, U256::ZERO);

        let mut total = frame();
        token_mut(&mut total).admission_cap = Some("4500".to_owned());
        let got = preview(&total, 400);
        assert_eq!(got.total_headroom, U256::ZERO);
        assert!(!got.admitted);
        assert_eq!(got.reward, U256::ZERO);
    }

    #[test]
    fn no_anchor_means_no_reward() {
        let mut unanchored = frame();
        token_mut(&mut unanchored).anchor = None;
        let got = preview(&unanchored, 400);
        assert_eq!(got.deficit, U256::ZERO);
        assert!(got.admitted);
        assert_eq!(got.reward, U256::ZERO);
    }

    #[test]
    fn an_amount_converting_to_no_canonical_unit_is_refused() {
        let mut half = frame();
        token_mut(&mut half).canonical_per_representation = Some("500000000000000000".to_owned());
        let atom = preview(&half, 1);
        assert_eq!(atom.canonical_amount, U256::ZERO);
        assert!(!atom.admitted);
        assert_eq!(atom.reward, U256::ZERO);

        let two_atoms = preview(&half, 2);
        assert_eq!(two_atoms.canonical_amount, U256::from(1));
        assert!(two_atoms.admitted);

        assert_eq!(
            admission_preview(&half, TOKEN, U256::ZERO, NOW),
            Err(AdmissionPreviewError::ZeroAmount)
        );
    }

    #[test]
    fn an_unusable_observation_is_an_error() {
        let fresh = frame();
        let amount = U256::from(400);
        assert_eq!(
            admission_preview(&fresh, TOKEN, amount, 2_001),
            Err(AdmissionPreviewError::Expired {
                valid_until_ns: 2_000,
                now_ns: 2_001
            })
        );
        assert_eq!(
            admission_preview(&fresh, "0xother@1", amount, NOW),
            Err(AdmissionPreviewError::UnknownToken("0xother@1".to_owned()))
        );

        let unavailable = ProtocolValuesFrame {
            kind: ProtocolValuesKind::Unavailable,
            ..fresh.clone()
        };
        assert_eq!(
            admission_preview(&unavailable, TOKEN, amount, NOW),
            Err(AdmissionPreviewError::Unavailable)
        );

        let mut unpriced = fresh.clone();
        token_mut(&mut unpriced).ingested = None;
        assert_eq!(
            admission_preview(&unpriced, TOKEN, amount, NOW),
            Err(AdmissionPreviewError::Missing("ingested"))
        );

        let no_asset = ProtocolValuesFrame {
            assets: BTreeMap::new(),
            ..fresh
        };
        assert_eq!(
            admission_preview(&no_asset, TOKEN, amount, NOW),
            Err(AdmissionPreviewError::UnknownAsset(3))
        );
    }
}
