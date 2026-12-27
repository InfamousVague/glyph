//! The records kept the same by cores that run: beside devices of today's Dart, as they were recorded, and by themselves.
use super::copies_tests::{Relay, said};
use super::outside::{RecordHere, RecordLines, RecordPart, object};
use super::record::Part;
use super::record::plays::{self, Dice, lay, list, mark, number, text};
use super::turns::*;
use crate::json;
use crate::json::{Json, Map};
use crate::running::tests::Device;
use crate::running::{Asked, QUESTIONS};
use crate::wire::{In, Take};

const ALPHA: &str = "one";
/// A record none of whose parts the core keeps itself.
const SLOT: i64 = 5;

/// A device with the app on it: the parts that the app keeps itself, and what it was asked.
struct Phone {
    device: Device,
    account: String,
    parts: Vec<Part>,
    look: u32,
    found: Vec<Part>,
    /// What the person does as the account's lines are about to be put there.
    meanwhile: Option<fn(&mut Vec<Part>)>,
    writes: Vec<(u32, Json)>,
    holds: bool,
    puts: usize,
    ends: Vec<Option<super::KeptNot>>,
}

fn part(id: &str, lines: Json) -> Part {
    Part { id: id.into(), ready: true, lines: lines.into_map(), ..Part::default() }
}

impl Phone {
    fn new(account: &str, name: &str, parts: Vec<Part>) -> Self {
        let device = Device::new([("shared_device", name)]);
        Self { device, account: account.into(), parts, look: 0, found: vec![], meanwhile: None, writes: vec![], holds: false, puts: 0, ends: vec![] }
    }
    fn open(&mut self, relay: &mut Relay) {
        self.device.open_again();
        self.writes.clear();
        self.device.turn(|core| records_begin(core, vec![SLOT]));
        self.settle(relay);
    }
    fn lines(&mut self, id: &str) -> &mut Map {
        &mut self.parts.iter_mut().find(|part| part.id == id).unwrap().lines
    }
    fn theme(&mut self) -> Option<&str> {
        self.lines("look").get("theme").and_then(Json::str)
    }
    fn silenced(&mut self) -> Json {
        plays::sorted(self.lines("silenced").clone())
    }
    fn here(&mut self, put: bool) -> RecordHere {
        self.look += 1;
        self.found = self.parts.clone();
        let of = |it: &Part| RecordPart {
            id: it.id.clone(),
            ready: it.ready,
            damaged: it.damaged,
            covers: it.covers.clone(),
            others: vec![],
            lines: Json::from(it.lines.clone()).to_string(),
        };
        RecordHere { look: self.look, account: self.account.clone(), after: String::new(), put, parts: self.parts.iter().map(of).collect() }
    }
    fn put_there(&mut self, look: u32, lines: Vec<RecordLines>) -> RecordHere {
        self.puts += 1;
        if let Some(does) = self.meanwhile.take() {
            does(&mut self.parts);
        }
        let as_found = |id: &str| {
            let of = |parts: &[Part]| parts.iter().find(|part| part.id == id).map(|part| part.lines.clone());
            of(&self.found) == of(&self.parts)
        };
        if look != self.look || !lines.iter().all(|it| as_found(&it.id)) {
            return self.here(false);
        }
        for RecordLines { id, lines } in lines {
            let part = self.lines(&id);
            for (line, value) in object(&lines).0.iter().filter(|(line, _)| !line.starts_with('?')) {
                if value.is_null() { drop(part.remove(line)) } else { part.set(line, value.clone()) }
            }
        }
        self.here(true)
    }
    /// Answers all that is asked, but for a write that is held.
    fn settle(&mut self, relay: &mut Relay) {
        while !self.device.asked.is_empty() {
            for Asked { ticket, question, given } in std::mem::take(&mut self.device.asked) {
                let from = &mut In::new(&given);
                let answer = match QUESTIONS[question as usize].name {
                    "account_here" => said(&relay.here(&self.account)),
                    "relay_ask" => {
                        let ask = Json::read(&String::take(from).unwrap()).unwrap();
                        if self.holds && ask.get_str("dir") == Some("sync-write") {
                            self.writes.push((ticket, ask));
                            continue;
                        }
                        said(&relay.answer(&ask))
                    }
                    "record_here" => said(&self.here(false)),
                    "record_put" => {
                        assert_eq!((u8::take(from), bool::take(from)), (Some(SLOT as u8), Some(false)));
                        let look = u32::take(from).unwrap();
                        said(&self.put_there(look, Vec::take(from).unwrap()))
                    }
                    "account_said" => {
                        let (_, _, not) = (u32::take(from), <Option<String> as Take>::take(from), <Option<_> as Take>::take(from));
                        self.ends.push(not.unwrap());
                        continue;
                    }
                    _ => continue,
                };
                self.device.answer(ticket, Some(&answer));
            }
        }
    }
    fn sync(&mut self, relay: &mut Relay) {
        self.device.turn(|core| records_read(core, 1));
        self.settle(relay);
    }
    fn wait(&mut self, relay: &mut Relay, ms: i64) {
        let until = self.device.now + ms;
        while let Some(at) = self.device.wake.filter(|at| *at <= until) {
            self.device.now = at;
            self.device.turn(|_| {});
            self.settle(relay);
        }
        self.device.now = until;
    }
}

