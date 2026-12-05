//! Port of Chunky's trim filters: `inhabited=<ticks|min..max>` and `unmodified=<time>`.

use crate::input;

pub const INHABITED: &str = "inhabited";
pub const UNMODIFIED: &str = "unmodified";
pub const KEYS: [&str; 2] = [INHABITED, UNMODIFIED];
const TICKS_PER_SECOND: i64 = 20;

/// What trim knows about one chunk when it applies filters.
#[derive(Clone, Copy, Debug, Default)]
pub struct TrimChunk {
    pub inhabited_time: i64,
    pub exists: bool,
    /// Unix seconds of the last known change, or 0 when unknown.
    pub last_modified: i64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TimeUnit {
    Seconds,
    Minutes,
    Hours,
    Days,
}

impl TimeUnit {
    fn seconds(self) -> i64 {
        match self {
            Self::Seconds => 1,
            Self::Minutes => 60,
            Self::Hours => 3600,
            Self::Days => 86_400,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum TrimFilter {
    Inhabited { min_ticks: i64, max_ticks: i64 },
    Unmodified { amount: f64, unit: TimeUnit, cutoff: i64 },
}

impl TrimFilter {
    pub fn key(&self) -> &'static str {
        match self {
            Self::Inhabited { .. } => INHABITED,
            Self::Unmodified { .. } => UNMODIFIED,
        }
    }

    pub fn test(&self, chunk: &TrimChunk) -> bool {
        match *self {
            Self::Inhabited { min_ticks, max_ticks } => {
                chunk.inhabited_time >= min_ticks && chunk.inhabited_time <= max_ticks
            }
            Self::Unmodified { cutoff, .. } => {
                !chunk.exists || (chunk.last_modified != 0 && chunk.last_modified <= cutoff)
            }
        }
    }

    pub fn reads_chunk_data(&self) -> bool {
        matches!(self, Self::Inhabited { .. })
    }

    /// The translation key and arguments for the notice shown before confirming a trim.
    pub fn notice(&self) -> (&'static str, Vec<String>) {
        match *self {
            Self::Inhabited { min_ticks, max_ticks } => {
                #[expect(clippy::cast_precision_loss, reason = "display only")]
                let ticks = |t: i64| input::number(t as f64);
                if min_ticks <= 0 {
                    ("format_trim_confirm_inhabited", vec![ticks(max_ticks)])
                } else if max_ticks == i64::MAX {
                    ("format_trim_confirm_inhabited_minimum", vec![ticks(min_ticks)])
                } else {
                    ("format_trim_confirm_inhabited_range", vec![ticks(min_ticks), ticks(max_ticks)])
                }
            }
            Self::Unmodified { amount, unit, .. } => {
                let singular = amount == 1.0;
                let key = match (unit, singular) {
                    (TimeUnit::Minutes, true) => "time_minute",
                    (TimeUnit::Minutes, false) => "time_minutes",
                    (TimeUnit::Hours, true) => "time_hour",
                    (TimeUnit::Hours, false) => "time_hours",
                    (TimeUnit::Days, true) => "time_day",
                    (TimeUnit::Days, false) => "time_days",
                    (TimeUnit::Seconds, true) => "time_second",
                    (TimeUnit::Seconds, false) => "time_seconds",
                };
                let duration = crate::translator::translate(key, &[input::number(amount)]);
                ("format_trim_confirm_unmodified", vec![duration])
            }
        }
    }
}

/// Parses trailing trim tokens; the error holds the offending token.
pub fn parse(tokens: &[String], now_seconds: i64) -> Result<Vec<TrimFilter>, String> {
    let mut filters: Vec<TrimFilter> = Vec::new();
    for (i, token) in tokens.iter().enumerate() {
        let filter = match token.find('=') {
            None if i == 0 => input::try_integer_suffixed(token).map(|max| TrimFilter::Inhabited {
                min_ticks: 0,
                max_ticks: i64::from(max),
            }),
            None => None,
            Some(separator) => {
                let value = &token[separator + 1..];
                match token[..separator].to_lowercase().as_str() {
                    INHABITED => parse_inhabited(value),
                    UNMODIFIED => parse_unmodified(value, now_seconds),
                    _ => None,
                }
            }
        };
        match filter {
            Some(filter) if !filters.iter().any(|f| f.key() == filter.key()) => filters.push(filter),
            _ => return Err(token.clone()),
        }
    }
    Ok(filters)
}

/// Suggests filter keys not used yet; `tokens` ends with the token being typed.
pub fn suggestions(tokens: &[String]) -> Vec<String> {
    let used: Vec<String> = tokens[..tokens.len().saturating_sub(1)]
        .iter()
        .map(|token| token.find('=').map_or(INHABITED.to_string(), |i| token[..i].to_lowercase()))
        .collect();
    KEYS.iter()
        .filter(|key| !used.iter().any(|u| u == *key))
        .map(|key| format!("{key}="))
        .collect()
}

fn parse_inhabited(value: &str) -> Option<TrimFilter> {
    let Some(range) = value.find("..") else {
        return parse_ticks(value).map(|max_ticks| TrimFilter::Inhabited { min_ticks: 0, max_ticks });
    };
    let (min, max) = (&value[..range], &value[range + 2..]);
    if min.is_empty() && max.is_empty() {
        return None;
    }
    let min_ticks = if min.is_empty() { Some(0) } else { parse_ticks(min) }?;
    let max_ticks = if max.is_empty() { Some(i64::MAX) } else { parse_ticks(max) }?;
    (min_ticks <= max_ticks).then_some(TrimFilter::Inhabited { min_ticks, max_ticks })
}

#[expect(clippy::cast_possible_truncation, clippy::cast_precision_loss, reason = "Java Math.round")]
fn parse_unmodified(value: &str, now_seconds: i64) -> Option<TrimFilter> {
    let unit = time_unit(value)?;
    let amount = parse_amount(&value[..value.len() - 1])?;
    let cutoff = now_seconds - (amount * unit.seconds() as f64).round() as i64;
    Some(TrimFilter::Unmodified { amount, unit, cutoff })
}

#[expect(clippy::cast_possible_truncation, clippy::cast_precision_loss, reason = "Java Math.round")]
fn parse_ticks(value: &str) -> Option<i64> {
    let unit = time_unit(value);
    let amount = if unit.is_some() { &value[..value.len() - 1] } else { value };
    let multiplier = unit.map_or(1, |u| u.seconds() * TICKS_PER_SECOND);
    parse_amount(amount).map(|number| (number * multiplier as f64).round() as i64)
}

fn time_unit(value: &str) -> Option<TimeUnit> {
    match value.chars().last()?.to_ascii_lowercase() {
        's' => Some(TimeUnit::Seconds),
        'm' => Some(TimeUnit::Minutes),
        'h' => Some(TimeUnit::Hours),
        'd' => Some(TimeUnit::Days),
        _ => None,
    }
}

fn parse_amount(amount: &str) -> Option<f64> {
    if !amount.chars().last()?.is_ascii_digit() {
        return None;
    }
    input::try_double(amount).filter(|n| n.is_finite() && *n >= 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(text: &str) -> Vec<String> {
        text.split(' ').map(str::to_string).collect()
    }

    #[test]
    fn parses_filters() {
        assert_eq!(parse(&tokens("200"), 0), Ok(vec![TrimFilter::Inhabited { min_ticks: 0, max_ticks: 200 }]));
        assert_eq!(
            parse(&tokens("inhabited=1m..2h"), 0),
            Ok(vec![TrimFilter::Inhabited { min_ticks: 1200, max_ticks: 144_000 }])
        );
        assert_eq!(
            parse(&tokens("inhabited=5s.."), 0),
            Ok(vec![TrimFilter::Inhabited { min_ticks: 100, max_ticks: i64::MAX }])
        );
        assert_eq!(
            parse(&tokens("unmodified=7d"), 1_000_000),
            Ok(vec![TrimFilter::Unmodified { amount: 7.0, unit: TimeUnit::Days, cutoff: 1_000_000 - 604_800 }])
        );
        assert!(parse(&tokens("unmodified=7"), 0).is_err());
        assert!(parse(&tokens("inhabited=.."), 0).is_err());
        assert!(parse(&tokens("inhabited=5..1"), 0).is_err());
        assert_eq!(parse(&tokens("200 inhabited=5"), 0), Err("inhabited=5".into()));
        assert_eq!(parse(&tokens("inhabited=1 300"), 0), Err("300".into()));
        assert!(parse(&[], 0).unwrap().is_empty());
    }

    #[test]
    fn filter_tests() {
        let unmodified = TrimFilter::Unmodified { amount: 1.0, unit: TimeUnit::Days, cutoff: 100 };
        assert!(unmodified.test(&TrimChunk { exists: false, ..TrimChunk::default() }));
        assert!(!unmodified.test(&TrimChunk { exists: true, last_modified: 0, ..TrimChunk::default() }));
        assert!(unmodified.test(&TrimChunk { exists: true, last_modified: 50, ..TrimChunk::default() }));
        assert!(!unmodified.test(&TrimChunk { exists: true, last_modified: 150, ..TrimChunk::default() }));
    }

    #[test]
    fn suggests_unused_keys() {
        assert_eq!(suggestions(&tokens("")), vec!["inhabited=", "unmodified="]);
        assert_eq!(suggestions(&tokens("200 ")), vec!["unmodified="]);
        assert_eq!(suggestions(&tokens("unmodified=1d in")), vec!["inhabited="]);
    }
}
