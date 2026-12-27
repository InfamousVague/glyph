//! A window's back stack, startup actions and page choices. The host keeps widget
//! handles, while this module selects the handles to keep, visit or discard.
use crate::open_chat::words::BubbleEffect;
use crate::rail::{RailFolder, RailSlot};
use crate::relays::address::component;
use crate::text::units;
use crate::time::{DAY, MINUTE, SECOND};
use crate::{calls, names, wire};

const MAX_PLACES: u32 = 100;
const CIRCLE: &str = "circle:";
const WORKSPACE: &str = "workspace:";

names! {
    pub enum WindowMove { Visit, Settle, Step, Drop, Overlay }
    pub enum WindowLanding { Cancel, Wait, Welcome, First }
    pub enum WindowUpdate { Progress, Restart, Wait, Retry, Offer }
    pub enum WindowDay { Today, Yesterday, Week, Year, Older }
    pub enum WindowAgentStatus { Active, Revoked, Expired }
    pub enum WindowJoin { Silent, Tell, Open }
}
wire! {
    pub struct WindowNamed {
        pub circle: bool,
        pub shown: bool,
        pub name: String,
    }
    pub struct WindowAgent {
        pub status: WindowAgentStatus,
        pub revoke: bool,
    }
    pub struct WindowPermission {
        pub name: String,
        pub covered: bool,
        pub checked: bool,
    }
    pub struct WindowRank {
        pub high: i64,
        pub middle: i64,
        pub low: i64,
        pub selected: i64,
    }
    pub struct WindowHistory {
        pub at: i64,
        pub count: u32,
        pub over: bool,
        pub back: bool,
        pub forward: bool,
        pub before: Vec<u32>,
        pub after: Vec<u32>,
    }
    pub struct WindowChange {
        pub history: WindowHistory,
        pub remove: u32,
        pub end: u32,
        pub trim: u32,
        pub append: bool,
        pub replace: bool,
        pub notify: bool,
    }
    pub struct WindowSide {
        pub circle: Option<String>,
        pub workspace: Option<String>,
    }
    pub struct WindowChannel {
        pub workspace: Option<String>,
        pub title: String,
        pub unread: i64,
        pub channel: bool,
    }
    pub struct WindowLaunch {
        pub renew_ms: i64,
        pub market: bool,
    }
    pub struct WindowRail {
        pub tools: Vec<u32>,
        pub rings: Vec<u32>,
        pub bottom: Vec<u32>,
    }
    pub struct WindowGate {
        pub asked: bool,
        pub request: bool,
        pub install: bool,
        pub step: WindowUpdate,
        pub download: bool,
    }
    pub struct WindowFolderStats {
        pub unread: i64,
        pub mentions: i64,
        pub badge: i64,
        pub holds: bool,
    }
    pub struct WindowFolderItem {
        pub unread: i64,
        pub mentions: i64,
        pub open: bool,
    }
    pub struct WindowFolderMenu {
        pub folders: Vec<u32>,
        pub loose: Vec<String>,
        pub inside: bool,
        pub move_to: bool,
    }
    pub struct WindowPlacement {
        pub folder: Option<String>,
        pub before: Option<String>,
        pub after: Option<String>,
        pub combine: bool,
    }
    pub struct WindowHold {
        pub wait: i64,
        pub grow: i64,
    }
    pub struct WindowStyle {
        pub name: String,
        pub unified: bool,
    }
}

fn history(count: u32, at: i64, over: bool) -> WindowHistory {
    let near = |by: i64| -> Vec<u32> {
        if over || at < 0 {
            return vec![];
        }
        (1..=8).map(|n| at + n * by).take_while(|&i| i >= 0 && i < i64::from(count)).map(|i| i as u32).collect()
    };
    WindowHistory { at, count, over, back: over || at > 0, forward: !over && at < i64::from(count) - 1, before: near(-1), after: near(1) }
}

