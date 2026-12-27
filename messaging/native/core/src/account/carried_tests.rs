//! What an account's devices carry to each other, by cores that run.
use super::carried::{CarriedDraft, CarryNot};
use super::copies_tests::{Relay, said};
use super::outside::{OwnWordsAt, RecordHere, RecordLines, RecordPart, object};
use super::record::plays::Dice;
use super::turns::*;
use crate::json::{Json, Map};
use crate::packs::portable::Topic;
use crate::running::tests::Device;
use crate::running::{Asked, QUESTIONS};
use crate::wire::{In, Take};
use std::collections::BTreeMap;

/// A device, and what its app has of each topic.
struct Carrier {
    device: Device,
    lines: BTreeMap<u8, Map>,
    /// The reminders that another device set.
    others: Vec<String>,
    look: u32,
    found: Map,
    /// What the person does as the account's lines are about to be put there.
    meanwhile: Option<fn(&mut Map)>,
    /// And what the person does while they are being put there.
    during: Option<fn(&mut Map)>,
}

const CHOICE: &str = "plugin_quiet_hours";

impl Carrier {
    fn new(topics: &[Topic]) -> Self {
        let mut it =
            Self { device: Device::new([]), lines: BTreeMap::new(), others: vec![], look: 0, found: Map::default(), meanwhile: None, during: None };
        it.device.now = 1_790_000_000_000;
        it.device.turn(|core| carry_begin(core, "one"));
        topics.iter().for_each(|topic| it.device.turn(|core| carry(core, *topic as u8, true)));
        it
    }
    fn has(&mut self, topic: Topic) -> &mut Map {
        self.lines.entry(topic as u8).or_default()
    }
    fn choice(&mut self, name: &str) -> Option<&str> {
        self.has(Topic::Preferences).get(name).and_then(Json::str)
    }
    fn sorted(&mut self, topic: Topic) -> Json {
        Json::from(self.has(topic).clone()).sorted()
    }
    fn here(&mut self, slot: u8, put: bool) -> RecordHere {
        self.look += 1;
        self.found = self.lines.get(&slot).cloned().unwrap_or_default();
        let lines = Json::from(self.found.clone()).to_string();
        let part = RecordPart { id: String::new(), ready: true, damaged: false, covers: vec![], lines, others: self.others.clone() };
        RecordHere { look: self.look, account: "one".into(), after: String::new(), put, parts: vec![part] }
    }
    fn put_there(&mut self, slot: u8, look: u32, lines: Vec<RecordLines>) -> RecordHere {
        let here = self.lines.entry(slot).or_default();
        if let Some(does) = self.meanwhile.take() {
            does(here);
        }
        if look != self.look || *here != self.found {
            return self.here(slot, false);
        }
        let is_timers = slot == Topic::Reminders as u8;
        for (name, value) in object(&lines[0].lines).0 {
            if value.is_null() {
                drop(here.remove(&name))
            } else {
                here.set(&name, value)
            }
            if is_timers && !self.others.contains(&name) {
                self.others.push(name);
            }
        }
        if let Some(does) = self.during.take() {
            does(self.lines.entry(slot).or_default());
        }
        self.here(slot, true)
    }
    fn settle(&mut self, relay: &mut Relay) {
        while !self.device.asked.is_empty() {
            for Asked { ticket, question, given } in std::mem::take(&mut self.device.asked) {
                let from = &mut In::new(&given);
                let answer = match QUESTIONS[question as usize].name {
                    "account_here" => said(&relay.here("one")),
                    "relay_ask" => said(&relay.answer(&Json::read(&String::take(from).unwrap()).unwrap())),
                    "record_here" => {
                        let slot = u8::take(from).unwrap();
                        said(&self.here(slot, false))
                    }
                    "record_put" => {
                        let (slot, _, look) = (u8::take(from).unwrap(), bool::take(from), u32::take(from).unwrap());
                        said(&self.put_there(slot, look, Vec::take(from).unwrap()))
                    }
                    "own_words_at" => said(&OwnWordsAt { words: 0, call_sign: 0 }),
                    "lists_recover" => said(&true),
                    other => panic!("{other}"),
                };
                self.device.answer(ticket, Some(&answer));
            }
        }
    }
    fn wait(&mut self, relay: &mut Relay, ms: i64) {
        self.settle(relay);
        let until = self.device.now + ms;
        while let Some(at) = self.device.wake.filter(|at| *at <= until) {
            self.device.now = at;
            self.device.turn(|_| {});
            self.settle(relay);
        }
        self.device.now = until;
    }
    /// Reads and writes all of it now.
    fn sync(&mut self, relay: &mut Relay) {
        self.device.turn(carry_touched);
        self.wait(relay, 400);
        self.device.turn(carry_soon);
        self.wait(relay, 0);
    }
    fn not(&mut self) -> Option<CarryNot> {
        self.device.turn(|core| super::carried::now(core).not)
    }
    fn drafts(&mut self) -> Vec<CarriedDraft> {
        self.device.turn(|core| super::carried::drafts(core))
    }
    fn write(&mut self, text: &str, from: Option<CarriedDraft>) -> Option<CarriedDraft> {
        self.device.turn(|core| draft_write(core, "@maya", text, from))
    }
}

