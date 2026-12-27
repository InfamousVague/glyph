//! What is being written where the cursor is, that someone or an emoji can be offered for: `@may` or `:joy`. Places are
//! counted in UTF-16 units.
use crate::text::units;
use crate::{calls, wire};
use std::ops::Range;

wire! {
    /// A mention that was put into the words, from its `@` to its end.
    pub struct SearchMade {
        pub from: u32,
        pub to: u32,
    }
}

calls! {
    now {
        /// Where the `@` is of a name that is being written at the cursor, outside the mentions already `made`.
        pub fn search_name_at(words: &str, cursor: u32, made: Vec<SearchMade>) -> Option<u32> {
            let made: Vec<_> = made.iter().map(|it| it.from as usize..it.to as usize).collect();
            name_at(words, cursor as usize, &made).map(|it| it.start as u32)
        }
        /// Where the `:` is of an emoji's code that is being written at the cursor.
        pub fn search_code_at(words: &str, cursor: u32) -> Option<u32> {
            code_at(words, cursor as usize).map(|it| it.start as u32)
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct Writing<'a> {
    /// Where its `@` or `:` is.
    pub start: usize,
    /// What is written after it, up to the cursor.
    pub text: &'a str,
}

/// The longest start of a name that is followed. It may have spaces in it.
const LONGEST_NAME: usize = 40;

/// A name after an `@` that begins a word, on the cursor's line and outside the mentions already `made`.
pub fn name_at<'a>(words: &'a str, cursor: usize, made: &[Range<usize>]) -> Option<Writing<'a>> {
    let before = before(words, cursor)?;
    let mut long = 0;
    let (at, _) = before.char_indices().rev().take(LONGEST_NAME + 1).find(|(_, c)| {
        long += c.len_utf16();
        matches!(c, '@' | '\n' | '\r')
    })?;
    if long > LONGEST_NAME + 1 {
        return None;
    }
    let text = before[at..].strip_prefix('@')?;
    let start = cursor - long;
    let joined = |c: char| c.is_alphanumeric() || "_.@/:+-".contains(c);
    let begins = !before[..at].ends_with(joined) && units::trim_start(text).len() == text.len();
    (begins && !made.iter().any(|it| it.contains(&start))).then_some(Writing { start, text })
}

/// Two letters or more of an emoji's name after a `:` that comes after no letter and no digit, as those in 10:30 do.
pub fn code_at(words: &str, cursor: usize) -> Option<Writing<'_>> {
    let before = before(words, cursor)?;
    let rest = before.trim_end_matches(|c: char| c.is_ascii_alphanumeric() || "_+-".contains(c));
    let text = &before[rest.len()..];
    let ahead = rest.strip_suffix(':')?;
    let is_one = text.len() >= 2 && !ahead.ends_with(char::is_alphanumeric);
    is_one.then(|| Writing { start: cursor - text.len() - 1, text })
}

/// What is before the cursor. None where it is past the end, or within a letter.
fn before(words: &str, cursor: usize) -> Option<&str> {
    let before = units::cut(words, cursor);
    (units::length(before) == cursor).then_some(before)
}
