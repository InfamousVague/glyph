//! Registry views retain SDK callback order. The host owns object identity,
//! generic fill types and widget handles, never installation or scope rules.
use super::device::PluginBinding;
use super::shelf::{BuiltInPlugin, PluginArea, PluginPageRule, plugin_catalog};
use super::sync::plugin_sync_said;
use super::threads::{PluginPeople, PluginPerson, plugin_people};
use crate::strangers::incoming::plugin_word_edit;
use crate::{calls, names, sign_ins::turns::PluginSaid, strangers::incoming::kind_threshold, wire};
pub mod records;

names! {
    pub enum RegistryAdd { Unavailable, Choose, Connect, Add }
    pub enum RegistryHint { Unavailable, Requirement, Circle, Scoped, Network, None }
}

wire! {
    pub struct RegistryFeature {
        pub circle_only: bool,
        pub available: bool,
        pub add: RegistryAdd,
        pub hint: RegistryHint,
    }
    pub struct RegistryEntry {
        pub circle: bool,
        pub text: bool,
        pub incoming: bool,
    }
    pub struct RegistryIndex {
        pub circles: Vec<u32>,
        pub text: Vec<u32>,
        pub incoming: Vec<u32>,
    }
    pub struct RegistryFill {
        pub entry: u32,
        pub slot: u32,
    }
    pub struct RegistryListing {
        pub index: Option<u32>,
        pub withdrawn: bool,
    }
    pub struct RegistryPages {
        pub listed: Vec<u32>,
        pub inline: Vec<u32>,
    }
    pub struct RegistryKind {
        pub hidden: bool,
        pub switch_key: String,
        pub words_key: String,
    }
    pub struct RegistryKinds {
        pub enabled: Vec<u32>,
        pub level: u32,
        pub lesser: u32,
    }
    pub struct RegistryButtons {
        pub tap: bool,
        pub word: bool,
        pub end: bool,
        pub avatar: bool,
    }
    pub struct RegistryOption {
        pub selected: Option<u32>,
        pub checked: Vec<bool>,
    }
    pub struct RegistryThread {
        pub people: Vec<PluginPerson>,
        pub grouped: bool,
        pub heard: bool,
    }
    pub struct RegistryHeader {
        pub contact: bool,
        pub group: bool,
        pub use_heard: bool,
        pub outgoing: Option<bool>,
    }
}

fn indexes<T>(rows: &[T], keep: impl Fn(&T) -> bool) -> Vec<u32> {
    rows.iter().enumerate().filter_map(|(i, row)| keep(row).then_some(i as u32)).collect()
}

