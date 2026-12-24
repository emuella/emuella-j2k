//! The forms that the values of `encode` options take.

use crate::arguments::number;

/// `WIDTHxHEIGHT`, or a pair of anything else that `x` parts.
pub(super) fn pair<T: std::str::FromStr>(value: &str, name: &str) -> Result<(T, T), String> {
    let (first, second) = value
        .split_once('x')
        .ok_or_else(|| format!("{name}: {value:?} is not two numbers with an x between them"))?;
    Ok((number(first, name)?, number(second, name)?))
}

/// `WIDTHxHEIGHT` of powers of two, as their exponents.
pub(super) fn power_pair(value: &str, name: &str) -> Result<(u8, u8), String> {
    let (width, height) = pair::<u32>(value, name)?;
    if !width.is_power_of_two() || !height.is_power_of_two() {
        return Err(format!("{name}: {value} is not of powers of two"));
    }
    Ok((width.ilog2() as u8, height.ilog2() as u8))
}

/// `FIRST-LAST`, or one number for both.
pub(super) fn range<T: std::str::FromStr + Copy + PartialOrd>(
    value: &str,
    name: &str,
) -> Result<(T, T), String> {
    let (first, last) = value.split_once('-').unwrap_or((value, value));
    let (first, last) = (number::<T>(first, name)?, number::<T>(last, name)?);
    if last < first {
        return Err(format!("{name}: {value} ends before it starts"));
    }
    Ok((first, last))
}

/// The thousandths of a decimal number of at most three decimals.
pub(super) fn thousandths(value: &str, name: &str) -> Result<u32, String> {
    let (whole, decimals) = value.split_once('.').unwrap_or((value, "0"));
    let short = (1..=3).contains(&decimals.len());
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    let thousandths = (short && !whole.is_empty() && digits(whole) && digits(decimals))
        .then(|| format!("{whole}{decimals:0<3}").parse().ok())
        .flatten();
    thousandths.ok_or_else(|| {
        format!("{name}: {value:?} is not a number of at most three decimals in its range")
    })
}

/// Items that commas part, each read by `item`.
pub(super) fn list<T>(
    value: &str,
    item: impl FnMut(&str) -> Result<T, String>,
) -> Result<Vec<T>, String> {
    value.split(',').map(item).collect()
}

/// The choice that `value` names.
pub(super) fn choice<T: Copy>(value: &str, name: &str, choices: &[(&str, T)]) -> Result<T, String> {
    choices
        .iter()
        .find_map(|(each, choice)| (*each == value).then_some(*choice))
        .ok_or_else(|| {
            let names = choices.iter().map(|(name, _)| *name).collect::<Vec<_>>();
            format!("{name}: {value:?} is not one of {}", names.join(", "))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_have_one_form() {
        assert_eq!(pair::<u8>("2x255", "--n"), Ok((2, 255)));
        assert_eq!(power_pair("1x32768", "--n"), Ok((0, 15)));
        assert_eq!(range::<u8>("3", "--n"), Ok((3, 3)));
        assert_eq!(range::<u8>("0-3", "--n"), Ok((0, 3)));
        assert_eq!(thousandths("1", "--n"), Ok(1000));
        assert_eq!(thousandths("0.5", "--n"), Ok(500));
        assert_eq!(thousandths("42.125", "--n"), Ok(42125));
        assert_eq!(
            list("1,2", |item| number::<u8>(item, "--n")),
            Ok(vec![1, 2])
        );
        assert_eq!(choice("b", "--n", &[("a", 1), ("b", 2)]), Ok(2));
    }

    #[test]
    fn other_forms_are_refused() {
        for value in ["", "1", "x", "1x", "1x2x3", "1X2", "1x256", "-1x2", "1 x2"] {
            let error = pair::<u8>(value, "--n").unwrap_err();
            assert!(error.starts_with("--n: "), "{error}");
        }
        for value in ["0x1", "3x4", "4x3"] {
            assert!(power_pair(value, "--n").is_err(), "{value}");
        }
        for value in ["", "-", "1-", "2-1", "1-2-3", "a"] {
            assert!(range::<u8>(value, "--n").is_err(), "{value}");
        }
        for value in [
            "",
            ".",
            ".5",
            "1.",
            "1.0000",
            "-1",
            "+1",
            "1e3",
            "1.+1",
            "4294967.296",
            "inf",
        ] {
            assert!(thousandths(value, "--n").is_err(), "{value}");
        }
        assert_eq!(
            choice("c", "--n", &[("a", 1), ("b", 2)]),
            Err("--n: \"c\" is not one of a, b".to_owned())
        );
    }
}
