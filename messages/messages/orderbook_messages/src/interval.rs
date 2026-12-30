//! The kline bucket width a client asks for. Tokens follow the TradingView datafeed set,
//! where bare numbers are minutes. Only `1M` is case-sensitive, being a month against the
//! minute `1m`. Mapping a variant onto an actual width is the serving side's job.

use serde::{Deserialize, Serialize};
use std::fmt::Display;
use std::str::FromStr;
use utoipa::ToSchema;

#[messages_common::wire_codec]
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, ToSchema,
)]
pub enum Interval {
    #[musli(name = 0)]
    #[serde(rename = "1S")]
    Sec1,
    #[musli(name = 1)]
    #[serde(rename = "5S")]
    Sec5,
    #[musli(name = 2)]
    #[serde(rename = "15S")]
    Sec15,
    #[musli(name = 3)]
    #[serde(rename = "30S")]
    Sec30,
    #[musli(name = 4)]
    #[serde(rename = "1")]
    Min1,
    #[musli(name = 5)]
    #[serde(rename = "3")]
    Min3,
    #[musli(name = 6)]
    #[serde(rename = "5")]
    Min5,
    #[musli(name = 7)]
    #[serde(rename = "15")]
    Min15,
    #[musli(name = 8)]
    #[serde(rename = "30")]
    Min30,
    #[musli(name = 9)]
    #[serde(rename = "60")]
    Hour1,
    #[musli(name = 10)]
    #[serde(rename = "120")]
    Hour2,
    #[musli(name = 11)]
    #[serde(rename = "240")]
    Hour4,
    #[musli(name = 12)]
    #[serde(rename = "360")]
    Hour6,
    #[musli(name = 13)]
    #[serde(rename = "480")]
    Hour8,
    #[musli(name = 14)]
    #[serde(rename = "720")]
    Hour12,
    #[musli(name = 15)]
    #[serde(rename = "1D")]
    Day1,
    #[musli(name = 16)]
    #[serde(rename = "3D")]
    Day3,
    #[musli(name = 17)]
    #[serde(rename = "1W")]
    Week1,
    #[musli(name = 18)]
    #[serde(rename = "1M")]
    Month1,
}

impl Interval {
    pub const ALL: [Self; 19] = [
        Self::Sec1,
        Self::Sec5,
        Self::Sec15,
        Self::Sec30,
        Self::Min1,
        Self::Min3,
        Self::Min5,
        Self::Min15,
        Self::Min30,
        Self::Hour1,
        Self::Hour2,
        Self::Hour4,
        Self::Hour6,
        Self::Hour8,
        Self::Hour12,
        Self::Day1,
        Self::Day3,
        Self::Week1,
        Self::Month1,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sec1 => "1S",
            Self::Sec5 => "5S",
            Self::Sec15 => "15S",
            Self::Sec30 => "30S",
            Self::Min1 => "1",
            Self::Min3 => "3",
            Self::Min5 => "5",
            Self::Min15 => "15",
            Self::Min30 => "30",
            Self::Hour1 => "60",
            Self::Hour2 => "120",
            Self::Hour4 => "240",
            Self::Hour6 => "360",
            Self::Hour8 => "480",
            Self::Hour12 => "720",
            Self::Day1 => "1D",
            Self::Day3 => "3D",
            Self::Week1 => "1W",
            Self::Month1 => "1M",
        }
    }
}

impl Display for Interval {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

/// Accepts the charting client's bare-number minutes and the equivalent suffixed forms, so
/// integrators can reuse either. Case-insensitive except for `1M`, which is a month; `1m`
/// is a minute and `1mo` is a case-proof month.
impl FromStr for Interval {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let raw = s.trim();
        if raw == "1M" {
            return Ok(Self::Month1);
        }

