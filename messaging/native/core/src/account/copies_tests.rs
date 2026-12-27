//! What the relay keeps, asked for by a core that runs.
use super::kept::{self, KeptNot};
use super::outside::{AccountHere, RelayWords};
use super::turns::*;
use crate::json;
use crate::json::Json;
use crate::running::tests::Device;
use crate::running::{Asked, QUESTIONS};
use crate::wire::{In, Out, Put, Take};
use std::collections::BTreeMap;

pub const KEY: [u8; 32] = [7; 32];

pub fn said<T: Put>(it: &T) -> Vec<u8> {
    let mut out = Out::default();
    it.put(&mut out);
    out.0
}

/// A relay with what it keeps for one account, by the number of each thing there.
pub struct Relay {
    pub kept: BTreeMap<i64, (usize, Option<String>)>,
    /// The copies that a satellite has of them.
    pub edges: BTreeMap<i64, (usize, Option<String>)>,
    /// Which life of its keeping this is.
    pub epoch: String,
    /// What was asked of it, by the `dir`.
    pub asked: Vec<String>,
    /// Whether it says nothing.
    pub away: bool,
}

impl Default for Relay {
    fn default() -> Self {
        Self { kept: BTreeMap::new(), edges: BTreeMap::new(), epoch: "e".into(), asked: vec![], away: false }
    }
}

fn key(index: i64) -> Vec<u8> {
    match index {
        0 => kept::lists_key(&"ab".repeat(32)).unwrap(),
        1 => KEY.into(),
        _ => kept::slot_key(&KEY, index as u8 - 2),
    }
}

impl Relay {
    pub fn here(&self, account: &str) -> AccountHere {
        let (lists, before, left, me) = ("ab".repeat(32), String::new(), String::new(), "me".into());
        let key = Some(KEY.to_vec()).filter(|_| !account.is_empty());
        AccountHere { key, lists, before, good: false, me, left, lent: false, relay: "wss://a.example/hub".into(), numbers: true }
    }
    pub fn answer(&mut self, ask: &Json) -> RelayWords {
        let dir = ask.get_str("dir").unwrap();
        self.asked.push(dir.into());
        if self.away {
            return RelayWords { said: None, code: String::new() };
        }
        if dir == "edge-read" {
            let (rev, blob) = self.edges.get(&ask.get("index").and_then(Json::int).unwrap()).cloned().unwrap_or_default();
            let mut answer = json!({"dir": dir, "epoch": "e", "rev": rev.to_string(), "rid": ask.get("rid").cloned().unwrap()}).into_map();
            answer.set("index", ask.get("index").cloned().unwrap());
            blob.into_iter().for_each(|blob| answer.set("blob", blob));
            return RelayWords { said: Some(Json::from(answer).to_string()), code: String::new() };
        }
        let index = match dir {
            "kept" | "keep" => 0,
            "curl-kept" | "curl-keep" => 1,
            _ => 2 + ask.get("slot").and_then(Json::int).unwrap(),
        };
        let (rev, blob) = self.kept.entry(index).or_default();
        let mut answer = json!({"dir": dir, "epoch": self.epoch.as_str(), "durable": true}).into_map();
        answer.set("rid", ask.get("rid").cloned().unwrap());
        if let Some(new) = ask.get_str("blob") {
            if ask.get_str("base") != Some(&rev.to_string()) {
                return RelayWords { said: None, code: "conflict".into() };
            }
            (*rev, *blob) = (*rev + 1, Some(new.into()));
            answer.set("ok", true);
        } else if ask.get_str("known") == Some(&rev.to_string()) {
            answer.set("unchanged", true);
        } else if let Some(blob) = blob {
            answer.set("blob", blob.as_str());
        }
        answer.set("rev", rev.to_string());
        RelayWords { said: Some(Json::from(answer).to_string()), code: String::new() }
    }
    /// Has it keep a record in a slot.
    pub fn has(&mut self, slot: i64, rev: usize, whole: &Json) {
        if self.kept.get(&(slot + 2)).is_none_or(|had| had.0 != rev) && rev > 0 {
            self.kept.insert(slot + 2, (rev, Some(kept::sealed(&key(slot + 2), whole))));
        }
    }
    /// What is in the blob.
    pub fn blob(&self) -> Json {
        self.kept.get(&1).and_then(|it| it.1.as_ref()).map_or(json!({}), |blob| open(&key(1), blob))
    }
    /// How often a slot was written, and what is in it.
    pub fn record(&self, slot: i64) -> (usize, Json) {
        let (rev, blob) = self.kept.get(&(slot + 2)).cloned().unwrap_or_default();
        (rev, blob.map_or(json!({}), |blob| open(&key(slot + 2), &blob)))
    }
    /// What a device asks it to write in a slot.
    pub fn opened(&self, ask: &Json) -> Json {
        open(&key(2 + ask.get("slot").and_then(Json::int).unwrap()), ask.get_str("blob").unwrap())
    }
}
fn open(key: &[u8], sealed: &str) -> Json {
    Json::read(&String::from_utf8(kept::opened(key, sealed).unwrap()).unwrap()).unwrap()
}