/// Plays a recorded run with the device `new` as a core that runs, among devices that do as they did.
fn replay(run: &Json, new: usize) {
    let (seed, marks) = (run.get("seed").and_then(Json::int).unwrap(), text(run.get("marks").unwrap()));
    let mut relay = Relay::default();
    let devices = list(run.get("devices").unwrap());
    let mut others: Vec<_> = devices.iter().enumerate().map(|(i, one)| plays::recorded(i, one)).collect();
    let mut it = Phone::new(ALPHA, &format!("d{new}"), others[new].parts.clone());
    (it.holds, it.device.now) = (true, 0);
    let (mut world, mut step, skew) = (plays::World::new(), 0, list(&devices[new])[1].int().unwrap());
    for (at, op) in list(run.get("ops").unwrap()).iter().enumerate() {
        let op = list(op);
        if text(&op[0]) == "theirs" {
            lay(&mut world, &op[1], op[2] == Json::Bool(true));
            continue;
        }
        let i = number(&op[1]);
        if i != new {
            others[i].does(op, &mut world);
            step += usize::from(text(&op[0]) == "go");
            continue;
        }
        relay.has(SLOT, world.revs[0], &world.records[0]);
        let now = |at: &Json| at.int().unwrap() + skew;
        match text(&op[0]) {
            "set" => {
                let lines = it.lines(text(&op[2]));
                if op[4].is_null() { drop(lines.remove(text(&op[3]))) } else { lines.set(text(&op[3]), plays::full(&op[4])) }
            }
            "look" => {
                it.device.now = now(&op[2]);
                it.device.turn(records_touched);
                it.device.turn(|core| core.none_later("records: next"));
                it.device.now += 350;
                it.device.turn(|_| {});
                it.device.now -= 350;
                it.settle(&mut relay);
            }
            "go" => {
                it.device.now = now(&op[2]);
                match it.writes.pop() {
                    None => it.sync(&mut relay),
                    Some((ticket, ask)) => {
                        let answer = said(&relay.answer(&ask));
                        it.device.answer(ticket, Some(&answer));
                        it.settle(&mut relay);
                        (world.revs[0], world.records[0]) = relay.record(SLOT);
                    }
                }
                let written = it.writes.last().map_or(Json::Null, |(_, ask)| relay.opened(ask).to_string().into());
                let lines = it.parts.iter().map(|part| (part.id.clone(), plays::sorted(part.lines.clone())));
                let is = Json::List(vec![written, plays::sorted(Map(lines.collect()))]);
                assert_eq!(mark(&is), marks[step * 8..][..8], "run {seed}, device {new}, op {at}: {op:?}: {is}");
                step += 1;
            }
            "away" => {
                it.device.turn(account_afresh);
                if let Some((ticket, _)) = it.writes.pop() {
                    it.device.answer(ticket, None);
                }
            }
            "ready" => it.parts.iter_mut().find(|part| part.id == text(&op[2])).unwrap().ready = op[3] == Json::Bool(true),
            "open" => {
                plays::reopen(&mut it.parts, op);
                it.device.open_again();
                it.writes.clear();
                it.device.turn(|core| (records_begin(core, vec![SLOT]), core.none_later("records: ")));
            }
            _ => return,
        }
        // Only what the run says is done.
        it.device.turn(|core| core.none_later("records: "));
    }
}

