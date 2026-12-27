//! A person's number and their accounts on other networks: how each is written so that two of one compare, and what it is
//! watched by on a relay, which is a hash and names nobody.
use crate::crypto::sha256;
use crate::files::hex;
use crate::signed::tidy_username;
use crate::text::units;

/// A number as the relay reads it, including a number the person is still typing.
pub fn tidy_number(typed: &str) -> String {
    let typed = units::trim(typed);
    let (plus, rest) = typed.strip_prefix('+').map_or((false, typed), |rest| (true, rest));
    if rest.is_empty() || !rest.bytes().all(|c| c.is_ascii_digit() || b" ().-".contains(&c)) {
        return String::new();
    }
    let digits: String = rest.chars().filter(char::is_ascii_digit).collect();
    if plus || digits.len() == 11 && digits.starts_with('1') {
        format!("+{digits}")
    } else if digits.len() == 10 {
        format!("+1{digits}")
    } else {
        digits
    }
}

/// A whole number, including the country.
pub fn number(typed: &str) -> Option<String> {
    let number = tidy_number(typed);
    let digits = number.strip_prefix('+')?;
    let is_whole = match digits.as_bytes() {
        [b'1', area, ..] => digits.len() == 11 && matches!(area, b'2'..=b'9'),
        [first, ..] => *first != b'0' && (8..=15).contains(&digits.len()),
        [] => false,
    };
    is_whole.then_some(number)
}

/// A number as it is shown.
pub fn shown(number: &str) -> String {
    match number.strip_prefix("+1").filter(|it| it.len() == 10 && matches!(it.as_bytes()[0], b'2'..=b'9') && it.bytes().all(|c| c.is_ascii_digit())) {
        Some(it) => format!("+1 ({}) {}-{}", &it[..3], &it[3..6], &it[6..]),
        None => number.into(),
    }
}

/// Whether a handle can be one on a network, by the id the network has here. It is compared as a username is.
pub fn is_handle(network: &str, handle: &str) -> bool {
    let is_plain = |it: &str| (1..=64).contains(&it.len()) && it.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"._-".contains(&c));
    let handle = tidy_username(handle);
    match network {
        "mastodon" => handle.split_once('@').is_some_and(|(name, site)| is_plain(name) && is_site(site)),
        "bluesky" => is_site(&handle),
        _ => is_plain(&handle),
    }
}

fn is_site(name: &str) -> bool {
    let fits = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    let is_part = |part: &str| {
        let ends = part.bytes().next().zip(part.bytes().last());
        part.len() <= 63 && ends.is_some_and(|(a, z)| fits(a) && fits(z)) && part.bytes().all(|c| fits(c) || c == b'-')
    };
    let Some((rest, last)) = name.rsplit_once('.') else { return false };
    (2..=24).contains(&last.len()) && last.bytes().all(|c| c.is_ascii_lowercase()) && rest.split('.').all(is_part)
}

/// What a handle is kept and watched by on a relay.
pub fn handle_key(network: &str, handle: &str) -> String {
    hex(&sha256(format!("ghost-handle v1|{network}|{}", tidy_username(handle)).as_bytes()))
}
