//! Ports of Chunky's `Input` and `Formatting` helpers.

use crate::iterator::pattern;
use crate::selection::Selection;
use crate::shape::shape_type;

fn suffix_value(suffix: char) -> Option<f64> {
    match suffix.to_ascii_lowercase() {
        'c' => Some(16.0),
        'r' => Some(512.0),
        'k' => Some(1000.0),
        _ => None,
    }
}

/// Java's `Double.parseDouble`, which also accepts a trailing `d`/`f` and surrounding spaces.
pub fn try_double(input: &str) -> Option<f64> {
    let trimmed = input.trim();
    let number = trimmed
        .strip_suffix(['d', 'D', 'f', 'F'])
        .filter(|rest| !rest.is_empty())
        .unwrap_or(trimmed);
    number.parse().ok()
}

pub fn try_double_suffixed(input: &str) -> Option<f64> {
    let last = input.chars().last()?;
    match suffix_value(last) {
        Some(multiplier) => try_double(&input[..input.len() - last.len_utf8()]).map(|d| d * multiplier),
        None => try_double(input),
    }
}

pub fn try_integer(input: &str) -> Option<i32> {
    input.parse().ok()
}

#[expect(clippy::cast_possible_truncation, reason = "suffix values are whole numbers")]
pub fn try_integer_suffixed(input: &str) -> Option<i32> {
    let last = input.chars().last()?;
    match suffix_value(last) {
        Some(multiplier) => try_integer(&input[..input.len() - last.len_utf8()])
            .map(|i| i.wrapping_mul(multiplier as i32)),
        None => try_integer(input),
    }
}

pub fn try_sign(input: &str) -> Option<f64> {
    match input.chars().next()? {
        '-' => Some(-1.0),
        '+' => Some(1.0),
        _ => None,
    }
}

pub fn is_past_world_limit(value: f64) -> bool {
    value.abs() > 3e7
}

pub fn try_shape(input: &str) -> Option<String> {
    let lower = input.to_lowercase();
    shape_type::ALL.contains(&lower.as_str()).then_some(lower)
}

pub fn try_pattern(input: &str) -> Option<String> {
    let lower = input.to_lowercase();
    pattern::ALL.contains(&lower.as_str()).then_some(lower)
}

/// Java's `DecimalFormat("#.##")`: up to two decimals, half-even rounding, no trailing zeros.
pub fn number(value: f64) -> String {
    if !value.is_finite() {
        return value.to_string();
    }
    let mut text = format!("{value:.2}");
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

/// Java's `String.format("%.Nf")`, which rounds the shortest decimal form half-up.
pub fn fixed(value: f64, places: usize) -> String {
    if !value.is_finite() {
        return value.to_string();
    }
    let shortest = format!("{}", value.abs());
    let (int_part, frac_part) = shortest.split_once('.').unwrap_or((&shortest, ""));
    let mut digits: Vec<u8> = int_part.bytes().chain(frac_part.bytes().chain(std::iter::repeat(b'0')).take(places)).collect();
    if frac_part.as_bytes().get(places).is_some_and(|&d| d >= b'5') {
        let mut i = digits.len();
        loop {
            if i == 0 {
                digits.insert(0, b'1');
                break;
            }
            i -= 1;
            if digits[i] == b'9' {
                digits[i] = b'0';
            } else {
                digits[i] += 1;
                break;
            }
        }
    }
    let split = digits.len() - places;
    let mut text = String::from_utf8_lossy(&digits[..split]).into_owned();
    if places > 0 {
        text.push('.');
        text.push_str(&String::from_utf8_lossy(&digits[split..]));
    }
    if value.is_sign_negative() {
        text.insert(0, '-');
    }
    text
}

pub fn radius(selection: &Selection) -> String {
    if selection.shape == shape_type::RECTANGLE || selection.shape == shape_type::ELLIPSE {
        format!("{}, {}", number(selection.radius_x), number(selection.radius_z))
    } else {
        number(selection.radius_x)
    }
}

pub fn worlds(names: &[String]) -> String {
    names
        .iter()
        .map(|name| name.strip_prefix("minecraft:").unwrap_or(name))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suffixes() {
        assert_eq!(try_double_suffixed("2c"), Some(32.0));
        assert_eq!(try_double_suffixed("1r"), Some(512.0));
        assert_eq!(try_double_suffixed("1.5k"), Some(1500.0));
        assert_eq!(try_double_suffixed("-20"), Some(-20.0));
        assert_eq!(try_double_suffixed("x"), None);
        assert_eq!(try_double_suffixed(""), None);
        assert_eq!(try_integer_suffixed("3k"), Some(3000));
        assert_eq!(try_integer_suffixed("3.5k"), None);
    }

    #[test]
    fn number_format() {
        assert_eq!(number(500.0), "500");
        assert_eq!(number(1.005), "1");
        assert_eq!(number(2.5), "2.5");
        assert_eq!(number(-12.345), "-12.35");
        assert_eq!(number(0.125), "0.12");
        assert_eq!(number(29_999_984.0), "29999984");
        assert_eq!(number(-0.001), "-0");
    }

    #[test]
    fn fixed_format() {
        assert_eq!(fixed(0.125, 2), "0.13");
        assert_eq!(fixed(1.005, 2), "1.01");
        assert_eq!(fixed(99.999, 2), "100.00");
        assert_eq!(fixed(12.0, 2), "12.00");
        assert_eq!(fixed(3.25, 1), "3.3");
        assert_eq!(fixed(0.0, 3), "0.000");
        assert_eq!(fixed(1234.5678, 3), "1234.568");
    }
}
