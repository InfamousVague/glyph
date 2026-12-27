//! Devices of one account changing things, reading and writing in any order: as today's Dart did it, recorded in
//! `vectors/account_record_v1.json`, and then at random, with today's rule as one of the devices.
use super::*;
use crate::crypto::sha256;
use crate::files::hex;
use crate::json;
use std::sync::LazyLock;

/// Or a longer recording by the same recorder, where one is named.
static RECORDED: LazyLock<Json> = LazyLock::new(|| {
    let more = std::env::var("ACCOUNT_RUNS").map(|path| std::fs::read_to_string(path).unwrap());
    Json::read(more.as_deref().unwrap_or(include_str!("../../../vectors/account_record_v1.json")).trim()).unwrap()
});
const NAMES: [&str; 8] = ["a", "b", "c", "d", "?e", "f:g", "é🚀", "\"q\""];
const ACCOUNTS: [&str; 2] = ["one", "two"];

/// The recorded runs.
pub fn runs() -> &'static [Json] {
    list(RECORDED.get("runs").unwrap())
}
pub fn list(it: &Json) -> &[Json] {
    it.list().unwrap()
}
pub fn text(it: &Json) -> &str {
    it.str().unwrap()
}
pub fn number(it: &Json) -> usize {
    it.int().unwrap() as usize
}
/// The start of the hash of what came out then.
pub fn mark(it: &Json) -> String {
    hex(&sha256(it.to_string().as_bytes())[..4])
}
/// `{"fill": n}` stands for a text of n letters.
pub fn full(it: &Json) -> Json {
    match it {
        Json::Map(it) if it.get("fill").is_some() => "x".repeat(number(it.get("fill").unwrap())).into(),
        Json::Map(it) => Map(it.0.iter().map(|(key, one)| (key.clone(), full(one))).collect()).into(),
        _ => it.clone(),
    }
}
pub fn sorted(mut it: Map) -> Json {
    it.0.sort_by(|a, b| units::order(&a.0, &b.0));
    it.into()
}

/// The records of two accounts, and how often each was written.
pub struct World {
    pub records: [Json; 2],
    pub revs: [usize; 2],
}

impl World {
    pub fn new() -> Self {
        Self { records: [Map::default().into(), Map::default().into()], revs: [0; 2] }
    }
}

pub struct Write {
    base: usize,
    record: Json,
    tries: usize,
}

pub struct Device {
    name: String,
    skew: i64,
    pub parts: Vec<Part>,
    record: Record,
    account: usize,
    kept: String,
    pub writing: Option<Write>,
    /// Whether it lives by today's rule of what to leave out ([`today`]).
    old: bool,
}