#[test]
fn a_device_with_this_core_goes_the_way_todays_did_among_todays() {
    // Where there is more than fits, what is left out is chosen with more care than it was.
    let fits = |run: &&Json| !run.to_string().contains("\"fill\"");
    let mut played = 0;
    for run in plays::runs().iter().filter(fits) {
        for new in 0..list(run.get("devices").unwrap()).len() {
            replay(run, new);
            played += 1;
        }
    }
    assert!(played > 20, "{played}");
}

/// Devices of one account, each with a part that the app keeps itself.
fn devices(relay: &mut Relay, count: usize) -> Vec<Phone> {
    let make = |i: usize| {
        let had = Map(vec![(format!("had{i}"), true.into())]);
        let parts = vec![part("silenced", had.into()), part("look", json!({"theme": format!("t{i}")}))];
        let mut it = Phone::new(ALPHA, &format!("d{i}"), parts);
        it.device.now = 10_000 + i as i64;
        it.open(relay);
        it
    };
    (0..count).map(make).collect()
}
fn wait_all(all: &mut [Phone], relay: &mut Relay, ms: i64) {
    for _ in 0..ms / 500 {
        all.iter_mut().for_each(|it| it.wait(relay, 500));
    }
}

#[test]
fn a_change_goes_to_the_others_a_moment_later_and_once() {
    let relay = &mut Relay::default();
    let mut all = devices(relay, 2);
    wait_all(&mut all, relay, 1000);
    all[0].sync(relay);
    assert_eq!(*all[0].lines("silenced"), json!({"had0": true, "had1": true}).into_map());
    assert_eq!(all[0].theme(), Some("t0"), "each keeps its look until somebody chooses one");
    relay.asked.clear();
    all[0].wait(relay, 5000);
    assert_eq!(relay.asked, [""; 0], "nothing is asked for where nothing happens");
    // A run of changes is one, and goes two seconds after the look that finds it.
    for value in ["a", "b", "c"] {
        all[0].lines("look").set("theme", value);
        all[0].device.turn(records_touched);
        all[0].wait(relay, 100);
    }
    all[0].wait(relay, 2000);
    assert_eq!(relay.asked, [""; 0]);
    all[0].wait(relay, 100);
    assert_eq!(relay.asked, ["sync-read", "sync-write"]);
    // The others read it as the relay says that there is something, or ten minutes later at the latest.
    all[1].wait(relay, 590_000);
    assert_eq!(all[1].theme(), Some("t1"));
    all[1].wait(relay, 20_000);
    assert_eq!(all[1].theme(), Some("c"));
    all[1].lines("look").set("theme", "d");
    all[1].device.turn(records_touched);
    all[1].wait(relay, 2500);
    all[0].device.turn(records_soon);
    all[0].wait(relay, 0);
    assert_eq!(all[0].theme(), Some("d"));
}

#[test]
fn what_the_person_does_while_lines_are_put_there_counts_first() {
    let relay = &mut Relay::default();
    let mut all = devices(relay, 2);
    wait_all(&mut all, relay, 1000);
    all[1].lines("silenced").set("new", true);
    all[1].lines("look").set("theme", "theirs");
    all[1].sync(relay);
    all[0].meanwhile = Some(|parts| {
        parts[0].lines.set("mine", true);
        parts[0].lines.remove("had0");
        parts[1].lines.set("theme", "mine");
    });
    all[0].sync(relay);
    assert_eq!(all[0].puts, 2, "refused once, and done after");
    all[1].sync(relay);
    for it in &mut all {
        assert_eq!(it.silenced(), json!({"had1": true, "mine": true, "new": true}));
        assert_eq!(it.theme(), Some("mine"));
    }
}

