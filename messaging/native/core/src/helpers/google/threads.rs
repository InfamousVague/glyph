//! Google Messages conversation numbers. A group is identified by its full conversation id, even when two ids hash alike.
use super::business::gm_business;
use crate::text::units;
use crate::time::MINUTE;
use crate::{calls, names, wire};
use std::collections::HashSet;

const SHORTCUT: &str = "gm:shortcut:";
const UNKNOWN: &str = "gm:unverified:";
pub(super) const DESKTOP: i64 = -2_000_000_000;

names! {
    pub enum GmNumber { Direct, Group, Desktop, Media, Picture, Message, Cache }
}
wire! {
    pub struct GmSource {
        pub conversation: String,
        pub group: bool,
    }
    pub struct GmTarget {
        pub shortcut: bool,
        pub id: String,
    }
    pub struct GmAction {
        pub shortcut: Option<String>,
        pub posted: i64,
        pub group: bool,
        /// Local identity of the PendingIntent. No Android handle crosses.
        pub reply: Option<i32>,
        pub tokens: Vec<String>,
    }
}

pub(super) fn hash(s: &str) -> i64 {
    i64::from(s.encode_utf16().fold(0x811c9dc5u32, |h, c| (h ^ u32::from(c)).wrapping_mul(0x01000193)) & 0x3fff_ffff)
}
fn java(s: &str) -> i64 {
    i64::from(s.encode_utf16().fold(0u32, |h, c| h.wrapping_mul(31).wrapping_add(u32::from(c))) & 0x7fff_ffff)
}
/// A direct conversation as the Android bridge numbered it before the port.
pub(super) fn old_direct(id: &str) -> i64 {
    -1 - java(id)
}
pub(super) fn normalized(address: &str) -> String {
    if gm_placeholder(address) {
        return address.trim().into();
    }
    if let Some(key) = gm_business(address).key {
        return format!("business:{key}");
    }
    let digits: String = address.chars().filter(char::is_ascii_digit).collect();
    if digits.len() < 7 { address.trim().to_lowercase() } else { digits[digits.len().saturating_sub(10)..].into() }
}

calls! {
    now {
        /// The provider's existing direct numbers remain valid. New numbers avoid the desktop and the missing-thread sentinel.
        pub fn gm_number(kind: GmNumber, id: &str, kept: Option<i64>) -> i64 {
            match kind {
                GmNumber::Direct => {
                    if let Some(existing) = kept.filter(|it| *it != -1 && *it != 0) {
                        return existing;
                    }
                    let old = old_direct(id);
                    if old > DESKTOP && old != -1 { old } else { -2 - java(id) % 1_999_999_998 }
                }
                GmNumber::Group => -2 - java(&format!("gm:group:{id}")) % 1_999_999_998,
                GmNumber::Desktop => DESKTOP - hash(id),
                GmNumber::Media => 1_000_000_000_000 + java(id),
                GmNumber::Picture => hash(&format!("p:{id}")),
                GmNumber::Message => hash(&format!("m:{id}")),
                GmNumber::Cache => hash(id),
            }
        }
        /// The number of an outgoing chat before Google has named it.
        pub fn gm_pending(addresses: Vec<&str>) -> i64 {
            let mut addresses: Vec<_> = addresses.into_iter().map(str::trim).collect();
            addresses.sort_by(|a, b| units::order(a, b));
            gm_number(GmNumber::Direct, &format!("to:{}", addresses.join(",")), None)
        }
        /// A group placeholder is never a direct recipient.
        pub fn gm_placeholder(address: &str) -> bool {
            units::trim(address).to_ascii_lowercase().ends_with("@rcs.google.com")
        }
        /// The common lookup key of two direct chats with the same people.
        pub fn gm_people_key(addresses: Vec<&str>) -> String {
            let mut keys: Vec<_> = addresses.into_iter().map(normalized).collect();
            keys.sort_by(|a, b| units::order(a, b));
            keys.dedup();
            keys.join(",")
        }
        /// One notification of a group can have a single visible writer.
        pub fn gm_group_notice(flagged: bool, senders: Vec<&str>, address_count: i32, known: bool) -> bool {
            flagged || address_count > 1 || known || senders.into_iter().map(|s| s.trim().to_lowercase()).collect::<HashSet<_>>().len() > 1
        }
        /// Conversation identity supplied by Android, kept apart from the web session.
        pub fn gm_notice_id(shortcut: Option<&str>, key: &str) -> String {
            shortcut.filter(|s| !s.trim().is_empty()).map_or_else(|| format!("{UNKNOWN}{key}"), |s| format!("{SHORTCUT}{s}"))
        }
        /// None for a direct chat, empty for a group the phone cannot identify.
        pub fn gm_binding(thread: i64, rows: Vec<GmSource>) -> Option<String> {
            if !rows.iter().any(|row| row.group) {
                return None;
            }
            if let [one] = rows.as_slice() {
                let id = &one.conversation;
                if !id.trim().is_empty() && !id.starts_with(UNKNOWN) && gm_number(GmNumber::Group, id, None) == thread {
                    return Some(id.clone());
                }
            }
            Some(String::new())
        }
        /// Where a selected phone group can be reached. A failed group reply has no other destination.
        pub fn gm_group_target(thread: i64, selected: &str, current: Option<&str>, google_default: bool) -> Option<GmTarget> {
            if !google_default
                || selected.trim().is_empty()
                || Some(selected) != current
                || selected.starts_with(UNKNOWN)
                || thread != gm_number(GmNumber::Group, selected, None)
            {
                return None;
            }
            let shortcut = selected.strip_prefix(SHORTCUT);
            let id = shortcut.unwrap_or(selected);
            (!id.trim().is_empty()).then(|| GmTarget { shortcut: shortcut.is_some(), id: id.into() })
        }
        /// Selects a current, exclusive group reply action by its position in the active notifications.
        pub fn gm_reply(shortcut: &str, now: i64, active: Vec<GmAction>) -> Option<u32> {
            let mut matches = active.iter().enumerate().filter(|(_, one)| one.shortcut.as_deref() == Some(shortcut));
            let (index, one) = matches.next()?;
            if matches.next().is_some() || !one.group || one.posted <= 0 || !(0..=15 * MINUTE).contains(&now.saturating_sub(one.posted)) {
                return None;
            }
            let reply = one.reply?.to_string();
            (active.iter().flat_map(|it| &it.tokens).filter(|token| **token == reply).count() == 1).then_some(index as u32)
        }
        /// Rechecks a desktop group against the current session and every conversation with this number.
        pub fn gm_desktop_group(
            thread: i64,
            selected: &str,
            current: Option<&str>,
            chats: Vec<GmSource>,
            paired: bool,
            connected: bool,
            inactive: bool,
        ) -> Option<String> {
            let current = current?;
            if !paired || !connected || inactive || selected.strip_prefix("desktop:") != Some(current) {
                return None;
            }
            let mut found = chats.iter().filter(|one| gm_number(GmNumber::Desktop, &one.conversation, None) == thread);
            let matched = found.next()?;
            (matched.group && matched.conversation == current && found.next().is_none()).then(|| current.into())
        }
    }
}
