//! Foreground topic scans as plain snapshots. Only an in-flight scan has the examples'
//! words. Everything published is a reference, a score or an opaque adapter stamp.
use super::{Changed, Details, Hit, MOST, RECENT, Suggestions, best};
use crate::recaps::quotes::TopicDetails;
use crate::recaps::topics::{Ref, Topics};
use crate::{calls, names, wire};
use std::collections::{HashMap, HashSet};

names! {
    pub enum TopicWindowKind { Messages, Texts, ChatMap }
}

wire! {
    pub struct TopicNetwork { pub id: String, pub composite: bool }
    pub struct TopicSources {
        pub linked: Vec<u32>,
        pub groups: Vec<String>,
        pub order: Vec<String>,
        pub voice: Vec<String>,
        pub people: Vec<String>,
    }
    pub struct TopicScan {
        pub topics: Vec<TopicDetails>,
        pub refs: Vec<Ref>,
        pub providers: Vec<String>,
    }
    pub struct TopicScanLimits {
        pub cap: u32,
        pub recent: u32,
        pub delay: u32,
        pub slice: u32,
        pub lines: u32,
    }
    pub struct TopicStamp {
        pub chat: String,
        pub stamp: i64,
    }
    pub struct TopicStamps {
        pub provider: String,
        pub chats: Option<Vec<TopicStamp>>,
    }
    pub struct TopicExample {
        pub source: Ref,
        pub words: String,
    }
    pub struct TopicWords<'a> {
        pub at: i64,
        pub words: &'a str,
    }
    pub struct TopicFit {
        pub index: u32,
        pub before: Option<Ref>,
        pub flag: Option<Changed>,
        pub score: u32,
    }
    pub struct TopicFits {
        pub position: u32,
        pub matches: Vec<TopicFit>,
    }
    pub struct TopicNamed {
        pub message: String,
        pub source: Option<Ref>,
        pub matches: Vec<TopicFit>,
    }
    pub struct TopicSuggestion {
        pub source: Ref,
        pub before: Option<Ref>,
        pub flag: Option<Changed>,
        pub score: u32,
    }
    pub struct TopicFound {
        pub name: String,
        pub hits: Vec<TopicSuggestion>,
    }
    pub struct TopicChat {
        pub chat: String,
        pub stamp: i64,
        pub previous: Option<Vec<String>>,
        pub fetch: bool,
    }
    pub struct TopicRead {
        pub chat: String,
        pub stamp: Option<i64>,
        pub fits: Vec<String>,
    }
    pub struct TopicBatch {
        pub read: Vec<TopicRead>,
        pub results: Vec<TopicFound>,
    }
    pub struct TopicPartition {
        pub provider: String,
        pub batch: TopicBatch,
    }
    pub struct TopicEdits {
        pub name: String,
        pub count: u32,
    }
    pub struct TopicState {
        pub groups: Vec<TopicPartition>,
        pub versions: Vec<String>,
        pub requested: Vec<TopicStamps>,
        pub edits: Vec<TopicEdits>,
        pub dirty: Vec<String>,
        pub heard: Vec<String>,
        pub threads: Vec<i64>,
    }
    pub struct TopicPass {
        pub state: TopicState,
        pub providers: Vec<String>,
        pub threads: Vec<i64>,
    }
}

fn insert<T: PartialEq>(items: &mut Vec<T>, item: T) {
    if !items.contains(&item) {
        items.push(item);
    }
}

fn ranked(items: Vec<TopicSuggestion>) -> Vec<TopicSuggestion> {
    let mut hits = items.into_iter().map(|it| Hit { it: it.source, changes: it.before.zip(it.flag), score: it.score as usize }).collect();
    best(&mut hits);
    hits.into_iter()
        .map(|it| {
            let (before, flag) = it.changes.unzip();
            TopicSuggestion { source: it.it, before, flag, score: it.score as u32 }
        })
        .collect()
}

fn profiles(topics: Vec<TopicDetails>, examples: &[TopicExample]) -> Suggestions {
    let rows: HashMap<_, _> = examples.iter().map(|row| (&row.source.id, row)).collect();
    let topics = Topics(topics.into_iter().map(Into::into).collect());
    Suggestions::new(&topics, &|it| {
        let row = rows.get(&it.id)?;
        Some((row.source.clone(), row.words.clone()))
    })
}