impl Device {
    pub fn new(name: String, ids: &[&str], skew: i64, covered: usize) -> Self {
        let part = |id: &&str| {
            let covers = matches!(*id, "look" | "css" | "set" | "keys" | "audience" | "vouches").then_some(covered).unwrap_or(0);
            Part { id: id.to_string(), ready: true, covers: covers_of(covers), ..Part::default() }
        };
        let parts = ids.iter().map(part).collect();
        Self { name, skew, parts, record: Record::default(), account: 0, kept: String::new(), writing: None, old: true }
    }
    fn part(&mut self, id: &str) -> &mut Part {
        self.parts.iter_mut().find(|part| part.id == id).unwrap()
    }
    pub fn open(&mut self) {
        self.record = Record::open(&self.kept, ACCOUNTS[self.account], "");
        self.record.mend(&self.parts);
        if self.parts.iter().any(|part| part.ready && part.damaged) {
            self.kept = self.record.to_keep();
        }
        self.writing = None;
    }
    pub fn look(&mut self, now: i64) {
        if self.record.look(&self.parts, &self.name, now + self.skew) {
            self.kept = self.record.to_keep();
        }
    }
    /// Reads the record, puts the account's lines here, and says what is to be written.
    fn read(&mut self, world: &World, now: i64, tries: usize) {
        let read = &world.records[self.account];
        if self.old {
            self.record.told_gone.clear();
        }
        for (id, lines) in self.record.join(read, &self.parts, &self.name, now + self.skew) {
            let part = self.part(&id);
            // A line whose name begins so is one the part can't use.
            for (line, value) in lines.0.iter().filter(|(line, _)| !line.starts_with('?')) {
                if value.is_null() { drop(part.lines.remove(line)) } else { part.lines.set(line, value.clone()) }
            }
        }
        self.record.note(&self.parts);
        self.kept = self.record.to_keep();
        let room = Json::from(self.record.rows.record()).to_string().len() + read.to_string().len() <= MOST - SPARE;
        let mine = (!self.old || room).then(|| self.record.write(read));
        let record = if self.old { today(&mut self.record, &self.parts, read) } else { mine.clone().flatten() };
        assert!(!room || mine == Some(record.clone()), "where there is room both rules write the same");
        self.writing = record.map(|record| Write { base: world.revs[self.account], record, tries });
    }
    /// Goes one step on: a write under way arrives, or else the record is read.
    pub fn go(&mut self, world: &mut World, now: i64) {
        match self.writing.take() {
            None => self.read(world, now, 0),
            Some(write) if write.base == world.revs[self.account] => {
                self.record.written(&write.record);
                self.kept = self.record.to_keep();
                world.records[self.account] = write.record;
                world.revs[self.account] += 1;
            }
            Some(write) if write.tries < 3 => self.read(world, now, write.tries + 1),
            Some(_) => {}
        }
    }
    fn lines(&self) -> Json {
        sorted(Map(self.parts.iter().map(|part| (part.id.clone(), sorted(part.lines.clone()))).collect()))
    }
}

fn covers_of(n: usize) -> Vec<String> {
    NAMES[..n].iter().map(|name| name.to_string()).collect()
}

/// The record as today's Dart writes it, which lets go of lines taken away before it looks whether that helps.
fn today(it: &mut Record, parts: &[Part], read: &Json) -> Option<Json> {
    let (rows, found) = found(read);
    let bytes = |name: &str, row: &Json| Json::Map(Map(vec![(name.into(), row.clone())])).to_string().len() - 1;
    let next = |it: &Record| {
        let mut items = Map(it.rows.iter().map(|(name, row)| (name.into(), row.json())).collect());
        rows.iter().filter(|(name, row)| known(name, row).is_none()).for_each(|(name, row)| items.set(name, row.clone()));
        let mut whole = read.map().cloned().unwrap_or_default();
        whole.set("v", Json::Int(1));
        whole.set("items", items);
        whole
    };
    let mut whole = next(it);
    let mut size = Json::from(whole.clone()).to_string().len();
    if size > MOST - SPARE {
        let mut gone: Vec<_> = it.rows.iter().filter_map(|(name, row)| Some((gone_at(row)?, name.to_owned(), bytes(name, &row.json())))).collect();
        gone.sort_by_key(|one| one.0);
        for (_, name, bytes) in gone {
            if size > MOST - SPARE {
                size -= bytes;
                it.rows.retain(|other, _| other != name);
            }
        }
        whole = next(it);
        size = Json::from(whole.clone()).to_string().len();
    }
    let mut items = whole.get("items").and_then(Json::map).cloned().unwrap();
    if size > MOST - SPARE {
        let part = |name: &str| parts.iter().position(|part| name.starts_with(&part.start()));
        let mut room = HashMap::<_, usize>::new();
        let sizes: Vec<_> = it.rows.iter().map(|(name, _)| (name.to_owned(), bytes(name, items.get(name).unwrap()))).collect();
        sizes.iter().for_each(|(name, bytes)| *room.entry(part(name)).or_default() += bytes);
        let mut fresh: Vec<_> = sizes.iter().rev().filter(|(name, _)| !found.contains_key(name.as_str())).collect();
        fresh.sort_by_key(|(name, _)| Reverse(room[&part(name)]));
        for (name, bytes) in fresh {
            if size > if room[&part(name)] > SPARE { MOST - SPARE } else { MOST } {
                size -= bytes;
                items.remove(name);
            }
        }
        for (name, row) in items.0.iter_mut().filter(|(name, _)| it.rows.get(name).is_some()) {
            let was = found.get(name.as_str()).filter(|_| size > MOST);
            if let Some((&was, more)) = was.and_then(|was| Some((was, row.to_string().len().checked_sub(was.to_string().len() + 1)? + 1))) {
                size -= more;
                *row = was.clone();
            }
        }
    }
    let as_read = same(&items.clone().into(), read.get("items").unwrap_or(&Map::default().into()));
    whole.set("items", items);
    (!as_read).then(|| whole.into())
}