#[test]
fn a_record_written_meanwhile_is_read_again_and_a_relay_that_is_away_tried_again() {
    let relay = &mut Relay::default();
    let mut all = devices(relay, 2);
    wait_all(&mut all, relay, 1000);
    // Both write over the same one: the second reads it again.
    all[0].holds = true;
    all[0].lines("silenced").set("a", true);
    all[0].sync(relay);
    all[1].lines("silenced").set("b", true);
    all[1].sync(relay);
    let (ticket, ask) = all[0].writes.pop().unwrap();
    all[0].holds = false;
    let answer = said(&relay.answer(&ask));
    all[0].device.answer(ticket, Some(&answer));
    all[0].settle(relay);
    all[1].sync(relay);
    assert_eq!(all[0].silenced(), all[1].silenced());
    assert_eq!(all[0].ends.last(), Some(&None));
    // The relay says nothing: later each time, and nothing is lost.
    all[0].lines("silenced").set("c", true);
    relay.away = true;
    all[0].sync(relay);
    assert_eq!(all[0].ends.last(), Some(&Some(super::KeptNot::Away)));
    relay.asked.clear();
    all[0].wait(relay, 600_000);
    assert!((5..=9).contains(&relay.asked.len()), "{}", relay.asked.len());
    relay.away = false;
    all[0].wait(relay, 1_100_000);
    all[1].sync(relay);
    assert!(all[1].lines("silenced").get("c").is_some());
}

#[test]
fn another_accounts_lines_are_not_given_to_this_one() {
    let relay = &mut Relay::default();
    let mut all = devices(relay, 1);
    let it = &mut all[0];
    it.sync(relay);
    let before = relay.record(SLOT);
    it.account = String::new();
    it.lines("silenced").0.clear();
    it.sync(relay);
    assert_eq!((relay.record(SLOT), it.ends.last()), (before, Some(&None)), "signed out, nothing is read or written");
    assert_eq!(it.device.kept("shared_packs"), r#"{"who":"one"}"#);
    // Somebody else signs in, with lists that were filled again meanwhile.
    it.lines("silenced").set("of another", true);
    it.account = "two".into();
    relay.kept.clear();
    it.open(relay);
    it.sync(relay);
    let items = relay.record(SLOT).1;
    assert_eq!(items.get("items").unwrap().get("own:silenced:of another"), None);
    assert!(items.get("items").unwrap().get("own:look:theme").is_some(), "how the app looks is nobody's secret");
}

#[test]
fn cores_come_level_whatever_happens_in_between() {
    for seed in 0..60 {
        let (relay, mut dice) = (&mut Relay::default(), Dice(seed));
        let mut all = devices(relay, 2 + seed as usize % 2);
        for step in 0..80 {
            let i = dice.below(all.len());
            let it = &mut all[i];
            match dice.below(8) {
                0..3 => {
                    let line = format!("l{}", dice.below(5));
                    let lines = it.lines("silenced");
                    if lines.get(&line).is_some() {
                        drop(lines.remove(&line))
                    } else {
                        lines.set(&line, true)
                    }
                    it.device.turn(records_touched);
                }
                3 => it.lines("look").set("theme", format!("s{step}")),
                4 => it.meanwhile = Some(|parts| parts[0].lines.set("meanwhile", true)),
                5 => it.device.turn(account_afresh),
                6 => it.open(relay),
                _ => it.sync(relay),
            }
            it.settle(relay);
            relay.away = dice.below(10) == 0;
            let ms = 100 * dice.below(40) as i64;
            wait_all(&mut all, relay, ms);
        }
        relay.away = false;
        for _ in 0..3 {
            all.iter_mut().for_each(|it| it.sync(relay));
        }
        let first = all[0].silenced();
        for it in &mut all {
            assert_eq!(it.silenced(), first, "seed {seed}");
        }
    }
}