#[test]
fn a_choice_is_carried_to_the_other_devices_and_the_persons_own_counts_first() {
    let relay = &mut Relay::default();
    let [mut phone, mut desk] = [(); 2].map(|_| Carrier::new(&[Topic::Preferences]));
    phone.has(Topic::Preferences).set(CHOICE, "on");
    phone.sync(relay);
    desk.sync(relay);
    assert_eq!(desk.choice(CHOICE), Some("on"));
    relay.asked.clear();
    // Two seconds after the look that finds it, and once.
    phone.has(Topic::Preferences).set(CHOICE, "off");
    phone.device.turn(carry_touched);
    phone.wait(relay, 2_300);
    assert_eq!(relay.asked, [""; 0]);
    phone.wait(relay, 100);
    assert_eq!(relay.asked, ["sync-read", "sync-write"]);
    // The person changes it here as another's comes.
    desk.meanwhile = Some(|here| here.set("plugin_quiet_everyone", "on"));
    desk.sync(relay);
    phone.sync(relay);
    for it in [&mut phone, &mut desk] {
        assert_eq!(it.choice(CHOICE), Some("off"));
        assert_eq!(it.choice("plugin_quiet_everyone"), Some("on"));
    }
    // Switched off, it stays as it is and asks for nothing.
    phone.device.turn(|core| carry(core, Topic::Preferences as u8, false));
    relay.asked.clear();
    phone.wait(relay, 700_000);
    assert_eq!(relay.asked, [""; 0]);
}

#[test]
fn a_message_begun_on_one_device_goes_on_at_another() {
    let relay = &mut Relay::default();
    let [mut phone, mut desk] = [(); 2].map(|_| Carrier::new(&[Topic::Drafts]));
    phone.sync(relay);
    let first = phone.write("Shall we", None).unwrap();
    assert_eq!(phone.write("Shall we go", Some(first.clone())).unwrap().id, first.id, "written on at the device it began on");
    phone.wait(relay, 800);
    desk.sync(relay);
    let found = desk.drafts();
    assert_eq!((found.len(), found[0].text.as_str()), (1, "Shall we go"));
    // Written on at another it is another, and the first is gone; sent, there is none.
    let next = desk.write("Shall we go now", Some(found[0].clone())).unwrap();
    assert_ne!(next.id, first.id);
    desk.wait(relay, 800);
    phone.sync(relay);
    assert_eq!(phone.drafts(), std::slice::from_ref(&next));
    assert_eq!(desk.write("", Some(next)), None);
    desk.wait(relay, 800);
    phone.sync(relay);
    assert_eq!(phone.drafts(), []);
    assert_eq!(phone.write(&"é".repeat(4097), None), None);
    assert_eq!(phone.not(), Some(CarryNot::LongDraft));
}

#[test]
fn a_reminder_of_another_device_is_not_the_persons_here() {
    let relay = &mut Relay::default();
    let [mut phone, mut desk] = [(); 2].map(|_| Carrier::new(&[Topic::Reminders]));
    let until = phone.device.now + 3_600_000;
    phone.has(Topic::Reminders).set("space:a", until);
    phone.sync(relay);
    desk.sync(relay);
    assert_eq!(desk.has(Topic::Reminders).get("space:a").and_then(Json::int), Some(until));
    let had = relay.record(2);
    desk.sync(relay);
    assert_eq!(relay.record(2), had, "which it is told of nobody");
    phone.has(Topic::Reminders).remove("space:a");
    phone.sync(relay);
    desk.sync(relay);
    assert!(desk.has(Topic::Reminders).0.is_empty());
}

#[test]
fn a_reminder_set_while_anothers_is_put_there_goes_to_the_others_too() {
    let relay = &mut Relay::default();
    let [mut phone, mut desk] = [(); 2].map(|_| Carrier::new(&[Topic::Reminders]));
    let until = phone.device.now + 3_600_000;
    phone.has(Topic::Reminders).set("space:theirs", until);
    phone.sync(relay);
    desk.during = Some(|here| here.set("space:mine", 1_790_000_000_000_i64 + 7_200_000));
    (0..2).for_each(|_| desk.sync(relay));
    phone.sync(relay);
    assert_eq!(phone.sorted(Topic::Reminders), desk.sorted(Topic::Reminders));
    assert_eq!(phone.has(Topic::Reminders).0.len(), 2);
}

