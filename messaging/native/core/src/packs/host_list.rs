//! Decisions made between calls to list and conversation plugins. The host keeps
//! SDK objects and widget handles. Indices refer to the same snapshot it supplied.
use super::threads::{PluginColumn, PluginCount, plugin_tag_limit};
use crate::strangers::{cleaner::CleanProgress, incoming::QUIET_KINDS};
use crate::text::{
    companies,
    shown::{MOST, ShownChange},
    units,
};
use crate::{calls, names, wire};
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

names! {
    pub enum HostFiling { None, Clear, File }
    pub enum HostDay { Today, Tomorrow, Week, Month }
    pub enum HostListMove { None, Text, Linked }
    pub enum HostCleanStep { Choose, Confirm, Deleting, Done }
    pub enum HostCleanEvent { Tick, Review, Back, Start, Stop, Tried, Finish }
}

wire! {
    pub struct HostListLimits { pub shown: u32, pub initial: u32, pub slice_ms: u32 }
    pub struct HostChatStamp<'a> {
        pub key: &'a str,
        pub words: i64,
        pub unread: bool,
        pub contact: bool,
        pub outgoing: Option<bool>,
        pub spam: Option<bool>,
    }
    pub struct HostTabCheck { pub present: bool, pub inspect: Vec<u32> }
    pub struct HostCounts { pub counts: Vec<u32>, pub unread: Vec<u32> }
    pub struct HostSwitchStamp { pub choices: i64, pub version: i64, pub contacts: bool }
    pub struct HostSwitchPlan { pub ask: bool, pub release: bool }
    pub struct HostTagPlan { pub mark: Option<String>, pub evict: u32 }
    pub struct HostShownPatch {
        pub forget: Vec<String>,
        pub due: Vec<String>,
        pub current: Vec<String>,
        pub flipped: Vec<String>,
        pub plain: Vec<String>,
        pub refresh: bool,
    }
    pub struct HostActionClock { pub minute: i64, pub exactly: bool, pub zone: i64 }
    pub struct HostActionPlan { pub clock: HostActionClock, pub reuse: bool, pub evict: u32 }
    pub struct HostWhen { pub day: HostDay, pub hour: u32, pub pm: bool }
    pub struct HostCodeFace { pub company: Option<u32>, pub sender: Option<String> }
    pub struct HostSenderKeys { pub keep: String, pub remove: String }
    pub struct HostSpamWhy { pub word: Option<String>, pub sender: bool, pub indices: Vec<u32> }
    pub struct HostStranger { pub address: String, pub words: String }
    pub struct HostCleaner {
        pub step: HostCleanStep, pub ticked: Vec<String>, pub done: u32,
        pub failed: u32, pub total: u32, pub stop: bool,
    }
    pub struct HostCleanView {
        pub count: u32, pub review: bool, pub start: bool, pub can_pop: bool,
        pub current: u32, pub left: u32, pub stopped: bool, pub groups: Vec<u32>,
    }
    pub struct HostCleanWork {
        pub proceed: bool, pub reload: bool,
    }
}

fn evict(size: u32, replacing: bool) -> u32 {
    size.saturating_add(u32::from(!replacing)).saturating_sub(plugin_tag_limit())
}

