//! The order of the pages under Settings and how a linked section is reached.
use crate::text::units;
use crate::{calls, names, wire};
use std::collections::{HashMap, HashSet};

names! {
    pub enum SettingsReadEvent { Refresh, Computers, Preferences }

    pub enum SettingsAnchor { Own, Parent, Label, Blocked }
}

wire! {
    pub struct SettingsVisibility {
        pub id:String,
        pub device:String,
        pub conditional:bool,
    }
    pub struct SettingsListEntry {
        pub id:String,
        pub group:String,
        pub listed:bool,
    }
    pub struct SettingsListPlan {
        pub query:String,
        pub first:Option<u32>,
        pub catalog:Option<u32>,
        pub rows:Vec<u32>,
    }
    pub struct SettingsPending {
        pub name: String,
        pub round: u32,
        pub notify: bool,
    }
    pub struct SettingsReads {
        pub round: u32,
        pub started: bool,
        pub developer: bool,
        pub waiting: Vec<String>,
        pub pending: Vec<SettingsPending>,
    }
    pub struct SettingsReadPlan {
        pub next: SettingsReads,
        pub requests: Vec<String>,
        pub refresh_at_end: bool,
    }
    pub struct SettingsReadResult {
        pub next: SettingsReads,
        pub accept: bool,
        pub notify: bool,
    }

    pub struct SettingsMenuItem {
        pub id: String,
        pub group: String,
    }
    pub struct SettingsMenuGroup {
        pub group: String,
        pub indexes: Vec<u32>,
        pub expandable: bool,
    }
    pub struct SettingsIndexSource {
        pub id: String,
        pub label: String,
        pub inside: Option<String>,
        pub apart: bool,
    }
    pub struct SettingsIndexPage {
        pub index: u32,
        pub duplicate: bool,
        pub read: bool,
    }
    pub struct SettingsIndexLabel {
        pub page: u32,
        pub row: u32,
    }

    /// A searchable name and the words on its page, folded once when the index opens.
    pub struct SettingsEntry {
        pub name: String,
        pub words: Vec<String>,
        pub duplicate: bool,
    }
    /// A built-in or contributed section before grouping.
    pub struct SettingsSectionInfo {
        pub id: String,
        pub group: String,
        pub label: String,
        pub device: String,
        pub home: String,
    }
    /// The place of a section in Settings. Children that have a page of their own
    /// open from a row on the parent's page. Others are drawn there inline.
    pub struct SettingsPlace {
        pub id: String,
        pub inside: String,
        pub apart: bool,
        pub linked: bool,
    }
}

const LEFT_OUT: &[&str] = &[
    "plugin-performance",
    "vpn",
    "wallet",
    "plugin-cleaner",
    "plugin-codes",
    "plugin-kinds",
    "plugin-spam",
    "plugin-strangers",
    "plugin-quiet",
    "tests",
    "android-alerts",
    "rcs",
    "android",
    "keyboard",
    "texts",
    "updates",
    "developer",
    "api",
    "agents",
    "connections",
    "encryption",
];
const PLUGINS: &[&str] = &[
    "wallet",
    "spotify",
    "codex",
    "claude",
    "notion",
    "humancheck",
    "voicechanger",
    "discordcloner",
    "codes",
    "kinds",
    "spam",
    "strangers",
    "cleaner",
    "quiet",
];