calls! {
    now {
        pub fn window_title(items: Vec<WindowNamed>) -> Option<String> {
            for circle in [true, false] {
                if let Some(t) =
                    items.iter().rev().filter(|it| it.circle == circle && it.shown).map(|it| units::trim(&it.name)).find(|it| !it.is_empty())
                {
                    return Some(t.into());
                }
            }
            None
        }
        pub fn window_agent(mine: bool, revoked: bool, expired: bool, local_revoked: Option<bool>) -> WindowAgent {
            use WindowAgentStatus::*;
            WindowAgent {
                status: if revoked {
                    Revoked
                } else if expired {
                    Expired
                } else {
                    Active
                },
                revoke: mine && local_revoked == Some(false),
            }
        }
        pub fn window_ids(ids: Vec<String>) -> Vec<String> {
            let mut ids = ids;
            ids.sort_unstable_by(|a, b| units::order(a, b));
            ids
        }
        pub fn window_indexes(show: Vec<bool>) -> Vec<u32> {
            show.iter().enumerate().filter_map(|(i, b)| b.then_some(i as u32)).collect()
        }
        pub fn window_last(matching: Vec<bool>) -> Option<u32> {
            matching.into_iter().rposition(|b| b).map(|i| i as u32)
        }
        pub fn window_rank(rank: i64) -> WindowRank {
            WindowRank {
                high: 25,
                middle: 15,
                low: 5,
                selected: if rank > 20 {
                    25
                } else if rank > 10 {
                    15
                } else {
                    5
                },
            }
        }
        pub fn window_permissions(files: bool, admin: bool, chosen: Vec<&str>) -> Vec<WindowPermission> {
            crate::spaces::pages::space_permissions(files, None)
                .into_iter()
                .map(|name| {
                    let covered = name == "comment" && chosen.contains(&"chat");
                    WindowPermission { covered, checked: admin || covered || chosen.contains(&name.as_str()), name }
                })
                .collect()
        }
        pub fn window_permission(chosen: Vec<String>, name: &str, on: bool) -> Vec<String> {
            let mut out: Vec<_> = chosen.into_iter().filter(|c| on || c != name).collect();
            if on && !out.iter().any(|n| n == name) {
                out.push(name.into())
            }
            out
        }
        pub fn window_style(name: &str) -> WindowStyle {
            let name = match name {
                "classic" | "dock" => name,
                _ => "rail",
            };
            WindowStyle { name: name.into(), unified: name != "classic" }
        }
        pub fn window_folder_key(workspace: bool, id: &str, group: &str) -> String {
            let scope = if workspace { "workspace" } else { "circle" };
            format!("sidebar_folded:{scope}:{}:{}", component(id), component(group))
        }
        pub fn window_item_key(workspace: bool, id: &str) -> String {
            format!("{}:{id}", if workspace { "w" } else { "c" })
        }
        pub fn window_folder(order: &str, id: &str) -> Option<RailFolder> {
            crate::rail::rail_folders(order).into_iter().find(|f| f.id == id)
        }
        pub fn window_folder_menu(slots: Vec<RailSlot>, key: &str) -> WindowFolderMenu {
            let mut folders = vec![];
            let mut loose = vec![];
            let mut inside = false;
            for (i, slot) in slots.into_iter().enumerate() {
                if slot.items.iter().any(|k| k == key) {
                    inside = slot.folder.is_some();
                } else if slot.folder.is_some() {
                    folders.push(i as u32);
                } else {
                    loose.extend(slot.items);
                }
            }
            WindowFolderMenu { move_to: !folders.is_empty() || !loose.is_empty(), folders, loose, inside }
        }
        pub fn window_folder_stats(open: bool, items: Vec<WindowFolderItem>) -> WindowFolderStats {
            let mut unread = 0i64;
            let mut mentions = 0i64;
            let mut holds = false;
            for t in items {
                unread = unread.saturating_add(t.unread);
                mentions = mentions.saturating_add(t.mentions);
                holds |= t.open;
            }
            WindowFolderStats { unread, mentions, badge: if mentions > 0 { mentions } else { unread }, holds: !open && holds }
        }
        pub fn window_drop_allowed(same: bool, end: bool, folder: bool, inside: bool) -> bool {
            !same && (end || !folder || !inside)
        }
        pub fn window_drop(
            target: &str,
            zone: &str,
            folder: bool,
            inside: Option<String>,
            open: bool,
            first: Option<String>,
            moving_folder: bool,
        ) -> WindowPlacement {
            let mut result = WindowPlacement { folder: None, before: None, after: None, combine: false };
            if folder {
                match zone {
                    "before" => result.before = Some(target.into()),
                    "after" if open && !moving_folder => {
                        result.folder = Some(target.into());
                        result.before = first;
                    }
                    "after" => result.after = Some(target.into()),
                    _ => result.folder = Some(target.into()),
                }
            } else if inside.is_some() {
                result.folder = inside;
                if zone == "before" {
                    result.before = Some(target.into());
                } else {
                    result.after = Some(target.into());
                }
            } else {
                match zone {
                    "before" => result.before = Some(target.into()),
                    "after" => result.after = Some(target.into()),
                    _ => result.combine = true,
                }
            }
            result
        }
        pub fn window_hold() -> WindowHold {
            WindowHold { wait: 260, grow: 1400 }
        }
        pub fn window_effect(value: f64) -> Option<BubbleEffect> {
            if value < 0.2 {
                None
            } else if value < 0.75 {
                Some(BubbleEffect::Loud)
            } else {
                Some(BubbleEffect::Slam)
            }
        }
        pub fn window_loudness(effect: Option<BubbleEffect>) -> f64 {
            match effect {
                Some(BubbleEffect::Loud) => 0.5,
                Some(BubbleEffect::Slam) => 1.,
                _ => 0.,
            }
        }
        pub fn window_effect_words(words: &str, effect: Option<BubbleEffect>) -> String {
            crate::open_chat::draft::with_effect(words.to_owned(), effect)
        }
        pub fn window_places() -> u32 {
            MAX_PLACES
        }
        pub fn window_history() -> WindowHistory {
            history(0, -1, false)
        }
        pub fn window_move(count: u32, at: i64, over: bool, action: WindowMove, by: i64, same: bool) -> WindowChange {
            let mut at = at.clamp(-1, i64::from(count) - 1);
            let mut change =
                WindowChange { history: history(count, at, over), remove: 0, end: 0, trim: 0, append: false, replace: false, notify: false };
            let mut length = count;
            match action {
                WindowMove::Visit if !same || at < 0 => {
                    let keep = (at + 1) as u32;
                    change.remove = keep;
                    change.end = count;
                    change.append = true;
                    length = keep.saturating_add(1);
                    change.trim = length.saturating_sub(MAX_PLACES);
                    length -= change.trim;
                    at = i64::from(length) - 1;
                }
                WindowMove::Visit | WindowMove::Settle => {
                    change.replace = at >= 0;
                    return change;
                }
                WindowMove::Step => {
                    let next = at.saturating_add(by);
                    if !(0..i64::from(count)).contains(&next) {
                        return change;
                    }
                    at = next;
                }
                WindowMove::Drop => {
                    if at < 0 {
                        return change;
                    }
                    change.remove = at as u32;
                    change.end = change.remove + 1;
                    length -= 1;
                    at = (at - i64::from(by > 0)).clamp(-1, i64::from(length) - 1);
                }
                WindowMove::Overlay => {}
            }
            change.notify = true;
            change.history = history(length, at, over);
            change
        }
        pub fn window_side(settings: bool, circle: Option<&str>, workspace: Option<&str>, archive: bool) -> String {
            if settings {
                "settings".into()
            } else if let Some(id) = circle {
                format!("{CIRCLE}{id}")
            } else if let Some(key) = workspace {
                format!("{WORKSPACE}{key}")
            } else if archive {
                "archive".into()
            } else {
                "messages".into()
            }
        }
        pub fn window_destination(side: &str) -> WindowSide {
            WindowSide { circle: side.strip_prefix(CIRCLE).map(str::to_owned), workspace: side.strip_prefix(WORKSPACE).map(str::to_owned) }
        }
        pub fn window_active(showing: Option<&str>, settings: bool, archive: bool, circle: bool, workspace: bool) -> String {
            showing
                .unwrap_or(if settings {
                    "settings"
                } else if archive {
                    "archive"
                } else if circle {
                    "circle"
                } else if workspace {
                    "workspace"
                } else {
                    "messages"
                })
                .into()
        }
        pub fn window_rail(ids: Vec<&str>, foot: bool) -> WindowRail {
            let mut tools = vec![];
            let mut bottom = vec![];
            for (i, id) in ids.iter().enumerate() {
                match *id {
                    "new" | "connect" => {}
                    "contacts" | "files" | "wallet" | "shop" | "plugins" => tools.push(i as u32),
                    _ if foot => bottom.push(i as u32),
                    _ => {}
                }
            }
            let rings = ["connect", "new"].into_iter().filter_map(|id| ids.iter().position(|s| *s == id).map(|i| i as u32)).collect();
            WindowRail { tools, rings, bottom }
        }
        pub fn window_conversation(ids: Vec<i64>, thread: Option<i64>, by: i64) -> Option<u32> {
            if ids.is_empty() {
                return None;
            }
            let at = ids.iter().position(|id| Some(*id) == thread).map_or(-1, |i| i as i64);
            let next = crate::shortcuts::shortcut_step(ids.len() as i64, at, by);
            (at != next).then_some(next as u32)
        }
        /// Any unread conversation wins, even when it isn't a channel. Only
        /// the fallback filters to channels and orders their titles.
        pub fn window_channel(workspace: &str, chats: Vec<WindowChannel>) -> Option<u32> {
            let mut best: Option<(u32, &str)> = None;
            for (i, c) in chats.iter().enumerate() {
                if c.workspace.as_deref() != Some(workspace) {
                    continue;
                }
                if c.unread > 0 {
                    return Some(i as u32);
                }
                if c.channel && best.is_none_or(|(_, title)| units::order(&c.title, title).is_lt()) {
                    best = Some((i as u32, &c.title));
                }
            }
            best.map(|(index, _)| index)
        }
        pub fn window_space(seeds: Vec<&str>, last: Option<&str>, fallback: bool) -> Option<u32> {
            seeds.iter().position(|s| Some(*s) == last).map(|i| i as u32).or_else(|| (fallback && !seeds.is_empty()).then_some(0))
        }
        pub fn window_land(land: bool, wide: bool, bare: bool, dashboard: bool) -> Option<i64> {
            (land || wide && !bare && !dashboard).then_some(2 * MINUTE)
        }
        pub fn window_landing(active: bool, now: i64, until: i64, loading: bool, welcome: bool, wide: bool, any: bool) -> WindowLanding {
            if !active || now > until {
                return WindowLanding::Cancel;
            }
            if loading {
                return WindowLanding::Wait;
            }
            if welcome {
                return WindowLanding::Welcome;
            }
            if wide && any { WindowLanding::First } else { WindowLanding::Cancel }
        }
        pub fn window_join(enabled: bool, resumed: Option<bool>, open: bool) -> WindowJoin {
            if !enabled || resumed == Some(false) {
                WindowJoin::Silent
            } else if open {
                WindowJoin::Tell
            } else {
                WindowJoin::Open
            }
        }
        pub fn window_launch(testing: bool, store: bool) -> WindowLaunch {
            WindowLaunch { renew_ms: 30 * SECOND, market: !testing && store }
        }
        pub fn window_gate(desk: bool, phase: &str, behind: bool, asked: bool, failed: bool) -> WindowGate {
            use WindowUpdate::*;
            let ask = behind && !asked && !desk;
            let request = ask && !matches!(phase, "ready" | "downloading" | "installing");
            let step = match phase {
                "downloading" => Progress,
                "checking" => Wait,
                "restarting" if desk => Wait,
                "installing" if !desk => Wait,
                _ if !desk && failed => Retry,
                "ready" => Restart,
                "failed" => Retry,
                "manual" if desk => Retry,
                _ => Offer,
            };
            WindowGate { asked: ask || asked, request, install: phase == "ready", step, download: matches!(step, Retry | Offer) }
        }
        pub fn window_banner(visible: bool, told: Option<&str>, available: Option<&str>, dismissed: &str) -> bool {
            visible && told == available && available != Some(dismissed)
        }
        /// Actual local midnights preserve the old duration-based behaviour
        /// across daylight saving transitions, including a 23-hour day.
        pub fn window_day(day: i64, today: i64, same_year: bool) -> WindowDay {
            match today.saturating_sub(day) / DAY {
                ..=0 => WindowDay::Today,
                1 => WindowDay::Yesterday,
                2..=6 => WindowDay::Week,
                _ if same_year => WindowDay::Year,
                _ => WindowDay::Older,
            }
        }
    }
}

#[cfg(test)]
mod tests;
