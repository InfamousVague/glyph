//! The editable TL;DR dashboard. An editor belongs to one scope. The saved layout changes only on Save.
pub mod launcher;
#[cfg(test)]
mod tests;
pub mod view;

use super::layout::{self, Layout, Options};
use crate::json::Json;
use crate::text::units;
use crate::{calls, names, wire};

names! {
    pub enum DashboardAction { Load, Edit, Move, Resize, Reorder, Add, Remove, Configure, Reset, Undo, Save, Cancel, Preview }
}
wire! {
    pub struct DashboardScope {
        pub key: Option<String>,
        pub network: bool,
        pub dms: bool,
    }
    pub struct DashboardEditor {
        pub preference: String,
        pub saved: String,
        pub editing: Option<String>,
        pub undo: Vec<String>,
        pub reveal: Option<String>,
        pub available: Vec<String>,
        pub choices: Vec<String>,
        pub source: Option<String>,
        pub unread_only: bool,
        pub write: Option<String>,
    }
    pub struct DashboardChange<'a> {
        pub action: DashboardAction,
        pub key: &'a str,
        pub x: i32,
        pub y: i32,
        pub narrowest: i32,
        pub options: &'a str,
    }
    pub struct DashboardWeekRow {
        pub source: String,
        pub direct: bool,
    }
    pub struct DashboardWeek {
        pub apps: Vec<String>,
        pub rows: Vec<u32>,
    }
    pub struct DashboardTopic {
        pub name: String,
        pub suggest: bool,
        pub changes: i32,
        pub suggestions: i32,
    }
    pub struct DashboardBadge {
        pub name: String,
        /// paused, changes, suggestions or no label. The app supplies the words.
        pub label: Option<String>,
        pub count: i32,
        pub selected: bool,
    }
}
impl DashboardScope {
    fn permits(&self, kind: &str) -> bool {
        match kind {
            "circles" | "handoffs" | "planChanges" => self.key.is_none(),
            "callRewind" => !self.network,
            "dms" | "chats" => self.dms,
            _ => true,
        }
    }
    fn preference(&self) -> String {
        match &self.key {
            Some(key) => format!("{}:{key}", layout::KEY),
            None => layout::KEY.into(),
        }
    }
    fn usual(&self) -> Layout {
        Layout::usual(!self.dms)
    }
}
fn editor(scope: &DashboardScope, kept: &str) -> DashboardEditor {
    DashboardEditor {
        preference: scope.preference(),
        saved: Layout::read(kept).filter(|layout| layout.0.iter().all(|slot| scope.permits(&slot.key))).unwrap_or_else(|| scope.usual()).written(),
        editing: None,
        undo: Vec::new(),
        reveal: None,
        available: Vec::new(),
        choices: Vec::new(),
        source: None,
        unread_only: false,
        write: None,
    }
}
/// A filter is only accessible while the saved layout has its selector.
pub(crate) fn retain_filters<'a>(source: &mut Option<String>, unread_only: &mut bool, mut parts: impl Iterator<Item = &'a str> + Clone) {
    if !parts.clone().any(|id| id == "unread") {
        *source = None;
    }
    if !parts.any(|id| id == "mentions") {
        *unread_only = false;
    }
}

calls! {
    now {
        /// Apply an editor action. The two distances are grid units, or x is the reorder step. Only write, when present, goes to preferences.
        pub fn dashboard_edit(
            scope: DashboardScope,
            kept: &str,
            previous: Option<DashboardEditor>,
            change: DashboardChange,
        ) -> DashboardEditor {
            let DashboardChange { action, key, x, y, narrowest, options } = change;
            use DashboardAction::*;
            let mut state = previous.filter(|it| it.preference == scope.preference() && action != Load).unwrap_or_else(|| editor(&scope, kept));
            state.write = None;
            state.reveal = None;
            if action == Edit && state.editing.is_none() {
                state.editing = Some(state.saved.clone())
            }
            if let Some(old) = state.editing.as_deref().and_then(Layout::read) {
                let mut next = old.clone();
                let (x, y) = (i64::from(x), i64::from(y));
                match action {
                    Move => next = old.shift(key, x, y),
                    Resize => next = old.resize(key, x, y, narrowest.into()),
                    Reorder => next = old.reorder(key, x),
                    Add if scope.permits(key) && layout::PARTS.iter().any(|(name, ..)| *name == key) => {
                        next.add(key);
                        state.reveal = next.0.iter().find(|n| !old.0.iter().any(|o| o.key == n.key)).map(|s| s.key.clone());
                    }
                    Remove => next.remove(key),
                    Configure => {
                        if let Some(it @ Json::Map(_)) = Json::read(options) {
                            next.configure(key, Options::read(&it));
                        }
                    }
                    Reset => next = scope.usual(),
                    Preview => {
                        if let Some(layout) = Layout::read(options) {
                            if !key.is_empty() && layout.0.iter().any(|slot| slot.key == key) {
                                state.reveal = Some(key.into());
                            }
                            next = layout;
                        }
                    }
                    Undo => {
                        if let Some(previous) = state.undo.pop() {
                            state.editing = Some(previous);
                        }
                    }
                    Save | Cancel => {
                        if action == Save {
                            state.saved = old.written();
                            state.write = Some(state.saved.clone());
                            retain_filters(&mut state.source, &mut state.unread_only, old.0.iter().map(|s| s.key.as_str()));
                        }
                        state.editing = None;
                        state.undo.clear();
                    }
                    _ => {}
                }
                if old != next {
                    state.undo.push(old.written());
                    let drop = state.undo.len().saturating_sub(50);
                    state.undo.drain(..drop);
                    state.editing = Some(next.written());
                }
            }
            let layout = Layout::read(state.editing.as_ref().unwrap_or(&state.saved)).unwrap_or_else(|| scope.usual());
            state.available = layout::PARTS.iter().filter(|(kind, ..)| scope.permits(kind)).map(|(kind, ..)| kind.to_string()).collect();
            state.choices = state.available.iter().filter(|kind| layout.takes(kind)).cloned().collect();
            state
        }
        /// Week filters leave the source picker complete.
        pub fn dashboard_week(chats: Vec<DashboardWeekRow>, source: Option<&str>, direct: Option<bool>) -> DashboardWeek {
            let mut apps: Vec<_> = chats.iter().map(|it| it.source.clone()).collect();
            apps.sort_by(|a, b| units::order(a, b));
            apps.dedup();
            let rows = chats
                .iter()
                .enumerate()
                .filter(|(_, it)| source.is_none_or(|s| s == it.source) && direct.is_none_or(|d| d == it.direct))
                .map(|(i, _)| i as u32)
                .collect();
            DashboardWeek { apps, rows }
        }
        /// The strip shows three names. The topic screen shows them all. Quotes never go into the strip.
        pub fn dashboard_topics(topics: Vec<DashboardTopic>, strip: bool) -> Vec<DashboardBadge> {
            topics
                .into_iter()
                .take(if strip { 3 } else { usize::MAX })
                .map(|it| {
                    let (label, count) = if !it.suggest {
                        (Some("paused"), 0)
                    } else if it.changes > 0 {
                        (Some("changes"), it.changes)
                    } else if it.suggestions > 0 {
                        (Some("suggestions"), it.suggestions)
                    } else {
                        (None, 0)
                    };
                    DashboardBadge { name: it.name, label: label.map(String::from), count, selected: it.changes > 0 }
                })
                .collect()
        }
    }
}