calls! {
    now {
        /// A child drawn on its parent's page opens at its heading unless the heading was omitted.
        pub fn settings_anchor(id: &str, parent: bool, apart: bool, screen: bool, same_title: bool) -> SettingsAnchor {
            if !parent || apart || screen { return SettingsAnchor::Own; }
            if same_title || matches!(id, "me" | "appearance" | "messages" | "notifications" | "security-switches" | "routes-switches") {
                return SettingsAnchor::Parent;
            }
            if id == "privacy" { SettingsAnchor::Blocked } else { SettingsAnchor::Label }
        }

        /// Preserve first-seen group order. A collapsed list still shows the selected plugin.
        pub fn settings_menu(items: Vec<SettingsMenuItem>, expanded: bool, chosen: Option<&str>) -> Vec<SettingsMenuGroup> {
            const PREVIEW: usize = 3;
            let mut result: Vec<SettingsMenuGroup> = Vec::new();
            for (index,item) in items.iter().enumerate() {
                let group = match result.iter_mut().find(|g|g.group == item.group) {
                    Some(g) => g,
                    None => {
                        result.push(SettingsMenuGroup{group:item.group.clone(), indexes:vec![], expandable:false});
                        result.last_mut().unwrap()
                    },
                };
                if item.group == "plugin-pages" && group.indexes.len() >= PREVIEW {
                    group.expandable = true;
                    if !expanded && chosen != Some(item.id.as_str()) { continue; }
                }
                group.indexes.push(index as u32);
            }
            result
        }

        /// Decide before asking Flutter to draw any cards. A signed-in plugin supplants the inbox's copy.
        pub fn settings_index_pages(sections: Vec<SettingsIndexSource>) -> Vec<SettingsIndexPage> {
            let folded: HashSet<_> = sections.iter().filter_map(|s|s.inside.as_deref()).collect();
            let destinations: HashMap<_,_> = sections.iter().map(|s|(s.id.as_str(),s.label.as_str())).collect();
            sections.iter().enumerate().filter_map(|(i,s)| {
                if s.id.strip_prefix("inbox-").is_some_and(|name| destinations.contains_key(format!("plugin-net{name}").as_str())) { return None; }
                let duplicate = !s.apart && s.inside.as_deref().and_then(|p|destinations.get(p).copied()) == Some(s.label.as_str());
                let read = s.id != "emoji-effects" && (!folded.contains(s.id.as_str()) || matches!(s.id.as_str(),"developer"|"voice"));
                Some(SettingsIndexPage{index:i as u32,duplicate,read})
            }).collect()
        }

        /// Section titles come first. Prefer a direct destination to its shortcut; retain only the first copy of a row.
        pub fn settings_index_labels(sections: Vec<SettingsIndexSource>, labels: Vec<Vec<String>>) -> Vec<SettingsIndexLabel> {
            let direct: HashSet<_> = sections.iter().filter(|s|matches!(s.id.as_str(),
                "background"|"emoji-effects"|"emoji"|"effects"|"plugin-quiet"|"android-alerts"|"message-marks"|"rcs"))
                .map(|s|s.label.as_str()).collect();
            let mut seen = HashSet::new();
            let mut result = Vec::new();
            for (page,(s,rows)) in sections.iter().zip(&labels).enumerate() {
                for (row,label) in rows.iter().enumerate() {
                    if label == &s.label || (s.inside.is_some() && direct.contains(label.as_str())) || !seen.insert(format!("{}|{label}",s.id)) { continue; }
                    result.push(SettingsIndexLabel{page:page as u32,row:row as u32});
                }
            }
            result
        }

        /// Words of the translated setting, folded as for the rest of the app.
        pub fn settings_words(text: &str) -> Vec<String> {
            words(text).map(String::from).collect()
        }

        /// Whether every query word starts a word of the setting.
        pub fn settings_matches(want: Vec<&str>, have: Vec<&str>) -> bool {
            !want.is_empty() && starts(&want,&have)
        }

        /// Matching positions, exact names first, then prefixes, names and other text.
        pub fn settings_find(needle: &str, entries: Vec<SettingsEntry>, limit: u32) -> Vec<u32> {
            let want: Vec<_> = words(needle).collect();
            if want.is_empty() || limit == 0 { return vec![]; }
            let mut ranked = [vec![],vec![],vec![],vec![]];
            for (index,entry) in entries.into_iter().enumerate() {
                if !starts(&want,&entry.words) { continue; }
                let name = starts(&want,&words(&entry.name).collect::<Vec<_>>());
                if entry.duplicate && name { continue; }
                let rank = if entry.name == needle {0} else if entry.name.starts_with(needle) {1} else if name {2} else {3};
                ranked[rank].push(index as u32);
            }
            ranked.into_iter().flatten().take(limit as usize).collect()
        }

        /// Destinations omitted from the store build.
        pub fn settings_omitted(plugin: bool) -> Vec<String> {
            (if plugin { PLUGINS } else { LEFT_OUT }).iter().copied().map(Into::into).collect()
        }

        /// Which values are read as the settings model opens or refreshes.
        pub fn settings_requests(developer: bool) -> Vec<String> {
            ["status","ownNumber","update","e2e","myKey","blocked","keyboardHere","arriving","computers","unrestricted","phoneAddresses","mms","log","archived"]
                .into_iter().filter(|name| developer || *name != "log").map(Into::into).collect()
        }

        /// The phone is queried lazily when Settings opens on a page that needs it.
        pub fn settings_reader(developer: bool) -> SettingsReads {
            SettingsReads { round:0, started:false, developer, waiting:vec![], pending:vec![] }
        }

        /// A newer read of one field must not discard an unrelated answer still in flight.
        /// Turning developer mode off while on the page does not remove the log.
        pub fn settings_read_plan(state: SettingsReads, event: SettingsReadEvent, developer: bool, phone: bool) -> SettingsReadPlan {
            let mut state = state;
            let computers = event == SettingsReadEvent::Computers;
            if event == SettingsReadEvent::Preferences {
                let start = !state.developer && developer;
                state.developer |= developer;
                if !start || !phone {
                    return SettingsReadPlan { next:state, requests:vec![], refresh_at_end:false };
                }
                state.waiting.push("log".into());
            }
            let requests = if computers { vec!["computers".into()] } else { settings_requests(state.developer) };
            let refresh_at_end = !computers && state.started;
            if !computers && !state.started {
                state.started = true;
                state.waiting = requests.clone();
            }
            state.round = state.round.wrapping_add(1);
            for name in &requests {
                let item = SettingsPending { name:name.clone(), round:state.round, notify:computers };
                if let Some(old) = state.pending.iter_mut().find(|p|p.name == *name) {
                    *old = item;
                } else {
                    state.pending.push(item);
                }
            }
            SettingsReadPlan { next:state, requests, refresh_at_end }
        }

        /// A live update (no round number) supersedes any outstanding poll of that field.
        /// A refusal also ends the wait, so a skeleton never outlives the request.
        pub fn settings_read_result(state: SettingsReads, name: &str, round: Option<u32>) -> SettingsReadResult {
            let mut state = state;
            let current = state.pending.iter().position(|p| p.name == name && round.is_none_or(|n|p.round == n));
            let accept = current.is_some() || round.is_none();
            let mut notify = round.is_none();
            if let Some(index) = current { notify |= state.pending.remove(index).notify; }
            if accept && let Some(index) = state.waiting.iter().position(|s|s == name) {
                state.waiting.remove(index);
                notify = true;
            }
            SettingsReadResult { next:state, accept, notify }
        }

        /// How long before the next refresh after a change on the phone.
        pub fn settings_refresh(since_ms: i64) -> i64 {
            500_i64.saturating_sub(since_ms.saturating_abs()).max(0)
        }

        pub fn settings_eligible(id:&str,device:&str,computer:bool,store:bool)->bool{
            let here=if computer{"computer"}else{"phone"};
            (device=="everywhere"||device==here)&&(!store||!LEFT_OUT.contains(&id))
        }
        pub fn settings_unconditional(parts:Vec<SettingsVisibility>,store:bool)->bool{
            !parts.is_empty() && parts.iter().all(|part|part.device=="everywhere"&&!part.conditional&&(!store||!LEFT_OUT.contains(&part.id.as_str())))
        }
        pub fn settings_list_plan(entries:Vec<SettingsListEntry>,typed:&str)->SettingsListPlan{
            let listed:Vec<_>=entries.iter().enumerate().filter_map(|(i,s)|s.listed.then_some(i as u32)).collect();
            let groups=listed.iter().map(|i|entries[*i as usize].group.as_str()).collect();
            let first=super::controls::settings_first(groups).map(|i|listed[i as usize]);
            let catalog=listed.iter().copied().find(|i|entries[*i as usize].id=="plugins");
            let rows=listed.into_iter().filter(|i|entries[*i as usize].id!="plugins").collect();
            SettingsListPlan{query:units::trim(typed).into(),first,catalog,rows}
        }
        /// Place each plugin page in its home, preserving both source and catalog order.
        pub fn settings_catalog_pages(sections:Vec<SettingsSectionInfo>,computer:bool,browser:bool)->Vec<SettingsPlace>{
            use crate::packs::shelf::{PluginArea::*,plugin_pages};
            let positions:HashMap<_,_>=sections.iter().enumerate().map(|(i,s)|(s.id.as_str(),i)).collect();
            let mut homes=HashMap::new();
            let mut linked=Vec::new();
            for (area,home) in [(Developer,"developer"),(Calls,"calls"),(Presence,"presence"),(Messages,"messages"),(Safety,"safety"),(Storage,"storage")]{
                for id in plugin_pages(area){
                    if let Some(&i) = positions.get(id.as_str()) && homes.insert(id, home).is_none() {
                        linked.push(i);
                    }
                }
            }
            let mut all:Vec<_>=sections.iter().filter(|s|!homes.contains_key(&s.id)).cloned().collect();
            for i in linked {
                let mut item=sections[i].clone();
                item.home=homes[&item.id].into();
                all.push(item);
            }
            pages(&all,computer,browser)
        }

        /// The sections in their order. Give the translated labels folded as for search.
        pub fn settings_order(sections: Vec<SettingsSectionInfo>, computer: bool, store: bool) -> Vec<String> {
            ordered(sections, computer, store)
        }

        /// Folds the surviving sections, including the plugin pages in each home, in the order given.
        pub fn settings_pages(sections: Vec<SettingsSectionInfo>, computer: bool, browser: bool) -> Vec<SettingsPlace> {
            pages(&sections, computer, browser)
        }
    }
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c| !crate::text::letters::is_word(c)).filter(|s| !s.is_empty())
}

