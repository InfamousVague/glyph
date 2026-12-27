//! The recent and visible chats to prepare. All ids are local adapter handles.
//! Screen changes invalidate a generation before an outstanding read can finish.
#![expect(clippy::too_many_arguments, reason = "map_warm_read passes a cache state, a stamp and independent observations from the reader")]
use super::ahead::{self, AGAIN, APART, EACH, FEWEST, JOINED, LINKED, PHONE, SPACES, THREADS, VIEW};
use super::asked;
use crate::{calls, names, wire};
use std::cmp::Reverse;
use std::collections::HashSet;

wire! {
    pub struct MapWarmTask {
        pub key: String,
        pub gap: i64,
    }
    pub struct MapNearby {
        pub network: String,
        pub chat: String,
    }
    pub struct MapJoined {
        pub network: String,
        pub workspace: String,
        pub chat: String,
    }
    pub struct MapChannel {
        pub chat: String,
        pub member: bool,
        pub muted: bool,
        pub archived: bool,
        pub at: i64,
    }
    pub struct MapText {
        pub id: i64,
        pub archived: bool,
    }
    pub struct MapWindow {
        pub generation: u32,
        pub nearby: Vec<MapNearby>,
        pub joined: Vec<MapJoined>,
        pub texts: Vec<i64>,
        pub each: u32,
        pub page: u32,
    }
    pub struct MapInbox {
        pub key: String,
        pub at: i64,
        pub eligible: bool,
    }
    pub struct MapStamp {
        pub adapter: i64,
        pub account: Option<String>,
        pub stamp: i64,
    }
    pub struct MapSpace {
        pub room: String,
        pub at: Option<i64>,
        pub archived: bool,
        pub hangout: bool,
    }
    pub struct MapThread {
        pub root: String,
        pub count: u32,
        pub last: i64,
    }
    pub struct MapPart {
        pub root: Option<String>,
        pub rows: Vec<u32>,
    }
    pub struct MapTextStamp {
        pub at: i64,
        pub snippet: String,
        pub fold: bool,
    }
    pub struct MapSelection {
        pub keys: Vec<String>,
        pub rows: Vec<u32>,
        pub state: MapWarmState,
    }
    pub struct MapWarmInbox {
        pub key: String,
        pub stamp: MapStamp,
    }
    pub struct MapWarmRoom {
        pub room: String,
        pub stamp: i64,
    }
    pub struct MapWarmText {
        pub id: i64,
        pub stamp: MapTextStamp,
    }
    pub struct MapWarmRequest {
        pub key: String,
        pub at: i64,
    }
    pub struct MapWarmState {
        pub phone: bool,
        pub enabled: bool,
        pub generation: u32,
        pub blocked: Vec<String>,
        pub nearby: Vec<MapNearby>,
        pub spaces: Vec<String>,
        pub texts: Vec<i64>,
        pub joined: Vec<MapJoined>,
        pub inbox: Vec<MapWarmInbox>,
        pub rooms: Vec<MapWarmRoom>,
        pub messages: Vec<MapWarmText>,
        pub requested: Vec<MapWarmRequest>,
    }
    pub struct MapReadStep {
        pub state: MapWarmState,
        pub action: MapRead,
    }
    pub struct MapRooms {
        pub state: MapWarmState,
        pub rows: Vec<u32>,
    }
}

names! {
    pub enum MapRead { Prepare, History, Skip }
}

impl MapWarmState {
    fn reset(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.inbox.clear();
        self.rooms.clear();
        self.messages.clear();
        self.requested.clear();
    }

    fn pick(mut self, visible: u32, joined: u32, chats: Vec<MapInbox>, now: i64) -> MapSelection {
        self.requested.retain(|it| now.saturating_sub(it.at) <= AGAIN);
        self.messages.retain(|row| self.texts.contains(&row.id));
        let first = visible as usize;
        let mut recent: Vec<usize> = (first..chats.len()).collect();
        recent.sort_by_key(|i| Reverse(chats[*i].at));
        let priority = first + JOINED.min(joined as usize);
        let mut seen = HashSet::new();
        let mut rows = vec![];
        let mut keys = vec![];
        for index in (0..priority.min(chats.len())).chain(recent) {
            if keys.len() >= if self.phone { PHONE } else { LINKED } {
                break;
            }
            let chat = &chats[index];
            if !chat.eligible || !seen.insert(chat.key.as_str()) {
                continue;
            }
            keys.push(chat.key.clone());
            rows.push(index as u32);
        }
        self.inbox.retain(|it| seen.contains(it.key.as_str()));
        MapSelection { rows, keys, state: self }
    }