/// A device that asks the relay for what it keeps.
struct Asking {
    device: Device,
    relay: Relay,
    account: AccountHere,
    /// What is not answered yet.
    held: Vec<(u32, Json)>,
    holds: bool,
    said: Vec<(u32, Option<String>, Option<KeptNot>)>,
    lost: Vec<bool>,
    keys: Vec<(String, String, bool, bool)>,
}

impl Asking {
    fn new() -> Self {
        let (device, relay) = (Device::new([]), Relay::default());
        let account = relay.here("one");
        Self { device, relay, account, held: vec![], holds: false, said: vec![], lost: vec![], keys: vec![] }
    }
    fn turn<T>(&mut self, does: impl FnOnce(&mut crate::running::Core) -> T) -> Vec<(u32, Option<String>, Option<KeptNot>)> {
        self.device.turn(does);
        self.settle()
    }
    fn settle(&mut self) -> Vec<(u32, Option<String>, Option<KeptNot>)> {
        while !self.device.asked.is_empty() {
            for Asked { ticket, question, given } in std::mem::take(&mut self.device.asked) {
                let from = &mut In::new(&given);
                match QUESTIONS[question as usize].name {
                    "account_here" => self.device.answer(ticket, Some(&said(&self.account))),
                    "relay_ask" => {
                        let ask = Json::read(&String::take(from).unwrap()).unwrap();
                        if self.holds {
                            self.held.push((ticket, ask));
                        } else {
                            self.device.answer(ticket, Some(&said(&self.relay.answer(&ask))));
                        }
                    }
                    "account_said" => self.said.push((Take::take(from).unwrap(), Take::take(from).unwrap(), Take::take(from).unwrap())),
                    "kept_lost" => self.lost.push(Take::take(from).unwrap()),
                    "lists_key" => {
                        let (own, before, good, taken) =
                            (String::take(from).unwrap(), String::take(from).unwrap(), bool::take(from).unwrap(), bool::take(from).unwrap());
                        (self.account.lists, self.account.before, self.account.good) = (own.clone(), before.clone(), good);
                        self.keys.push((own, before, good, taken));
                    }
                    _ => {}
                }
            }
        }
        std::mem::take(&mut self.said)
    }
    fn answer(&mut self) {
        for (ticket, ask) in std::mem::take(&mut self.held) {
            self.device.answer(ticket, Some(&said(&self.relay.answer(&ask))));
        }
    }
}