fn starts(want: &[&str], have: &[impl AsRef<str>]) -> bool {
    want.iter().all(|w| have.iter().any(|s| s.as_ref().starts_with(*w)))
}

fn ordered(mut sections: Vec<SettingsSectionInfo>, computer: bool, store: bool) -> Vec<String> {
    sections.retain(|s| settings_eligible(&s.id, &s.device, computer, store));
    let rank = |s: &SettingsSectionInfo| match s.group.as_str() {
        "plugins" => 0,
        "plugin-pages" => 2,
        _ => 1,
    };
    sections
        .sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| if rank(a) == 2 { units::order(&a.label, &b.label) } else { std::cmp::Ordering::Equal }));
    sections.into_iter().map(|s| s.id).collect()
}

fn pages(sections: &[SettingsSectionInfo], computer: bool, browser: bool) -> Vec<SettingsPlace> {
    let mut available: HashSet<&str> = sections.iter().map(|s| s.id.as_str()).collect();
    let mut by_home: HashMap<&str, Vec<&str>> = HashMap::new();
    for s in sections {
        if !s.home.is_empty() {
            by_home.entry(&s.home).or_default().push(&s.id);
        }
    }
    let mut parts = Vec::new();
    let mut listed = Vec::new();
    let item = |key: &str, parent: &str, apart, linked| SettingsPlace { id: key.into(), inside: parent.into(), apart, linked };
    if !computer {
        available.insert("phone");
    }
    for (parent, children, inline) in [
        ("phone", "texts android", "texts android"),
        ("developer", "api tests *", ""),
        ("voice", "*", ""),
        ("you", "me friends-joining wallet", "me"),
        ("presence", "*", ""),
        ("conversations", "messages receipts archived *", "messages receipts"),
        ("alerts", "notifications sounds", "notifications sounds"),
        ("look", "appearance", "appearance"),
        ("security", "security-switches * encryption vpn blocked pay-to-dm reports both-here usage", "security-switches both-here usage"),
        ("storage", "file-cache *", ""),
        ("devices", "computers phone account-sessions rcs gmessages connections agents keyboard", ""),
        ("network", "routes-switches vpn host-relay", "routes-switches"),
        ("about-app", "language shortcuts kept updates mac-updates about mac-about browser-about developer", ""),
    ] {
        if matches!(parent, "phone" | "developer" | "voice") && !available.contains(parent) {
            continue;
        }
        let home = match parent {
            "conversations" => "messages",
            "security" => "safety",
            "voice" => "calls",
            _ => parent,
        };
        let before = parts.len();
        let mut take = |id: &str| {
            if available.remove(id) {
                parts.push(item(id, parent, !inline.split_whitespace().any(|s| s == id), true));
            }
        };
        for child in children.split_whitespace() {
            if child == "*" {
                if let Some(group) = by_home.get(home) {
                    for id in group {
                        take(id);
                    }
                }
            } else if parent != "security" || child != "vpn" || browser {
                take(child);
            }
        }
        if !matches!(parent, "phone" | "developer" | "voice") && (parts.len() != before || !matches!(parent, "storage" | "presence")) {
            listed.push(item(parent, "", false, false));
        }
        let beside = match parent {
            "alerts" => "voice",
            "devices" => "work-apps",
            _ => "",
        };
        if !beside.is_empty() && available.remove(beside) {
            listed.push(item(beside, "", false, false));
        }
    }
    for (parent, names) in [
        ("look", "manage-looks background emoji-effects emoji effects"),
        ("voice", "processing"),
        ("alerts", "plugin-quiet"),
        ("conversations", "message-marks"),
        ("alerts", "android-alerts"),
        ("security", "privacy encryption-method ip-mask app-lock"),
        ("network", "routes-relay routes-direct routes-lan routes-sms routes-lora routes-check routes-people routes-lately"),
    ] {
        for name in names.split_whitespace() {
            if available.remove(name) || name == "privacy" {
                parts.push(item(name, parent, name != "privacy", false));
            }
        }
    }
    for section in sections {
        if section.id.starts_with("inbox-") && available.remove(section.id.as_str()) {
            parts.push(item(&section.id, "devices", true, false));
        }
    }
    let mut result = Vec::new();
    for section in sections {
        if section.id == "me" {
            result.append(&mut listed);
            result.append(&mut parts);
        } else if available.contains(section.id.as_str()) {
            result.push(item(&section.id, "", false, false));
        }
    }
    result
}
