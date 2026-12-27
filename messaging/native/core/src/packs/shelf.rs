//! The plugins shipped with the app, in dispatch order. Their words, pictures and widget builders belong to the face.
//! The same switch can give different answers in a personal call and in each circle. Work them out together when a
//! choice changes so drawing a message or a call never has to ask.
use crate::list::sections::Filed;
use crate::running::Kept;
use crate::text::units;
use crate::{calls, names, wire};
use std::collections::HashSet;

names! {
    pub enum PluginArea { Messages, Safety, Notifications, Calls, Presence, Wallet, Storage, Developer, Connections, Optional }
    pub enum PluginGroup { Organise, Safety, Messages, Tools, Networks }
    pub enum BuiltInScope { Device, Circle, Both }
    pub enum PluginChange { BuiltIn, Install, Replace, Remove }
    pub enum PluginPrefWrite { Skip, Store, Retune }
    pub enum PluginWrite { Refuse, Preference, Network }
    pub enum PluginToggle { Invalidate, Leave, Switched, Network, On, Off, Notify }
}

wire! {
    pub struct BuiltInPlugin {
        pub id: String,
        pub area: PluginArea,
        pub group: PluginGroup,
        pub scope: BuiltInScope,
        pub default_on: bool,
        pub store_build: bool,
        pub order: i32,
    }
    /// A plugin that wants to be registered. A legacy entry has no SDK version.
    pub struct PluginEntry {
        pub id: String,
        pub sdk: Option<i32>,
        pub has_scope: bool,
        pub server: bool,
        pub sections: Vec<String>,
    }
    pub struct PluginRegistered {
        pub id: String,
        pub sections: Vec<String>,
    }
    pub struct PluginRegistration {
        pub problem: Option<String>,
        pub index: Option<u32>,
    }
    pub struct PluginRegistryError {
        pub id: String,
        pub problem: String,
    }
    /// The device's current choices. An external switch, such as a network's, supplies its own state.
    pub struct PluginSwitch {
        pub id: String,
        pub area: PluginArea,
        pub device: bool,
        pub circle: bool,
        pub default_on: bool,
        pub choice: Option<String>,
        pub own_switch: Option<bool>,
        pub effects: bool,
        pub approved: bool,
        pub call_tool: bool,
        pub music: bool,
    }
    pub struct PluginAccess {
        pub key: String,
        pub on: bool,
        pub personal: bool,
        pub scoped: bool,
        pub device_session: bool,
        pub circle_session: bool,
        pub leave_github: bool,
        pub notify_calls: bool,
        pub granted: bool,
        pub denied: bool,
        pub added: bool,
        pub enable: PluginWrite,
        pub disable: PluginWrite,
    }
    pub struct PluginFiling {
        pub thread: i64,
        pub section: String,
    }
    pub struct PluginTextChoices {
        pub id: String,
        pub on: bool,
        pub own: Vec<Kept>,
    }
    pub struct PluginPage<'a> {
        pub id: &'a str,
        pub area: PluginArea,
        pub circle_only: bool,
        pub network_soon: Option<bool>,
        pub settings: bool,
        pub on: bool,
        pub dev_mode: bool,
        pub calls_here: bool,
    }
    pub struct PluginSettingsSwitch {
        pub area: PluginArea,
        pub circle_only: bool,
    }
    pub struct PluginPageRule {
        pub listed: bool,
        pub shown: bool,
        pub show_inline: bool,
    }
}

use BuiltInScope::{Both, Circle, Device};
use PluginArea as Area;
use PluginGroup as Group;

