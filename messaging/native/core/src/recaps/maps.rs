//! Work requested by a chat-map reader takes precedence over preparation in the
//! background. Results stay only as long as one of those two windows still wants them.
use super::{asked, sections};
use crate::json::{Json, Map};
use crate::time::MINUTE;
use crate::{calls, wire};
use crate::{crypto::sha256, files::hex};

const CHATS: usize = 96;

wire! {
    pub struct ChatMapAddress {
        pub key: String,
        pub bucket: String,
        pub capacity: u32,
    }
    pub struct ChatMapSaved {
        pub key: String,
        pub value: String,
    }
    pub struct ChatMapSync {
        pub desktop: bool,
        pub notify: bool,
        pub publish: bool,
    }
    pub struct ChatMapFriend<'a> {
        pub id: &'a str,
        pub state: &'a str,
    }
    pub struct ChatMapLimits {
        pub reach: u32,
        pub least: u32,
        pub most: u32,
        pub brief: u32,
        pub settle: u32,
        pub pause: i64,
    }
    pub struct ChatMapItem {
        pub lines: String,
        pub worth: bool,
    }
    pub struct ChatMapRequest {
        pub chat: String,
        pub lines: String,
        pub background: bool,
    }
    pub struct ChatMapChoice {
        pub panel: ChatMapPanel,
        pub lookup: Vec<String>,
        pub schedule: bool,
    }
    pub struct ChatMapAnswer {
        pub chat: String,
        pub lines: String,
        pub name: Option<String>,
        pub visible: bool,
    }
    pub struct ChatMapLabel {
        pub lines: String,
        pub saved: Option<String>,
    }
    pub struct ChatMapResult {
        pub panel: ChatMapPanel,
        pub failure: bool,
        pub name: Option<String>,
    }
    pub struct ChatMapLine {
        pub lines: String,
        pub visible: bool,
        pub warm: bool,
        pub answered: bool,
        pub name: Option<String>,
        pub after: Option<i64>,
    }
    pub struct ChatMapPanel {
        pub chat: String,
        pub local: Option<bool>,
        pub desktop: Option<bool>,
        pub version: u32,
        pub lines: Vec<ChatMapLine>,
        pub waiting: Vec<u32>,
        pub background: Vec<u32>,
        pub active: bool,
    }
    pub struct ChatMapIdle {
        pub chat: String,
        pub active: bool,
        pub waiting: bool,
        pub background: bool,
    }
    pub struct ChatMapPop {
        pub panel: ChatMapPanel,
        pub request: Option<ChatMapRequest>,
    }
    pub struct ChatMapPublish {
        pub panel: ChatMapPanel,
        pub answers: Vec<ChatMapAnswer>,
    }
}

impl ChatMapLine {
    fn needs(&self, now: i64) -> bool {
        !self.answered && self.after.is_none_or(|after| now >= after)
    }
}

impl ChatMapPanel {
    fn submit(mut self, rows: Vec<ChatMapItem>, local: bool, desktop: bool, background: bool, now: i64) -> ChatMapChoice {
        // Only reader keys survive another preparation. Keep indices stable
        // while either queue refers to them.
        if !background {
            self.local = Some(local);
            self.desktop = Some(desktop);
            self.waiting.clear();
        }
        self.background.clear();
        for line in &mut self.lines {
            if !background {
                line.visible = false;
            }
            line.warm = false;
        }
        let mut lookup = vec![];
        for row in rows.into_iter().rev() {
            if background && !row.worth {
                continue;
            }
            let index = self.lines.iter().position(|it| it.lines == row.lines).unwrap_or_else(|| {
                self.lines.push(ChatMapLine { lines: row.lines, visible: false, warm: false, answered: false, name: None, after: None });
                self.lines.len() - 1
            });
            let line = &mut self.lines[index];
            if background {
                line.warm = true;
            } else {
                line.visible = true;
            }
            if !row.worth || line.answered {
                continue;
            }
            if !lookup.contains(&line.lines) {
                lookup.push(line.lines.clone());
            }
            if !line.needs(now) {
                continue;
            }
            if background && !line.visible {
                self.background.push(index as u32);
            } else if !background && local {
                self.waiting.push(index as u32);
            }
        }
        let mut map = vec![0; self.lines.len()];
        let mut next = 0;
        for (i, line) in self.lines.iter().enumerate() {
            if line.visible || line.warm {
                map[i] = next;
                next += 1;
            }
        }
        self.lines.retain(|line| line.visible || line.warm);
        for index in self.waiting.iter_mut().chain(&mut self.background) {
            *index = map.get(*index as usize).copied().unwrap_or(u32::MAX);
        }
        self.active = self.lines.iter().any(|line| line.visible);
        let schedule = if background { !self.background.is_empty() } else { !self.waiting.is_empty() };
        if !background {
            lookup.reverse();
        }
        ChatMapChoice { panel: self, lookup, schedule }
    }
}

