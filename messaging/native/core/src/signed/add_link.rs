//! The link that adds someone: `https://uplinkmessenger.com/add/maya#KEY@relay.example.com`. What is after the `#` is told
//! to no server. It holds whoever answers for the username to the account the link was made by, whichever relay it is
//! asked of.
use super::names::{is_username, tidy_username};
use super::{NAME, is_hex};
use crate::relays::address::{escaped, is_relay_host, read_query};
use crate::text::units;
use crate::wire;

const SITE: &str = "https://uplinkmessenger.com";
const HOSTS: [&str; 3] = ["uplinkmessenger.com/add/", "satellite.im/add/", "gogho.st/add/"];
const LINE_ENDS: [char; 4] = ['\n', '\r', '\u{2028}', '\u{2029}'];
const LONGEST_WITH_REFERRAL: usize = 512;

wire! {
    /// What a link says that adds someone.
    pub struct AddLink {
        pub username: String,
        /// The name of the account, or the start of it: at least eight of its digits.
        pub key: Option<String>,
        /// The relay the username is on, where it is not Uplink's own; only ever with a key.
        pub relay: Option<String>,
        /// The code of whoever invited.
        pub referral: Option<String>,
    }
}

impl AddLink {
    pub fn read(text: &str) -> Option<Self> {
        let link = units::trim(text);
        let rest = link.strip_prefix("ghostmsg://add/").or_else(|| after_site(link))?;
        let (name, after) = rest.split_at(rest.find(['?', '#']).unwrap_or(rest.len()));
        let name = name.strip_prefix('@').unwrap_or(name);
        let name = name.strip_suffix('/').unwrap_or(name);
        let plain = name.bytes().all(|c| c.is_ascii_alphanumeric() || b"._".contains(&c));
        if !plain || !is_username(name) || after.contains(LINE_ENDS) {
            return None;
        }
        let (query, fragment) = after.split_once('#').unwrap_or((after, ""));
        let fragment = fragment.to_ascii_lowercase();
        let (key, relay) = fragment.split_once('@').unwrap_or((&fragment, ""));
        let key = ((8..=NAME).contains(&key.len()) && is_hex(key, key.len())).then(|| key.to_string());
        let relay = (key.is_some() && is_relay_host(relay)).then(|| relay.to_string());
        // An invitation with a broken end is none.
        let whole = !after.contains('#') || (key.is_some() && relay.is_some() == fragment.contains('@'));
        let referral = if whole && !link.starts_with("http://") && units::length(text) <= LONGEST_WITH_REFERRAL { referral(query) } else { None };
        Some(Self { username: tidy_username(name), key, relay, referral })
    }
}

fn after_site(link: &str) -> Option<&str> {
    let rest = link.strip_prefix("https://").or_else(|| link.strip_prefix("http://"))?;
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    HOSTS.iter().find_map(|host| rest.strip_prefix(host))
}

fn referral(query: &str) -> Option<String> {
    let code = read_query(query.strip_prefix('?')?)?.remove("ref")?.to_ascii_uppercase();
    let fits = |c: u8| (c.is_ascii_uppercase() && !b"ILO".contains(&c)) || matches!(c, b'2'..=b'9');
    (code.len() == 8 && code.bytes().all(fits)).then_some(code)
}

/// The link that adds the account `name` by its `username`. The relay it is on is said only with the name, which holds what
/// that relay answers to the account.
pub fn add_link(username: &str, name: Option<&str>, relay: Option<&str>, referral: Option<&str>) -> String {
    let asked = referral.map(|code| format!("?ref={}", escaped(code))).unwrap_or_default();
    let relay = relay.map(|relay| units::trim(relay).to_ascii_lowercase()).filter(|relay| is_relay_host(relay));
    let relay = relay.map(|relay| format!("@{relay}")).unwrap_or_default();
    let name = name.filter(|name| is_hex(name, NAME)).map(|name| format!("#{name}{relay}")).unwrap_or_default();
    format!("{SITE}/add/{username}{asked}{name}")
}