type BuiltIn = (&'static str, Area, Group, BuiltInScope, bool, bool);

/// Id, settings area, shelf, scope, initial switch, available in the App Store build.
#[rustfmt::skip]
const BUILT_IN: &[BuiltIn] = &[
    ("codes",         Area::Messages,      Group::Organise, Device, true,  false),
    ("kinds",         Area::Messages,      Group::Organise, Device, true,  false),
    ("spam",          Area::Safety,        Group::Safety,   Device, true,  false),
    ("embeds",        Area::Messages,      Group::Messages, Device, true,  true),
    ("actions",       Area::Messages,      Group::Messages, Device, true,  true),
    ("replies",       Area::Messages,      Group::Messages, Device, true,  true),
    ("quiet",         Area::Notifications, Group::Safety,   Device, true,  false),
    ("strangers",     Area::Safety,        Group::Safety,   Device, true,  false),
    ("humancheck",    Area::Optional,      Group::Safety,   Device, false, false),
    ("cleaner",       Area::Storage,       Group::Organise, Device, true,  false),
    ("translate",     Area::Messages,      Group::Messages, Device, false, true),
    ("recordcall",    Area::Calls,         Group::Tools,    Both,   false, true),
    ("scribe",        Area::Calls,         Group::Tools,    Both,   false, true),
    ("captions",      Area::Optional,      Group::Tools,    Both,   false, true),
    ("watch",         Area::Optional,      Group::Tools,    Both,   false, true),
    ("soundboard",    Area::Optional,      Group::Tools,    Both,   false, true),
    ("autoleveler",   Area::Calls,         Group::Tools,    Both,   false, true),
    ("voicechanger",  Area::Optional,      Group::Tools,    Device, false, false),
    ("gameactivity",  Area::Presence,      Group::Tools,    Device, false, true),
    ("musicactivity", Area::Presence,      Group::Tools,    Device, false, true),
    ("performance",   Area::Developer,     Group::Tools,    Device, false, true),
    ("github",        Area::Optional,      Group::Messages, Device, false, true),
    ("notion",        Area::Optional,      Group::Messages, Circle, false, false),
    ("claude",        Area::Optional,      Group::Messages, Both,   false, false),
    ("codex",         Area::Optional,      Group::Messages, Both,   false, false),
    ("spotify",       Area::Optional,      Group::Tools,    Circle, false, false),
    ("wallet",        Area::Wallet,        Group::Tools,    Device, false, false),
    ("discordcloner", Area::Optional,      Group::Tools,    Device, false, false),
];

const NETWORKS: &[&str] =
    &["telegram", "signal", "whatsapp", "matrix", "teams", "googlechat", "messenger", "instagram", "discord", "twitter", "slack"];

fn shipped(id: &str) -> bool {
    BUILT_IN.iter().any(|one| one.0 == id) || id.strip_prefix("net").is_some_and(|id| NETWORKS.contains(&id))
}

impl From<BuiltIn> for BuiltInPlugin {
    fn from((id, area, group, scope, default_on, store_build): BuiltIn) -> Self {
        Self { id: id.into(), area, group, scope, default_on, store_build, order: if id == "autoleveler" { -1 } else { 0 } }
    }
}

impl Area {
    pub(super) fn in_settings(self) -> bool {
        !matches!(self, Self::Connections | Self::Optional)
    }
}

impl PluginSwitch {
    fn access(&self, dev_mode: bool, app_store: bool, circle: Option<bool>) -> PluginAccess {
        let developer = self.area == Area::Developer;
        let allowed = !developer || (dev_mode && !app_store);
        let value = self.choice.as_deref().filter(|s| !s.is_empty());
        let on = if developer {
            allowed && value == Some("on")
        } else {
            (!self.effects || self.approved) && self.own_switch.unwrap_or_else(|| value.map_or(self.default_on, |v| v == "on"))
        };
        let write = if self.own_switch.is_some() { PluginWrite::Network } else { PluginWrite::Preference };
        let granted = if self.call_tool { on } else { self.circle || on };
        let personal = on && !(self.call_tool && self.music);
        let denied = !self.call_tool && !self.circle && on;
        PluginAccess {
            key: plugin_switch_key(&self.id, self.area),
            on,
            personal,
            scoped: in_scope(personal, granted, denied, circle),
            granted,
            device_session: self.device && on,
            circle_session: self.circle && granted,
            leave_github: self.id == "github",
            notify_calls: self.call_tool,
            denied,
            added: on && (self.device || !self.circle),
            enable: if allowed { write } else { PluginWrite::Refuse },
            disable: write,
        }
    }
}

/// Built-in features can be asked directly inside the core. An account connection has its own switch outside this list.
pub fn built_in_on(id: &str, value: Option<&str>, dev_mode: bool, app_store: bool, circle: Option<bool>) -> bool {
    let Some(&(_, area, _, scope, default_on, offered)) = BUILT_IN.iter().find(|one| one.0 == id) else { return false };
    if app_store && !offered {
        return false;
    }
    let it = PluginSwitch {
        id: id.into(),
        area,
        device: scope != Circle,
        circle: scope != Device,
        default_on,
        choice: value.map(Into::into),
        own_switch: None,
        effects: false,
        approved: false,
        call_tool: false,
        music: false,
    };
    it.access(dev_mode, app_store, circle).scoped
}

pub(super) fn in_scope(personal: bool, granted: bool, denied: bool, circle: Option<bool>) -> bool {
    match circle {
        Some(true) => granted,
        Some(false) => denied,
        None => personal,
    }
}

fn valid(text: &str, max: usize) -> bool {
    (1..=max).contains(&text.len()) && text.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

fn refusal(what: PluginChange, entry: &PluginEntry, ids: &[String], taken: &[String]) -> Option<&'static str> {
    let dynamic = what != PluginChange::BuiltIn;
    if what != PluginChange::Remove && entry.sdk.is_some_and(|sdk| sdk != 1 || !entry.has_scope || entry.server) {
        return Some("unsupported_sdk");
    }
    if matches!(what, PluginChange::Replace | PluginChange::Remove) {
        if shipped(&entry.id) {
            return Some("built_in");
        }
        if !ids.contains(&entry.id) {
            return Some("missing");
        }
        if what == PluginChange::Remove {
            return None;
        }
    } else {
        if !valid(&entry.id, if dynamic { 32 } else { usize::MAX }) {
            return Some("bad_id");
        }
        if (dynamic && shipped(&entry.id)) || ids.contains(&entry.id) {
            return Some("id_taken");
        }
    }
    let mut seen: HashSet<_> = taken.iter().collect();
    for section in &entry.sections {
        if !valid(section, if dynamic { 48 } else { usize::MAX }) || (dynamic && section == "other") {
            return Some("bad_section");
        }
        if !seen.insert(section) {
            return Some("section_taken");
        }
    }
    None
}

calls! {
    now {
        /// Trusted entry points in dispatch order, followed by the connections.
        pub fn plugin_catalog(app_store: bool) -> Vec<BuiltInPlugin> {
            let mut all: Vec<_> = BUILT_IN.iter().copied().filter(|one| !app_store || one.5).map(BuiltInPlugin::from).collect();
            if !app_store {
                all.extend(NETWORKS.iter().map(|network| BuiltInPlugin {
                    id: format!("net{network}"), area: Area::Connections, group: Group::Networks, scope: Device,
                    default_on: false, store_build: false, order: 0,
                }));
            }
            all
        }
        /// The names of an area's pages, in settings order with dispatch order breaking ties.
        pub fn plugin_pages(area: PluginArea) -> Vec<String> {
            let mut all = plugin_catalog(false);
            all.retain(|it| it.area == area);
            all.sort_by_key(|it| it.order);
            all.into_iter().map(|it| format!("plugin-{}", it.id)).collect()
        }
        /// The first invalid entry in dispatch order determines the constructor error.
        pub fn plugin_registry_error(entries: Vec<PluginEntry>) -> Option<PluginRegistryError> {
            let mut ids = vec![];
            let mut sections = vec![];
            for entry in entries {
                if let Some(problem) = refusal(PluginChange::BuiltIn, &entry, &ids, &sections) {
                    return Some(PluginRegistryError { id: entry.id, problem: problem.into() });
                }
                ids.push(entry.id);
                sections.extend(entry.sections);
            }
            None
        }
        /// A replacement retains its position and may reuse its own section ids.
        pub fn plugin_registration(what: PluginChange, entry: PluginEntry, current: Vec<PluginRegistered>) -> PluginRegistration {
            let mut ids = vec![];
            let mut sections = vec![];
            let mut index = None;
            for old in current {
                if old.id == entry.id {
                    index = Some(ids.len() as u32);
                } else {
                    sections.extend(old.sections);
                }
                ids.push(old.id);
            }
            let problem = plugin_refusal(what, entry, ids, sections);
            PluginRegistration { problem, index }
        }
        pub fn plugin_pref_write(previous: Option<&str>, value: &str, tuned: bool) -> PluginPrefWrite {
            match (previous == Some(value), tuned) {
                (true, _) => PluginPrefWrite::Skip,
                (false, false) => PluginPrefWrite::Store,
                (false, true) => PluginPrefWrite::Retune,
            }
        }
        /// Why this change cannot be made. For an update, taken excludes the copy being replaced.
        pub fn plugin_refusal(what: PluginChange, entry: PluginEntry, ids: Vec<String>, taken: Vec<String>) -> Option<String> {
            refusal(what, &entry, &ids, &taken).map(Into::into)
        }
        /// The preference used for an ordinary switch.
        pub fn plugin_switch_key(id: &str, area: PluginArea) -> String {
            if area == Area::Developer { format!("plugin_local_{id}") } else { format!("plugin_{id}") }
        }
        /// Which plugins are on here and in calls, in the order given.
        pub fn plugin_access(switches: Vec<PluginSwitch>, dev_mode: bool, app_store: bool, in_circle: bool, circle_on: Option<bool>) -> Vec<PluginAccess> {
            let circle = in_circle.then_some(circle_on.unwrap_or(false));
            switches.iter().map(|it| it.access(dev_mode, app_store, circle)).collect()
        }
        /// Revocation precedes listeners. A network reports its own change and
        /// must never write a device preference or notify call listeners here.
        pub fn plugin_toggle(access: PluginAccess, on: bool) -> Vec<PluginToggle> {
            use PluginToggle::*;
            let write = if on { access.enable } else { access.disable };
            if write == PluginWrite::Refuse {
                return vec![];
            }
            let mut tasks = Vec::new();
            if !on {
                tasks.push(Invalidate);
                if access.leave_github {
                    tasks.push(Leave);
                }
            }
            tasks.push(Switched);
            if write == PluginWrite::Network {
                tasks.push(Network);
            } else {
                tasks.push(if on { On } else { Off });
                if access.notify_calls {
                    tasks.push(Notify);
                }
            }
            tasks
        }
        /// Notes have no key. A plugin with notes alone is configurable only
        /// when it also supplies a widget for the settings slot.
        pub fn plugin_configurable(keyed: Vec<bool>, widgets: Vec<String>, slot: &str) -> bool {
            keyed.into_iter().any(|has_key| has_key) || widgets.iter().any(|name| name == slot)
        }
        /// The conversations filed by hand. An empty section means the main list.
        pub fn plugin_filing(kept: &str) -> Vec<PluginFiling> {
            Filed::read(kept).entries().map(|(thread, section)| PluginFiling { thread, section: section.into() }).collect()
        }
        /// Moving back to the section the rules chose lets the rules decide again.
        pub fn plugin_file(kept: &str, thread: i64, section: Option<&str>, automatic: Option<&str>) -> String {
            let mut filed = Filed::read(kept);
            filed.set(thread, (section != automatic).then(|| section.unwrap_or_default().into()));
            filed.text()
        }
        /// What a cached classification depends on, in dispatch order.
        pub fn plugin_switches(version: i64, contacts: bool, on: Vec<bool>, tuned: &str) -> String {
            let contacts = if contacts { 'c' } else { 'n' };
            let flags: String = on.into_iter().map(|yes| if yes { '1' } else { '0' }).collect();
            format!("{version}:{contacts}:{flags}:{tuned}")
        }
        /// Only changes to these plugins affect text already shown.
        pub fn plugin_text_mark(plugins: Vec<PluginTextChoices>) -> String {
            let parts = plugins.into_iter().map(|mut it| {
                it.own.sort_by(|a, b| units::order(&a.name, &b.name));
                let own: Vec<_> = it.own.into_iter().map(|pair| format!("{}={}", pair.name, pair.value)).collect();
                format!("{}:{}:{}", it.id, u8::from(it.on), own.join("&"))
            });
            parts.collect::<Vec<_>>().join("|")
        }
        /// The new classifier revision after a change of one of its settings.
        pub fn plugin_tuned(kept: &str) -> String {
            kept.trim().parse::<i64>().unwrap_or_default().wrapping_add(1).to_string()
        }
        /// Whether this installation may take the place of a circle's approved copy.
        pub fn plugin_circle_grant(on: bool, digest: Option<&str>, installed: &str) -> bool {
            on && digest == Some(installed)
        }
        /// The same switches feed the summary and the searchable settings list.
        pub fn plugin_settings_switches(rows: Vec<PluginSettingsSwitch>) -> Vec<u32> {
            rows.iter().enumerate().filter_map(|(i, row)| (!row.area.in_settings() && !row.circle_only).then_some(i as u32)).collect()
        }
        /// Which settings pages exist and when to show each.
        pub fn plugin_page_rule(page: PluginPage) -> PluginPageRule {
            let PluginPage { id, area, circle_only, network_soon, settings, on, dev_mode, calls_here } = page;
            let listed = id != "wallet" && !circle_only && network_soon.map_or(area.in_settings() || settings, |soon| !soon);
            let shown = listed && match area {
                Area::Developer => dev_mode,
                Area::Calls => calls_here,
                _ => area.in_settings() || on,
            };
            PluginPageRule { listed, shown, show_inline: on && !listed }
        }
    }
}