/// Lays what others wrote over a record.
pub fn lay(world: &mut World, more: &Json, later: bool) {
    let mut whole = world.records[0].map().cloned().unwrap();
    let mut items = whole.get("items").and_then(Json::map).cloned().unwrap_or_default();
    more.map().unwrap().0.iter().for_each(|(name, row)| items.set(name, row.clone()));
    whole.set("v", Json::Int(1));
    whole.set("items", items);
    if later {
        whole.set("later", true);
    }
    world.records[0] = whole.into();
    world.revs[0] += 1;
}

/// What is kept, but for the order of what has none.
fn meaning(kept: &str) -> (Option<Json>, bool, BTreeSet<String>, Option<Json>, Option<Json>) {
    let kept = Json::read(kept).unwrap();
    let doc = kept.get("doc").map(|doc| Json::read(text(doc)).unwrap());
    let of_doc = |name| doc.as_ref().map(|doc| doc.get(name).cloned().unwrap());
    let unsent = kept.get("unsent").map(list).unwrap_or_default().iter().map(|name| text(name).to_owned()).collect();
    let seen = of_doc("observed").map(|seen| sorted(seen.map().cloned().unwrap()));
    (kept.get("who").cloned(), is_another(&kept), unsent, of_doc("items"), seen)
}

/// The device of a recorded run with this number.
pub fn recorded(i: usize, one: &Json) -> Device {
    let ids: Vec<_> = list(&list(one)[0]).iter().map(text).collect();
    Device::new(format!("d{i}"), &ids, list(one)[1].int().unwrap(), number(&list(one)[2]))
}

/// What the run says of a device's parts as it is opened again.
pub fn reopen(parts: &mut [Part], op: &[Json]) {
    let Some(broken) = op.get(2) else { return };
    let mut more = list(&op[3]).iter().map(number);
    for part in parts {
        part.damaged = broken.str() == Some(&part.id);
        if part.damaged {
            part.lines = Map::default();
        }
        if !part.covers.is_empty() {
            part.covers = covers_of(more.next().unwrap());
        }
    }
}

impl Device {
    /// What the run says of it. A step that is marked gives what is to be written, and its lines.
    pub fn does(&mut self, op: &[Json], world: &mut World) -> Option<Json> {
        match text(&op[0]) {
            "set" => {
                let part = self.part(text(&op[2]));
                if op[4].is_null() { drop(part.lines.remove(text(&op[3]))) } else { part.lines.set(text(&op[3]), full(&op[4])) }
            }
            "look" => self.look(op[2].int().unwrap()),
            "go" => {
                self.go(world, op[2].int().unwrap());
                let written = self.writing.as_ref().map_or(Json::Null, |write| write.record.to_string().into());
                return Some(Json::List(vec![written, self.lines()]));
            }
            "away" => self.writing = None,
            "ready" => self.part(text(&op[2])).ready = op[3] == Json::Bool(true),
            "open" => {
                reopen(&mut self.parts, op);
                if let Some(kept) = op.get(4).and_then(Json::str).filter(|kept| !kept.is_empty()) {
                    // It goes on from what the Dart kept, which says what this did.
                    assert_eq!(meaning(&self.kept), meaning(kept), "{op:?}");
                    self.kept = kept.into();
                }
                self.open();
            }
            "in" => {
                let to = number(&op[2]);
                self.kept = match op[3] == Json::Bool(true) {
                    true => moved(&self.kept, ACCOUNTS[self.account], ACCOUNTS[to]).unwrap_or(self.kept.clone()),
                    false => signed_out(&self.kept),
                };
                self.account = to;
                self.open();
            }
            other => panic!("{other}"),
        }
        None
    }
}