        match raw.to_ascii_lowercase().as_str() {
            "1s" => Ok(Self::Sec1),
            "5s" => Ok(Self::Sec5),
            "15s" => Ok(Self::Sec15),
            "30s" => Ok(Self::Sec30),
            "1" | "1m" | "1min" => Ok(Self::Min1),
            "3" | "3m" | "3min" => Ok(Self::Min3),
            "5" | "5m" | "5min" => Ok(Self::Min5),
            "15" | "15m" | "15min" => Ok(Self::Min15),
            "30" | "30m" | "30min" => Ok(Self::Min30),
            "60" | "1h" => Ok(Self::Hour1),
            "120" | "2h" => Ok(Self::Hour2),
            "240" | "4h" => Ok(Self::Hour4),
            "360" | "6h" => Ok(Self::Hour6),
            "480" | "8h" => Ok(Self::Hour8),
            "720" | "12h" => Ok(Self::Hour12),
            "1d" => Ok(Self::Day1),
            "3d" => Ok(Self::Day3),
            "1w" => Ok(Self::Week1),
            "1mo" | "1month" => Ok(Self::Month1),
            _ => Err(format!("unsupported interval: {s}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_from_str_round_trips_every_variant() {
        for interval in Interval::ALL {
            assert_eq!(Interval::from_str(interval.as_str()), Ok(interval));
        }
    }

    #[test]
    fn test_from_str_ignores_case_except_for_month() {
        for interval in Interval::ALL {
            if interval == Interval::Month1 {
                continue;
            }

            assert_eq!(
                Interval::from_str(&interval.as_str().to_ascii_lowercase()),
                Ok(interval),
                "{interval}"
            );
        }
    }

    #[test]
    fn test_from_str_distinguishes_month_from_minute_by_case() {
        assert_eq!(Interval::from_str("1M"), Ok(Interval::Month1));
        assert_eq!(Interval::from_str("1m"), Ok(Interval::Min1));
    }

    /// For callers that cannot preserve case, since `1m` cannot mean a month.
    #[test]
    fn test_from_str_accepts_case_proof_month_aliases() {
        assert_eq!(Interval::from_str("1mo"), Ok(Interval::Month1));
        assert_eq!(Interval::from_str("1MO"), Ok(Interval::Month1));
        assert_eq!(Interval::from_str("1month"), Ok(Interval::Month1));
    }

    /// The suffixed form of every variant that has one, so integrators can reuse either
    /// spelling.
    #[test]
    fn test_from_str_accepts_every_suffixed_form() {
        let suffixed = [
            ("1s", Interval::Sec1),
            ("1m", Interval::Min1),
            ("3m", Interval::Min3),
            ("5m", Interval::Min5),
            ("15m", Interval::Min15),
            ("30m", Interval::Min30),
            ("1h", Interval::Hour1),
            ("2h", Interval::Hour2),
            ("4h", Interval::Hour4),
            ("6h", Interval::Hour6),
            ("8h", Interval::Hour8),
            ("12h", Interval::Hour12),
            ("1d", Interval::Day1),
            ("3d", Interval::Day3),
            ("1w", Interval::Week1),
            ("1M", Interval::Month1),
        ];
        for (token, expected) in suffixed {
            assert_eq!(Interval::from_str(token), Ok(expected), "{token}");
        }
    }

    #[test]
    fn test_from_str_accepts_aliases() {
        assert_eq!(Interval::from_str("4h"), Ok(Interval::Hour4));
        assert_eq!(Interval::from_str("5m"), Ok(Interval::Min5));
        assert_eq!(Interval::from_str("1min"), Ok(Interval::Min1));
        assert!(Interval::from_str("7m").is_err());
    }

    #[test]
    fn test_from_str_rejects_unknown_token() {
        assert!(Interval::from_str("").is_err());
        assert!(Interval::from_str("2").is_err());
        assert!(Interval::from_str("1Y").is_err());
    }

    #[test]
    fn test_as_str_matches_serde_representation() {
        for interval in Interval::ALL {
            let json = serde_json::to_string(&interval).unwrap();
            assert_eq!(json, format!("\"{}\"", interval.as_str()));
        }
    }

    #[test]
    fn test_as_str_is_unique_per_variant() {
        let mut tokens: Vec<&str> = Interval::ALL.into_iter().map(Interval::as_str).collect();
        let total = tokens.len();
        tokens.sort_unstable();
        tokens.dedup();
        assert_eq!(tokens.len(), total);
    }
}