impl TopicState {
    fn group(&self, provider: &str) -> Option<&TopicBatch> {
        Some(&self.groups.iter().find(|group| group.provider == provider)?.batch)
    }

    fn same(&self, group: &TopicStamps) -> bool {
        let Some(old) = self.group(&group.provider) else { return false };
        let Some(chats) = &group.chats else { return false };
        if old.read.len() != chats.len() {
            return false;
        }
        let now: HashMap<_, _> = chats.iter().map(|it| (&it.chat, it.stamp)).collect();
        let asked = self.requested.iter().find(|it| it.provider == group.provider).and_then(|it| it.chats.as_ref());
        old.read.iter().all(|it| it.stamp.is_some() && now.get(&it.chat) == it.stamp.as_ref())
            && asked.is_none_or(|asked| asked.iter().all(|it| now.get(&it.chat).copied().unwrap_or_default() == it.stamp))
    }

    fn stale(&mut self, group: &TopicStamps) {
        let Some(old) = self.groups.iter_mut().find(|it| it.provider == group.provider) else { return };
        let now: HashMap<_, _> = group.chats.iter().flatten().map(|it| (&it.chat, it.stamp)).collect();
        let mut drop = HashSet::new();
        for row in &mut old.batch.read {
            if row.stamp.is_none() || now.get(&row.chat) != row.stamp.as_ref() {
                row.stamp = None;
                row.fits.clear();
                drop.insert(&row.chat);
            }
        }
        for topic in &mut old.batch.results {
            topic.hits.retain(|hit| !drop.contains(&hit.source.chat));
        }
    }

    fn hits(&self, name: &str) -> Vec<TopicSuggestion> {
        let all = self.groups.iter().flat_map(|it| &it.batch.results).filter(|it| it.name == name);
        ranked(all.flat_map(|it| it.hits.iter().cloned()).collect())
    }
}

impl TopicBatch {
    fn hits(&mut self, name: &str) -> &mut Vec<TopicSuggestion> {
        let at = self.results.iter().position(|it| it.name == name).unwrap_or_else(|| {
            self.results.push(TopicFound { name: name.into(), hits: vec![] });
            self.results.len() - 1
        });
        &mut self.results[at].hits
    }
}

wire! {
    pub struct TopicWake {pub invalidate:bool,pub tell:bool,pub revisit:bool,pub texts:bool,pub cancel:bool}
    pub struct TopicScanChunk {pub start:u32,pub end:u32,pub pause:bool}
    pub struct TopicPageId {pub id:i64,pub seen:bool}
    pub struct TopicPageStep {pub positions:Vec<u32>,pub next:Option<i64>}
    pub struct TopicScanEnd {pub state:TopicState,pub again:bool}
}

fn pending(state: &TopicState) -> bool {
    !(state.dirty.is_empty() && state.heard.is_empty() && state.threads.is_empty())
}