fn replay(run: &Json) {
    let seed = run.get("seed").and_then(Json::int).unwrap();
    let mut world = World::new();
    let mut devices: Vec<_> = list(run.get("devices").unwrap()).iter().enumerate().map(|(i, one)| recorded(i, one)).collect();
    let marks = text(run.get("marks").unwrap());
    let mut step = 0;
    for (at, op) in list(run.get("ops").unwrap()).iter().enumerate() {
        let op = list(op);
        if text(&op[0]) == "theirs" {
            lay(&mut world, &op[1], op[2] == Json::Bool(true));
        } else if let Some(now) = devices[number(&op[1])].does(op, &mut world) {
            assert_eq!(mark(&now), marks[step * 8..][..8], "run {seed}, op {at}: {op:?}: {now}");
            step += 1;
        }
    }
    assert_eq!(step * 8, marks.len());
    assert_eq!(mark(&Json::from(world.records.to_vec())), text(run.get("end").unwrap()), "run {seed}");
}

#[test]
fn devices_go_the_way_they_went() {
    runs().iter().for_each(replay);
}

/// The same numbers for the same seed, everywhere.
pub struct Dice(pub u64);

impl Dice {
    pub fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % n
    }
    pub fn one<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[self.below(of.len())]
    }
}

const IDS: [&str; 12] =
    ["chats", "friends", "circles", "rail", "audience", "vouches", "assistant_read", "silenced", "topics", "set", "channels", "blocked_names"];

fn value(dice: &mut Dice, id: &str, now: i64, long: bool) -> Json {
    let at = now - dice.below(4000) as i64;
    let word = dice.one(&NAMES).to_string();
    let long = "x".repeat(if long { *dice.one(&[4000, 9000, 15_000, 23_900, 24_100]) } else { 0 });
    match id {
        "chats" => json!({"at": at, "on": dice.below(2) == 0}),
        "friends" => dice.one(&[json!({"at": at, "u": word, "w": long}), json!({"at": at, "s": "blocked"}), json!({"gone": at})]).clone(),
        "circles" => dice.one(&[json!({"at": at, "l": word, "w": long}), json!({"gone": at})]).clone(),
        "rail" => json!({"at": at, "order": *dice.one(&["[\"a\"]", "[\"b\",\"a\"]", "[{\"id\":\"f\",\"items\":[\"a\",\"b\"]}]"])}),
        "assistant_read" => Json::Int(dice.below(50) as i64),
        "silenced" | "blocked_names" => true.into(),
        "audience" | "vouches" => (dice.below(2) == 0).into(),
        _ => json!({"word": word, "w": long}),
    }
}

