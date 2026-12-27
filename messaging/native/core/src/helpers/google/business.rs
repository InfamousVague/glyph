//! RCS businesses can be identified by an agent address or by its base32 name in the phone's address book.
use crate::json::{Json, Map};
use crate::{calls, wire};
use std::collections::{BTreeMap, HashSet};

const BOT: &str = "@bot.rcs.google.com";

wire! {
    pub struct GmBusiness {
        pub stand_in: bool,
        pub id: Option<String>,
        pub key: Option<String>,
        pub name: Option<String>,
    }
    pub struct GmKept {
        pub title: Option<String>,
        pub group: bool,
        pub addresses: Vec<String>,
    }
}

calls! {
    now {
        /// The identity, lookup key and fallback label of a business sender.
        pub fn gm_business(address: &str) -> GmBusiness {
            let a = address.trim();
            let stand_in = a.to_ascii_lowercase().ends_with(BOT);
            let id = if stand_in {
                decode(&a[..a.len() - BOT.len()]).and_then(|s| s.split('\x1f').map(str::trim).find(|v| !v.is_empty()).map(String::from))
            } else {
                a.rsplit_once('@')
                    .filter(|(name, host)| !name.is_empty() && (host.eq_ignore_ascii_case("goog") || host.to_ascii_lowercase().ends_with(".goog")))
                    .map(|_| a.to_string())
            };
            let name = id.as_deref().and_then(|s| s.split('@').next()).map(str::trim).filter(|v| !v.is_empty()).map(String::from);
            let key = if id.is_none() && stand_in && a.len() > BOT.len() {
                Some(a[..a.len() - BOT.len()].to_lowercase())
            } else {
                name.as_deref().map(str::to_lowercase)
            };
            GmBusiness { stand_in, id, key, name }
        }
        /// Whether this is a name someone gave the business.
        pub fn gm_is_name(title: &str, address: Option<&str>) -> bool {
            let title = title.trim();
            !title.is_empty()
                && gm_business(title).key.is_none()
                && address.is_none_or(|a| {
                    let lower = title.to_lowercase();
                    lower != a.trim().to_lowercase() && gm_business(a).key.as_deref() != Some(&lower)
                })
        }
        /// The newest name of each direct business chat. The database returns them oldest first.
        pub fn gm_names(chats: Vec<GmKept>) -> String {
            let mut names = BTreeMap::new();
            for chat in chats {
                let Some(key) = chat.business() else { continue };
                let Some(title) = chat.title else { continue };
                if gm_is_name(&title, Some(&chat.addresses[0])) {
                    names.insert(key, Json::from(title.trim()));
                }
            }
            Json::Map(Map(names.into_iter().collect())).to_string()
        }
        /// Which direct chats to bring together, including notifications that gave only the name.
        pub fn gm_same_business(key: &str, name: &str, chat: GmKept) -> bool {
            if chat.group {
                return false;
            }
            if chat.addresses.is_empty() {
                return gm_is_name(name, None) && chat.title.as_deref().map(str::trim) == Some(name.trim());
            }
            chat.business().as_deref() == Some(key)
        }
        /// Takes pins and mutes from any joined thread, an archive from all, only onto an empty thread.
        pub fn gm_join_flags(flags: Vec<String>, from: Vec<String>, to: i64, fresh: bool, every: bool) -> Vec<String> {
            let had: HashSet<_> = flags.iter().collect();
            let carry = fresh && !from.is_empty() && if every { from.iter().all(|it| had.contains(it)) } else { from.iter().any(|it| had.contains(it)) };
            let gone: HashSet<_> = from.into_iter().collect();
            let mut flags = flags;
            flags.retain(|it| !gone.contains(it));
            if carry && !flags.contains(&to.to_string()) {
                flags.push(to.to_string());
            }
            flags
        }
        /// The group name embedded in the provider's stand-in address.
        pub fn gm_group_name(address: &str) -> String {
            let code = address.split('@').next().unwrap_or_default();
            decode(code)
                .and_then(|it| it.split('\x1f').next().map(|s| s.replace('+', " ").trim().to_string()).filter(|s| !s.is_empty()))
                .unwrap_or_else(|| "Group chat".into())
        }
    }
}

impl GmKept {
    pub(super) fn business(&self) -> Option<String> {
        if self.group || self.addresses.len() != 1 {
            return None;
        }
        gm_business(&self.addresses[0]).key
    }
}

fn decode(code: &str) -> Option<String> {
    let mut bytes = Vec::new();
    let (mut bits, mut word) = (0, 0u16);
    for ch in code.trim().trim_end_matches('=').bytes() {
        let value = match ch.to_ascii_uppercase() {
            c @ b'A'..=b'Z' => c - b'A',
            c @ b'2'..=b'7' => c - b'2' + 26,
            _ => return None,
        };
        word = (word << 5) | u16::from(value);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            bytes.push((word >> bits) as u8)
        }
    }
    let text = String::from_utf8(bytes).ok()?;
    (!text.trim().is_empty() && !text.chars().any(|c| c == char::REPLACEMENT_CHARACTER || c.is_control() && c != '\x1f')).then_some(text)
}