calls! {
    now {
        pub fn topic_scan_wake(was: bool, front: bool, paused: bool, attached: bool, paired: bool, phone: bool) -> TopicWake {
            let tell = was != front && attached;
            let revisit = tell && front;
            TopicWake { invalidate: paused, tell, revisit, texts: revisit && (paired || phone), cancel: tell && !front }
        }
        pub fn topic_scan_delay(busy: bool, scheduled: bool, attached: bool, front: bool) -> Option<u32> {
            (!busy && !scheduled && attached && front).then(|| topic_scan_limits().delay)
        }
        /// Words are newest first. Apply the same cap before intersecting with
        /// previously matched ids for every source, including a cold cache.
        /// SMS pages arrive newest first. Linked chats and spaces store the newest row last.
        pub fn topic_scan_window(kind: TopicWindowKind, count: u32) -> Vec<u32> {
            let rows = 0..count;
            match kind {
                TopicWindowKind::Messages => rows.rev().take(RECENT).collect(),
                TopicWindowKind::Texts => rows.take(RECENT).collect(),
                TopicWindowKind::ChatMap => rows.rev().take(crate::recaps::sections::REACH).collect(),
            }
        }
        pub fn topic_scan_positions(ids: Vec<&str>, previous: Option<Vec<&str>>) -> Vec<u32> {
            let previous = previous.map(|items| items.into_iter().collect::<HashSet<_>>());
            ids.into_iter()
                .take(RECENT)
                .enumerate()
                .filter_map(|(i, id)| previous.as_ref().is_none_or(|items| items.contains(id)).then_some(i as u32))
                .collect()
        }
        pub fn topic_scan_chunks(count: u32) -> Vec<TopicScanChunk> {
            let size = topic_scan_limits().lines;
            (0..count)
                .step_by(size as usize)
                .map(|start| {
                    let end = start.saturating_add(size).min(count);
                    TopicScanChunk { start, end, pause: end - start == size }
                })
                .collect()
        }
        /// Only the ids in this page need to cross the bridge, even late in a large inbox.
        pub fn topic_scan_page(rows: Vec<TopicPageId>, offset: i64, next: Option<i64>) -> TopicPageStep {
            let mut seen = HashSet::new();
            let positions = rows.into_iter().enumerate().filter_map(|(i, r)| (!r.seen && seen.insert(r.id)).then_some(i as u32)).collect();
            TopicPageStep { positions, next: next.filter(|&n| n > offset) }
        }
        pub fn topic_scan_end(pass: TopicPass, same: bool) -> TopicScanEnd {
            let TopicPass { state, providers, threads } = pass;
            // Stash interrupted work for a later wake. Only a new notice can
            // schedule an immediate repeat on the same scan.
            let again = !same || pending(&state);
            let state = if same { topic_scan_interrupted(state, providers, threads) } else { state };
            TopicScanEnd { state, again }
        }

        /// Merged chats mirror the originals. Listen to each original, but scan each
        /// partition just once, in insertion order as in the released Dart map.
        pub fn topic_scan_sources(networks: Vec<TopicNetwork>) -> TopicSources {
            let mut linked = Vec::new();
            let mut groups = Vec::new();
            for (i, network) in networks.into_iter().enumerate() {
                if !network.composite {
                    linked.push(i as u32);
                    groups.push(network.id);
                }
            }
            let voice = vec![String::from("space"), String::from("call")];
            let mut people = voice.clone();
            people.push("text".into());
            groups.extend_from_slice(&people);
            let mut seen = HashSet::new();
            let order = groups.iter().filter(|g| seen.insert(*g)).cloned().collect();
            TopicSources { linked, groups, order, voice, people }
        }
        pub fn topic_scan_limits() -> TopicScanLimits {
            TopicScanLimits { cap: MOST as u32, recent: RECENT as u32, delay: 220, slice: 6, lines: 50 }
        }
        pub fn topic_scan_open(topics: Vec<TopicDetails>) -> Option<TopicScan> {
            let mut topics = topics;
            topics.retain(|it| it.suggest);
            if topics.is_empty() { return None; }
            let mut seen = HashMap::<&str, usize>::new();
            let mut providers = Vec::new();
            let mut refs = Vec::new();
            for it in topics.iter().flat_map(|topic| &topic.refs) {
                insert(&mut providers, it.provider.clone());
                if let Some(&at) = seen.get(it.id.as_str()) {
                    refs[at] = it.clone();
                } else {
                    seen.insert(&it.id, refs.len());
                    refs.push(it.clone());
                }
            }
            Some(TopicScan { topics, refs, providers })
        }
        pub fn topic_scan_state() -> TopicState {
            TopicState { groups: vec![], versions: vec![], requested: vec![], edits: vec![], dirty: vec![], heard: vec![], threads: vec![] }
        }
        pub fn topic_scan_changed(state: TopicState, provider: String, thread: Option<i64>, revisit: bool) -> TopicState {
            let mut state = state;
            if let Some(thread) = thread.filter(|id| *id != -1) {
                insert(&mut state.threads, thread);
            } else {
                if !revisit {
                    if provider == "*" {
                        state.groups.clear();
                    } else if let Some(it) = state.groups.iter_mut().find(|it| it.provider == provider) {
                        it.batch.results.clear();
                    }
                }
                insert(&mut state.dirty, provider);
            }
            state
        }
        pub fn topic_scan_listen(state: TopicState, provider: &str) -> bool {
            !state.heard.iter().any(|it| it == provider)
                || state.group(provider).is_some_and(|it| it.results.iter().any(|it| !it.hits.is_empty()))
        }
        pub fn topic_scan_notice(state: TopicState, group: TopicStamps, busy: bool) -> Option<TopicState> {
            if !busy && state.same(&group) { return None; }
            let mut state = state;
            state.stale(&group);
            insert(&mut state.heard, group.provider);
            Some(state)
        }
        pub fn topic_scan_pending(state: TopicState) -> bool {
            pending(&state)
        }
        pub fn topic_scan_begin(state: TopicState, heard: Vec<TopicStamps>) -> TopicPass {
            let mut state = state;
            let mut providers = std::mem::take(&mut state.dirty);
            for group in heard {
                if !state.same(&group) { insert(&mut providers, group.provider); }
            }
            state.heard.clear();
            TopicPass { threads: std::mem::take(&mut state.threads), state, providers }
        }
        pub fn topic_scan_plan(pass: TopicPass, scan: TopicScan, rows: Vec<TopicExample>, asked: Vec<TopicStamps>, providers: Vec<String>) -> TopicPass {
            let TopicPass { mut state, providers: mut selected, mut threads } = pass;
            let profiles = profiles(scan.topics, &rows);
            state.edits = profiles.0.into_iter().map(|it| TopicEdits { name: it.name, count: it.edited as u32 }).collect();
            state.requested = asked.into_iter().map(|group| {
                let now: HashMap<_, _> = group.chats.iter().flatten().map(|it| (&it.chat, it.stamp)).collect();
                let chats = scan.refs.iter().filter(|it| it.provider == group.provider)
                    .map(|it| TopicStamp { chat: it.chat.clone(), stamp: now.get(&it.chat).copied().unwrap_or_default() }).collect();
                TopicStamps { provider: group.provider, chats: Some(chats) }
            }).collect();
            let versions: Vec<_> = rows.into_iter().map(|row| row.source.version).collect();
            if state.versions != versions {
                state.versions = versions;
                state.groups.clear();
                insert(&mut selected, "*".into());
            }
            if selected.iter().any(|it| it == "*" || it == "text") || state.versions.is_empty() {
                threads.clear();
            }
            let providers = providers.into_iter().filter(|provider| !state.versions.is_empty()
                && (selected.contains(provider) || selected.iter().any(|it| it == "*") || provider == "text" && !threads.is_empty())).collect();
            TopicPass { state, providers, threads }
        }
        pub fn topic_scan_chats(state: TopicState, group: TopicStamps) -> Vec<TopicChat> {
            let cache: HashMap<_, _> = state.group(&group.provider).into_iter().flat_map(|it| &it.read)
                .map(|row| (&row.chat, row)).collect();
            group.chats.into_iter().flatten().map(|it| {
                let previous = cache.get(&it.chat).filter(|old| old.stamp == Some(it.stamp)).map(|old| old.fits.clone());
                TopicChat { chat: it.chat, stamp: it.stamp, fetch: previous.as_ref().is_none_or(|items| !items.is_empty()), previous }
            }).collect()
        }
        /// Only matches need live permission and the four source hashes.
        pub fn topic_scan_words(topics: Vec<TopicDetails>, examples: Vec<TopicExample>, provider: &str, chat: &str, rows: Vec<TopicWords>) -> Vec<TopicFits> {
            let profiles = profiles(topics, &examples);
            let mut positions = vec![];
            for (at, row) in rows.iter().enumerate() {
                let details = Details::of(row.words);
                let matches: Vec<_> = profiles.0.iter().enumerate().filter_map(|(index, topic)| {
                    let (score, change) = topic.fits(provider, chat, row.at, &details)?;
                    let (before, flag) = change.unzip();
                    Some(TopicFit { index: index as u32, before, flag, score: score as u32 })
                }).collect();
                if !matches.is_empty() {
                    positions.push(TopicFits { position: at as u32, matches });
                }
            }
            positions
        }
        pub fn topic_scan_named(batch: TopicBatch, topics: Vec<TopicDetails>, stamp: Option<TopicStamp>, previous: Vec<String>, rows: Vec<TopicNamed>) -> TopicBatch {
            let mut batch = batch;
            let mut fits = previous;
            for row in rows {
                if stamp.is_some() { insert(&mut fits, row.message); }
                let Some(source) = row.source else { continue };
                for matched in row.matches {
                    let Some(topic) = topics.get(matched.index as usize) else { continue };
                    if topic.refs.iter().any(|it| it.id == source.id) || topic.dismissed.contains(&source.version) { continue; }
                    let hits = batch.hits(&topic.name);
                    hits.push(TopicSuggestion { source: source.clone(), before: matched.before, flag: matched.flag, score: matched.score });
                    if hits.len() > MOST * 2 { *hits = ranked(std::mem::take(hits)); }
                }
            }
            if let Some(stamp) = stamp {
                batch.read.push(TopicRead { chat: stamp.chat, stamp: Some(stamp.stamp), fits });
            }
            batch
        }
        pub fn topic_scan_finish(state: TopicState, provider: String, batch: TopicBatch, threads: Vec<i64>, failed: bool,
            current: Option<TopicStamps>) -> TopicState {
            let mut state = state;
            let partial = provider == "text" && !threads.is_empty();
            if failed {
                if !partial { state.groups.retain(|it| it.provider != provider); }
                return state;
            }
            if state.dirty.contains(&provider) || state.dirty.iter().any(|it| it == "*") { return state; }
            let mut batch = batch;
            if partial && let Some(old) = state.group(&provider) {
                for topic in &old.results {
                    let keep = |it: &&TopicSuggestion| it.source.chat.parse::<i64>().ok().is_none_or(|id| !threads.contains(&id));
                    batch.hits(&topic.name).extend(topic.hits.iter().filter(keep).cloned());
                }
            }
            for topic in &mut batch.results { topic.hits = ranked(std::mem::take(&mut topic.hits)); }
            if let Some(group) = state.groups.iter_mut().find(|it| it.provider == provider) {
                group.batch = batch;
            } else {
                state.groups.push(TopicPartition { provider, batch });
            }
            if let Some(group) = current { state.stale(&group); }
            state
        }
        pub fn topic_scan_interrupted(state: TopicState, providers: Vec<String>, threads: Vec<i64>) -> TopicState {
            let mut state = state;
            for provider in providers {
                if provider != "text" || threads.is_empty() { insert(&mut state.dirty, provider); }
            }
            for thread in threads { insert(&mut state.threads, thread); }
            state
        }
        pub fn topic_scan_hits(state: TopicState, name: &str) -> Vec<TopicSuggestion> {
            state.hits(name)
        }
        pub fn topic_scan_count(state: TopicState, name: Option<&str>) -> u32 {
            state.edits.iter().filter(|it| name.is_none_or(|name| name == it.name)).map(|it| {
                it.count + state.hits(&it.name).iter().filter(|hit| hit.flag.is_some()).count() as u32
            }).sum()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(provider: &str, chat: &str, at: i64) -> Ref {
        Ref::read(&crate::json!([provider, "owner", chat, "message", at, "revision"])).unwrap()
    }

    #[test]
    fn a_matched_row_is_cached_even_when_the_live_gate_denies_it() {
        let first = source("text", "1", 10);
        let topics = vec![TopicDetails { name: "Friday show".into(), refs: vec![first.clone()], suggest: true, change: None, dismissed: vec![] }];
        let rows = vec![TopicExample { source: first, words: "Friday show at 7 PM east gate".into() }];
        let fits = topic_scan_words(
            topics.clone(),
            rows,
            "net",
            "show",
            vec![TopicWords { at: 20, words: "Other news" }, TopicWords { at: 40, words: "Friday show at 8 PM north gate" }],
        );
        assert_eq!(fits.len(), 1);
        assert_eq!(fits[0].position, 1);
        assert_eq!(fits[0].matches[0].flag, Some(Changed::TimeAndPlace));
        let blank = TopicBatch { read: vec![], results: vec![] };
        let stamp = TopicStamp { chat: "show".into(), stamp: 4 };
        let row = TopicNamed { message: "message".into(), source: None, matches: fits[0].matches.clone() };
        let batch = topic_scan_named(blank, topics, Some(stamp), vec![], vec![row]);
        assert!(batch.results.is_empty());
        let state = topic_scan_finish(topic_scan_state(), "net".into(), batch, vec![], false, None);
        let group = |stamp| TopicStamps { provider: "net".into(), chats: Some(vec![TopicStamp { chat: "show".into(), stamp }]) };
        assert_eq!(topic_scan_chats(state.clone(), group(4))[0].previous, Some(vec!["message".into()]));
        assert!(topic_scan_chats(state, group(5))[0].previous.is_none());
    }

    #[test]
    fn partial_reads_remove_only_the_updated_conversation() {
        let hit = |chat: &str| TopicSuggestion { source: source("text", chat, 20), before: None, flag: None, score: 3 };
        let topic = TopicFound { name: "one".into(), hits: vec![hit("8"), hit("9")] };
        let first = TopicBatch { read: vec![], results: vec![topic] };
        let state = topic_scan_finish(topic_scan_state(), "text".into(), first, vec![], false, None);
        let blank = TopicBatch { read: vec![], results: vec![] };
        let state = topic_scan_finish(state, "text".into(), blank, vec![8], false, None);
        assert_eq!(topic_scan_hits(state, "one"), vec![hit("9")]);
    }
}

#[cfg(test)]
mod device_examples {
    use super::*;
    #[test]
    fn lifecycle_and_interruptions() {
        assert!(topic_scan_wake(false, false, true, true, false, false).invalidate);
        assert!(topic_scan_wake(false, true, false, true, true, false).texts);
        assert_eq!(topic_scan_delay(true, false, true, true), None);
        let pass = TopicPass { state: topic_scan_state(), providers: vec!["text".into(), "space".into()], threads: vec![3] };
        let end = topic_scan_end(pass, true);
        assert!(!end.again);
        assert_eq!(end.state.dirty, ["space"]);
        assert_eq!(end.state.threads, [3]);
    }
    #[test]
    fn released_topic_source_order() {
        let tape: serde_json::Value = serde_json::from_str(include_str!("../../../vectors/topic_sources_0166.json")).unwrap();
        let inputs = ["merged", "b", "a", "b", "call"].into_iter().map(|id| TopicNetwork { id: id.into(), composite: id == "merged" }).collect();
        for (i, networks) in [vec![], inputs].into_iter().enumerate() {
            let p = topic_scan_sources(networks);
            assert_eq!(
                tape[i],
                serde_json::json!({
                    "linked": p.linked, "groups": p.groups, "order": p.order, "voice": p.voice, "people": p.people,
                })
            );
        }
    }

    #[test]
    fn released_local_page_windows() {
        use TopicWindowKind::{ChatMap, Messages, Texts};
        let tape: serde_json::Value = serde_json::from_str(include_str!("../../../vectors/topic_windows_0166.json")).unwrap();
        for (i, n) in [0, 3, 99, 101, 400, 401].into_iter().enumerate() {
            for (j, kind) in [Messages, Texts, ChatMap].into_iter().enumerate() {
                let rows = topic_scan_window(kind, n);
                assert_eq!(tape[i][j], serde_json::json!([rows.len(), rows.first(), rows.last()]));
            }
        }
    }

    #[test]
    fn page_order_and_yields() {
        assert_eq!(topic_scan_positions(vec!["c", "b", "a"], Some(vec!["a", "c"])), [0, 2]);
        let steps = topic_scan_chunks(101);
        assert_eq!(steps.iter().map(|r| (r.end, r.pause)).collect::<Vec<_>>(), [(50, true), (100, true), (101, false)]);
        let rows = [4, 1, 1, 2].map(|id| TopicPageId { id, seen: id == 4 });
        let step = topic_scan_page(rows.into(), 15, Some(15));
        assert_eq!(step.positions, [1, 3]);
        assert!(step.next.is_none());
    }
}