/// Plays devices of two versions until nobody has anything more to say. The first may be of today's, with its rule of what to
/// leave out, and lacks parts; the second has a part the others don't know. `wide` ones have more than fits.
fn play(seed: u64, wide: bool) {
    let mut dice = Dice(seed);
    let mut world = World::new();
    let mut now = 10_000;
    let count = 2 + dice.below(3);
    let mut devices: Vec<_> = (0..count)
        .map(|i| {
            let mut ids: Vec<_> = IDS.into_iter().filter(|_| i != 0 || dice.below(4) > 0).collect();
            ids.extend((i == 1).then_some("next"));
            let mut it = Device::new(format!("d{i}"), &ids, dice.below(6000) as i64 - 3000, 3);
            // At the limit three devices, one of them of today's, can still take turns: it lets go of a line taken away as soon
            // as it sees it, before the third did.
            it.old = i == 0 && (count == 2 || !wide);
            it.open();
            it
        })
        .collect();
    let change = |dice: &mut Dice, it: &mut Device, now: i64| {
        let at = dice.below(it.parts.len());
        let part = &mut it.parts[at];
        let line = if part.covers.is_empty() { *dice.one(&NAMES) } else { dice.one(&part.covers).as_str() }.to_owned();
        if part.lines.get(&line).is_some() && dice.below(3) == 0 {
            part.lines.remove(&line);
        } else {
            let wide = wide && dice.below(3) > 0;
            let value = value(dice, &part.id, now + it.skew, wide);
            part.lines.set(&line, value);
        }
    };
    let foreign = Json::read(r#"{"n":3,"d":"x","value":7,"expires":9,"later":1}"#).unwrap();
    for step in 0..120_i64 {
        now += 1 + dice.below(300) as i64;
        let i = dice.below(devices.len());
        match dice.below(24) {
            0..8 => change(&mut dice, &mut devices[i], now),
            8..11 => devices[i].look(now),
            11..20 => devices[i].go(&mut world, now),
            20 => devices[i].writing = None,
            21 => devices[i].open(),
            22 => {
                let part = dice.below(devices[i].parts.len());
                devices[i].parts[part].ready ^= true;
            }
            _ => lay(
                &mut world,
                &json!({"plugin": json!({"n": step, "d": "x", "value": 1.5}), "own:unheard:a": foreign.clone(), "own:rail": 7_i64}),
                true,
            ),
        }
        assert!(world.records[0].to_string().len() <= MOST);
    }
    devices.iter_mut().flat_map(|it| &mut it.parts).for_each(|part| part.ready = true);
    lay(&mut world, &json!({"own:unheard:a": foreign.clone()}), true);
    let mut quiet = 0;
    for round in 0.. {
        assert!(round < 60, "seed {seed}: they never come to rest");
        let before = world.revs;
        for it in &mut devices {
            now += 50;
            it.go(&mut world, now);
            while it.writing.is_some() {
                it.go(&mut world, now);
            }
        }
        quiet = if before == world.revs { quiet + 1 } else { 0 };
        if quiet == 2 {
            break;
        }
    }
    let record = &world.records[0];
    assert_eq!(record.get("later"), Some(&true.into()), "a field of a later version stays");
    let items = record.get("items").unwrap();
    assert_eq!(items.get("own:unheard:a"), Some(&foreign), "and a line of one, whole");
    for (name, row) in &items.map().unwrap().0 {
        let Some((id, line)) = split(name).filter(|(_, line)| !line.starts_with('?')) else { continue };
        let there = row.get("value").unwrap();
        for it in &devices {
            let Some(part) = it.parts.iter().find(|part| part.id == id && !waits(id)) else { continue };
            let here = part.lines.get(line).unwrap_or(&Json::Null);
            let waiting = long(here) || wide && it.record.unsent.contains(name);
            assert!(waiting || alike(id, here, there), "seed {seed}: {name} is {here} here and {there} there");
        }
    }
}

/// More where they are asked for.
fn seeds(few: u64) -> u64 {
    std::env::var("ACCOUNT_PLAYS").ok().and_then(|n| n.parse().ok()).unwrap_or(few)
}

#[test]
fn two_versions_come_level_in_any_order() {
    (0..seeds(100)).for_each(|seed| play(seed, false));
}

#[test]
fn they_come_to_rest_with_more_than_fits() {
    (0..seeds(8)).for_each(|seed| play(seed, true));
}