calls! {
    now {
        /// Local summaries and summaries received over the network have different keys.
        /// Keep the exact 0.16.6 address, including the optional model and language suffixes.
        pub fn chat_map_address(chat: &str, lines: &str, model: Option<&str>, ollama: bool, language: &str) -> ChatMapAddress {
            let mut parts = vec!["chatMap-v3".into(), model.unwrap_or("system").into(), chat.into(), lines.into()];
            if ollama { parts.push("ollama".into()); }
            if !language.is_empty() { parts.push(language.into()); }
            let key = hex(&sha256(Json::List(parts).to_string().as_bytes()));
            ChatMapAddress { bucket: format!("map_summaries_{}", &key[..1]), key, capacity: 256 }
        }
        pub fn chat_map_saved(raw: &str) -> Vec<ChatMapSaved> {
            Json::read(raw).unwrap_or_default().into_map().0.into_iter().filter_map(|(key, answer)| {
                let value = answer.text()?.into_owned();
                (!value.is_empty()).then_some(ChatMapSaved { key, value })
            }).collect()
        }
        /// Each of sixteen buckets keeps its last thirty-two answers in insertion order.
        pub fn chat_map_save(saved: Vec<ChatMapSaved>, key: String, answer: String) -> Option<String> {
            if saved.iter().any(|it| it.key == key && it.value == answer) { return None; }
            let mut kept = saved.into_iter().filter(|it| it.key != key)
                .map(|it| (it.key, Json::Text(it.value))).collect::<Vec<_>>();
            kept.push((key, Json::Text(answer)));
            kept.drain(..kept.len().saturating_sub(32));
            Some(Json::Map(Map(kept)).to_string())
        }
        /// Local progress already reaches the reader through chat_map_answer. Only
        /// incoming desktop changes (including their removal) invalidate the map again.
        pub fn chat_map_sync(previous: bool, desktop: bool, sending: bool) -> ChatMapSync {
            ChatMapSync { desktop, notify: previous || desktop, publish: sending }
        }
        pub fn chat_map_inbox_key(network: &str, chat: &str) -> String {
            format!("inbox:{network}:{chat}")
        }
        pub fn chat_map_thread_key(parent: &str, root: &str) -> String {
            sections::thread_key(parent, root)
        }
        pub fn chat_map_bookmark_key(chat: &str) -> String { format!("map_bookmarks_{chat}") }
        pub fn chat_map_fold_key(chat: &str) -> String { format!("map_folds_{chat}") }
        pub fn chat_map_bookmarks(raw: &str) -> Vec<String> {
            super::names_in(raw).into_iter().collect()
        }
        pub fn chat_map_notice(notice: Option<&str>) -> bool {
            matches!(notice, Some("key" | "background" | "group" | "call" | "device" | "moved" | "contested"))
        }
        pub fn chat_map_blocked(friends: Vec<ChatMapFriend>) -> Vec<String> {
            let mut seen = std::collections::HashSet::new();
            friends.into_iter().filter(|friend| seen.insert(friend.id) && friend.state == "blocked")
                .map(|friend| friend.id.to_owned()).collect()
        }
        pub fn chat_map_limits() -> ChatMapLimits {
            ChatMapLimits { reach: sections::REACH as u32, least: sections::FEWEST, most: sections::SECTION,
                brief: sections::BRIEF as u32, settle: 700, pause: crate::text::topics::LONG_PAUSE }
        }
        pub fn chat_map_sources(chosen: bool, available: bool, synced: bool) -> bool { chosen && (available || synced) }
        pub fn chat_map_recent(oldest: Vec<u32>) -> Vec<u32> {
            oldest.into_iter().enumerate().filter(|(_, row)| (*row as usize) < asked::MOST).map(|(i, _)| i as u32).collect()
        }
        pub fn chat_map_submit(prior: Option<ChatMapPanel>, chat: String, rows: Vec<ChatMapItem>, local: bool,
            desktop: bool, background: bool, now: i64) -> Option<ChatMapChoice> {
            if chat.is_empty() || background && prior.is_none() && !rows.iter().any(|row| row.worth) { return None; }
            let panel = prior.unwrap_or(ChatMapPanel {
                chat, local: None, desktop: None, version: 1, lines: vec![], waiting: vec![], background: vec![], active: false,
            });
            Some(panel.submit(rows, local, desktop, background, now))
        }
        pub fn chat_map_evict(recent: Vec<ChatMapIdle>) -> Option<String> {
            if recent.len() <= CHATS { return None; }
            let idle = recent[..recent.len()-1].iter().find(|it| !it.active && !it.background);
            Some(idle.unwrap_or(&recent[0]).chat.clone())
        }
        pub fn chat_map_restore(panel: ChatMapPanel, answers: Vec<ChatMapLabel>) -> ChatMapPanel {
            let mut panel = panel;
            for row in answers {
                if let Some(line) = panel.lines.iter_mut().find(|it| it.lines == row.lines && !it.answered) {
                    line.answered = row.saved.is_some();
                    line.name = row.saved;
                }
            }
            // Queue construction precedes the adapter's synchronous preference
            // reads. Restored sections must no longer count as pending work.
            let pending = |index: &u32| panel.lines.get(*index as usize).is_some_and(|it| !it.answered);
            panel.waiting.retain(pending);
            panel.background.retain(pending);
            panel
        }
        pub fn chat_map_next(recent: Vec<ChatMapIdle>) -> Option<String> {
            let next = recent.iter().rev().find(|it| it.waiting).or_else(|| recent.iter().find(|it| it.background))?;
            Some(next.chat.clone())
        }
        pub fn chat_map_pop(panel: ChatMapPanel, now: i64, permitted: bool) -> ChatMapPop {
            let mut panel = panel;
            let background = panel.waiting.is_empty();
            let queue = if background { &mut panel.background } else { &mut panel.waiting };
            let mut request = None;
            while !queue.is_empty() {
                let Some(line) = panel.lines.get(queue.remove(0) as usize) else { continue };
                if line.needs(now) {
                    request = Some(ChatMapRequest { chat: panel.chat.clone(), lines: line.lines.clone(), background });
                    break;
                }
            }
            if background && request.is_some() && !permitted {
                panel.background.clear();
                request = None;
            }
            ChatMapPop { panel, request }
        }
        pub fn chat_map_wanted(panel: ChatMapPanel, request: ChatMapRequest, local: bool, desktop: Option<&str>, allowed: bool) -> bool {
            local && desktop.and_then(|answer|sections::check(answer,&request.lines)).is_none() && panel.lines.iter().any(|it| it.lines == request.lines
                && (it.visible || request.background && allowed && it.warm))
        }
        pub fn chat_map_answer(panel: ChatMapPanel, request: ChatMapRequest, answer: Option<&str>, now: i64) -> Option<ChatMapResult> {
            let mut panel = panel;
            let line = panel.lines.iter_mut().find(|it| it.lines == request.lines)?;
            let Some(answer) = answer else {
                line.after = Some(now.saturating_add(MINUTE));
                return Some(ChatMapResult { panel, failure: true, name: None });
            };
            let name = sections::check(answer, &request.lines);
            line.after = None;
            line.name = name.clone();
            line.answered = true;
            panel.version = panel.version.saturating_add(1);
            Some(ChatMapResult { panel, failure: false, name })
        }
        pub fn chat_map_labels(panel: ChatMapPanel, rows: Vec<ChatMapLabel>) -> Vec<Option<String>> {
            rows.into_iter().map(|row| {
                row.saved.as_deref().and_then(|answer| sections::check(answer, &row.lines))
                    .or_else(|| panel.lines.iter().find(|it| it.lines == row.lines).and_then(|it| it.name.clone()))
            }).collect()
        }
        pub fn chat_map_version(version: u32, generated: Option<bool>, synced: Option<bool>, local: bool, desktop: bool) -> u32 {
            if generated.is_none_or(|it| it == local) && synced.is_none_or(|it| it == desktop) { version } else { 0 }
        }
        pub fn chat_map_synced(panel: ChatMapPanel, change: ChatMapSync, allowed:bool) -> ChatMapPublish {
            let mut panel = panel;
            let answers = panel.lines.iter().filter(|it| change.publish && it.answered && (it.visible || allowed)).map(|it| ChatMapAnswer {
                chat: panel.chat.clone(), lines: it.lines.clone(), name: it.name.clone(), visible: it.visible,
            }).collect();
            if panel.active && change.notify { panel.version = panel.version.saturating_add(1); }
            ChatMapPublish { panel, answers }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn submit(panel: Option<ChatMapPanel>, now: i64) -> ChatMapPanel {
        let row = ChatMapItem { lines: "Where are we meeting?".into(), worth: true };
        chat_map_submit(panel, "one".into(), vec![row], true, false, false, now).unwrap().panel
    }

    #[test]
    fn desktop_changes_notify_including_the_last_removal() {
        assert!(!chat_map_sync(false, false, true).notify);
        assert!(chat_map_sync(false, true, false).notify);
        assert!(chat_map_sync(true, false, false).notify);
    }

    #[test]
    fn saved_maps_are_local_ordered_and_bounded() {
        let a = chat_map_address("chat", "words", None, false, "");
        assert_ne!(a.key, chat_map_address("other", "words", None, false, "").key);
        assert_ne!(a.key, chat_map_address("chat", "words", Some("two"), false, "").key);
        let entries = (0..32).map(|i| ChatMapSaved { key: i.to_string(), value: "old".into() }).collect();
        let raw = chat_map_save(entries, a.key, "new".into()).unwrap();
        let kept = chat_map_saved(&raw);
        assert_eq!(kept.len(), 32);
        assert_eq!(kept[0].key, "1");
        assert_eq!(kept[31].value, "new");
        assert!(chat_map_saved("{bad").is_empty());
    }

    #[test]
    fn fully_restored_panels_need_no_timer() {
        for background in [false, true] {
            let row = ChatMapItem { lines: "Where are we meeting?".into(), worth: true };
            let choice = chat_map_submit(None, "one".into(), vec![row], true, false, background, 0).unwrap();
            assert!(choice.schedule);
            let restored = ChatMapLabel { lines: choice.lookup[0].clone(), saved: Some("The gate".into()) };
            let panel = chat_map_restore(choice.panel, vec![restored]);
            assert!(panel.waiting.is_empty() && panel.background.is_empty());
            assert_eq!(panel.lines[0].name.as_deref(), Some("The gate"));
        }
    }

    #[test]
    fn a_temporary_failure_is_retried_on_demand_only_past_the_cooldown() {
        let pop = chat_map_pop(submit(None, 0), 0, true);
        let failed = chat_map_answer(pop.panel, pop.request.unwrap(), None, 0).unwrap();
        assert!(failed.failure);
        let soon = submit(Some(failed.panel), MINUTE - 1);
        assert!(soon.waiting.is_empty());
        let again = submit(Some(soon), MINUTE);
        assert_eq!(again.waiting.len(), 1);
    }
}
