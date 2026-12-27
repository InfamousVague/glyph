//! What people wrote: how it is compared, the pieces a week's summary is asked for in, and the sections of a chat's map.
pub(crate) mod base64;
pub(crate) mod companies;
pub(crate) mod format;
pub(crate) mod letters;
pub(crate) mod offers;
pub(crate) mod patterns;
pub(crate) mod recap;
pub(crate) mod shown;
pub(crate) mod topics;
pub(crate) mod translate;
pub(crate) mod units;

pub use recap::CALLS as RECAP;
pub use topics::CALLS as TOPICS;

/// A text for comparing: small letters, and straight quotes for curly ones. One letter for each, as Dart has it.
pub(crate) fn fold(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars().map(|c| match c {
        '‘' | '’' => '\'',
        '“' | '”' => '"',
        _ => small(c),
    })
}

/// A small letter, one for each, as Dart has it.
pub(crate) fn small(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// What JavaScript's and Dart's `\s` match.
pub(crate) fn is_gap(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

#[cfg(test)]
mod offer_tests;