#[test]
fn a_thing_asked_for_twice_is_read_once() {
    let it = &mut Asking::new();
    assert_eq!(it.turn(|core| kept_write(core, 1, 1, r#"{"a":1}"#, false)), [(1, None, None)]);
    let whole = |work| (work, Some(r#"{"a":1,"n":1}"#.to_owned()), None);
    it.holds = true;
    assert_eq!(it.turn(|core| (kept_read(core, 2, 1), kept_read(core, 3, 1))), []);
    assert_eq!(it.held.len(), 1);
    it.answer();
    let both = it.settle();
    let without_time = |all: Vec<(u32, Option<String>, Option<KeptNot>)>| {
        let of = |text: &String| {
            let mut whole = Json::read(text).unwrap().into_map();
            whole.remove("at");
            Json::from(whole).to_string()
        };
        all.iter().map(|(work, text, not)| (*work, text.as_ref().map(of), *not)).collect::<Vec<_>>()
    };
    assert_eq!(without_time(both), [whole(2), whole(3)]);
}

#[test]
fn what_was_asked_before_the_relay_was_reached_anew_is_nobodys() {
    let it = &mut Asking::new();
    it.turn(|core| kept_write(core, 1, 1, r#"{"a":1}"#, false));
    it.holds = true;
    it.turn(|core| kept_read(core, 2, 1));
    assert_eq!(it.turn(account_afresh), [(2, None, Some(KeptNot::Moved))]);
    it.answer();
    assert_eq!(it.settle(), [], "the answer comes too late");
    // Nobody is signed in to, and then the relay is one that numbers nothing.
    it.holds = false;
    it.account.key = None;
    assert_eq!(it.turn(|core| kept_read(core, 3, 1)), [(3, None, Some(KeptNot::NoAccount))]);
    it.account = AccountHere { numbers: false, ..it.relay.here("one") };
    assert_eq!(it.turn(|core| kept_read(core, 4, 2)), [(4, None, Some(KeptNot::OldRelay))]);
    // It says nothing at all.
    it.relay.away = true;
    assert_eq!(it.turn(|core| kept_read(core, 5, 1)), [(5, None, Some(KeptNot::Away))]);
    assert_eq!(it.turn(|core| kept_read(core, 6, 99)), [(6, None, Some(KeptNot::Refused))]);
}

#[test]
fn a_copy_that_is_older_than_one_seen_is_told_of_and_never_written_over() {
    let it = &mut Asking::new();
    it.turn(|core| kept_write(core, 1, 1, r#"{"a":1}"#, false));
    let first = it.relay.kept[&1].clone();
    let over = it.turn(|core| kept_write(core, 1, 1, r#"{"a":2}"#, true));
    assert_eq!(over, [(1, None, Some(KeptNot::Conflict))], "it was not read since");
    it.turn(|core| kept_write(core, 1, 1, r#"{"a":2}"#, false));
    let known = it.device.kept(&kept::seen_name(&KEY)).to_owned();
    assert_eq!(known, "2");
    // Another run of the app, whose relay went back.
    it.device.open_again();
    it.relay.kept.insert(1, first);
    assert_eq!(it.turn(|core| kept_read(core, 2, 1)), [(2, None, Some(KeptNot::Old))]);
    assert!(it.lost.is_empty());
    // Or has none at all.
    it.relay.kept.clear();
    it.turn(account_afresh);
    assert_eq!(it.turn(|core| kept_read(core, 3, 1)), [(3, None, Some(KeptNot::Lost))]);
    assert_eq!(it.lost, [true]);
}

#[test]
fn the_lists_are_opened_with_another_devices_key_once_it_is_told() {
    let it = &mut Asking::new();
    assert_eq!(it.turn(|core| kept_write(core, 1, 0, r#"{"x":[]}"#, false)), [(1, None, None)]);
    it.turn(account_afresh);
    let theirs = std::mem::replace(&mut it.account.lists, "cd".repeat(32));
    (it.account.good, it.account.before) = (false, String::new());
    it.device.open_again();
    assert_eq!(it.turn(|core| kept_read(core, 2, 0)), [(2, None, Some(KeptNot::Unreadable))]);
    it.keys.clear();
    it.turn(|core| lists_key_take(core, &theirs));
    assert_eq!(it.keys, [(theirs.clone(), "cd".repeat(32), false, true)]);
    assert_eq!(it.turn(|core| kept_read(core, 3, 0)), [(3, Some(r#"{"x":[]}"#.into()), None)]);
    assert!(it.account.good);
}
