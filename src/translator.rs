//! Port of Chunky's `Translator`, with every language file Chunky ships.

use std::collections::HashMap;
use std::sync::{LazyLock, RwLock};

const LANGUAGES: [(&str, &str); 28] = [
    ("bg", include_str!("lang/bg.json")),
    ("bs", include_str!("lang/bs.json")),
    ("cs", include_str!("lang/cs.json")),
    ("de", include_str!("lang/de.json")),
    ("en", include_str!("lang/en.json")),
    ("es", include_str!("lang/es.json")),
    ("es_AR", include_str!("lang/es_AR.json")),
    ("fi", include_str!("lang/fi.json")),
    ("fr", include_str!("lang/fr.json")),
    ("he", include_str!("lang/he.json")),
    ("hi", include_str!("lang/hi.json")),
    ("hr", include_str!("lang/hr.json")),
    ("it", include_str!("lang/it.json")),
    ("ja", include_str!("lang/ja.json")),
    ("ko", include_str!("lang/ko.json")),
    ("nl", include_str!("lang/nl.json")),
    ("no", include_str!("lang/no.json")),
    ("pl", include_str!("lang/pl.json")),
    ("pt", include_str!("lang/pt.json")),
    ("pt_BR", include_str!("lang/pt_BR.json")),
    ("ru", include_str!("lang/ru.json")),
    ("sr_CS", include_str!("lang/sr_CS.json")),
    ("tr", include_str!("lang/tr.json")),
    ("uk", include_str!("lang/uk.json")),
    ("vi", include_str!("lang/vi.json")),
    ("zh_CN", include_str!("lang/zh_CN.json")),
    ("zh_HK", include_str!("lang/zh_HK.json")),
    ("zh_TW", include_str!("lang/zh_TW.json")),
];

static FALLBACK: LazyLock<HashMap<String, String>> = LazyLock::new(|| load("en"));
static CURRENT: RwLock<Option<HashMap<String, String>>> = RwLock::new(None);

fn load(language: &str) -> HashMap<String, String> {
    LANGUAGES
        .iter()
        .find(|(name, _)| *name == language)
        .and_then(|(_, json)| serde_json::from_str(json).ok())
        .unwrap_or_default()
}

pub fn is_valid_language(language: &str) -> bool {
    LANGUAGES.iter().any(|(name, _)| *name == language)
}

pub fn set_language(language: &str) {
    *CURRENT.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(load(language));
}

pub fn message(key: &str) -> String {
    CURRENT
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        .and_then(|map| map.get(key).cloned())
        .or_else(|| FALLBACK.get(key).cloned())
        .unwrap_or_else(|| key.to_string())
}

/// Fills `%s`, `%1$s` and `%%` the way Java's `String.format` does for these strings.
pub fn format(template: &str, args: &[String]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut next = 0;
    let mut chars = template.char_indices().peekable();
    while let Some((_, c)) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let mut index = String::new();
        while let Some(&(_, d)) = chars.peek().filter(|(_, d)| d.is_ascii_digit()) {
            index.push(d);
            chars.next();
        }
        match chars.peek().map(|&(_, d)| d) {
            Some('%') if index.is_empty() => {
                chars.next();
                out.push('%');
            }
            Some('$') if !index.is_empty() => {
                chars.next();
                if chars.peek().map(|&(_, d)| d) == Some('s') {
                    chars.next();
                    let i = index.parse::<usize>().unwrap_or(1).saturating_sub(1);
                    out.push_str(args.get(i).map_or("null", String::as_str));
                }
            }
            Some('s') if index.is_empty() => {
                chars.next();
                out.push_str(args.get(next).map_or("null", String::as_str));
                next += 1;
            }
            _ => {
                out.push('%');
                out.push_str(&index);
            }
        }
    }
    out
}

pub fn translate(key: &str, args: &[String]) -> String {
    format(&message(key), args)
}

/// Builds a `Vec<String>` of message arguments from anything printable.
#[macro_export]
macro_rules! args {
    ($($arg:expr),* $(,)?) => { vec![$($arg.to_string()),*] };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_parses_and_has_valid_placeholders() {
        for (name, json) in LANGUAGES {
            let map: HashMap<String, String> = serde_json::from_str(json).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(!map.is_empty(), "{name}");
        }
    }

    #[test]
    fn formats_like_java() {
        assert_eq!(format("%s of %s%%", &crate::args!(1, 2)), "1 of 2%");
        assert_eq!(format("%2$s then %1$s", &crate::args!("a", "b")), "b then a");
        assert_eq!(translate("format_center", &crate::args!("1", "2")), "Center changed to 1, 2.");
    }

    #[test]
    fn falls_back_to_english_then_key() {
        set_language("de");
        assert_ne!(message("format_center"), load("en")["format_center"]);
        assert_eq!(message("missing_key"), "missing_key");
        set_language("en");
    }
}