    fn needs_stamp(&self, room: &MapSpace) -> bool {
        room.hangout && !room.archived && (!self.phone || self.spaces.contains(&room.room))
    }

    fn spaces(&mut self, rooms: Vec<MapSpace>) -> Vec<u32> {
        let mut at: Vec<usize> =
            rooms.iter().enumerate().filter_map(|(i, room)| (self.needs_stamp(room) && room.at.is_some()).then_some(i)).collect();
        at.sort_by_key(|i| (!self.spaces.contains(&rooms[*i].room), Reverse(rooms[*i].at)));
        at.truncate(SPACES);
        self.rooms.retain(|it| at.iter().any(|i| rooms[*i].room == it.room));
        at.into_iter().map(|i| i as u32).collect()
    }
}

wire! {
    pub struct MapWarmPerson {pub address:String,pub label:String}
    pub struct MapWarmNames {pub friend:bool,pub labels:Vec<String>}
    pub struct MapWarmPrune {pub pending:Vec<String>,pub history:Vec<String>}
}

calls! {
    now {
        /// Probe the hangout log only for rooms that can enter the warmup.
        pub fn map_warm_probe(state: MapWarmState, rooms: Vec<MapSpace>) -> Vec<u32> {
            rooms.iter().enumerate().filter_map(|(i, r)| state.needs_stamp(r).then_some(i as u32)).collect()
        }
        pub fn map_warm_prune(chosen: Vec<String>, pending: Vec<String>, history: Vec<String>) -> MapWarmPrune {
            let keys: HashSet<_> = chosen.into_iter().collect();
            MapWarmPrune {
                pending: pending.into_iter().filter(|s| s.starts_with("inbox:") && !keys.contains(s)).collect(),
                history: history.into_iter().filter(|s| !keys.contains(s)).collect(),
            }
        }
        pub fn map_warm_people(people: Vec<MapWarmPerson>, senders: Vec<&str>) -> MapWarmNames {
            let friend = !people.is_empty() && people.iter().all(|p| p.address.starts_with('@'));
            let labels = senders
                .into_iter()
                .map(|address| {
                    people
                        .iter()
                        .find(|p| p.address == address)
                        .or_else(|| (people.len() == 1).then(|| &people[0]))
                        .map_or_else(|| address.to_owned(), |p| p.label.clone())
                })
                .collect();
            MapWarmNames { friend, labels }
        }

        pub fn map_warm_open(phone: bool, blocked: Vec<String>) -> MapWarmState {
            MapWarmState {
                phone, blocked, enabled: false, generation: 0, nearby: vec![], spaces: vec![], texts: vec![],
                joined: vec![], inbox: vec![], rooms: vec![], messages: vec![], requested: vec![],
            }
        }
        pub fn map_warm_reset(state: MapWarmState, blocked: Option<Vec<String>>) -> Option<MapWarmState> {
            let mut it = state;
            if let Some(blocked) = blocked {
                if it.blocked == blocked { return None; }
                it.blocked = blocked;
            }
            it.reset();
            Some(it)
        }
        pub fn map_warm_settings(state: MapWarmState, front: bool, generate: bool, summaries: bool, maps: bool) -> Option<MapWarmState> {
            let mut it = state;
            let enabled = (!it.phone || front) && generate && summaries && maps;
            if it.enabled == enabled { return None; }
            it.enabled = enabled;
            it.reset();
            Some(it)
        }
        pub fn map_warm_texts(state: MapWarmState, rows: Vec<MapText>, replace: bool) -> Option<MapWarmState> {
            let mut it = state;
            if replace {
                it.texts = rows.into_iter().filter(|row| !row.archived).take(EACH).map(|row| row.id).collect();
            } else {
                let row = rows.first()?;
                if !it.enabled || row.archived || it.texts.contains(&row.id) { return None; }
                it.texts.insert(0, row.id);
                it.texts.truncate(EACH);
            }
            Some(it)
        }
        pub fn map_warm_near(state: MapWarmState, network: Option<String>, chat: String) -> Option<MapWarmState> {
            let mut it = state;
            if !it.enabled { return None; }
            if let Some(network) = network {
                let row = MapNearby { network, chat };
                if it.nearby.contains(&row) { return None; }
                it.nearby.insert(0, row);
                it.nearby.truncate(VIEW);
            } else {
                if it.spaces.contains(&chat) { return None; }
                it.spaces.insert(0, chat);
                it.spaces.truncate(PHONE);
            }
            Some(it)
        }
        pub fn map_warm_joined(state: MapWarmState, network: String, workspace: String, channels: Vec<MapChannel>) -> Option<MapWarmState> {
            let mut it = state;
            if it.phone { return None; }
            let mut recent: Vec<_> = channels.into_iter().filter(|c| c.member && !c.archived && !c.muted).collect();
            recent.sort_by_key(|c| Reverse(c.at));
            it.joined.retain(|row| row.network != network);
            it.joined.extend(recent.into_iter().take(SPACES).map(|c| MapJoined {
                network: network.clone(), workspace: workspace.clone(), chat: c.chat,
            }));
            Some(it)
        }
        pub fn map_warm_window(state: MapWarmState, networks: Vec<String>) -> Option<MapWindow> {
            if !state.enabled { return None; }
            let joined = networks.iter().flat_map(|id| state.joined.iter().filter(move |row| row.network == *id)).cloned().collect();
            Some(MapWindow {
                generation: state.generation, nearby: state.nearby, joined,
                texts: state.texts.into_iter().take(if state.phone { PHONE } else { EACH }).collect(),
                each: if state.phone { 0 } else { EACH as u32 },
                page: if state.phone { asked::MOST as u32 } else { 120 },
            })
        }
        pub fn map_warm_choose(state: MapWarmState, visible: u32, joined: u32, chats: Vec<MapInbox>, now: i64) -> MapSelection {
            state.pick(visible, joined, chats, now)
        }
        pub fn map_warm_read(state: MapWarmState, key: String, stamp: MapStamp, count: Option<u32>, network: &str, composite: bool,
            assistant: bool, loaded: bool) -> MapReadStep {
            let mut state = state;
            let action = if let Some(count) = count {
                let enough = count as usize >= FEWEST;
                if !enough && !loaded && !state.phone && !composite && !assistant && network != "discord" {
                    if state.requested.iter().any(|it| it.key == key) { MapRead::Skip } else { MapRead::History }
                } else {
                    state.inbox.retain(|it| it.key != key);
                    state.inbox.push(MapWarmInbox { key, stamp });
                    if enough { MapRead::Prepare } else { MapRead::Skip }
                }
            } else if state.inbox.iter().any(|it| it.key == key && it.stamp == stamp) {
                MapRead::Skip
            } else {
                MapRead::Prepare
            };
            MapReadStep { state, action }
        }
        pub fn map_warm_load(state: MapWarmState, key: String, now: i64) -> Option<MapWarmState> {
            let mut state = state;
            if state.requested.iter().any(|it| it.key == key) { return None; }
            state.requested.push(MapWarmRequest { key, at: now });
            Some(state)
        }
        pub fn map_warm_spaces(state: MapWarmState, rooms: Vec<MapSpace>) -> MapRooms {
            let mut state = state;
            let rows = state.spaces(rooms);
            MapRooms { state, rows }
        }
        pub fn map_warm_space(state: MapWarmState, room: String, stamp: Option<i64>, read: bool) -> Option<MapWarmState> {
            let mut state = state;
            if let Some(stamp) = stamp {
                if state.rooms.iter().any(|it| it.room == room && it.stamp == stamp) { return None; }
                if read {
                    state.rooms.retain(|it| it.room != room);
                    state.rooms.push(MapWarmRoom { room, stamp });
                }
            }
            Some(state)
        }
        pub fn map_warm_text(state: MapWarmState, id: i64, stamp: MapTextStamp, read: bool) -> Option<MapWarmState> {
            let mut state = state;
            if !state.texts.contains(&id) || state.messages.iter().any(|it| it.id == id && it.stamp == stamp) { return None; }
            if read {
                state.messages.retain(|it| it.id != id);
                state.messages.push(MapWarmText { id, stamp });
            }
            Some(state)
        }
        pub fn map_warm_parts(threads: Vec<Option<&str>>) -> Vec<MapPart> {
            let mut parts = ahead::parts(&threads);
            parts.sort_by_key(|(_, rows)| Reverse(rows.last().copied()));
            parts.into_iter().map(|(root, rows)| MapPart { root, rows: rows.into_iter().rev().map(|i| i as u32).collect() }).collect()
        }
        pub fn map_warm_roots(threads: Vec<MapThread>) -> Vec<String> {
            let mut roots: Vec<_> = threads.into_iter().filter(|it| it.count as usize >= FEWEST).collect();
            roots.sort_by_key(|it| Reverse(it.last));
            roots.into_iter().take(THREADS).map(|it| it.root).collect()
        }
        pub fn map_warm_enough(count: u32) -> bool { count as usize >= FEWEST }
        /// The first queued adapter operation, with the gap to the following one.
        pub fn map_warm_next(keys: Vec<String>, history: bool) -> Option<MapWarmTask> {
            Some(MapWarmTask { key: keys.into_iter().next()?, gap: if history { APART } else { 100 } })
        }
        pub fn map_warm_members(readable: Vec<bool>) -> bool {
            readable.len() > 1 && readable.into_iter().all(|it| it)
        }
        pub fn map_warm_channel(member: bool, workspace: bool) -> bool { member && workspace }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_history_for_phones_discord_merged_or_assistant() {
        let read = |phone, network: &str, composite, assistant| {
            let state = map_warm_open(phone, vec![]);
            let stamp = MapStamp { adapter: 0, account: None, stamp: 1 };
            map_warm_read(state, "chat".into(), stamp, Some(11), network, composite, assistant, false).action
        };
        assert_eq!(read(true, "signal", false, false), MapRead::Skip);
        assert_eq!(read(false, "discord", false, false), MapRead::Skip);
        assert_eq!(read(false, "merged", true, false), MapRead::Skip);
        assert_eq!(read(false, "custom", false, true), MapRead::Skip);
        assert_eq!(read(false, "signal", false, false), MapRead::History);
    }

    #[test]
    fn a_history_request_expires_only_after_fifteen_minutes() {
        let it = map_warm_load(map_warm_open(false, vec![]), "a".into(), 10).unwrap();
        let it = it.pick(0, 0, vec![], 10 + AGAIN).state;
        assert!(map_warm_load(it.clone(), "a".into(), 10 + AGAIN).is_none());
        let it = it.pick(0, 0, vec![], 11 + AGAIN).state;
        assert!(map_warm_load(it, "a".into(), 11 + AGAIN).is_some());
    }
}

#[cfg(test)]
mod adapter_examples {
    use super::*;
    #[test]
    fn queue_scope_and_text_labels() {
        let removed = map_warm_prune(
            vec!["inbox:a".into()],
            ["inbox:a", "sms:7", "space:c", "inbox:b"].map(String::from).into(),
            vec!["x".into(), "inbox:a".into()],
        );
        assert_eq!(removed.pending, ["inbox:b"]);
        assert_eq!(removed.history, ["x"]);
        let names = map_warm_people(vec![MapWarmPerson { address: "@one".into(), label: "One".into() }], vec!["@two"]);
        assert!(names.friend);
        assert_eq!(names.labels, ["One"]);
        assert!(!map_warm_people(vec![], vec![]).friend);
    }
    #[test]
    fn room_stamps_follow_visibility() {
        let rooms = || vec![MapSpace { room: "r".into(), at: None, archived: false, hangout: true }];
        assert!(map_warm_probe(map_warm_open(true, vec![]), rooms()).is_empty());
        assert_eq!(map_warm_probe(map_warm_open(false, vec![]), rooms()), [0]);
    }
}