calls! {
    now {
        pub fn host_list_limits() -> HostListLimits {
            HostListLimits { shown: MOST as u32, initial: 64, slice_ms: 2 }
        }

        /// Compared only within the current session. Reuse each host string's
        /// cached hash so unchanged conversations needn't send their entire body.
        pub fn host_chat_stamp(filters: Vec<bool>, chats: Vec<HostChatStamp>) -> i64 {
            let mut hash = DefaultHasher::new();
            filters.hash(&mut hash);
            for chat in chats {
                (chat.key, chat.words, chat.unread, chat.contact, chat.outgoing, chat.spam).hash(&mut hash);
            }
            (hash.finish() & ((1u64 << 53) - 1)) as i64
        }
        /// Only ask an always-visible plugin about a matching empty tab.
        pub fn host_tab_check(section: Option<&str>, counted: bool, tabs: Vec<&str>) -> HostTabCheck {
            let present = section.is_some() && counted;
            let inspect = tabs.into_iter().enumerate().filter_map(|(i, id)| (!present && section == Some(id)).then_some(i as u32)).collect();
            HostTabCheck { present, inspect }
        }
        pub fn host_list_has(present: bool, always: Vec<bool>) -> bool {
            present || always.into_iter().any(|v|v)
        }
        pub fn host_list_index(ids: Vec<&str>, id: Option<&str>) -> Option<u32> {
            let id = id?;
            ids.iter().position(|it| *it == id).map(|i| i as u32)
        }
        pub fn host_list_matches(flags: Vec<bool>, wanted: bool) -> Vec<u32> {
            flags.into_iter().enumerate().filter_map(|(i, v)| (v == wanted).then_some(i as u32)).collect()
        }
        pub fn host_list_first(flags: Vec<bool>) -> Option<u32> {
            flags.into_iter().position(|v| v).map(|i| i as u32)
        }
        pub fn host_list_counts(rows: Vec<PluginCount>) -> HostCounts {
            let mut result = HostCounts { counts: vec![], unread: vec![] };
            for (i, row) in rows.iter().enumerate() {
                if row.count != 0 {
                    result.counts.push(i as u32);
                }
                if row.unread != 0 {
                    result.unread.push(i as u32);
                }
            }
            result
        }
        pub fn host_list_visible(value: Option<&str>, fallback: bool) -> bool {
            value.map_or(fallback, |v| v == "on")
        }
        pub fn host_list_extra(tabs: bool, columns: Vec<PluginColumn>) -> Vec<String> {
            columns.into_iter().filter_map(|col| (tabs && col.shown).then_some(col.id)).collect()
        }
        pub fn host_list_move(text: bool, linked: bool) -> HostListMove {
            if text {
                HostListMove::Text
            } else if linked {
                HostListMove::Linked
            } else {
                HostListMove::None
            }
        }
        pub fn host_thread_move(current: i64, requested: i64) -> bool {
            current == requested
        }
        pub fn host_reply_slot(enabled: bool, suggest: bool) -> bool {
            enabled && suggest
        }
        pub fn host_switch_plan(previous: Option<HostSwitchStamp>, current: HostSwitchStamp, same_store: bool) -> HostSwitchPlan {
            HostSwitchPlan { ask: !same_store || previous.as_ref() != Some(&current), release: previous.is_none() }
        }
        pub fn host_header_key(newest: Option<&str>) -> String {
            format!("header:{}", newest.unwrap_or_default())
        }
        pub fn host_tag_plan(switches: &str, text: &str, previous: Option<&str>, size: u32) -> HostTagPlan {
            let mark = format!("{switches}\0{text}");
            let reuse = previous == Some(mark.as_str());
            HostTagPlan { mark: (!reuse).then_some(mark), evict: if reuse { 0 } else { evict(size, previous.is_some()) } }
        }
        pub fn host_tag_queue(held: Vec<i64>, waiting: Vec<i64>) -> Vec<i64> {
            let waiting: HashSet<_> = waiting.into_iter().collect();
            held.into_iter().filter(|id| !waiting.contains(id)).collect()
        }
        /// Changes for one bubble can arrive together. A stale transition
        /// notifies once even if a later change has already cleared it.
        pub fn host_shown_patch(changes: Vec<ShownChange>, pending: Vec<String>) -> HostShownPatch {
            let mut due: HashSet<_> = pending.into_iter().collect();
            let mut last = HashMap::new();
            let mut patch = HostShownPatch { forget: vec![], due: vec![], current: vec![], flipped: vec![], plain: vec![], refresh: false };
            for c in &changes {
                if c.forget {
                    patch.forget.push(c.id.clone());
                }
                if c.stale && !c.forget {
                    patch.refresh |= due.insert(c.id.clone());
                } else {
                    due.remove(c.id.as_str());
                }
                last.insert(&c.id, c);
            }
            for c in last.values() {
                if c.stale && !c.forget {
                    patch.due.push(c.id.clone());
                } else {
                    patch.current.push(c.id.clone());
                }
                if c.flipped && !c.forget {
                    patch.flipped.push(c.id.clone());
                } else {
                    patch.plain.push(c.id.clone());
                }
            }
            patch
        }
        pub fn host_shown_again(id: Option<&str>, held: Vec<String>) -> Vec<String> {
            held.into_iter().filter(|key| id.is_none_or(|id| key == id)).collect()
        }
        pub fn host_shown_flip(flipped: bool) -> bool {
            !flipped
        }
        pub fn host_action_plan(micros: i64, zone: i64, previous: Option<HostActionClock>, size: u32) -> HostActionPlan {
            let clock = HostActionClock { minute: micros / 60_000_000, exactly: micros % 60_000_000 == 0, zone };
            let reuse = previous.as_ref() == Some(&clock);
            HostActionPlan { clock, reuse, evict: if reuse { 0 } else { evict(size, previous.is_some()) } }
        }
        pub fn host_action_rows(kinds: Vec<&str>, remote: bool) -> Vec<u32> {
            kinds.into_iter().enumerate().filter_map(|(i, k)| (!remote || matches!(k, "code" | "track")).then_some(i as u32)).collect()
        }
        /// The two midnights are local instants. As with Dart Duration.inDays,
        /// allow 23 or 25 hours between them and truncate towards zero.
        pub fn host_when(elapsed_ms: i64, hour: u32) -> HostWhen {
            let day = match elapsed_ms / 86_400_000 {
                0 => HostDay::Today,
                1 => HostDay::Tomorrow,
                2..=6 => HostDay::Week,
                _ => HostDay::Month,
            };
            HostWhen {
                day,
                hour: match hour % 12 {
                    0 => 12,
                    h => h,
                },
                pm: hour >= 12,
            }
        }
        /// A calendar title is limited in UTF-16 units as on Android,
        /// including where the last unit is half a surrogate pair.
        pub fn host_event_title(text: &str) -> Vec<u32> {
            let flat = text.replace('\n', " ");
            let mut units = units::trim(&flat).encode_utf16();
            let mut title: Vec<_> = units.by_ref().take(60).map(u32::from).collect();
            if units.next().is_some() {
                title.push('…' as u32);
            }
            title
        }

        pub fn host_code_sources(texts: bool, network: Option<bool>) -> Option<bool> {
            if texts { Some(true) } else { network }
        }
        pub fn host_code_section(tagged: bool, contact: bool, group: bool) -> bool {
            tagged && !contact && !group
        }
        pub fn host_code_read(read: bool, thread: Option<i64>) -> Option<i64> {
            thread.filter(|_| read)
        }
        pub fn host_code_menu(section: Option<&str>, has_code: bool) -> HostFiling {
            match section {
                Some("codes") => HostFiling::Clear,
                None if has_code => HostFiling::File,
                _ => HostFiling::None,
            }
        }
        pub fn host_message_code(outgoing: Option<bool>, code: Option<String>) -> Option<String> {
            code.filter(|_| outgoing != Some(true))
        }
        pub fn host_code_face(text: &str, enabled: bool) -> HostCodeFace {
            let company = enabled.then(|| companies::code_company(text)).flatten();
            let sender = if enabled && company.is_none() { companies::code_sender(text) } else { None };
            HostCodeFace { company, sender }
        }
        pub fn host_spam_menu(section: Option<&str>, contact: bool) -> HostFiling {
            if section == Some("spam") {
                HostFiling::Clear
            } else if !contact {
                HostFiling::File
            } else {
                HostFiling::None
            }
        }
        pub fn host_spam_learn(spam: bool, enabled: bool, senders: bool) -> Option<HostSenderKeys> {
            if !enabled || (!spam && !senders) {
                return None;
            }
            let (keep, remove) = if spam { ("always_senders", "never_senders") } else { ("never_senders", "always_senders") };
            Some(HostSenderKeys { keep: keep.into(), remove: remove.into() })
        }
        pub fn host_spam_why(word: Option<String>, sender: bool, matched: Vec<bool>) -> HostSpamWhy {
            let indices = if word.is_none() && !sender { host_list_matches(matched, true) } else { vec![] };
            HostSpamWhy { sender: sender && word.is_none(), word, indices }
        }
        pub fn host_spam_level(value: Option<&str>) -> u32 {
            match value {
                Some("relaxed") => 0,
                Some("strict") => 2,
                Some("strictest") => 3,
                _ => 1,
            }
        }
        pub fn host_quiet_kinds() -> Vec<String> {
            QUIET_KINDS.iter().map(|id| (*id).into()).collect()
        }
        pub fn host_network_key(id: &str) -> String {
            format!("net_{id}")
        }
        pub fn host_stranger_key(thread: i64) -> String {
            format!("away_{thread}")
        }
        pub fn host_stranger(
            contact: bool,
            group: bool,
            remote: bool,
            away: bool,
            senders: Vec<&str>,
            last_in: Option<&str>,
            last_out: Option<&str>,
        ) -> Option<HostStranger> {
            if contact || group || remote || away {
                return None;
            }
            Some(HostStranger { address: senders.first()?.to_string(), words: last_in.or(last_out).unwrap_or_default().into() })
        }

        pub fn host_clean_begin() -> HostCleaner {
            HostCleaner { step: HostCleanStep::Choose, ticked: vec![], done: 0, failed: 0, total: 0, stop: false }
        }
        /// Confirmation freezes the selected threads in the host until the
        /// cleaner engine takes them. A second press must never start a job.
        pub fn host_clean_shift(
            state: HostCleaner,
            event: HostCleanEvent,
            id: Option<String>,
            count: u32,
            progress: Option<CleanProgress>,
        ) -> HostCleaner {
            use HostCleanEvent::*;
            use HostCleanStep::*;
            let mut state = state;
            match (state.step, event) {
                (Choose, Tick) => {
                    if let Some(id) = id {
                        if let Some(i) = state.ticked.iter().position(|key| *key == id) {
                            state.ticked.remove(i);
                        } else {
                            state.ticked.push(id);
                        }
                    }
                }
                (Choose, Review) if count > 0 => state.step = Confirm,
                (Confirm, Back) => state.step = Choose,
                (Confirm, Start) if count > 0 => {
                    state.step = Deleting;
                    state.total = count;
                    state.done = 0;
                    state.failed = 0;
                    state.stop = false;
                }
                (Deleting, Tried) => {
                    if let Some(row) = progress {
                        state.done = row.done;
                        state.failed = row.failed;
                    } else {
                        state.stop = true;
                    }
                }
                (Deleting, Stop) => state.stop = true,
                (Deleting, Finish) => state.step = Done,
                _ => {}
            }
            state
        }
        pub fn host_clean_view(state: HostCleaner, selected: u32, confirmed: u32, groups: Vec<&str>) -> HostCleanView {
            use HostCleanStep::*;
            let taken = state.done.saturating_add(state.failed);
            let count = if state.step == Choose { selected } else { confirmed };
            HostCleanView {
                count,
                review: state.step == Choose && selected != 0,
                start: state.step == Confirm && confirmed != 0,
                can_pop: state.step != Deleting,
                current: taken + u32::from(taken < state.total),
                left: if state.stop { state.total.saturating_sub(taken) } else { 0 },
                stopped: state.stop && state.done < state.total,
                groups: groups.iter().enumerate().filter_map(|(i, id)| state.ticked.iter().any(|t| t == *id).then_some(i as u32)).collect(),
            }
        }
        pub fn host_clean_work(state: HostCleaner, progress: Option<CleanProgress>) -> HostCleanWork {
            let more = progress.as_ref().is_some_and(|p| p.next.is_some());
            HostCleanWork {
                proceed: state.step == HostCleanStep::Deleting && !state.stop && more,
                reload: more && progress.is_some_and(|p| p.reload),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    // Captured from the original Dart expressions on app 891d5d69 before
    // switching the slots, cleaner sheet, and per-message caches.
    fn recorded() -> Value {
        serde_json::from_str(include_str!("../../vectors/plugin_host_list_v1.json")).unwrap()
    }

    #[test]
    fn tab_checks_are_lazy_and_stamps_see_network_changes() {
        let tabs = vec!["codes", "spam"];
        let check = host_tab_check(Some("codes"), false, tabs.clone());
        assert_eq!(check.inspect, [0]);
        assert!(host_list_has(check.present, vec![true]));
        assert!(host_tab_check(Some("spam"), true, tabs.clone()).inspect.is_empty());
        assert!(!host_tab_check(None, true, tabs).present);
        assert_eq!(host_code_sources(true, None), Some(true));
        assert_eq!(host_code_sources(false, None), None);
        let stamp =
            |spam| host_chat_stamp(vec![true], vec![HostChatStamp { key: "id", words: 3, unread: false, contact: false, outgoing: None, spam }]);
        assert_ne!(stamp(None), stamp(Some(false)));
        assert_ne!(stamp(Some(true)), stamp(Some(false)));
    }

    #[test]
    fn menus_and_guards_match_the_slots() {
        let data = recorded();
        let kinds = vec!["event", "track", "call", "code", "map"];
        for (i, row) in data["gates"].as_array().unwrap().iter().enumerate() {
            let bit = |n: u32| i & (1usize << n) != 0;
            let senders = if bit(3) { vec![] } else { vec!["a", "b"] };
            let stranger = host_stranger(bit(0), bit(1), bit(2), bit(4), senders, None, Some("words"));
            if let Some(ref result) = stranger {
                assert_eq!(result.address, "a");
                assert_eq!(result.words, "words");
            }
            let actions = host_action_rows(kinds.clone(), bit(2)).into_iter().map(|i| kinds[i as usize]).collect::<Vec<_>>();
            assert_eq!(
                json!([
                    stranger.is_some(),
                    host_spam_learn(false, bit(5), !bit(3)).is_some(),
                    host_spam_learn(true, bit(5), !bit(3)).is_some(),
                    host_code_section(bit(5), bit(0), bit(1)),
                    actions,
                    host_code_sources(bit(0), Some(bit(1))),
                    host_reply_slot(bit(0), bit(1))
                ]),
                *row
            );
        }
        for row in data["menus"].as_array().unwrap() {
            let section = row[0].as_str();
            let spam = host_spam_menu(section, row[1].as_bool().unwrap());
            let code = host_code_menu(section, row[2].as_bool().unwrap());
            assert_eq!(Some(spam), HostFiling::named(row[3].as_str().unwrap()));
            assert_eq!(Some(code), HostFiling::named(row[4].as_str().unwrap()));
        }
        for row in data["levels"].as_array().unwrap() {
            assert_eq!(host_spam_level(row[0].as_str()), row[1]);
        }
        assert_eq!(json!(host_quiet_kinds()), data["hush"]);
        assert_eq!(host_spam_learn(true, true, true).unwrap().keep, "always_senders");
        assert_eq!(host_spam_learn(false, true, true).unwrap().keep, "never_senders");
        assert_eq!(host_message_code(Some(true), Some("1234".into())), None);
        assert_eq!(host_message_code(None, Some("1234".into())).as_deref(), Some("1234"));
    }

    #[test]
    fn event_and_cache_boundaries_match_dart() {
        let data = recorded();
        let limits = host_list_limits();
        assert_eq!(json!([limits.shown, limits.initial, limits.slice_ms, plugin_tag_limit()]), data["limits"]);
        for row in data["clock"].as_array().unwrap() {
            let us = row[0].as_i64().unwrap();
            let plan = host_action_plan(us, 1, None, 500);
            assert_eq!(plan.clock.minute, row[1]);
            assert_eq!(plan.clock.exactly, row[2]);
            assert_eq!(plan.evict, 1);
            assert!(host_action_plan(us, 1, Some(plan.clock.clone()), 500).reuse);
            assert!(!host_action_plan(us, 0, Some(plan.clock), 500).reuse);
        }
        for row in data["day"].as_array().unwrap() {
            let when = host_when(row[0].as_i64().unwrap() * 3_600_000, 12);
            assert_eq!(Some(when.day), HostDay::named(row[1].as_str().unwrap()));
            assert_eq!((when.pm, when.hour), (true, 12));
        }
        for row in data["title"].as_array().unwrap() {
            assert_eq!(json!(host_event_title(row[0].as_str().unwrap())), row[1]);
        }
        for row in data["marks"].as_array().unwrap() {
            let (switches, text) = (row[0].as_str().unwrap(), row[1].as_str().unwrap());
            let plan = host_tag_plan(switches, text, None, 500);
            assert_eq!(plan.mark.as_deref(), row[2].as_str());
            assert_eq!(plan.evict, 1);
            assert_eq!(host_tag_plan(switches, text, plan.mark.as_deref(), 500).mark, None);
        }
    }

    #[test]
    fn cleaner_requires_confirmation_and_preserves_stop() {
        use HostCleanEvent::*;
        let data = recorded();
        let mut state = host_clean_begin();
        for row in data["ticks"].as_array().unwrap() {
            state = host_clean_shift(state, Tick, Some(row[0].as_str().unwrap().into()), 0, None);
            assert_eq!(json!(state.ticked), row[1]);
        }
        assert_eq!(host_clean_shift(state.clone(), Start, None, 3, None), state);
        state = host_clean_shift(state, Review, None, 3, None);
        assert!(!host_clean_view(state.clone(), 3, 0, vec![]).start);
        state = host_clean_shift(state, Start, None, 3, None);
        assert!(!host_clean_view(state.clone(), 3, 3, vec![]).start);
        for row in data["clean"].as_array().unwrap() {
            state.stop = row[0].as_bool().unwrap();
            state.done = row[1].as_u64().unwrap() as u32;
            state.failed = row[2].as_u64().unwrap() as u32;
            assert_eq!(host_clean_shift(state.clone(), Start, None, 3, None), state);
            let view = host_clean_view(state.clone(), 0, 3, vec!["sales", "debt", "spam"]);
            assert_eq!(view.groups, [1]);
            assert_eq!(view.current, row[3]);
            assert_eq!(view.stopped, row[4]);
            assert_eq!(view.left, row[5]);
        }
    }
    #[test]
    fn only_new_stale_transitions_wake_the_view() {
        let change = |forget, stale, flipped| ShownChange { id: "message".into(), forget, stale, flipped };
        let same = host_shown_patch(vec![change(false, true, true)], vec!["message".into()]);
        assert!(!same.refresh);
        assert_eq!(same.flipped, ["message"]);
        let again =
            host_shown_patch(vec![change(false, false, false), change(false, true, false), change(true, false, false)], vec!["message".into()]);
        assert!(again.refresh);
        assert_eq!(again.forget, ["message"]);
        assert_eq!(again.current, ["message"]);
        assert_eq!(again.plain, ["message"]);
        assert_eq!(host_tag_queue(vec![7, 1, 9], vec![1, 4]), [7, 9]);
    }
}
