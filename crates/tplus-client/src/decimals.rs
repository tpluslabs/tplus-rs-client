use anyhow::anyhow;
use rust_decimal::Decimal;

/// `value * 10^decimals` as a `u64`, an error when not a whole number or out of range.
pub(crate) fn to_book_units(value: Decimal, decimals: i8, field: &str) -> anyhow::Result<u64> {
    let not_whole = || anyhow!("{field} {value} is not a whole number at {decimals} book decimals");
    let too_large = || anyhow!("{field} {value} does not fit u64 at {decimals} book decimals");
    let mantissa = value.mantissa();
    if mantissa == 0 {
        return Ok(0);
    }

    let exponent = i32::from(decimals)
        .checked_sub(i32::try_from(value.scale())?)
        .ok_or_else(too_large)?;
    let scaled = match u32::try_from(exponent) {
        Ok(exponent) => multiply_by_power_of_ten(mantissa, exponent).ok_or_else(too_large)?,
        Err(_) => divide_by_power_of_ten_exactly(mantissa, exponent.unsigned_abs())
            .ok_or_else(not_whole)?,
    };
    u64::try_from(scaled).map_err(|_| too_large())
}

/// `mantissa * 10^exponent`, `None` when it overflows `i128`.
fn multiply_by_power_of_ten(mantissa: i128, exponent: u32) -> Option<i128> {
    10_i128
        .checked_pow(exponent)
        .and_then(|factor| mantissa.checked_mul(factor))
}

/// `mantissa / 10^exponent`, `None` when the division leaves a remainder.
fn divide_by_power_of_ten_exactly(mantissa: i128, exponent: u32) -> Option<i128> {
    let divisor = 10_i128.checked_pow(exponent)?;
    match mantissa.checked_rem(divisor) {
        Some(0) => mantissa.checked_div(divisor),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn test_to_book_units_scales_by_decimals() {
        let cases = [
            ("105400.25", 2, 10_540_025),
            ("5000", -3, 5),
            ("7", 0, 7),
            ("0", 18, 0),
            ("1.500", 3, 1_500),
            ("1.50000", 3, 1_500),
            ("0.000000000000000001", 18, 1),
            ("18446744073709551615", 0, u64::MAX),
        ];
        for (value, decimals, expected) in cases {
            let scaled = to_book_units(Decimal::from_str(value).unwrap(), decimals, "quantity");
            assert_eq!(scaled.unwrap(), expected, "{value} at {decimals}");
        }
    }

    #[test]
    fn test_to_book_units_refuses_unscalable_values() {
        let cases = [
            ("0.155", 2, "not a whole number"),
            ("5500", -3, "not a whole number"),
            ("1", -127, "not a whole number"),
            ("18446744073709551616", 0, "does not fit u64"),
            ("-1", 0, "does not fit u64"),
            ("1", 127, "does not fit u64"),
        ];
        for (value, decimals, expected_error) in cases {
            let error = to_book_units(Decimal::from_str(value).unwrap(), decimals, "quantity")
                .expect_err(value)
                .to_string();
            assert!(
                error.contains(expected_error),
                "{value} at {decimals}: {error}"
            );
            assert!(error.starts_with("quantity"), "{error}");
        }
    }

    #[test]
    fn test_to_book_units_round_trips_every_unit_count() {
        for decimals in -6_i8..=18 {
            for units in [0, 1, 9, 10, 123_456_789, u64::MAX] {
                let value = if decimals >= 0 {
                    Decimal::try_from_i128_with_scale(
                        i128::from(units),
                        u32::from(decimals.unsigned_abs()),
                    )
                } else {
                    Decimal::try_from_i128_with_scale(
                        i128::from(units)
                            * 10_i128
                                .checked_pow(u32::from(decimals.unsigned_abs()))
                                .unwrap(),
                        0,
                    )
                }
                .unwrap();
                let scaled = to_book_units(value, decimals, "quantity").unwrap();
                assert_eq!(scaled, units, "{value} at {decimals}");
            }
        }
    }
}