#[test]
fn what_a_relay_lost_is_written_over_only_when_the_person_asks() {
    let relay = &mut Relay::default();
    let [mut phone, mut desk] = [(); 2].map(|_| Carrier::new(&[Topic::Preferences]));
    phone.has(Topic::Preferences).set(CHOICE, "on");
    phone.sync(relay);
    // A satellite has a copy with something that this device never had.
    let copy = relay.kept[&3].clone();
    desk.has(Topic::Preferences).set("plugin_quiet_everyone", "on");
    desk.sync(relay);
    relay.edges.insert(3, relay.kept[&3].clone());
    relay.kept.insert(3, copy);
    relay.epoch = "e2".into();
    phone.has(Topic::Preferences).set(CHOICE, "off");
    let had = relay.record(1);
    // The first answer is that it is as it was, which can't be so in another life of the relay's keeping.
    (0..2).for_each(|_| phone.sync(relay));
    assert_eq!((phone.not(), relay.record(1)), (Some(CarryNot::Review), had));
    phone.device.turn(carry_mend);
    phone.wait(relay, 0);
    let now = phone.device.turn(|core| super::carried::now(core));
    let mended = now.mended.unwrap();
    assert_eq!((now.not, now.mending, mended.went, mended.failed), (None, false, 1, 0));
    assert_eq!([phone.choice(CHOICE).unwrap().to_owned(), phone.choice("plugin_quiet_everyone").unwrap().to_owned()], ["off", "on"]);
    assert_eq!(phone.device.kept("portable_recovered_one_3_e"), "e:2");
    // The same copy is never taken in twice.
    phone.device.turn(carry_mend);
    phone.wait(relay, 0);
    assert_eq!(phone.device.turn(|core| super::carried::now(core)).mended.unwrap().went, 0);
}

#[test]
fn what_is_kept_and_can_not_be_read_is_left_as_it_is() {
    let mut phone = Carrier::new(&[Topic::Preferences]);
    phone.device.know("portable_one_1_state", "{\"v\":1");
    phone.device.open_again();
    phone.device.turn(|core| carry_begin(core, "one"));
    phone.has(Topic::Preferences).set(CHOICE, "on");
    let relay = &mut Relay::default();
    phone.sync(relay);
    assert_eq!((phone.not(), relay.asked.len()), (Some(CarryNot::Damaged), 0));
    assert_eq!(phone.device.kept("portable_one_1_state"), "{\"v\":1");
}

/// Three devices choose in any order, with a relay that is away at times: once all have been asked they have the same, and
/// what was chosen last where nobody else chose meanwhile.
#[test]
fn devices_come_level_in_any_order() {
    const NAMES: [&str; 3] = [CHOICE, "plugin_quiet_everyone", "filter_spam"];
    for seed in 0..60 {
        let (mut dice, relay) = (Dice(seed + 1), &mut Relay::default());
        let mut all = [(); 3].map(|_| Carrier::new(&[Topic::Preferences, Topic::Filters]));
        for _ in 0..30 {
            let (at, name) = (dice.below(3), NAMES[dice.below(3)]);
            let topic = if name.starts_with("filter") { Topic::Filters } else { Topic::Preferences };
            relay.away = dice.below(4) == 0;
            match dice.below(4) {
                0 => all[at].has(topic).set(name, ["on", "off"][dice.below(2)]),
                1 => all[at].wait(relay, 3_000),
                2 => {
                    all[at].device.open_again();
                    all[at].device.turn(|core| carry_begin(core, "one"));
                }
                _ => all[at].sync(relay),
            }
        }
        relay.away = false;
        (0..2).for_each(|_| all.iter_mut().for_each(|it| it.sync(relay)));
        all[1].has(Topic::Preferences).set(CHOICE, "on");
        (0..2).for_each(|_| all.iter_mut().for_each(|it| it.sync(relay)));
        assert_eq!(all[0].choice(CHOICE), Some("on"), "{seed}");
        for topic in [Topic::Preferences, Topic::Filters] {
            let first = all[0].sorted(topic);
            assert!(all.iter_mut().all(|it| it.sorted(topic) == first), "{seed}");
            assert!(all.iter_mut().all(|it| it.not().is_none()), "{seed}");
        }
    }
}
