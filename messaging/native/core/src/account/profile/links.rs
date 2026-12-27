//! The links a person puts on their profile: a name and an address each, which nobody checks. Those that come are read by the
//! same rules as those typed, so none is shown here that couldn't be made here.
use super::one_line;
use crate::json;
use crate::json::Json;
use crate::text::{is_gap, units};

/// How many a profile has at most, and how long each part may be.
pub const MOST: usize = 5;
const MOST_NAME: usize = 24;
const MOST_ADDRESS: usize = 200;

#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub name: String,
    pub address: String,
}

/// Why something can't be a link.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Problem {
    NoName,
    LongName,
    /// The name has a letter that can't be seen.
    UnseenName,
    NoAddress,
    LongAddress,
    Gaps,
    NotSecure,
    NoAddressAtAll,
    /// It names no site, or not plainly.
    NoSite,
}

impl Link {
    /// One as it was typed, made tidy.
    pub fn new(name: &str, address: &str) -> Result<Self, Problem> {
        Self::checked(one_line(name), Self::tidy_address(address))
    }

    pub fn tidy_address(address: &str) -> String {
        let address = units::trim(address);
        let bare = !address.is_empty() && !address.contains("://");
        if bare { format!("https://{address}") } else { address.into() }
    }

    pub fn checked(name: String, address: String) -> Result<Self, Problem> {
        let problem = if name.is_empty() {
            Problem::NoName
        } else if name.chars().count() > MOST_NAME {
            Problem::LongName
        } else if name.contains(is_unseen) {
            Problem::UnseenName
        } else if address.is_empty() {
            Problem::NoAddress
        } else if units::length(&address) > MOST_ADDRESS {
            Problem::LongAddress
        } else if address.contains(|c| is_unseen(c) || is_gap(c)) {
            Problem::Gaps
        } else if !address.starts_with("https://") {
            Problem::NotSecure
        } else if address.contains('\\') {
            Problem::NoAddressAtAll
        } else if !names_a_site(&address["https://".len()..]) {
            Problem::NoSite
        } else {
            return Ok(Self { name, address });
        };
        Err(problem)
    }

    pub fn to_json(&self) -> Json {
        json!({"l": self.name.as_str(), "u": self.address.as_str()})
    }

    /// The links in what was sent or kept, one of each address. None for what is no list, as where nothing was said.
    pub fn read_all(from: &Json) -> Option<Vec<Self>> {
        let mut all: Vec<Self> = vec![];
        for one in from.list()?.iter().take(MOST * 4) {
            let Some((name, address)) = one.get_str("l").zip(one.get_str("u")).filter(|it| units::length(it.0) <= MOST_NAME * 4) else { continue };
            let Ok(link) = Self::checked(one_line(name), address.into()) else { continue };
            if all.len() < MOST && all.iter().all(|it| it.address != link.address) {
                all.push(link);
            }
        }
        Some(all)
    }
}

/// Whether a letter isn't drawn as itself: one that steers, or turns or hides what is around it.
fn is_unseen(c: char) -> bool {
    matches!(c, '\0'..='\x1f' | '\x7f'..='\u{9f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
}

/// Whether an address, after its `https://`, begins with the name of a site as it is shown to people: in plain letters, with a
/// dot in it, no name or password before it, and no other port than the usual one.
fn names_a_site(address: &str) -> bool {
    let site = address.split(['/', '?', '#']).next().unwrap_or_default();
    let site = site.strip_suffix(":443").unwrap_or(site);
    let is_end = |c: Option<&u8>| c.is_some_and(u8::is_ascii_alphanumeric);
    let is_part = |part: &str, most: usize| {
        let bytes = part.as_bytes();
        (1..=most).contains(&bytes.len())
            && is_end(bytes.first())
            && is_end(bytes.last())
            && bytes.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'-')
    };
    let Some((rest, last)) = site.rsplit_once('.') else { return false };
    let is_last = is_part(last, 24) && last.len() > 1 && last.as_bytes()[0].is_ascii_alphabetic();
    site.len() <= 100 && is_last && rest.split('.').all(|part| is_part(part, 63))
}
