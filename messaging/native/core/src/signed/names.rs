//! Usernames as they are typed, compared and claimed.
use crate::text::{fold, units};

/// A username as it is compared: no gaps around it, small letters, and no `@` in front.
pub fn tidy_username(typed: &str) -> String {
    let small: String = fold(units::trim(typed)).collect();
    small.trim_start_matches('@').into()
}

/// Whether it can be a username: three to twenty letters, digits, dots and underscores, beginning with a letter or a digit,
/// and no two dots together.
pub fn is_username(typed: &str) -> bool {
    let name = tidy_username(typed);
    let fits = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    (3..=20).contains(&name.len()) && name.bytes().all(|c| fits(c) || b"._".contains(&c)) && fits(name.as_bytes()[0]) && !name.contains("..")
}

/// A username and the relay it is on, where one is typed after it: `maya@relay.example.com`.
pub fn split_username(typed: &str) -> (String, Option<String>) {
    let name = tidy_username(typed);
    match name.split_once('@') {
        Some((name, relay)) => (name.into(), Some(relay.into())),
        None => (name, None),
    }
}