calls! {
    now {
        pub fn registry_homes() -> Vec<BuiltInPlugin> {
            plugin_catalog(false).into_iter().filter(|p| p.area != PluginArea::Connections).collect()
        }
        pub fn registry_preferences(area: PluginArea) -> bool {
            area.in_settings()
        }
        pub fn registry_circle(circle: bool, device: bool) -> bool {
            circle && !device
        }
        /// None identifies a non-network plugin. A network with no adapter
        /// reports false, which takes precedence even over a custom hint.
        pub fn registry_feature(circle: bool, device: bool, connection: Option<bool>, requirement: bool) -> RegistryFeature {
            let circle_only = registry_circle(circle, device);
            let available = connection.unwrap_or(true);
            let add = if !available {
                RegistryAdd::Unavailable
            } else if circle_only {
                RegistryAdd::Choose
            } else if connection.is_some() {
                RegistryAdd::Connect
            } else {
                RegistryAdd::Add
            };
            let hint = if !available {
                RegistryHint::Unavailable
            } else if requirement {
                RegistryHint::Requirement
            } else if circle_only {
                RegistryHint::Circle
            } else if circle {
                RegistryHint::Scoped
            } else if connection.is_some() {
                RegistryHint::Network
            } else {
                RegistryHint::None
            };
            RegistryFeature { circle_only, available, add, hint }
        }
        pub fn registry_network(present: bool, soon: bool, listed: bool) -> bool {
            present && !soon && listed
        }
        pub fn registry_index(entries: Vec<RegistryEntry>) -> RegistryIndex {
            RegistryIndex {
                circles: indexes(&entries, |e| e.circle),
                text: indexes(&entries, |e| e.text),
                incoming: indexes(&entries, |e| e.incoming),
            }
        }
        /// A null slot is handled by a different SDK callback type.
        pub fn registry_fills(name: &str, entries: Vec<Vec<Option<&str>>>) -> Vec<RegistryFill> {
            let mut fills = vec![];
            for (entry, slots) in entries.into_iter().enumerate() {
                for (slot, id) in slots.into_iter().enumerate() {
                    if id == Some(name) {
                        fills.push(RegistryFill { entry: entry as u32, slot: slot as u32 });
                    }
                }
            }
            fills
        }
        /// None asks the host for the live circle permission. Never inspect
        /// the circle for an expired handle or an ungranted session.
        pub fn registry_authorization(binding: PluginBinding, device: bool, circle: bool) -> Option<bool> {
            match binding {
                PluginBinding::Expired => Some(false),
                PluginBinding::Device => Some(device),
                PluginBinding::Circle => (!circle).then_some(false),
            }
        }
        pub fn registry_terms(raw: Option<&str>) -> Vec<String> {
            plugin_word_edit(raw.unwrap_or_default(), None).unwrap_or_default().lines().map(String::from).collect()
        }
        pub fn registry_prefix(id: &str) -> String {
            format!("plugin_{id}_")
        }
        pub fn registry_flag(on: bool) -> String {
            if on { "on" } else { "off" }.into()
        }
        pub fn registry_error(id: &str, message: &str) -> String {
            format!("{id}: {}", message.split('\n').next().unwrap_or_default())
        }
        pub fn registry_pages(rows: Vec<PluginPageRule>) -> RegistryPages {
            RegistryPages { listed: indexes(&rows, |r| r.listed), inline: indexes(&rows, |r| r.show_inline) }
        }
        pub fn registry_levels(id: &str, key: Option<&str>, choices: u32) -> bool {
            matches!(id, "spam" | "kinds") && key == Some("level") && choices > 0
        }
        pub fn registry_option(choices: Vec<&str>, saved: Option<&str>, fallback: Option<&str>) -> RegistryOption {
            let chosen = saved.or(fallback);
            let checked: Vec<_> = choices.into_iter().map(|v| Some(v) == chosen).collect();
            RegistryOption { selected: checked.iter().position(|v| *v).map(|i| i as u32), checked }
        }
        pub fn registry_kind(id: &str) -> RegistryKind {
            RegistryKind {
                hidden: matches!(id, "debt" | "political" | "sales" | "scams"),
                switch_key: format!("kind_{id}"),
                words_key: format!("words_{id}"),
            }
        }
        pub fn registry_kinds(level: Option<&str>, enabled: Vec<bool>) -> RegistryKinds {
            let lesser = kind_threshold(level);
            RegistryKinds {
                enabled: indexes(&enabled, |on| *on),
                level: match lesser {
                    0 => 0,
                    1 => 2,
                    _ => 1,
                },
                lesser,
            }
        }
        /// One call for the visible list and backlog. The host keeps both preview strings.
        /// Even a blank incoming message takes precedence over an outgoing reply.
        pub fn registry_headers(rows: Vec<RegistryThread>) -> Vec<RegistryHeader> {
            rows.into_iter().map(|row| {
                let audience = plugin_people(row.people);
                RegistryHeader {
                    contact: audience.contact,
                    group: row.grouped || audience.group,
                    use_heard: row.heard,
                    outgoing: row.heard.then_some(false),
                }
            }).collect()
        }
        /// Incoming contacts belong to the actual sender. The single-person
        /// fallback also covers an outgoing reply and a missing sender address.
        pub fn registry_sender(people: Vec<PluginPerson>, address: &str, outgoing: bool) -> PluginPeople {
            let contact =
                people.iter().any(|p| (people.len() == 1 || (!outgoing && p.address == address)) && p.name.as_ref().is_some_and(|n| !n.is_empty()));
            let mut result = plugin_people(people);
            result.contact = contact;
            if !outgoing && !address.is_empty() {
                result.senders = vec![address.into()];
            }
            result
        }
        pub fn registry_listing(id: &str, listings: Vec<&str>, catalog: Option<Vec<&str>>) -> RegistryListing {
            RegistryListing {
                index: listings.into_iter().position(|entry| entry == id).map(|i| i as u32),
                withdrawn: catalog.is_some_and(|ids| !ids.contains(&id)),
            }
        }
        pub fn registry_acknowledge(outcome: &str) -> bool {
            outcome != "later"
        }
        pub fn registry_said(line: Option<PluginSaid>, enabled: bool) -> bool {
            plugin_sync_said(line, enabled) > 0
        }
        pub fn registry_buttons(selecting: bool, tap: bool, word: bool, end: bool, title: bool, people: u32) -> RegistryButtons {
            RegistryButtons { tap: tap && !selecting, word: word && !selecting, end: end && !selecting, avatar: title && people == 1 }
        }
        pub fn registry_unread(count: i64) -> bool {
            count > 0
        }
        pub fn registry_badge(count: i64) -> Option<String> {
            (count > 0).then(|| if count > 99 { "99+".to_owned() } else { count.to_string() })
        }
        pub fn registry_letter(name: &str) -> String {
            name.chars().find(char::is_ascii_alphanumeric).unwrap_or('?').to_ascii_uppercase().to_string()
        }
        pub fn registry_words(snippet: &str) -> String {
            snippet.replace('\n', " ")
        }
    }
}

#[cfg(test)]
mod tests;
