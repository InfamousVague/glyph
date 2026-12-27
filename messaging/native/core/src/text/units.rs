//! Texts as Dart counts and orders them, by their UTF-16 units: every limit and every order the app has kept or sent goes
//! by these.
#![allow(dead_code)] // until the parts it is for are here
use std::cmp::Ordering;

pub fn length(text: &str) -> usize {
    text.encode_utf16().count()
}

/// The start of a text, `most` units of it and no half letter.
pub fn cut(text: &str, most: usize) -> &str {
    let mut left = most;
    let end = text.char_indices().find(|(_, c)| left.checked_sub(c.len_utf16()).map(|rest| left = rest).is_none());
    end.map_or(text, |(at, _)| &text[..at])
}

/// The same, with � for half a letter at its end: what a text that Dart cut there is written and hashed as.
pub fn start(text: &str, most: usize) -> String {
    let start = cut(text, most);
    let half = if start.len() < text.len() && length(start) < most { "\u{fffd}" } else { "" };
    format!("{start}{half}")
}

pub fn order(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// A text with no gaps around it, and one with none before it.
pub fn trim(text: &str) -> &str {
    text.trim_matches(is_gap)
}
pub fn trim_start(text: &str) -> &str {
    text.trim_start_matches(is_gap)
}

/// What Dart's `trim` takes away: U+0085 too, which is no gap to its `\s` ([`super::is_gap`]).
fn is_gap(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

/// Dart's int.tryParse with the default radix. Signed decimal or a hexadecimal bit pattern.
pub fn integer(text: &str) -> Option<i64> {
    let s = trim(text);
    let raw = s.strip_prefix(['+', '-']).unwrap_or(s);
    if let Some(hex) = raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")) {
        if !hex.as_bytes().first()?.is_ascii_hexdigit() {
            return None;
        }
        let n = u64::from_str_radix(hex, 16).ok()? as i64;
        return Some(if s.starts_with('-') { n.wrapping_neg() } else { n });
    }
    s.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_integers_and_hexadecimal_settings() {
        assert_eq!(integer("\u{feff}+1234\u{85}"), Some(1234));
        assert_eq!(integer("0x1e6b"), Some(7787));
        assert_eq!(integer("-0Xf"), Some(-15));
        assert_eq!(integer("0xffffffffffffffff"), Some(-1));
        assert_eq!(integer("0x+1"), None);
        assert_eq!(integer("9223372036854775808"), None);
        assert_eq!(integer("0x10000000000000000"), None);
    }

    #[test]
    fn they_are_counted_as_dart_counts() {
        assert_eq!((length("é🚀a"), cut("é🚀a", 2), cut("é🚀a", 3), cut("é🚀a", 9)), (4, "é", "é🚀", "é🚀a"));
        assert_eq!((start("é🚀a", 2), start("é🚀a", 3), start("é", 2)), ("é\u{fffd}".into(), "é🚀".into(), "é".into()));
        assert_eq!(order("🚀", "\u{ff5e}"), Ordering::Less);
        assert_eq!(trim("\u{feff} \u{85}a b\u{3000}\n"), "a b");
    }
}
