//! The host supplies account-local handles and snapshots. Both reading and
//! applying a pack setting require the current signed-in account's allowed
//! values. A missing shared settings snapshot never authorizes a write.
use super::super::{
    carry::{PortableListed, PortableMatch, PortableNetwork, plugin_connections, plugin_setting_value},
    portable::Topic,
};
use crate::{
    account::outside::RecordPart,
    calls,
    json::{Json, Map},
    names,
    running::Kept,
    wire,
};
use std::collections::HashMap;

names! {
    pub enum RegistrySource { Connections, Choices, Reminders, Packs, Empty }
}
wire! {
    pub struct RegistryLinks {
        pub changed: bool,
        pub rows: Vec<PortableMatch>,
    }
    pub struct RegistryTimer {
        pub name: String,
        pub until: i64,
        pub mirrored: bool,
    }
    pub struct RegistrySetting {
        pub name: String,
        pub allowed: Vec<String>,
        pub value: Option<String>,
    }
    pub struct RegistryData {
        pub connections: Vec<PortableMatch>,
        pub choices: Vec<Kept>,
        pub timers: Vec<RegistryTimer>,
        pub packs: Vec<RegistrySetting>,
        pub reminders_ready: bool,
        pub packs_ready: bool,
    }
    pub struct RegistryWorkspace {
        pub name: String,
        pub enabled: Option<bool>,
        pub hidden: Option<bool>,
    }
    pub struct RegistryWrites {
        pub workspaces: Vec<RegistryWorkspace>,
        pub choices: Vec<Kept>,
        pub clear: Vec<String>,
        pub timers: Vec<RegistryTimer>,
        pub mirror: bool,
    }
}

fn choice_topic(slot: u32) -> Option<Topic> {
    [Topic::Preferences, Topic::Filters].into_iter().find(|t| *t as u32 == slot)
}

// As with Dart maps, a second value for a key overwrites its first value
// without moving the row. This also keeps large reminder lists linear.
fn object(rows: Vec<(String, Json)>) -> String {
    let mut seen = HashMap::new();
    let mut map = Map::default();
    for (name, value) in rows {
        if let Some(i) = seen.get(&name).copied() {
            let row: &mut (String, Json) = &mut map.0[i];
            row.1 = value;
        } else {
            seen.insert(name.clone(), map.0.len());
            map.0.push((name, value));
        }
    }
    Json::Map(map).to_string()
}

calls! {
    now {
        pub fn registry_watch(owner: &str) -> bool {
            !owner.is_empty()
        }
        pub fn registry_draft(chat: &str) -> bool {
            !chat.is_empty()
        }
        pub fn registry_source(slot: u32) -> RegistrySource {
            if slot == Topic::Connections as u32 {
                RegistrySource::Connections
            } else if choice_topic(slot).is_some() {
                RegistrySource::Choices
            } else if slot == Topic::Reminders as u32 {
                RegistrySource::Reminders
            } else if slot == Topic::Packs as u32 {
                RegistrySource::Packs
            } else {
                RegistrySource::Empty
            }
        }
        pub fn registry_links(account: &str, networks: Vec<PortableNetwork>, previous: Vec<PortableListed>) -> RegistryLinks {
            let rows = plugin_connections(account, networks);
            let previous: HashMap<_, _> = previous.iter().map(|r| (r.id.as_str(), r.connected)).collect();
            let current: HashMap<_, _> = rows.iter().map(|r| (r.name.as_str(), r.connected)).collect();
            RegistryLinks { changed: current != previous, rows }
        }
        pub fn registry_read(slot: u32, data: RegistryData) -> RecordPart {
            let mut ready = true;
            let mut others = vec![];
            let rows = match registry_source(slot) {
                RegistrySource::Connections => data.connections.into_iter().filter_map(|row| Some((row.name, Json::read(&row.record)?))).collect(),
                RegistrySource::Choices => data
                    .choices
                    .into_iter()
                    .filter(|c| choice_topic(slot).is_some_and(|t| t.takes(&c.name, &c.value)))
                    .map(|c| (c.name, Json::from(c.value)))
                    .collect(),
                RegistrySource::Reminders => {
                    ready = data.reminders_ready;
                    data.timers
                        .into_iter()
                        .map(|r| {
                            if r.mirrored {
                                others.push(r.name.clone());
                            }
                            (r.name, Json::Int(r.until))
                        })
                        .collect()
                }
                RegistrySource::Packs => {
                    ready = data.packs_ready;
                    data.packs.into_iter().filter_map(|s| Some((s.name, Json::from(plugin_setting_value(s.value, s.allowed)?)))).collect()
                }
                RegistrySource::Empty => vec![],
            };
            RecordPart { id: String::new(), ready, damaged: false, covers: vec![], lines: object(rows), others }
        }
        pub fn registry_put(slot: u32, lines: &str, packs: Vec<RegistrySetting>) -> RegistryWrites {
            let source = registry_source(slot);
            let mut out =
                RegistryWrites { workspaces: vec![], choices: vec![], clear: vec![], timers: vec![], mirror: source == RegistrySource::Reminders };
            let Some(Json::Map(input)) = Json::read(lines) else {
                out.mirror = false;
                return out;
            };
            let mut allowed: HashMap<_, _> = packs.into_iter().map(|s| (s.name, s.allowed)).collect();
            for (name, value) in input.0 {
                match source {
                    RegistrySource::Connections => {
                        let enabled = value.get("enabled").and_then(Json::bool);
                        let hidden = value.get("hidden").and_then(Json::bool);
                        if enabled.is_some() || hidden.is_some() {
                            out.workspaces.push(RegistryWorkspace { name, enabled, hidden });
                        }
                    }
                    RegistrySource::Choices => {
                        if let Some(value) = value.str() {
                            out.choices.push(Kept { name, value: value.into() });
                        }
                    }
                    RegistrySource::Packs => {
                        if let Some(options) = allowed.remove(&name)
                            && let Some(value) = plugin_setting_value(value.str().map(str::to_owned), options)
                        {
                            out.choices.push(Kept { name, value });
                        }
                    }
                    RegistrySource::Reminders => {
                        if value.is_null() {
                            out.clear.push(name);
                        } else if let Some(until) = value.int() {
                            out.timers.push(RegistryTimer { name, until, mirrored: true });
                        }
                    }
                    RegistrySource::Empty => {}
                }
            }
            out
        }
    }
}
