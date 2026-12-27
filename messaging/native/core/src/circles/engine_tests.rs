//! Whole circles: the devices of several people with a relay between them, all in one test. What every face is told is
//! put together as a face does it, and is at every moment what the device itself holds.
use super::change::RoleStep;
use super::engine::{Due, Moved};
use super::kept::Part;
use super::keys::CircleKeys;
use super::people::circles_moved;
use super::record::{Circle, Record, SpaceKind, SpaceWriters};
use super::record_tests::{NOW, WHO, id, who};
use super::rights::{CircleRight, Rights};
use super::shown::{CircleDid, CircleShown, CirclesShown, shown};
use super::tests::Dice;
use super::turns::*;
use super::welcome::CircleNews;
use crate::calls::Outcome;
use crate::crypto::{BOUND, public_key, seal, sign, unseal};
use crate::files::{hex, unhex};
use crate::json;
use crate::json::{Json, Map};
use crate::money::outside::WebSaid;
use crate::net::moves::{self, moves_begin};
use crate::running::tests::Device;
use crate::running::{Asked, Core, QUESTIONS};
use crate::signed::Move;
use crate::text::base64;
use crate::time::{DAY, HOUR, MINUTE};
use crate::wire::{In, Out, Put, Take};
use std::collections::{BTreeMap, BTreeSet};

/// What is kept, in the order in which it is written.
const PARTS: [&str; 16] = [
    "circles_seen",
    "circles_was",
    "circles_last_join",
    "circles_system",
    "circles_joins",
    "circle_relays",
    "circles_joined_at",
    "circles_joined",
    "circles_left_at",
    "circles_gone",
    "circles_announce",
    "circles_moves_done",
    "circles_admin_asks",
    "circles_owner_moves",
    "circle_invites",
    "circles",
];

const SECOND: i64 = 1000;

/// The relay's side of a room: what it keeps for those who are away.
#[derive(Default)]
struct Kept {
    packets: Vec<(String, Vec<u8>)>,
}

/// One device of someone, with the app around the core.
struct Phone {
    who: &'static str,
    /// Its own name, as it asks for keys.
    name: String,
    device: Device,
    /// The key store.
    keys: Option<String>,
    on: bool,
    /// It signs what it is asked to, at once.
    signs: bool,
    /// The rooms it is to be in, by the circle, and how far it has read in each.
    rooms: BTreeMap<String, String>,
    read: BTreeMap<String, usize>,
    /// What it was told and asked beside, as `question what`.
    told: Vec<String>,
    done: BTreeMap<u32, (CircleDid, String)>,
    face: Face,
    /// How often a circle's whole record was drawn, and the list of circles written.
    drawn: usize,
    wrote: usize,
    /// It runs a version from before circles had keys of their own.
    old: bool,
    /// The accounts it knows to have gone on under another key.
    /// What it was asked to sign and did not: the ticket, by which key, and the words.
    unsigned: Vec<(u32, Vec<u8>, Vec<u8>)>,
}

/// What a version from before circles had keys of their own says, and what it understands.
fn long_ago(said: &Json) -> Option<Json> {
    let kind = said.get_str("t")?;
    match kind {
        "sync?" => Some(json!({"t": "sync?", "v": said.get("v").cloned()?})),
        "circle" | "joined" | "was" => Some(said.clone()),
        _ => None,
    }
}

/// What a face makes of the feed.
#[derive(Default)]
struct Face {
    order: Vec<String>,
    circles: BTreeMap<String, CircleShown>,
    rest: Option<CirclesShown>,
}

impl Face {
    fn hear(&mut self, said: CirclesShown) {
        self.order = said.order.clone().unwrap_or(std::mem::take(&mut self.order));
        self.circles.retain(|seed, _| self.order.contains(seed));
        for new in said.circles {
            let Some(had) = self.circles.get_mut(&new.seed) else {
                self.circles.insert(new.seed.clone(), new);
                continue;
            };
            had.line = new.line.or(had.line.take());
            had.record = new.record.or(had.record.take());
            had.pictures = new.pictures.or(had.pictures.take());
            had.notes = new.notes.or(had.notes.take());
            had.greetings = new.greetings.or(had.greetings.take());
            had.online = new.online;
            if new.relays.is_some() {
                had.relays = new.relays;
                had.offered = new.offered;
                had.waiting = new.waiting;
                had.serving = new.serving;
            }
            for person in new.people {
                had.people.retain(|it| it.id != person.id);
                had.people.extend(Some(person).filter(|it| it.name.is_some()));
            }
            had.people.sort_by(|a, b| a.id.cmp(&b.id));
            let mut here: BTreeSet<String> = new.here.or(had.here.take()).unwrap_or_default().into_iter().collect();
            here.retain(|id| new.moved.iter().all(|it| it.id != *id));
            here.extend(new.moved.into_iter().filter(|it| it.here).map(|it| it.id));
            had.here = Some(here.into_iter().collect());
        }
        let before = self.rest.take();
        let (invites, asks, same, left) = before.map_or((None, None, None, None), |it| (it.invites, it.asks, it.same, it.left));
        // A full snapshot describes the entire list to a new reader.
        self.rest = Some(CirclesShown {
            notify: true,
            channels_changed: true,
            relays_changed: !self.order.is_empty(),
            opened: self.circles.values().any(|c| c.line.as_ref().is_some_and(|line| line.open)),
            order: Some(self.order.clone()),
            circles: vec![],
            invites: said.invites.or(invites),
            asks: said.asks.or(asks),
            same: said.same.or(same),
            left: said.left.or(left),
        });
    }
}

impl Phone {
    fn new(who: &'static str, name: &str, now: i64) -> Self {
        let mut device = Device::new([]);
        device.now = now;
        let name = hex(&crate::crypto::sha256(name.as_bytes())[..16]);
        let mut phone = Self {
            who,
            name,
            device,
            keys: Some(String::new()),
            on: true,
            signs: true,
            rooms: BTreeMap::new(),
            read: BTreeMap::new(),
            told: vec![],
            done: BTreeMap::new(),
            face: Face::default(),
            drawn: 0,
            wrote: 0,
            old: false,
            unsigned: vec![],
        };
        phone.begin();
        phone
    }

    /// The app starts: with what was kept, and nothing else.
    fn begin(&mut self) {
        let (keys, name, who) = (self.keys.clone(), self.name.clone(), self.who);
        (self.face, self.rooms) = (Face::default(), BTreeMap::new());
        self.device.open_again();
        self.device.turn(|core| circles_begin(core, keys.as_deref(), &name, true));
        self.device.turn(moves_begin);
        self.device.feed(1, |core, first, _, out| {
            circles(core, first).into_iter().for_each(|all| all.put(out));
            Outcome::Done
        });
        self.device.turn(|core| circles_sign_in(core, Some(&super::record_tests::who(who).1), who));
        self.look();
    }

    /// Every turn that is made here has its face looked at.
    fn turn<T>(&mut self, what: impl FnOnce(&mut Core) -> T) -> T {
        if self.device.wake.is_some_and(|at| at <= self.device.now) {
            self.device.turn(|_| ());
            self.look();
        }
        let said = self.device.turn(what);
        self.look();
        said
    }

    /// The keys of a circle, as its face has them.
    fn ring(&self, seed: &str) -> Vec<u8> {
        self.face.circles[seed].line.as_ref().unwrap().keys.clone()
    }

    fn look(&mut self) {
        for seen in std::mem::take(&mut self.device.seen) {
            let mut from = In::new(&seen.what);
            let said = CirclesShown::take(&mut from).unwrap();
            self.drawn += said.circles.iter().filter(|circle| circle.record.is_some()).count();
            self.face.hear(said);
        }
        // Whoever is in a circle is kept before the circle, and what happened before who came.
        let parts: Vec<usize> = std::mem::take(&mut self.device.written).iter().filter_map(|name| PARTS.iter().position(|it| it == name)).collect();
        assert!(parts.is_sorted(), "{parts:?}");
        self.wrote += parts.iter().filter(|part| PARTS[**part] == "circles").count();
        // What came of the past is told once it is quiet.
        let circles = &*self.device.core.circles;
        if !circles.due.contains_key(&Due::Keep) {
            let all = shown(circles, true, self.device.now).unwrap();
            assert_eq!(self.face.order, circles.seeds());
            for one in &all.circles {
                let face = &self.face.circles[&one.seed];
                assert_eq!((&face.line, &face.here, &face.relays), (&one.line, &one.here, &one.relays), "{}", self.who);
                assert_eq!((&face.people, &face.notes, &face.record), (&one.people, &one.notes, &one.record), "{}", self.who);
                assert_eq!(face.pictures, one.pictures);
                assert_eq!((face.online, &face.greetings), (one.online, &one.greetings));
                assert_eq!((&face.offered, &face.waiting, &face.serving), (&one.offered, &one.waiting, &one.serving));
            }
            assert_eq!(self.face.rest, Some(CirclesShown { circles: vec![], ..all }));
            // And nothing is known that would not be known after a restart.
            for part in [Part::Seen, Part::LastJoin, Part::Notes, Part::Joins, Part::Relays, Part::Since, Part::Joined, Part::Left, Part::Gone]
                .into_iter()
                .chain([Part::Was, Part::Announce, Part::Folded, Part::Asks, Part::OwnerMoves, Part::Invites, Part::All])
            {
                let (kept, now) = (self.device.kept(part.name()), circles.written(part));
                assert!(kept == now || kept.is_empty() && now.len() == 2, "{} of {}: {kept} {now}", part.name(), self.who);
            }
        }
    }

    fn held(&self, seed: &str) -> &Circle {
        self.device.core.circles.held(seed).expect("a circle it is in")
    }
    fn has(&self, seed: &str) -> bool {
        self.device.core.circles.held(seed).is_some()
    }
    fn record(&self, seed: &str) -> &Record {
        &self.held(seed).record
    }
    fn key(&self, seed: &str) -> u32 {
        self.device.core.circles.keys.as_ref().unwrap().current(seed).map_or(0, |epoch| epoch.number)
    }
    fn news(&self, seed: &str) -> Vec<(CircleNews, String)> {
        self.device.core.circles.people.get(seed).map_or(vec![], |it| it.notes.iter().map(|note| (note.news, note.name.clone())).collect())
    }
    /// How often it was told something that begins with this.
    fn heard(&self, what: &str) -> usize {
        self.told.iter().filter(|told| told.starts_with(what)).count()
    }
}

impl Phone {
    /// The signatures it was asked for and did not give.
    fn tickets(&mut self) -> Vec<u32> {
        let all = self.told.iter().filter_map(|told| told.strip_prefix("sign ")?.parse().ok()).collect();
        self.told.retain(|told| !told.starts_with("sign "));
        all
    }
}

/// Everyone, and the relay between them.
struct Town {
    now: i64,
    phones: Vec<Phone>,
    rooms: BTreeMap<String, Kept>,
    /// What went through it, opened with the key every member has by the circle's link: who, and what it was. Only its
    /// form is known of what is sealed under another.
    heard: Vec<(&'static str, String)>,
    raw: Vec<Json>,
    keeps: bool,
    /// The words the relay holds: whose each is, and the link sealed with it.
    words: BTreeMap<String, (&'static str, String)>,
    /// Until when people paid, by what the chain says, in seconds.
    paid: BTreeMap<String, i64>,
    works: u32,
}

const OWNER: usize = 0;
const DESK: usize = 1;
const ADMIN: usize = 2;
const MEMBER: usize = 3;

impl Town {
    /// The owner's phone and computer, an admin to be, and a member to be.
    fn new() -> Self {
        let mut town = Self {
            now: NOW,
            phones: vec![],
            rooms: BTreeMap::new(),
            heard: vec![],
            raw: vec![],
            keeps: true,
            words: BTreeMap::new(),
            paid: BTreeMap::new(),
            works: 0,
        };
        for (who, name) in [("owner", "phone"), ("owner", "desk"), ("admin", "a"), ("member", "m")] {
            town.phones.push(Phone::new(who, name, NOW));
        }
        town.run();
        town
    }

    /// A circle that all four are in, and that knows its admin.
    fn with_circle() -> (Self, String) {
        let mut town = Self::new();
        let (did, seed) = town.work(OWNER, |core, work| circle_make(core, work, larks()));
        assert_eq!(did, CircleDid::Done);
        let link = town.phones[OWNER].held(&seed).link(None);
        let stands = |mine| vec![CircleStands { link: &link, mine, at: 5 }];
        town.turn(DESK, |core| circles_stand(core, vec![], stands(true)));
        town.wait(SECOND);
        for one in [ADMIN, MEMBER] {
            town.wait(SECOND);
            assert_eq!(town.turn(one, |core| circle_join(core, &link)).as_ref(), Some(&seed));
        }
        town.wait(5 * SECOND);
        assert_eq!(town.work(OWNER, |core, work| circle_admin(core, work, &seed, &id("admin"), true)).0, CircleDid::Done);
        town.wait(MINUTE);
        (town, seed)
    }

    fn turn<T>(&mut self, at: usize, what: impl FnOnce(&mut Core) -> T) -> T {
        let said = self.phones[at].turn(what);
        self.run();
        said
    }
    /// Something a person asks for, until it is done.
    fn work(&mut self, at: usize, what: impl FnOnce(&mut Core, u32)) -> (CircleDid, String) {
        self.works += 1;
        let work = self.works;
        self.turn(at, |core| what(core, work));
        self.phones[at].done.remove(&work).unwrap_or_else(|| panic!("work {work} of {} came to no end", self.phones[at].who))
    }

    /// Answers whatever was asked, until nothing is.
    fn run(&mut self) {
        while let Some(at) = self.phones.iter().position(|phone| !phone.device.asked.is_empty()) {
            for asked in std::mem::take(&mut self.phones[at].device.asked) {
                self.answer(at, asked);
            }
        }
    }

    fn here(&self, room: &str) -> BTreeSet<&'static str> {
        self.phones.iter().filter(|phone| phone.on && phone.rooms.values().any(|it| it == room)).map(|phone| phone.who).collect()
    }

    /// Someone's device goes into a room: it hears who is there, and then what it missed.
    fn enter(&mut self, at: usize, seed: &str) {
        let room = self.phones[at].rooms[seed].clone();
        let here: Vec<String> = self.here(&room).into_iter().map(id).collect();
        self.phones[at].turn(|core| circle_room_in(core, seed, here.iter().map(String::as_str).collect()));
        self.others(at, &room, |phone, seed, who| phone.turn(|core| circle_room_moved(core, seed, &id(who), true)));
        let kept = self.rooms.entry(room.clone()).or_default().packets.clone();
        let read = self.phones[at].read.insert(room, kept.len()).unwrap_or(0);
        for (from, sealed) in &kept[read..] {
            self.phones[at].turn(|core| circle_heard(core, seed, from, sealed));
        }
        self.phones[at].turn(|core| circles_keep(core, Some(seed)));
    }

    /// Has every other device in a room do something.
    fn others(&mut self, at: usize, room: &str, mut each: impl FnMut(&mut Phone, &str, &'static str)) {
        let who = self.phones[at].who;
        for (n, phone) in self.phones.iter_mut().enumerate() {
            let seed = phone.rooms.iter().find(|(_, it)| *it == room).map(|(seed, _)| seed.clone());
            if let Some(seed) = seed.filter(|_| n != at && phone.on) {
                each(phone, &seed, who);
            }
        }
    }

    fn go(&mut self, at: usize) {
        self.phones[at].on = false;
        for (seed, room) in self.phones[at].rooms.clone() {
            self.phones[at].turn(|core| circle_room_out(core, &seed));
            self.gone(at, &room);
        }
        self.run();
    }
    fn gone(&mut self, at: usize, room: &str) {
        if !self.here(room).contains(self.phones[at].who) {
            self.others(at, room, |phone, seed, who| phone.turn(|core| circle_room_moved(core, seed, &id(who), false)));
        }
    }
    fn come(&mut self, at: usize) {
        self.phones[at].on = true;
        for seed in self.phones[at].rooms.keys().cloned().collect::<Vec<_>>() {
            self.enter(at, &seed);
        }
        self.run();
    }
    /// Its app is closed and started again.
    fn restart(&mut self, at: usize) {
        self.go(at);
        self.phones[at].begin();
        self.phones[at].on = true;
        self.run();
    }

    /// Lets time go by for everyone, waking each core whenever it wants to be.
    fn wait(&mut self, ms: i64) {
        let until = self.now + ms;
        loop {
            let next = self.phones.iter().filter_map(|phone| phone.device.wake).min();
            self.now = next.filter(|at| *at <= until).map_or(until, |at| at.max(self.now));
            for phone in &mut self.phones {
                phone.device.now = self.now;
                if phone.device.wake.is_some_and(|at| at <= self.now) {
                    phone.turn(|_| ());
                }
            }
            self.run();
            if self.now == until && self.phones.iter().all(|phone| phone.device.wake.is_none_or(|at| at > until)) {
                return;
            }
        }
    }

    fn say(&mut self, at: usize, seed: &str, sealed: &[u8], keep: bool) {
        let phone = &self.phones[at];
        let key = phone.held(seed).key();
        let (from, room) = (id(phone.who), phone.rooms[seed].clone());
        assert!(phone.on, "nothing is said in a room before one is in it");
        let mut plain = unseal(&key, BOUND, sealed).and_then(|it| Json::read(std::str::from_utf8(&it).unwrap()));
        if phone.old {
            let Some(said) = plain.as_ref().and_then(long_ago) else { return };
            return self.say_plain(at, seed, said, keep);
        }
        let kind = plain.as_ref().map_or("sealed", |it| it.get_str("t").unwrap());
        self.heard.push((phone.who, format!("{kind}{}", if keep { "+" } else { "" })));
        self.others(at, &room, |phone, seed, _| {
            if !phone.old || plain.as_ref().is_some_and(|said| long_ago(said).is_some()) {
                phone.turn(|core| circle_heard(core, seed, &from, sealed));
            }
        });
        self.raw.extend(plain.take());
        if keep && self.keeps {
            self.rooms.entry(room.clone()).or_default().packets.push((from, sealed.to_vec()));
            for phone in self.phones.iter_mut().filter(|phone| phone.on && phone.rooms.values().any(|it| *it == room)) {
                *phone.read.entry(room.clone()).or_default() += 1;
            }
        }
    }

    /// Signs what was waiting for it.
    fn sign_now(&mut self, at: usize) {
        for (ticket, own, words) in std::mem::take(&mut self.phones[at].unsigned) {
            let mut said = Out::default();
            sign(&own, &words).unwrap().put(&mut said);
            self.turn(at, |core| crate::running::_said(core, ticket, Some(&said.0)));
        }
    }

    /// Something said by hand, under the key everyone with the link has.
    fn say_plain(&mut self, at: usize, seed: &str, said: Json, keep: bool) {
        let old = std::mem::take(&mut self.phones[at].old);
        let sealed = seal(&self.phones[at].held(seed).key(), BOUND, said.to_string().as_bytes());
        self.say(at, seed, &sealed, keep);
        self.phones[at].old = old;
    }

    fn answer(&mut self, at: usize, Asked { ticket, question, given }: Asked) {
        let mut from = In::new(&given);
        let text = |from: &mut In| String::take(from).unwrap();
        let name = QUESTIONS[question as usize].name;
        let told = |phone: &mut Phone, what: &str| phone.told.push(format!("{} {what}", name.trim_start_matches("circle_")));
        let phone = &mut self.phones[at];
        match name {
            "sign" => {
                let (by, words) = (text(&mut from), <Vec<u8>>::take(&mut from).unwrap());
                let own = WHO.iter().find(|name| id(name) == by).map(|name| who(name).0).unwrap();
                if phone.signs {
                    let mut said = Out::default();
                    sign(&own, &words).unwrap().put(&mut said);
                    phone.device.answer(ticket, Some(&said.0));
                    phone.look();
                } else {
                    phone.told.push(format!("sign {ticket}"));
                    phone.unsigned.push((ticket, own, words));
                }
            }
            "keep_circle_keys" => phone.keys = Some(text(&mut from)),
            "circle_room_open" => {
                let (seed, room, token) = (text(&mut from), text(&mut from), text(&mut from));
                assert_eq!((room.as_str(), token.as_str()), (&*phone.held(&seed).room(), &*phone.held(&seed).token()));
                phone.rooms.insert(seed.clone(), room);
                if phone.on {
                    self.enter(at, &seed);
                }
            }
            "circle_room_close" => {
                if let Some(room) = phone.rooms.remove(&text(&mut from)) {
                    self.gone(at, &room);
                }
            }
            "circle_room_send" => {
                let (seed, sealed, keep) = (text(&mut from), <Vec<u8>>::take(&mut from).unwrap(), bool::take(&mut from).unwrap());
                if phone.rooms.contains_key(&seed) {
                    self.say(at, &seed, &sealed, keep);
                }
            }
            "circle_room_again" => {
                let seed = text(&mut from);
                let room = phone.rooms[&seed].clone();
                phone.read.remove(&room);
                told(phone, &seed);
                self.enter(at, &seed);
            }
            "ask_invite_word" => {
                let ask = Json::read(&text(&mut from)).unwrap();
                let (dir, hash) = (ask.get_str("dir").unwrap(), ask.get_str("h").unwrap().to_owned());
                told(phone, dir);
                let said = match (dir, self.words.get(&hash)) {
                    ("word", held) => json!({"b": held.map_or("", |(_, link)| link.as_str())}),
                    ("word-set", Some((who, _))) if *who != phone.who => json!({"error": "taken"}),
                    ("word-set", _) => {
                        self.words.insert(hash, (phone.who, ask.get_str("b").unwrap().to_owned()));
                        json!({"ok": true})
                    }
                    _ => {
                        self.words.remove(&hash);
                        json!({"ok": true})
                    }
                };
                let mut out = Out::default();
                said.to_string().put(&mut out);
                phone.device.answer(ticket, Some(&out.0));
                phone.look();
            }
            "circle_done" => {
                let (work, did, said) = (u32::take(&mut from).unwrap(), CircleDid::take(&mut from).unwrap(), text(&mut from));
                assert!(phone.done.insert(work, (did, said)).is_none(), "told once");
            }
            "circle_joined" => {
                let (_, _, name) = (text(&mut from), text(&mut from), text(&mut from));
                told(phone, &name);
            }
            "chain_ask" => {
                let (_, straight, asked) = (text(&mut from), bool::take(&mut from).unwrap(), Json::read(&text(&mut from)).unwrap());
                let data = asked.get("params").unwrap().list().unwrap()[0].get_str("data").unwrap().to_owned();
                let circles = phone.device.core.circles.all.iter().filter_map(|circle| circle.record.terms());
                let is_for = |name: &&&str| circles.clone().any(|terms| terms.access_until_call(&id(name)) == data);
                let asked = id(WHO.iter().find(is_for).expect("one of the circle's"));
                assert!(!straight);
                told(phone, &asked);
                let until = self.paid.get(&asked).copied().unwrap_or(0);
                let body = json!({"result": format!("0x{until:064x}")}).to_string().into_bytes();
                let mut said = Out::default();
                WebSaid { status: 200, body, passed: Some("chain".into()) }.put(&mut said);
                phone.device.answer(ticket, Some(&said.0));
                phone.look();
            }
            _ => told(phone, &text(&mut from)),
        }
    }

    /// What was said since the last look, but for what every device says as it comes in.
    fn said(&mut self) -> Vec<(&'static str, String)> {
        std::mem::take(&mut self.heard).into_iter().filter(|(_, kind)| !["sync?", "ik", "ik+"].contains(&kind.as_str())).collect()
    }
    fn agree(&self, seed: &str, who: &[usize]) {
        for one in who {
            let (phone, first) = (&self.phones[*one], &self.phones[who[0]]);
            assert_eq!(phone.record(seed).write(), first.record(seed).write(), "{} {one}", phone.who);
            assert_eq!(phone.key(seed), first.key(seed), "{} {one}", phone.who);
        }
    }
}

fn larks<'a>() -> NewCircle<'a> {
    NewCircle { name: "Larks", hue: Some("mint"), icon: "users", picture: None, spaces: None, rest: "" }
}
fn space(name: &str) -> NewCircleSpace<'_> {
    NewCircleSpace { seed: None, name, kind: SpaceKind::Text, grouping: None, rest: "" }
}
fn look(name: &str) -> CircleLook<'_> {
    CircleLook { name: Some(name), hue: None, icon: None, picture: None, banner: None }
}

const ALL: [usize; 4] = [OWNER, DESK, ADMIN, MEMBER];

#[test]
fn a_circle_is_made_and_joined() {
    let (mut town, seed) = Town::with_circle();
    town.agree(&seed, &ALL);
    let owner = &town.phones[OWNER];
    let record = owner.record(&seed);
    assert_eq!((record.name.as_str(), record.hue.as_str(), record.owner_id.as_str()), ("Larks", "mint", id("owner").as_str()));
    let spaces: Vec<_> = record.ordered().iter().map(|space| (space.name.clone(), space.kind)).collect();
    assert_eq!(spaces, [("General".into(), SpaceKind::Text), ("Lounge".into(), SpaceKind::Voice)]);
    assert!(owner.held(&seed).mine && town.phones[DESK].held(&seed).mine && !town.phones[MEMBER].held(&seed).mine);
    // Each who came in is told of once, on the devices that were there.
    assert_eq!((owner.heard("joined admin"), owner.heard("joined member"), owner.heard("joined")), (1, 1, 2));
    assert_eq!(town.phones[ADMIN].heard("joined"), 1);
    let joined = |name: &str| (CircleNews::Joined, name.to_owned());
    assert_eq!(owner.news(&seed), [joined("admin"), joined("member"), (CircleNews::Admin, "admin".into())]);
    assert!(town.phones[ADMIN].device.core.circles.i_sign(&seed) && !town.phones[MEMBER].device.core.circles.i_sign(&seed));
    town.wait(DAY);
    town.agree(&seed, &ALL);
    // It comes again with what everyone says as they come in, and nothing of it is news.
    for one in ALL {
        town.restart(one);
        town.wait(MINUTE);
    }
    town.agree(&seed, &ALL);
    assert_eq!((town.phones[OWNER].heard("joined"), town.phones[OWNER].news(&seed).len()), (2, 3));
}

#[test]
fn everything_is_as_it_was_after_a_restart() {
    let (mut town, seed) = Town::with_circle();
    town.work(OWNER, |core, work| circle_new_key(core, work, &seed));
    town.work(ADMIN, |core, work| circle_member(core, work, &seed, &id("guest"), MemberStep::Ban));
    town.turn(MEMBER, |core| circle_offer(core, &format!("https://satellite.im/#c.{}", "7".repeat(64)), ""));
    town.wait(MINUTE);
    for one in ALL {
        let (before, key) = (town.phones[one].face.circles[&seed].clone(), town.phones[one].key(&seed));
        let invites = town.phones[one].face.rest.clone().and_then(|it| it.invites).unwrap_or_default().len();
        town.restart(one);
        town.wait(MINUTE);
        let phone = &town.phones[one];
        let after = &phone.face.circles[&seed];
        assert_eq!((&after.record, &after.people, &after.notes, &after.here), (&before.record, &before.people, &before.notes, &before.here));
        let line = |it: &CircleShown| it.line.clone().map(|line| (line.owner, line.mine, line.joined, line.since, line.key, line.lacking, line.out));
        assert_eq!((line(after), phone.key(&seed)), (line(&before), key));
        assert_eq!(phone.face.rest.clone().and_then(|it| it.invites).unwrap_or_default().len(), invites);
    }
}

#[test]
fn a_change_is_made_of_the_newest_record_though_another_came_meanwhile() {
    let (mut town, seed) = Town::with_circle();
    town.phones[ADMIN].signs = false;
    town.turn(ADMIN, |core| circle_look(core, 901, &seed, look("Owls")));
    assert!(!town.phones[ADMIN].done.contains_key(&901));
    assert_eq!(town.work(OWNER, |core, work| circle_add_space(core, work, &seed, space("Den"))).0, CircleDid::Done);
    town.wait(SECOND);
    town.phones[ADMIN].signs = true;
    // What was signed is of a record that is older now: it is made anew, and signed again.
    town.sign_now(ADMIN);
    assert_eq!(town.phones[ADMIN].done.remove(&901).map(|it| it.0), Some(CircleDid::Done));
    town.wait(SECOND);
    town.agree(&seed, &ALL);
    let record = town.phones[MEMBER].record(&seed);
    assert!(record.name == "Owls" && record.spaces.iter().any(|space| space.name == "Den"));
}

#[test]
fn without_a_signature_nothing_changes() {
    let (mut town, seed) = Town::with_circle();
    town.phones[OWNER].signs = false;
    let before = town.phones[OWNER].record(&seed).write();
    // The key store says no, or says nothing at all.
    for refuses in [true, false] {
        town.turn(OWNER, |core| circle_look(core, 902, &seed, look("Owls")));
        let ticket = town.phones[OWNER].tickets().pop().unwrap();
        if refuses {
            town.turn(OWNER, |core| crate::running::_said(core, ticket, None));
        } else {
            town.wait(61 * SECOND);
        }
        assert_eq!(town.phones[OWNER].done.remove(&902), Some((CircleDid::Refused, String::new())));
    }
    assert_eq!(town.phones[OWNER].record(&seed).write(), before);
    town.turn(OWNER, |core| circle_make(core, 903, larks()));
    town.wait(61 * SECOND);
    assert_eq!((town.phones[OWNER].done.remove(&903).unwrap().0, town.phones[OWNER].face.order.len()), (CircleDid::Refused, 1));
    // A member may not, whoever signs; and what is so already is no change.
    assert_eq!(town.work(MEMBER, |core, work| circle_look(core, work, &seed, look("Owls"))).0, CircleDid::Refused);
    town.phones[OWNER].signs = true;
    let space = town.phones[OWNER].record(&seed).spaces[0].seed.clone();
    let except = |core: &mut Core, work| circle_except(core, work, &seed, &space, "@", CircleRight::Write, None);
    assert_eq!(town.work(OWNER, except).0, CircleDid::Same);
    assert_eq!(town.work(OWNER, |core, work| circle_look(core, work, "no such circle", look("Larks"))).0, CircleDid::Refused);
}

#[test]
fn a_restart_in_the_middle_loses_nothing_that_was_said_to_be_done() {
    let (mut town, seed) = Town::with_circle();
    town.phones[ADMIN].signs = false;
    town.turn(ADMIN, |core| circle_look(core, 904, &seed, look("Owls")));
    town.phones[ADMIN].signs = true;
    town.restart(ADMIN);
    town.wait(MINUTE);
    town.agree(&seed, &ALL);
    assert_eq!(town.phones[ADMIN].record(&seed).name, "Larks");
    // Someone who came in where nobody was says so once they are there.
    let link = town.phones[OWNER].held(&seed).link(None);
    town.phones.push(Phone::new("guest", "g", town.now));
    let guest = town.phones.len() - 1;
    town.phones[guest].on = false;
    town.turn(guest, |core| circle_join(core, &link));
    town.restart(guest);
    town.wait(MINUTE);
    town.agree(&seed, &[OWNER, guest]);
    assert_eq!(town.phones[OWNER].heard("joined guest"), 1);
}

#[test]
fn whoever_was_away_is_answered_once() {
    let (mut town, seed) = Town::with_circle();
    town.go(MEMBER);
    town.keeps = false;
    town.work(ADMIN, |core, work| circle_look(core, work, &seed, look("Owls")));
    town.work(OWNER, |core, work| circle_new_key(core, work, &seed));
    town.said();
    // Nothing is left of it on the relay, so those who are there tell of it.
    town.come(MEMBER);
    town.wait(MINUTE);
    town.agree(&seed, &ALL);
    let said = town.said();
    let count = |kind: &str| said.iter().filter(|(_, it)| it == kind).count();
    // The owner's two devices take their turn together, and nobody else answers: with the record, that there is a newer key,
    // and that key.
    assert!((1..=2).contains(&count("circle")) && (2..=4).contains(&count("kb")) && count("k?") == 1, "{said:?}");
    assert!(said.iter().filter(|(_, kind)| ["circle", "kb"].contains(&kind.as_str())).all(|(who, _)| *who != "member"));
}

#[test]
fn a_month_of_changes_is_kept_and_shown_once() {
    let (mut town, seed) = Town::with_circle();
    let link = town.phones[OWNER].held(&seed).link(None);
    town.work(OWNER, |core, work| circle_new_key(core, work, &seed));
    for n in 0..40 {
        let small = format!("{n}{}", "ab".repeat(n));
        let picture = CirclePicture { small: Some(&small), file: None };
        let banner = CircleLook { name: None, hue: None, icon: None, picture: None, banner: Some(picture) };
        town.work(OWNER, |core, work| circle_look(core, work, &seed, banner));
        town.wait(HOUR / 4);
    }
    // Someone comes in who reads all of that at once.
    town.phones.push(Phone::new("guest", "g", town.now));
    town.turn(4, |core| circle_join(core, &link));
    let kept = Json::read(town.phones[4].device.kept("circles")).unwrap();
    let kept = kept.list().unwrap().iter().filter_map(Circle::read).next().unwrap();
    assert_eq!(kept.record.write(), town.phones[OWNER].record(&seed).write(), "kept before the relay's place moves");
    town.wait(MINUTE);
    town.agree(&seed, &[OWNER, 4]);
    let guest = &town.phones[4];
    assert!(guest.drawn <= 5 && guest.wrote <= 5, "{} {}", guest.drawn, guest.wrote);
}

#[test]
fn someone_put_out_while_away_hears_of_it_and_reads_nothing_more() {
    let (mut town, seed) = Town::with_circle();
    town.work(OWNER, |core, work| circle_new_key(core, work, &seed));
    town.wait(MINUTE);
    town.agree(&seed, &ALL);
    assert_eq!(town.phones[MEMBER].key(&seed), 1);
    town.go(MEMBER);
    town.wait(HOUR);
    assert_eq!(town.work(ADMIN, |core, work| circle_member(core, work, &seed, &id("member"), MemberStep::Ban)).0, CircleDid::Done);
    town.agree(&seed, &[OWNER, DESK, ADMIN]);
    assert_eq!(town.phones[OWNER].key(&seed), 2);
    let base = [3; 32];
    let sealed = circle_seal(&town.phones[OWNER].ring(&seed), &base, CirclePurpose::Space, b"hello").unwrap();
    let open = |town: &Town, one: usize| circle_open(&town.phones[one].ring(&seed), &base, CirclePurpose::Space, vec![&sealed], town.now).remove(0);
    assert_eq!(open(&town, ADMIN).clear.as_deref(), Some(&b"hello"[..]));
    assert_eq!((open(&town, MEMBER).clear, open(&town, MEMBER).unknown), (None, true));

    town.wait(DAY);
    town.said();
    town.come(MEMBER);
    town.wait(MINUTE);
    let member = &town.phones[MEMBER];
    assert_eq!((member.has(&seed), member.heard("put_out Larks"), member.key(&seed)), (false, 1, 0));
    assert!(town.said().iter().all(|(_, kind)| kind != "kb"), "no key is handed to them");
    assert!(town.phones[MEMBER].device.kept("circles_gone").contains(&seed));

    // Whoever may put them out says so to a device of theirs that goes on asking, and not each time.
    let asks = seal(&town.phones[OWNER].held(&seed).key(), BOUND, json!({"t": "sync?", "v": 1}).to_string().as_bytes());
    for _ in 0..4 {
        [OWNER, DESK, ADMIN].into_iter().for_each(|one| town.turn(one, |core| circle_heard(core, &seed, &id("member"), &asks)));
        town.wait(SECOND);
    }
    assert_eq!(town.said().iter().filter(|(_, kind)| kind == "out").count(), 3);

    // The link alone brings them no further: they are told again, and still have no key.
    let link = town.phones[OWNER].held(&seed).link(None);
    town.turn(MEMBER, |core| circle_join(core, &link));
    town.wait(MINUTE);
    assert_eq!((town.phones[MEMBER].has(&seed), town.phones[MEMBER].heard("put_out"), town.phones[MEMBER].heard("key")), (false, 2, 1));

    // Let back in, they read what is said from then on.
    assert_eq!(town.work(ADMIN, |core, work| circle_member(core, work, &seed, &id("member"), MemberStep::LetBack)).0, CircleDid::Done);
    town.turn(MEMBER, |core| circle_join(core, &link));
    town.wait(MINUTE);
    town.agree(&seed, &ALL);
    assert!(town.phones[MEMBER].key(&seed) >= 2);
}

#[test]
fn someone_put_out_until_they_come_back_gets_no_key_from_before() {
    let (mut town, seed) = Town::with_circle();
    town.work(OWNER, |core, work| circle_new_key(core, work, &seed));
    town.raw.clear();
    town.phones[MEMBER].keys = Some(String::new());
    town.restart(MEMBER);
    town.wait(HOUR);
    assert_eq!(town.work(OWNER, |core, work| circle_member(core, work, &seed, &id("member"), MemberStep::Kick)).0, CircleDid::Done);
    town.wait(SECOND);
    assert_eq!((town.phones[MEMBER].has(&seed), town.phones[MEMBER].heard("put_out Larks")), (false, 1));
    assert_eq!(town.phones[OWNER].face.circles[&seed].line.as_ref().unwrap().out, [id("member")]);
    let between = circle_seal(&town.phones[OWNER].ring(&seed), &[3; 32], CirclePurpose::Space, b"while they were out").unwrap();
    assert_eq!(town.phones[OWNER].key(&seed), 2);
    // Asking for it alone does not bring them the key.
    let asks = town.raw.iter().find(|it| it.get_str("t") == Some("k?")).cloned().unwrap();
    let asks = seal(&town.phones[OWNER].held(&seed).key(), BOUND, asks.to_string().as_bytes());
    town.said();
    [OWNER, DESK, ADMIN].into_iter().for_each(|one| town.turn(one, |core| circle_heard(core, &seed, &id("member"), &asks)));
    town.wait(HOUR);
    assert_eq!(town.said(), []);

    let link = town.phones[OWNER].held(&seed).link(None);
    town.turn(MEMBER, |core| circle_join(core, &link));
    town.wait(MINUTE);
    assert!(town.phones[MEMBER].has(&seed) && town.phones[OWNER].face.circles[&seed].line.as_ref().unwrap().out.is_empty());
    let open =
        |town: &Town, sealed: &[u8]| circle_open(&town.phones[MEMBER].ring(&seed), &[3; 32], CirclePurpose::Space, vec![sealed], town.now).remove(0);
    assert_eq!(open(&town, &between).clear, None);
    // Another key was made for them, and with it they read on.
    town.agree(&seed, &ALL);
    let after = circle_seal(&town.phones[ADMIN].ring(&seed), &[3; 32], CirclePurpose::Space, b"after").unwrap();
    assert_eq!(open(&town, &after).clear.as_deref(), Some(&b"after"[..]));
    // Sealed for a space it is nothing else.
    assert!(circle_open(&town.phones[MEMBER].ring(&seed), &[3; 32], CirclePurpose::Files, vec![&after], town.now).remove(0).clear.is_none());
}

#[test]
fn someone_put_out_until_they_come_back_may_do_so_under_another_key() {
    let (mut town, seed) = Town::with_circle();
    assert_eq!(town.work(OWNER, |core, work| circle_member(core, work, &seed, &id("member"), MemberStep::Kick)).0, CircleDid::Done);
    town.wait(SECOND);
    town.phones[MEMBER].who = "next";
    let link = town.phones[OWNER].held(&seed).link(None);
    town.turn(MEMBER, |core| {
        circles_sign_in(core, Some(&who("next").1), "next");
        circle_join(core, &link)
    });
    town.wait(MINUTE);
    let out = |town: &Town| town.phones[OWNER].face.circles[&seed].line.clone().unwrap().out;
    assert_eq!(out(&town), [id("member")]);
    let signature = sign(&who("member").0, &super::room::was_words(&seed, &id("next"))).unwrap();
    let was = json!({"t": "was", "k": hex(&who("member").1), "sig": hex(&signature)});
    town.turn(MEMBER, |core| super::room::say(core, &seed, &was, true));
    assert_eq!((out(&town), town.phones[OWNER].device.core.circles.same(&id("member"))), (vec![], &*id("next")));
}

#[test]
fn an_older_version_of_the_app_goes_on_in_the_same_circle() {
    let (mut town, seed) = Town::with_circle();
    // The admin's app is from long ago: it has no keys, and says and understands less.
    town.phones[ADMIN].old = true;
    town.phones[ADMIN].keys = None;
    town.restart(ADMIN);
    town.wait(MINUTE);
    town.work(OWNER, |core, work| circle_new_key(core, work, &seed));
    town.go(ADMIN);
    town.work(OWNER, |core, work| circle_look(core, work, &seed, look("Owls")));
    town.go(MEMBER);
    town.come(ADMIN);
    town.wait(MINUTE);
    assert_eq!(town.phones[ADMIN].record(&seed).name, "Owls");
    // What it changes counts for everyone, and it changes nothing of what it does not know.
    assert_eq!(town.work(ADMIN, |core, work| circle_look(core, work, &seed, look("Wrens"))).0, CircleDid::Done);
    town.come(MEMBER);
    town.wait(MINUTE);
    for one in ALL {
        let record = town.phones[one].record(&seed);
        assert_eq!((record.name.as_str(), record.by.as_deref(), record.key_epoch()), ("Wrens", Some(id("admin").as_str()), 1));
    }
    town.agree(&seed, &[OWNER, DESK, MEMBER]);
    assert_eq!(town.phones[MEMBER].key(&seed), 1);
    // Out by its word they are out for everyone, and the owner sees to another key.
    assert_eq!(town.work(ADMIN, |core, work| circle_member(core, work, &seed, &id("member"), MemberStep::Ban)).0, CircleDid::Done);
    town.wait(MINUTE);
    assert!(!town.phones[MEMBER].has(&seed));
}

#[test]
fn someone_without_their_keys_seals_nothing_and_loses_nothing() {
    let (mut town, seed) = Town::with_circle();
    town.work(OWNER, |core, work| circle_new_key(core, work, &seed));
    let kept = town.phones[MEMBER].keys.replace(String::new()).unwrap();
    town.phones[MEMBER].keys = None;
    town.restart(MEMBER);
    town.wait(DAY);
    assert_eq!(circle_seal(&town.phones[MEMBER].ring(&seed), &[3; 32], CirclePurpose::Space, b"hello"), None);
    assert!(town.phones[MEMBER].keys.is_none(), "nothing is written over what could not be read");
    assert!(town.phones[MEMBER].face.circles[&seed].line.as_ref().unwrap().lacking);
    town.phones[MEMBER].keys = Some(kept);
    town.restart(MEMBER);
    town.wait(MINUTE);
    town.agree(&seed, &ALL);
}

#[test]
fn an_account_is_in_the_same_circles_on_all_its_devices() {
    let (mut town, seed) = Town::with_circle();
    let link = town.phones[OWNER].held(&seed).link(None);
    // Left on one, it is left on the other; unless they came in again there since.
    town.wait(MINUTE);
    town.turn(OWNER, |core| circle_leave(core, &seed));
    let left = town.phones[OWNER].face.rest.clone().unwrap().left.unwrap();
    assert_eq!((left.len(), left[0].seed.as_str(), left[0].at, left[0].gone), (1, seed.as_str(), town.now, true));
    town.turn(DESK, |core| circles_stand(core, vec![CircleLeftAt { seed: &seed, at: left[0].at }], vec![]));
    assert!(!town.phones[DESK].has(&seed));
    // An old word that it is held does not bring it back.
    town.turn(OWNER, |core| circles_stand(core, vec![], vec![CircleStands { link: &link, mine: true, at: left[0].at }]));
    assert!(!town.phones[OWNER].has(&seed));
    assert_eq!(town.turn(OWNER, |core| circles_shared(core, &json!([town_circle(&link)]).to_string())), 0);
    town.wait(MINUTE);
    town.turn(DESK, |core| circle_join(core, &link));
    let joined = town.phones[DESK].face.circles[&seed].line.as_ref().unwrap().joined;
    town.turn(OWNER, |core| circles_stand(core, vec![], vec![CircleStands { link: &link, mine: true, at: joined }]));
    town.turn(DESK, |core| circles_stand(core, vec![CircleLeftAt { seed: &seed, at: left[0].at }], vec![]));
    town.wait(MINUTE);
    town.agree(&seed, &ALL);
    assert!(town.phones[OWNER].held(&seed).mine);
}

fn town_circle(link: &str) -> Json {
    Circle::from_link(link).unwrap().write()
}

#[test]
fn a_phone_and_its_computer_tell_each_other_as_they_always_did() {
    let (mut town, seed) = Town::with_circle();
    let said = |town: &mut Town, at: usize| {
        let all: Vec<Json> = town.phones[at].told.iter().filter_map(|told| Json::read(told.strip_prefix("tell_pair ")?)).collect();
        town.phones[at].told.retain(|told| !told.starts_with("tell_pair"));
        all
    };
    let ops = |all: &[Json]| all.iter().map(|it| it.get_str("op").unwrap().to_owned()).collect::<Vec<_>>();
    assert_eq!(ops(&said(&mut town, MEMBER))[0], "circle-join");
    said(&mut town, OWNER);
    town.work(OWNER, |core, work| circle_look(core, work, &seed, look("Owls")));
    let one = said(&mut town, OWNER);
    assert_eq!((ops(&one), one[0].get("c")), (vec!["circle".into()], Some(&town.phones[OWNER].held(&seed).write())));

    // The computer has none of it, and is told all there is.
    let all = town.turn(OWNER, circles_for_pair);
    town.phones.push(Phone::new("owner", "laptop", town.now));
    let laptop = town.phones.len() - 1;
    town.phones[laptop].on = false;
    town.turn(laptop, |core| circles_pair_has(core, &all));
    assert_eq!(town.phones[laptop].held(&seed).write(), town.phones[OWNER].held(&seed).write());
    assert_eq!(ops(&said(&mut town, laptop)), [""; 0]);
    // What it changes there it says, and the phone takes it in.
    assert_eq!(town.work(laptop, |core, work| circle_look(core, work, &seed, look("Wrens"))).0, CircleDid::Done);
    let made = town.work(laptop, |core, work| circle_make(core, work, larks())).1;
    for what in said(&mut town, laptop) {
        assert_eq!(town.turn(OWNER, |core| circles_pair_says(core, &what.to_string())), r#"{"ok":true}"#);
    }
    assert!(town.phones[OWNER].held(&made).mine && town.phones[OWNER].record(&seed).name == "Wrens");
    town.turn(laptop, |core| circle_leave(core, &made));
    let left = said(&mut town, laptop);
    assert_eq!(left, [json!({"op": "circle-forget", "s": made.as_str()})]);
    assert_eq!(town.turn(OWNER, |core| circles_pair_says(core, &left[0].to_string())), r#"{"ok":true}"#);
    assert!(!town.phones[OWNER].has(&made));
    // An older word of a circle that was left does not bring it back, and one that they came in again does.
    let circle = town_circle(&format!("https://satellite.im/#c.{made}"));
    let say = |town: &mut Town, op: &str| town.turn(OWNER, |core| circles_pair_says(core, &json!({"op": op, "c": circle.clone()}).to_string()));
    assert_eq!(say(&mut town, "circle"), r#"{"ok":false,"gone":true}"#);
    assert_eq!((say(&mut town, "circle-join"), town.phones[OWNER].has(&made)), (r#"{"ok":true}"#.into(), true));
    assert_eq!(town.turn(OWNER, |core| circles_pair_says(core, r#"{"op":"circle"}"#)), r#"{"ok":false}"#);
}

/// An invite of a friend's by that name came. Whether it waits for the person.
fn circle_invited(core: &mut Core, from: &str, body: &str) -> bool {
    let circle = Json::read(body).as_ref().and_then(super::paired::invited);
    let waits = circle.is_some_and(|it| super::engine::offer(core, it, from, false));
    super::engine::finish(core);
    waits
}

#[test]
fn an_invite_waits_for_its_answer() {
    let (mut town, seed) = Town::with_circle();
    town.phones.push(Phone::new("guest", "g", town.now));
    let guest = town.phones.len() - 1;
    let body = town.turn(OWNER, |core| circle_invite(core, &seed, "olive")).unwrap();
    let link = town.phones[OWNER].held(&seed).link(None);
    let invites = |town: &Town| town.phones[guest].face.rest.clone().unwrap().invites.unwrap();
    fn name(one: &super::shown::CircleInvite) -> &str {
        &one.circle.record.as_ref().unwrap().name
    }
    assert!(!town.turn(guest, |core| circle_invited(core, "owner", r#"{"t":"circle","s":"x"}"#)));
    assert!(town.turn(guest, |core| circle_invited(core, "owner", &body)));
    let one = invites(&town).remove(0);
    assert_eq!(
        (name(&one), one.from.as_str(), one.circle.record.as_ref().map(|it| it.spaces.len()), one.later, one.by_link, one.fresh),
        ("Larks", "owner", Some(2), false, false, true)
    );
    // A link to it is the same invite, and a friend cannot say that the circle a link names is another's.
    assert_eq!(town.turn(guest, |core| circle_offer(core, &link, "")).as_ref(), Some(&seed));
    let other = json!({"t": "circle", "s": seed.as_str(), "o": hex(&who("other").1), "n": "Mine"}).to_string();
    assert!(town.turn(guest, |core| circle_invited(core, "other", &other)));
    let one = invites(&town);
    let owner = one[0].circle.line.as_ref().unwrap().owner.as_str();
    assert_eq!((one.len(), owner, name(&one[0]), one[0].by_link), (1, hex(&who("owner").1).as_str(), "Larks", true));
    town.turn(guest, |core| circle_answer(core, &seed, InviteAnswer::Later));
    town.restart(guest);
    let one = invites(&town);
    assert!(one[0].later && !one[0].fresh && one[0].by_link);
    assert!(town.turn(guest, |core| circle_answer(core, &seed, InviteAnswer::Accept)));
    assert!(!town.turn(guest, |core| circle_answer(core, &seed, InviteAnswer::Accept)));
    town.wait(MINUTE);
    town.agree(&seed, &[OWNER, guest]);
    assert_eq!(invites(&town).len(), 0);
    // No more than twenty wait, the newest first.
    for n in 0..25 {
        town.turn(guest, |core| circle_offer(core, &format!("https://satellite.im/#c.{n:064}"), ""));
    }
    assert_eq!((invites(&town).len(), invites(&town)[0].circle.seed.clone()), (20, format!("{:064}", 24)));
    assert!(town.turn(guest, |core| circle_answer(core, &format!("{:064}", 24), InviteAnswer::Dismiss)));
    assert_eq!(invites(&town).len(), 19);
}

#[test]
fn a_circle_is_found_by_its_word() {
    let (mut town, seed) = Town::with_circle();
    let word = |town: &mut Town, at, word: Option<&str>| town.work(at, |core, work| circle_word(core, work, &seed, word, None));
    assert_eq!(word(&mut town, OWNER, Some("larks")).0, CircleDid::Done);
    town.wait(SECOND);
    assert_eq!(town.phones[MEMBER].record(&seed).word(), Some("larks"));
    let (did, link) = town.work(MEMBER, |core, work| circle_word_find(core, work, "larks"));
    assert_eq!((did, Circle::from_link(&link).unwrap().seed), (CircleDid::Done, seed.clone()));
    assert_eq!(town.work(MEMBER, |core, work| circle_word_find(core, work, "owls")), (CircleDid::Done, String::new()));
    // Chosen once more it stays the circle's.
    assert_eq!((word(&mut town, OWNER, Some("larks")).0, town.words.len()), (CircleDid::Done, 1));
    // Only who may change the circle, and only a word nobody has.
    assert_eq!(word(&mut town, MEMBER, Some("owls")), (CircleDid::Refused, String::new()));
    let made = town.work(ADMIN, |core, work| circle_make(core, work, larks())).1;
    let taken = town.work(ADMIN, |core, work| circle_word(core, work, &made, Some("larks"), None));
    assert_eq!(taken, (CircleDid::Refused, "taken".into()));
    // Another lets go of the one before, and it is claimed again in each run.
    assert_eq!((word(&mut town, OWNER, Some("wrens")).0, town.words.len()), (CircleDid::Done, 1));
    let asked = town.phones[OWNER].heard("ask_invite_word word-set");
    town.turn(OWNER, |core| circle_words_again(core, None));
    assert_eq!(town.phones[OWNER].heard("ask_invite_word word-set"), asked + 1);
    assert_eq!((word(&mut town, OWNER, None).0, town.words.len()), (CircleDid::Done, 0));
}

/// The move of an account to another key, as both signed it.
fn moved(old: &str, new: &str, at: i64) -> Json {
    moved_by(&who(old).0, &who(new).0, at)
}
/// The same by the secret keys of both.
fn moved_by(old: &[u8], new: &[u8], at: i64) -> Json {
    let key = |own| -> [u8; 33] { public_key(own).unwrap().try_into().unwrap() };
    let mut it = Move::unsigned(key(old), key(new), "", at).unwrap();
    it.old_signature = sign(old, &it.words_to_sign()).unwrap().try_into().unwrap();
    it.new_signature = sign(new, &it.words_to_countersign()).unwrap().try_into().unwrap();
    it.to_json()
}

impl Town {
    /// The account of a device goes on under another key.
    fn go_on(&mut self, at: usize, new: &'static str, statement: Option<&Json>) -> (CircleDid, String) {
        let old = std::mem::replace(&mut self.phones[at].who, new);
        for room in self.phones[at].rooms.values().cloned().collect::<Vec<_>>() {
            self.gone_as(at, &room, old);
        }
        let statement = statement.map(Json::to_string);
        self.works += 1;
        let work = self.works;
        self.turn(at, |core| {
            circles_sign_in(core, Some(&who(new).1), new);
            circles_go_on(core, work, &who(old).1, statement.as_deref(), vec![]);
        });
        self.wait(30 * SECOND);
        self.phones[at].done.remove(&work).unwrap()
    }
    fn gone_as(&mut self, at: usize, room: &str, who: &'static str) {
        if !self.here(room).contains(who) {
            self.others(at, room, |phone, seed, _| phone.turn(|core| circle_room_moved(core, seed, &id(who), false)));
        }
    }
}

#[test]
fn an_owner_starts_over_and_everyone_follows() {
    let (mut town, seed) = Town::with_circle();
    let statement = moved("owner", "next", town.now);
    town.say_plain(OWNER, &seed, json!({"t": "joined", "n": "@Olive", "at": town.now}), false);
    town.go(MEMBER);
    // The admin had heard of it before.
    town.turn(ADMIN, |core| moves::hear(core, &statement));
    // The person's computer is signed in to the new account by hand, as after every start over.
    town.go(DESK);
    town.phones[DESK].who = "next";
    assert_eq!(town.go_on(OWNER, "next", Some(&statement)), (CircleDid::Done, seed.clone()));
    town.restart(DESK);
    town.come(MEMBER);
    town.wait(MINUTE);
    town.agree(&seed, &ALL);
    for one in ALL {
        let phone = &town.phones[one];
        let record = phone.record(&seed);
        assert_eq!((phone.held(&seed).owner.as_str(), record.owner_id.as_str()), (hex(&who("next").1).as_str(), id("next").as_str()));
        assert!(record.banned.contains(&id("owner")) && record.is_admin(&id("admin")));
    }
    for one in [ADMIN, MEMBER] {
        let circles = &town.phones[one].device.core.circles;
        assert_eq!((circles.same(&id("owner")), circles.name_of(&seed, &id("next"))), (&*id("next"), "Olive".into()));
        assert!(circles.folded.contains(&format!("{seed}|{}", id("owner"))));
    }
    // The record is theirs now: they change it, and the key they left can not.
    assert_eq!(town.work(OWNER, |core, work| circle_look(core, work, &seed, look("Owls"))).0, CircleDid::Done);
    town.wait(SECOND);
    assert_eq!(town.phones[MEMBER].record(&seed).name, "Owls");
    // A link from before finds it still.
    town.phones.push(Phone::new("guest", "g", town.now));
    let link = Circle { owner: hex(&who("owner").1), ..town.phones[OWNER].held(&seed).clone() }.link(None);
    town.turn(4, |core| circle_join(core, &link));
    town.wait(MINUTE);
    town.agree(&seed, &[OWNER, DESK, ADMIN, MEMBER, 4]);
}

#[test]
fn a_circle_that_two_claim_stands_still_until_the_person_says_whose_it_is() {
    let (mut town, seed) = Town::with_circle();
    let before = town.phones[OWNER].held(&seed).clone();
    // Whoever has the owner's old key says that it goes on as theirs.
    let claim = |own: &[u8]| {
        let (key, old, words) = (public_key(own).unwrap(), who("owner").0, super::record::owner_move_words);
        let word = sign(&old, &words(&seed, &key)).unwrap();
        let mut draft = before.hand_over(&moved_by(&old, own, NOW), &word, &key).unwrap();
        while let Some(words) = draft.words() {
            draft.signed(&sign(own, &words).unwrap());
        }
        json!({"t": "circle", "m": draft.record().unwrap().write()})
    };
    let say = claim(&who("other").0);
    town.go_on(OWNER, "next", Some(&moved("owner", "next", town.now)));
    let hear = |town: &mut Town, say: &Json| {
        let sealed = seal(&before.key(), BOUND, say.to_string().as_bytes());
        town.turn(MEMBER, |core| circle_heard(core, &seed, &id("other"), &sealed));
        town.wait(SECOND);
    };
    hear(&mut town, &say);
    let claims = |town: &Town| town.phones[MEMBER].face.circles[&seed].line.clone().unwrap().claims;
    let (next, other) = (hex(&who("next").1), hex(&who("other").1));
    assert_eq!(claims(&town), [next.clone(), other.clone()]);
    town.work(OWNER, |core, work| circle_look(core, work, &seed, look("Owls")));
    town.wait(SECOND);
    assert_eq!(town.phones[MEMBER].record(&seed).name, "Larks");
    // It is so after a restart as well, until the person says.
    town.restart(MEMBER);
    town.wait(MINUTE);
    assert_eq!(claims(&town).len(), 2);
    assert!(!town.turn(MEMBER, |core| circle_choose_owner(core, &seed, &hex(&who("guest").1))));
    assert!(town.turn(MEMBER, |core| circle_choose_owner(core, &seed, &next)));
    town.wait(SECOND);
    let goes_on = town.phones[MEMBER].device.core.circles.moves[&id("owner")].now.clone();
    assert_eq!((claims(&town).len(), goes_on), (0, Some(id("next"))));
    town.restart(MEMBER);
    town.wait(MINUTE);
    assert_eq!(town.phones[MEMBER].record(&seed).name, "Owls");
    // The other is not heard any more.
    hear(&mut town, &say);
    assert_eq!((claims(&town).len(), town.phones[MEMBER].held(&seed).owner.clone()), (0, next));
    // Many others can say so too, and not all of them are remembered.
    (100..130).for_each(|n| hear(&mut town, &claim(&[n; 32])));
    assert_eq!(claims(&town).len(), 21);

    // Had they said it is the other, the circle were the other's.
    assert!(!town.turn(MEMBER, |core| circle_choose_owner(core, &seed, &other)));
}

#[test]
fn an_admin_who_starts_over_is_made_one_again_by_the_owner() {
    let (mut town, seed) = Town::with_circle();
    let role = NewCircleRole { id: "mods", name: "Mods", hue: "mint", rights: Rights::of(&[CircleRight::Spaces]).bits() };
    town.work(OWNER, |core, work| circle_save_role(core, work, &seed, role));
    town.work(OWNER, |core, work| circle_roles_of(core, work, &seed, &id("admin"), vec!["mods"]));
    assert_eq!(town.go_on(ADMIN, "next", Some(&moved("admin", "next", town.now))), (CircleDid::Done, seed.clone()));
    town.wait(MINUTE);
    town.agree(&seed, &ALL);
    let record = town.phones[MEMBER].record(&seed);
    assert!(record.banned.contains(&id("admin")) && !record.is_admin(&id("next")));
    let asks = town.phones[OWNER].face.rest.clone().unwrap().asks.unwrap();
    assert_eq!((asks.len(), asks[0].old.as_str(), asks[0].now.as_str(), asks[0].name.as_str()), (1, &*id("admin"), &*id("next"), "admin"));
    town.restart(OWNER);
    let yes = |core: &mut Core, work| circle_admin_again(core, work, &seed, &id("admin"), &id("next"), true);
    assert_eq!(town.work(OWNER, yes).0, CircleDid::Done);
    town.wait(MINUTE);
    town.agree(&seed, &ALL);
    assert!(town.phones[MEMBER].record(&seed).is_admin(&id("next")));
    assert_eq!(town.phones[OWNER].face.rest.clone().unwrap().asks.unwrap().len(), 0);
    assert_eq!(town.work(OWNER, yes).0, CircleDid::Refused);
}

#[test]
fn what_was_asked_of_one_account_is_not_said_as_another() {
    let (mut town, seed) = Town::with_circle();
    town.go(ADMIN);
    town.phones[ADMIN].signs = false;
    town.turn(ADMIN, |core| circles_quantum(core, false));
    town.come(ADMIN);
    // The words are still to be signed as the person signs in to another account.
    let asked = std::mem::take(&mut town.phones[ADMIN].unsigned);
    assert_eq!(asked.len(), 1);
    town.phones[ADMIN].signs = true;
    town.go(ADMIN);
    (town.phones[ADMIN].who, town.phones[ADMIN].on) = ("next", true);
    town.turn(ADMIN, |core| circles_sign_in(core, Some(&who("next").1), "next"));
    let made = |town: &Town| town.phones[ADMIN].device.core.circles.rooms[&seed].inbox.clone().unwrap();
    assert_eq!(made(&town).get_str("k"), Some(&*hex(&who("next").1)));
    let before = made(&town);
    town.phones[ADMIN].unsigned = asked;
    town.sign_now(ADMIN);
    assert_eq!(made(&town).to_string(), before.to_string());
}

#[test]
fn a_new_key_for_a_device_is_known_by_the_one_before() {
    let (mut town, seed) = Town::with_circle();
    assert_eq!(town.go_on(MEMBER, "next", None), (CircleDid::Done, seed.clone()));
    // An owner's old key makes the new one an admin's, for it stays the owner's.
    assert_eq!(town.go_on(DESK, "keeper", None), (CircleDid::Done, seed.clone()));
    town.wait(MINUTE);
    town.agree(&seed, &ALL);
    for one in [OWNER, ADMIN] {
        let circles = &town.phones[one].device.core.circles;
        assert_eq!(circles.same(&id("member")), id("next"));
    }
    let record = town.phones[MEMBER].record(&seed);
    assert!(record.is_admin(&id("keeper")) && record.owner_id == id("owner"));
}

fn own_relay(relay: &str) -> OwnRelay<'_> {
    OwnRelay { relay, hub: "wss://box.test/hub", direct: None, disk: 5, up: 6, down: 7 }
}

#[test]
fn the_relays_of_a_circle_are_offered_granted_and_ended() {
    let (mut town, seed) = Town::with_circle();
    let relay = "5".repeat(32);
    let host = |town: &mut Town, at, chosen| town.work(at, |core, work| circle_host_relay(core, work, &seed, own_relay(&relay), chosen)).0;
    let state = |town: &Town, at: usize| {
        town.phones[at].face.circles[&seed]
            .relays
            .as_ref()
            .unwrap()
            .first()
            .map(|it| (it.state, it.offer.is_some(), it.grant.as_ref().map(|it| it.until)))
    };
    use super::relays::CircleRelayState::{Accepted, Declined, Offered, Withdrawn};
    assert_eq!(
        (host(&mut town, MEMBER, false), host(&mut town, MEMBER, true), host(&mut town, MEMBER, true)),
        (CircleDid::Same, CircleDid::Done, CircleDid::Same)
    );
    assert_eq!(state(&town, OWNER), Some((Offered, true, None)));
    let answer = |town: &mut Town, at, yes| town.work(at, |core, work| circle_answer_relay(core, work, &seed, &relay, yes)).0;
    assert_eq!((answer(&mut town, MEMBER, true), answer(&mut town, ADMIN, true)), (CircleDid::Refused, CircleDid::Done));
    let until = |town: &Town, at| state(town, at).and_then(|it| it.2).unwrap();
    let first = until(&town, DESK);
    assert_eq!(state(&town, DESK).unwrap().0, Accepted);
    // It is in use for as long as whoever granted it may grant one.
    for (on, now) in [(false, Offered), (true, Accepted)] {
        town.work(OWNER, |core, work| circle_admin(core, work, &seed, &id("admin"), on));
        assert_eq!(state(&town, MEMBER).unwrap().0, now);
    }
    // Whoever granted it does so again well before it is over, and who comes later hears of it.
    town.go(MEMBER);
    town.keeps = false;
    town.wait(65 * DAY);
    assert!(until(&town, OWNER) > first);
    town.come(MEMBER);
    town.wait(MINUTE);
    assert_eq!(until(&town, MEMBER), until(&town, OWNER));
    town.restart(DESK);
    town.wait(MINUTE);
    assert_eq!(until(&town, DESK), until(&town, OWNER));
    // Its host takes it back, or an admin ends it.
    assert_eq!((host(&mut town, MEMBER, false), state(&town, ADMIN).unwrap().0), (CircleDid::Done, Withdrawn));
    town.wait(MINUTE);
    assert_eq!(
        (host(&mut town, MEMBER, true), answer(&mut town, OWNER, false), state(&town, MEMBER).unwrap().0),
        (CircleDid::Done, CircleDid::Done, Withdrawn)
    );
    assert!(town.phones[MEMBER].face.circles[&seed].relays.as_ref().unwrap()[0].ended_by_circle && host(&mut town, MEMBER, true) == CircleDid::Same);
    let another = OwnRelay { relay: &"4".repeat(32), ..own_relay(&relay) };
    town.work(MEMBER, |core, work| circle_host_relay(core, work, &seed, another, true));
    town.work(OWNER, |core, work| circle_answer_relay(core, work, &seed, &"4".repeat(32), false));
    assert_eq!(state(&town, MEMBER).unwrap().0, Declined);
    let odd = OwnRelay { hub: "file:///etc", ..own_relay(&relay) };
    assert_eq!(town.work(OWNER, |core, work| circle_host_relay(core, work, &seed, odd, true)).0, CircleDid::Refused);
    // The card that says a relay is one's own is made once.
    let card = town.work(MEMBER, |core, work| circle_keeper_card(core, work, &relay, None));
    assert_eq!((card.0, town.work(MEMBER, |core, work| circle_keeper_card(core, work, &relay, Some(&card.1))).0), (CircleDid::Done, CircleDid::Same));
}

#[test]
fn a_blend_goes_through_the_records_of_its_circles() {
    let (mut town, seed) = Town::with_circle();
    let space = town.phones[OWNER].record(&seed).ordered()[0].seed.clone();
    let host = |town: &Town, one: usize| town.phones[one].record(&seed).space(&space).unwrap().host();
    assert_eq!(town.work(OWNER, |core, work| circle_blend(core, work, &seed, &space, true)).0, CircleDid::Done);
    let (did, link) = town.work(ADMIN, |core, work| circle_blend_invite(core, work, &seed, &space, "Wrens"));
    town.wait(SECOND);
    assert_eq!((did, host(&town, MEMBER).unwrap().circles[0].to.as_str()), (CircleDid::Done, "Wrens"));

    // The person has both circles, so the host hears of the guest at once.
    let wrens = town.work(OWNER, |core, work| circle_make(core, work, NewCircle { name: "Wrens", ..larks() })).1;
    assert_eq!(town.work(OWNER, |core, work| circle_blend_join(core, work, &wrens, &link, None)).0, CircleDid::Done);
    assert_eq!(town.work(OWNER, |core, work| circle_blend_join(core, work, &wrens, "https://satellite.im/", None)).0, CircleDid::Refused);
    town.wait(SECOND);
    let one = host(&town, MEMBER).unwrap().circles.remove(0);
    assert_eq!((one.name.as_str(), one.is_waiting()), ("Wrens", false));

    // One that is someone else's says it in the space's room.
    let link = town.work(OWNER, |core, work| circle_blend_invite(core, work, &seed, &space, "Owls")).1;
    let owls = town.work(MEMBER, |core, work| circle_make(core, work, NewCircle { name: "Owls", ..larks() })).1;
    assert_eq!(town.work(MEMBER, |core, work| circle_blend_join(core, work, &owls, &link, None)).0, CircleDid::Done);
    let record = town.phones[MEMBER].record(&owls).clone();
    let (space_there, guest) = (record.space(&space).unwrap(), record.space(&space).unwrap().guest().unwrap());
    let say = |what: &str| {
        let body = super::blend::greeting(&record);
        let signature = sign(&who("member").0, super::blend::guest_words(what, &space, &guest.id(), &body).as_bytes()).unwrap();
        let said = super::blend::seal_said(&record, space_there, what, body, &who("member").1, &signature, &[5; 12]).unwrap();
        said.get_str("b").unwrap().to_owned()
    };
    let names = |town: &Town| host(town, ADMIN).unwrap().circles.iter().map(|one| one.name.clone()).collect::<Vec<_>>();
    town.turn(OWNER, |core| circle_blend_heard(core, &space, &guest.id(), "bye", &say("hi")));
    town.turn(OWNER, |core| circle_blend_heard(core, &space, &guest.id(), "hi", &say("hi")));
    assert_eq!(names(&town), ["Wrens", "Owls"]);
    let key = host(&town, OWNER).unwrap().key;
    town.turn(ADMIN, |core| circle_blend_heard(core, &space, &guest.id(), "bye", &say("bye")));
    assert_eq!(names(&town), ["Wrens"]);
    assert_ne!(host(&town, OWNER).unwrap().key, key, "who goes takes no key along");

    // An invite nobody took up in time is let go of, and a space that is taken away ends its blend first.
    let (_, link) = town.work(OWNER, |core, work| circle_blend_invite(core, work, &seed, &space, "Finches"));
    let id_there = super::links::Invite::from_link(&link).map(|_| host(&town, OWNER).unwrap().circles[1].id()).unwrap();
    assert_eq!(town.work(OWNER, |core, work| circle_blend_remove(core, work, &seed, &space, &id_there, true)).0, CircleDid::Done);
    town.work(OWNER, |core, work| circle_blend_invite(core, work, &seed, &space, "Finches"));
    town.turn(OWNER, |core| circle_blend_sweep(core, &seed, &space));
    assert_eq!(host(&town, OWNER).unwrap().circles.len(), 2);
    town.wait(8 * DAY);
    town.turn(OWNER, |core| circle_blend_sweep(core, &seed, &space));
    assert_eq!(names(&town), ["Wrens"]);
    assert_eq!(town.work(OWNER, |core, work| circle_remove_space(core, work, &seed, &space)).0, CircleDid::Done);
    town.wait(SECOND);
    assert!(town.phones[MEMBER].record(&seed).space(&space).is_none());
}

/// A circle that costs something, for the tests of what is paid: its seed, and what a member's device keeps of it.
pub fn paid_circle() -> (String, String) {
    let (mut town, seed) = Town::with_circle();
    let terms = super::record_tests::at(&super::record_tests::RECORDED, &["pay", "terms"]).to_string();
    assert_eq!(town.work(OWNER, |core, work| circle_pay(core, work, &seed, Some(&terms))).0, CircleDid::Done);
    town.wait(MINUTE);
    (seed, town.phones[MEMBER].device.kept("circles").into())
}

#[test]
fn a_paid_circles_keys_go_to_those_who_paid() {
    let (mut town, seed) = Town::with_circle();
    let terms = super::record_tests::at(&super::record_tests::RECORDED, &["pay", "terms"]).to_string();
    assert_eq!(town.work(ADMIN, |core, work| circle_pay(core, work, &seed, Some(&terms))).0, CircleDid::Refused);
    assert_eq!(town.work(OWNER, |core, work| circle_pay(core, work, &seed, Some("{}"))).0, CircleDid::Refused);
    assert_eq!(town.work(OWNER, |core, work| circle_pay(core, work, &seed, Some(&terms))).0, CircleDid::Done);
    town.wait(MINUTE);
    // It is another key from then on, which nobody has who has not paid.
    assert_eq!((town.phones[ADMIN].key(&seed), town.phones[MEMBER].key(&seed)), (1, 0));
    assert!(town.phones[MEMBER].face.circles[&seed].line.as_ref().unwrap().lacking);
    town.turn(MEMBER, |core| circle_ask_key(core, &seed, true));
    assert!(town.phones[OWNER].told.contains(&format!("chain_ask {}", id("member"))));
    assert_eq!(town.phones[MEMBER].key(&seed), 0);
    town.paid.insert(id("member"), town.now / 1000 + 30 * 86400);
    town.wait(5 * MINUTE);
    town.turn(MEMBER, |core| circle_ask_key(core, &seed, true));
    town.wait(MINUTE);
    town.agree(&seed, &ALL);
    // Within the hour after their time ran out the circle has another key.
    town.wait(30 * DAY - 10 * MINUTE);
    let key = town.phones[MEMBER].key(&seed);
    town.agree(&seed, &ALL);
    town.wait(2 * HOUR);
    let next = town.phones[OWNER].key(&seed);
    assert!(next > key && town.phones[MEMBER].key(&seed) == key);
    // Let in for nothing they have it, and with their word taken back they do not.
    assert_eq!(town.work(OWNER, |core, work| circle_comped(core, work, &seed, &id("member"), true)).0, CircleDid::Done);
    town.turn(MEMBER, |core| circle_ask_key(core, &seed, true));
    town.wait(MINUTE);
    town.agree(&seed, &ALL);
    assert_eq!(town.work(OWNER, |core, work| circle_comped(core, work, &seed, &id("member"), false)).0, CircleDid::Done);
    town.wait(MINUTE);
    assert_eq!((town.phones[OWNER].key(&seed), town.phones[MEMBER].key(&seed)), (next + 1, next));
    // Nobody looks up what a stranger or someone who is out has paid.
    let asks = town.raw.iter().rfind(|said| said.get_str("t") == Some("k?")).cloned().unwrap();
    let looked_up = |town: &mut Town, id: &str| {
        // What the chain said is good for five minutes.
        town.wait(5 * MINUTE);
        let sealed = seal(&town.phones[ADMIN].held(&seed).key(), BOUND, asks.to_string().as_bytes());
        let before = town.phones[ADMIN].heard("chain_ask");
        town.turn(ADMIN, |core| circle_heard(core, &seed, id, &sealed));
        town.phones[ADMIN].heard("chain_ask") > before
    };
    assert!(looked_up(&mut town, &id("member")));
    assert_eq!(town.work(OWNER, |core, work| circle_member(core, work, &seed, &id("member"), MemberStep::Ban)).0, CircleDid::Done);
    assert!(!looked_up(&mut town, &id("member")));
}

#[test]
fn a_key_is_changed_in_its_time_by_one_device_alone() {
    let (mut town, seed) = Town::with_circle();
    town.work(OWNER, |core, work| circle_new_key(core, work, &seed));
    town.wait(DAY);
    town.said();
    for _ in 0..40 {
        town.turn(MEMBER, |core| circle_said(core, &seed));
        town.turn(ADMIN, |core| circle_said(core, &seed));
        town.wait(DAY);
    }
    town.agree(&seed, &ALL);
    let key = town.phones[OWNER].key(&seed);
    let made: Vec<_> = town.said().into_iter().filter(|(_, kind)| kind == "rk+").collect();
    assert!((2..=6).contains(&key) && made.len() as u32 == key - 1, "{key} {made:?}");
    assert_eq!(town.work(MEMBER, |core, work| circle_new_key(core, work, &seed)).0, CircleDid::Refused);
    // One that was made by an admin is no good once they are none.
    let admin = |town: &mut Town, on| assert_eq!(town.work(OWNER, |core, work| circle_admin(core, work, &seed, &id("admin"), on)).0, CircleDid::Done);
    town.work(ADMIN, |core, work| circle_new_key(core, work, &seed));
    admin(&mut town, false);
    town.agree(&seed, &ALL);
    assert_eq!(town.phones[OWNER].key(&seed), key + 2);
    admin(&mut town, true);
    admin(&mut town, false);
    assert_eq!(town.phones[OWNER].key(&seed), key + 2);
}

#[test]
fn a_space_on_the_web_is_sealed_with_a_key_of_the_circles_own() {
    let (mut town, seed) = Town::with_circle();
    let space = town.phones[OWNER].record(&seed).ordered()[0].seed.clone();
    let (did, fresh) = town.work(OWNER, |core, work| circle_web(core, work, &seed, &space, true));
    town.wait(MINUTE);
    let web = |town: &Town| town.phones[MEMBER].face.circles[&seed].record.clone().unwrap().spaces[0].clone();
    assert!(did == CircleDid::Done && web(&town).web.is_some_and(|at| at > 0) && town.phones[MEMBER].key(&seed) == 1);
    assert!(web(&town).rest.contains(&fresh) || web(&town).seed == fresh, "{}", web(&town).rest);
    let now = web(&town).seed;
    assert_eq!(town.work(OWNER, |core, work| circle_web(core, work, &seed, &now, false)).0, CircleDid::Done);
    town.wait(SECOND);
    assert!(web(&town).web.is_none_or(|at| at == 0));
}

#[test]
fn someone_who_asks_for_the_key_before_they_are_known_has_it_once_they_are() {
    let (mut town, seed) = Town::with_circle();
    town.work(OWNER, |core, work| circle_new_key(core, work, &seed));
    town.go(MEMBER);
    town.keeps = false;
    town.phones.push(Phone::new("guest", "g", town.now));
    let (guest, link) = (town.phones.len() - 1, town.phones[OWNER].held(&seed).link(None));
    town.raw.clear();
    town.turn(guest, |core| circle_join(core, &link));
    town.wait(MINUTE);
    let said = |kind: &str| town.raw.iter().find(|it| it.get_str("t") == Some(kind)).cloned().unwrap();
    let (asks, joined) = (said("k?"), said("joined"));
    // The one who was away has everyone else gone now.
    [OWNER, DESK, ADMIN].into_iter().for_each(|one| town.go(one));
    town.come(MEMBER);
    town.wait(MINUTE);
    town.said();
    town.say_plain(guest, &seed, asks.clone(), false);
    town.wait(MINUTE);
    assert_eq!(town.said(), [("guest", "k?".into())]);
    town.say_plain(guest, &seed, joined, false);
    town.wait(MINUTE);
    assert_eq!(town.said()[..2], [("guest", "joined".into()), ("member", "kb".into())]);
    let handed = |it: &Json| Some(it.get("x")?.list()?.iter().any(|one| one.get_str("i") == Some(&id("guest"))));
    assert!(town.raw.iter().rev().take(2).any(|it| handed(it) == Some(true)));
    // Asked over and over, it is handed out again, and once.
    town.wait(MINUTE);
    town.said();
    for _ in 0..4 {
        town.say_plain(guest, &seed, asks.clone(), false);
        town.wait(SECOND);
    }
    assert_eq!(town.said().iter().filter(|(_, kind)| kind == "kb").count(), 1);
}

#[test]
fn what_waits_for_a_key_is_said_and_read_once_it_is_there() {
    let (mut town, seed) = Town::with_circle();
    let key = town.phones[OWNER].held(&seed).key();
    for one in [OWNER, MEMBER] {
        town.turn(one, |core| circle_people(core, &seed, vec![SeenPerson { id: &id("guest"), name: "Guest" }], true));
    }
    // Someone says with an old key of theirs that they are someone new.
    let was = |old: &str| {
        let signature = sign(&who(old).0, &super::room::was_words(&seed, &id("next"))).unwrap();
        json!({"t": "was", "k": hex(&who(old).1), "sig": hex(&signature)}).to_string()
    };
    town.work(OWNER, |core, work| circle_new_key(core, work, &seed));
    town.wait(HOUR);
    let keys = |town: &Town| CircleKeys::read(town.phones[OWNER].keys.as_ref().unwrap(), "", town.now).unwrap();
    let sealed = keys(&town).seal(&seed, &key, super::keys::Purpose::Circle, was("guest").as_bytes()).unwrap();
    let same = |town: &Town, at: usize| town.phones[at].device.core.circles.same(&id("guest")).to_owned();
    // Under the key that everyone with the link has it counts no more.
    town.turn(OWNER, |core| circle_heard(core, &seed, &id("next"), &seal(&key, BOUND, was("guest").as_bytes())));
    assert_eq!(same(&town, OWNER), id("guest"));

    [OWNER, DESK, ADMIN, MEMBER].into_iter().for_each(|one| town.go(one));
    town.phones[MEMBER].keys = Some(String::new());
    town.restart(MEMBER);
    town.wait(MINUTE);
    town.said();
    for n in 0..120 {
        town.turn(MEMBER, |core| super::room::say(core, &seed, &json!({"t": "hello", "n": n}), false));
    }
    town.turn(MEMBER, |core| circle_heard(core, &seed, &id("next"), &sealed));
    let waits = |town: &Town| !town.phones[MEMBER].device.core.circles.rooms[&seed].waiting.is_empty();
    assert!(waits(&town) && same(&town, MEMBER) == id("guest") && town.said().iter().all(|(_, kind)| kind == "k?"));
    town.come(OWNER);
    town.turn(MEMBER, |core| circle_ask_key(core, &seed, true));
    town.wait(MINUTE);
    assert_eq!((waits(&town), same(&town, MEMBER)), (false, id("next")));
    assert_eq!(town.said().iter().filter(|said| **said == ("member", "sealed".into())).count(), 100);
}

#[test]
fn what_is_changed_while_away_is_said_on_coming_back() {
    let (mut town, seed) = Town::with_circle();
    town.go(OWNER);
    assert_eq!(town.work(OWNER, |core, work| circle_look(core, work, &seed, look("Owls"))).0, CircleDid::Done);
    town.wait(HOUR);
    assert_eq!(town.phones[MEMBER].record(&seed).name, "Larks");
    town.come(OWNER);
    town.wait(MINUTE);
    town.agree(&seed, &ALL);
    assert_eq!(town.phones[MEMBER].record(&seed).name, "Owls");
}

#[test]
fn an_account_that_two_go_on_from_is_handed_no_key() {
    let (mut town, seed) = Town::with_circle();
    town.work(OWNER, |core, work| circle_new_key(core, work, &seed));
    town.wait(MINUTE);
    for one in [OWNER, DESK, ADMIN] {
        town.turn(one, |core| circles_moved(core, [(id("member"), Moved { now: None, contested: true })].into()));
    }
    town.phones[MEMBER].keys = Some(String::new());
    town.restart(MEMBER);
    town.wait(MINUTE);
    assert_eq!(town.phones[MEMBER].key(&seed), 0);
    for one in [OWNER, DESK, ADMIN] {
        town.turn(one, |core| circles_moved(core, BTreeMap::new()));
    }
    town.turn(MEMBER, |core| circle_ask_key(core, &seed, true));
    town.wait(MINUTE);
    town.agree(&seed, &ALL);
}

#[test]
fn what_is_remembered_has_an_end() {
    let (mut town, seed) = Town::with_circle();
    let names: Vec<String> = (0..500).map(|n| format!("{n:064}")).collect();
    let left = names.iter().zip(1..).map(|(seed, at)| CircleLeftAt { seed, at }).collect();
    town.turn(MEMBER, |core| circles_stand(core, left, vec![]));
    let key = town.phones[MEMBER].held(&seed).key();
    for (at, name) in (NOW..).zip(&names) {
        let joined = json!({"t": "joined", "n": "x", "at": at});
        town.turn(MEMBER, |core| circle_heard(core, &seed, &name[32..], &seal(&key, BOUND, joined.to_string().as_bytes())));
    }
    town.wait(MINUTE);
    // Who came in some days ago is no news, though this device was there before them.
    town.wait(20 * DAY);
    let told = town.phones[MEMBER].heard("joined");
    for (days, more) in [(4, 0), (2, 1)] {
        let sealed = seal(&key, BOUND, json!({"t": "joined", "n": "x", "at": town.now - days * DAY}).to_string().as_bytes());
        town.turn(MEMBER, |core| circle_heard(core, &seed, &format!("{days:032}ab")[2..], &sealed));
        assert_eq!(town.phones[MEMBER].heard("joined"), told + more);
    }
    // Someone who was never there after all is forgotten, and nobody who said they came in.
    town.turn(MEMBER, |core| circle_people(core, &seed, vec![SeenPerson { id: "nobody", name: "x" }], true));
    town.turn(MEMBER, |core| circle_forget_people(core, &seed, vec!["nobody", &names[499][32..]]));
    let circles = &town.phones[MEMBER].device.core.circles;
    let people = &circles.people[&seed];
    assert!(!people.seen.contains_key("nobody") && people.seen.contains_key(&names[499][32..]));
    assert_eq!((circles.left.len(), circles.gone.len(), people.joins.len(), people.last_join.len(), people.notes.len()), (400, 300, 400, 400, 200));
    assert!(!circles.left.contains_key(&names[0]) && circles.gone.last() == names.last() && people.joins.contains_key(&names[499][32..]));
}

#[test]
fn two_keys_made_at_once_become_one() {
    let (mut town, seed) = Town::with_circle();
    for round in 1..=8 {
        for one in [OWNER, ADMIN] {
            town.phones[one].signs = false;
            town.turn(one, |core| circle_new_key(core, 900 + round, &seed));
        }
        for one in [OWNER, ADMIN] {
            town.phones[one].signs = true;
            town.sign_now(one);
        }
        let made = town.said().iter().filter(|(_, kind)| kind == "rk+").count();
        town.wait(MINUTE);
        town.agree(&seed, &ALL);
        assert_eq!((made, town.phones[OWNER].key(&seed)), (2, 2 * round));
        town.said();
    }
}

#[test]
fn everything_said_is_asked_for_again() {
    let (mut town, seed) = Town::with_circle();
    town.turn(MEMBER, |core| circle_again(core, 900, &seed));
    town.wait(MINUTE);
    let phone = &town.phones[MEMBER];
    assert_eq!((phone.done.get(&900).map(|it| it.0), phone.heard("room_again")), (Some(CircleDid::Done), 1));
    town.go(MEMBER);
    assert_eq!(town.work(MEMBER, |core, work| circle_again(core, work, &seed)).0, CircleDid::Refused);
    // How keys may be handed to it is the person's to choose.
    let quantum = |town: &Town| town.raw.iter().rev().find(|it| it.get_str("t") == Some("ik")).unwrap().get("q").is_some();
    assert!(quantum(&town));
    town.turn(MEMBER, |core| circles_quantum(core, false));
    town.come(MEMBER);
    assert!(!quantum(&town));
    // Told to, a device forgets the keys, and is asked to keep that. It is handed them again if it asks.
    town.work(OWNER, |core, work| circle_new_key(core, work, &seed));
    town.wait(MINUTE);
    town.turn(MEMBER, circles_forget_keys);
    assert!(town.phones[MEMBER].key(&seed) == 0 && !town.phones[MEMBER].keys.as_ref().unwrap().contains(&seed));
    town.turn(MEMBER, |core| circle_ask_key(core, &seed, true));
    town.wait(MINUTE);
    town.agree(&seed, &ALL);
}

#[test]
fn what_an_admin_asks_for_is_in_everyones_record() {
    let (mut town, seed) = Town::with_circle();
    macro_rules! ask {
        ($turn:ident $(, $given:expr)*) => {{
            let (did, said) = town.work(OWNER, |core, work| $turn(core, work, &seed $(, $given)*));
            assert_eq!(did, CircleDid::Done, stringify!($turn));
            town.wait(SECOND);
            said
        }};
    }
    let member = id("member");
    let role = |id, name, rights| NewCircleRole { id, name, hue: "mint", rights };
    let hall = town.phones[OWNER].record(&seed).ordered()[0].seed.clone();
    let den = ask!(circle_add_space, space("Den"));
    let attic = ask!(circle_add_space, space("Attic"));
    ask!(circle_edit_space, &den, Some("Cellar"), None, Some("House"));
    ask!(circle_slow_mode, &den, 30);
    ask!(circle_writers, &attic, SpaceWriters::Agents);
    ask!(circle_move_space, &attic, 0);
    ask!(circle_add_grouping, "Garden");
    ask!(circle_rename_grouping, "Garden", "Yard");
    ask!(circle_place_space, &attic, Some("Yard"), None);
    ask!(circle_move_grouping, "Yard", 0);
    ask!(circle_save_role, role("0123456789ab", "Reader", Rights::of(&[CircleRight::Write]).bits()));
    ask!(circle_save_role, role("0123456789cd", "Keeper", Rights::of(&[CircleRight::Files]).bits()));
    ask!(circle_move_role, "0123456789cd", 0);
    ask!(circle_step_role, vec![&*member], RoleStep::Add, "0123456789ab");
    ask!(circle_except, &den, "@", CircleRight::Write, Some(false));
    ask!(circle_everyone, Rights::of(&[CircleRight::Write, CircleRight::Voice]).bits());
    ask!(circle_direct, &member, &hall, CircleRight::Files, true);
    ask!(circle_plugin, "uplink.polls", true, r#"{"size":3}"#);
    ask!(circle_automod, r#"{"on":true}"#);
    ask!(circle_welcome, "Hello", Some(&den));
    ask!(circle_greet_space, Some(&attic));
    ask!(circle_system_space, Some(&hall));

    town.agree(&seed, &ALL);
    let record = town.phones[MEMBER].record(&seed);
    let (cellar, attic_now) = (record.space(&den).unwrap(), record.space(&attic).unwrap());
    assert_eq!((&*cellar.name, cellar.grouping.as_deref(), attic_now.grouping.as_deref()), ("Cellar", Some("House"), Some("Yard")));
    assert_eq!((cellar.writers(), attic_now.writers()), (SpaceWriters::Both, SpaceWriters::Agents));
    assert_eq!(record.groupings().iter().position(|it| it == "Yard"), Some(0));
    assert_eq!(record.roles.iter().map(|role| &*role.name).collect::<Vec<_>>(), ["Keeper", "Reader"]);
    let may = |space: &str, right| record.may(&member, Some(space), right);
    assert_eq!((may(&den, CircleRight::Write), may(&den, CircleRight::Voice), may(&hall, CircleRight::Files)), (false, true, true));
    assert_eq!((record.plugin_on("uplink.polls"), record.everyone().has(CircleRight::Files)), (Some(true), false));
    let kept = record.write().to_string();
    assert!(["Hello", "size", "Cellar"].iter().all(|word| kept.contains(word)), "{kept}");
    // What can be done with a role for someone is what the same rule lets through.
    let owner = id("owner");
    let steps: Vec<_> = circle_steps(&kept, &owner, vec![&member, &owner]).into_iter().map(|it| (it.step, it.role, it.ids)).collect();
    let step = |step, role: &str| (step, role.to_owned(), vec![member.clone()]);
    assert_eq!(
        steps,
        [(RoleStep::Add, "0123456789cd"), (RoleStep::Remove, "0123456789ab"), (RoleStep::Promote, "0123456789cd"), (RoleStep::Demote, "@")]
            .map(|(a, b)| step(a, b))
    );
    assert_eq!(circle_steps(&kept, &member, vec![&owner]), []);
    let after = circle_after_step(&kept, &owner, vec![&member], RoleStep::Promote, "0123456789cd").unwrap();
    let stand = after.stands.iter().find(|stand| stand.ids == [member.clone()]).unwrap();
    assert_eq!((stand.roles.as_slice(), after.signed), (&["0123456789cd".to_owned()][..], false));
    assert_eq!(circle_after_step(&kept, &member, vec![&member], RoleStep::Promote, "0123456789cd"), None);
    let gives = circle_gives(&kept, &owner, &member);
    let hall_at = record.ordered().iter().position(|space| space.seed == hall).unwrap();
    assert_eq!((gives.len(), gives[hall_at].take), (record.spaces.len(), Rights::of(&[CircleRight::Files]).bits()));
    let after = circle_after_direct(&kept, &owner, &member, &hall, CircleRight::Files, false).unwrap();
    assert!(after.stands.iter().all(|stand| stand.direct.iter().all(|given| *given == 0)));

    ask!(circle_clear_exceptions, &den, "@");
    ask!(circle_delete_role, "0123456789cd");
    ask!(circle_roles_of, &member, vec![]);
    ask!(circle_remove_grouping, "House");
    ask!(circle_read_only, &den, true);
    ask!(circle_edit_space, &attic, None, Some(SpaceKind::Voice), None);
    ask!(circle_admins_only, &attic, true);
    let record = town.phones[MEMBER].record(&seed);
    assert_eq!((record.roles.len(), record.roles_of(&member).count(), record.space(&den).unwrap().grouping.is_none()), (1, 0, true));
    assert!(record.space(&den).unwrap().read_only() && record.space(&attic).unwrap().admins_only());
}

/// Whatever someone says in the room, sealed as each member and each stranger with the link can, and whatever else comes from
/// outside or was kept: nothing goes wrong, no more is held than is allowed, and the circle goes on as before.
#[test]
fn nothing_that_is_said_upsets_a_circle() {
    let (mut town, seed) = Town::with_circle();
    town.phones[MEMBER].old = true;
    town.turn(OWNER, |core| circle_host_relay(core, 901, &seed, own_relay(&"a".repeat(32)), true));
    town.turn(OWNER, |core| circle_ask_key(core, &seed, true));
    town.phones[MEMBER].old = false;
    town.go(MEMBER);
    town.wait(MINUTE);
    town.work(OWNER, |core, work| circle_member(core, work, &seed, &id("guest"), MemberStep::Ban));
    town.wait(MINUTE);
    let statement = moved("admin", "next", NOW).to_string();
    let was = json!({"t": "was", "mv": Json::read(&statement).unwrap()});
    let said: Vec<Json> = std::mem::take(&mut town.raw).into_iter().chain([was]).collect();
    let kinds: BTreeSet<&str> = said.iter().filter_map(|it| it.get("t")?.str()).collect();
    assert!(
        ["circle", "ik", "joined", "k?", "kb", "relay-grant", "relay-offer", "rk", "sync?", "was"].iter().all(|kind| kinds.contains(kind)),
        "{kinds:?}"
    );

    town.come(MEMBER);
    town.wait(MINUTE);
    let mut dice = Dice(11);
    let whole = town.phones[MEMBER].record(&seed).write();
    let key = town.phones[MEMBER].held(&seed).key();
    let ids: Vec<String> = WHO.iter().map(|name| id(name)).chain(["".into(), "x".into(), "0".repeat(32)]).collect();
    for n in 0..4_000 {
        let one = &said[dice.roll(said.len())];
        let what = dice.bent(one).to_string();
        let from = &ids[dice.roll(ids.len())];
        let phone = &mut town.phones[MEMBER];
        let sealed = match dice.roll(8) {
            0..5 => seal(&key, BOUND, what.as_bytes()),
            5 => what.into_bytes(),
            _ => phone.device.core.circles.keys.as_ref().unwrap().seal(&seed, &key, super::keys::Purpose::Circle, what.as_bytes()).unwrap(),
        };
        let cut = if dice.roll(20) == 0 { dice.roll(sealed.len()) } else { sealed.len() };
        phone.turn(|core| circle_heard(core, &seed, from, &sealed[..cut]));
        if n % 50 == 0 {
            town.wait(SECOND * dice.roll(100) as i64);
        }
        // Something real that puts them out may be among it.
        assert!(town.phones[MEMBER].has(&seed));
    }
    assert_eq!(town.phones[MEMBER].record(&seed).write(), whole);
    let held = town.phones[MEMBER].device.core.circles.written(Part::Seen);
    assert!(held.len() < 100_000, "{}", held.len());
    town.work(OWNER, |core, work| circle_look(core, work, &seed, look("Owls")));
    town.wait(MINUTE);
    town.agree(&seed, &ALL);

    // What the account's other devices, its friends and the paired computer say.
    let pair = Json::read(&town.turn(OWNER, circles_for_pair)).unwrap();
    let invite = Json::read(&town.turn(OWNER, |core| circle_invite(core, &seed, "olive")).unwrap()).unwrap();
    let circle = pair.get("circles").and_then(Json::list).unwrap()[0].clone();
    let texts: Vec<(&str, String)> = PARTS.iter().map(|name| (*name, town.phones[OWNER].device.kept(name).to_owned())).collect();
    let keys = Json::read(town.phones[OWNER].keys.as_ref().unwrap()).unwrap();
    for n in 0..600 {
        // Each with what was kept bent too, and the keys.
        let kept: Vec<(&str, String)> = texts
            .iter()
            .map(|(name, text)| {
                let text = Json::read(text).map_or(String::new(), |it| dice.bent(&it).to_string());
                (*name, if dice.roll(20) == 0 { text.chars().take(dice.roll(text.len())).collect() } else { text })
            })
            .collect();
        let mut device = Device::new(kept.iter().map(|(name, text)| (*name, text.as_str())));
        device.now = NOW + n;
        let keys = dice.bent(&keys).to_string();
        device.turn(|core| circles_begin(core, Some(&keys), "", true));
        device.turn(|core| circles_sign_in(core, Some(&who("owner").1), "Olive"));
        let op = ["circle", "circle-join", "circle-forget"][dice.roll(3)];
        let (says, has) = (dice.bent(&json!({"op": op, "c": circle.clone(), "s": seed.as_str()})), dice.bent(&pair));
        device.turn(|core| circles_pair_says(core, &says.to_string()));
        device.turn(|core| circles_pair_has(core, &has.to_string()));
        device.turn(|core| circles_shared(core, &dice.bent(&json!([circle.clone()])).to_string()));
        device.turn(|core| circle_invited(core, "guest", &dice.bent(&invite).to_string()));
        device.turn(|core| circle_blend_heard(core, &seed, "x", "hi", &says.to_string()));
        for seed in device.core.circles.seeds() {
            device.turn(|core| circle_room_in(core, &seed, vec![&*ids[0]]));
            device.turn(|core| circle_heard(core, &seed, &ids[0], b"x"));
        }
        device.wait(DAY, |_| ());
    }
}

/// The same for a moment in time that may be told a little earlier or later.
fn same(kept: &Json, was: &Json, at: &str) {
    match (kept, was) {
        (Json::Map(kept), Json::Map(was)) => {
            let names = |map: &Map| map.0.iter().map(|(name, _)| name.clone()).collect::<BTreeSet<_>>();
            assert_eq!(names(kept), names(was), "{at}");
            kept.0.iter().for_each(|(name, one)| same(one, was.get(name).unwrap(), &format!("{at}.{name}")));
        }
        (Json::List(kept), Json::List(was)) => {
            assert_eq!(kept.len(), was.len(), "{at}: {kept:?} {was:?}");
            kept.iter().zip(was).for_each(|(kept, was)| same(kept, was, at));
        }
        (Json::Int(kept), Json::Int(was)) if *was > NOW - 10_000 * DAY => assert!((kept - was).abs() < 300, "{at}: {kept} {was}"),
        _ => assert_eq!(kept, was, "{at}"),
    }
}

/// Someone who only listened, with the app as it was before the core did this (`vectors/circles_v1.json`): what was said in
/// the circle's room, and what was kept of it in the end.
#[test]
fn what_is_heard_is_kept_as_the_app_always_kept_it() {
    let all = Json::read(include_str!("../../vectors/circles_v1.json").trim()).unwrap();
    let text = |j: &Json, key: &str| j.get_str(key).unwrap_or_default().to_owned();
    let number = |j: &Json, key: &str| j.get(key).and_then(Json::int).unwrap();
    let (own, link) = (unhex(&text(&all, "own")).unwrap(), text(&all, "link"));
    let seed = Circle::from_link(&link).unwrap().seed;
    let mut device = Device::new([]);
    let mut answer = |device: &mut Device| {
        while !device.asked.is_empty() {
            for Asked { ticket, question, given } in std::mem::take(&mut device.asked) {
                let (mut from, mut said) = (In::new(&given), Out::default());
                if QUESTIONS[question as usize].name == "sign" {
                    let _ = String::take(&mut from);
                    sign(&own, &<Vec<u8>>::take(&mut from).unwrap()).unwrap().put(&mut said);
                    device.answer(ticket, Some(&said.0));
                }
            }
        }
    };
    device.now = number(&all, "at");
    device.turn(|core| circles_begin(core, Some(&text(&all, "keys")), "", true));
    device.turn(|core| circles_sign_in(core, public_key(&own).as_deref(), "Sam"));
    device.turn(|core| circle_join(core, &link));
    answer(&mut device);
    let there: Vec<&str> = all.get("there").and_then(Json::list).unwrap().iter().filter_map(Json::str).collect();
    device.turn(|core| circle_room_in(core, &seed, there));
    let seen = all.get("seen").unwrap();
    let steps = all.get("heard").and_then(Json::list).unwrap().iter().map(|step| (number(step, "at"), Some(step)));
    let mut steps: Vec<_> = steps.chain([(number(seen, "at"), None)]).collect();
    steps.sort_by_key(|(at, _)| *at);
    for (at, step) in steps {
        device.wait(at - device.now, &mut answer);
        match step {
            None => {
                let people = seen.get("people").and_then(Json::map).unwrap();
                let people = people.0.iter().map(|(id, name)| SeenPerson { id, name: name.str().unwrap() }).collect();
                device.turn(|core| circle_people(core, &seed, people, true));
            }
            Some(step) if step.get("b").is_some() => {
                let sealed = base64::decode(&text(step, "b")).unwrap();
                device.turn(|core| circle_heard(core, &seed, &text(step, "from"), &sealed));
            }
            Some(step) => {
                let id = [text(step, "came"), text(step, "went")].concat();
                device.turn(|core| circle_room_moved(core, &seed, &id, step.get("came").is_some()));
            }
        }
        answer(&mut device);
    }
    device.wait(300, &mut answer);
    let wrens = Circle { seed: "9".repeat(64), owner: String::new(), record: Record::blank("", "Wrens", "mint"), mine: false };
    device.turn(|core| super::engine::offer(core, wrens, "Maya", false));
    device.turn(|core| circle_answer(core, &"9".repeat(64), InviteAnswer::Later));

    for (name, was) in &all.get("kept").and_then(Json::map).unwrap().0 {
        let mut kept = Json::read(device.kept(name)).unwrap_or(Json::Null);
        // Everyone in the recording shared one list of moves, so he looked at the owner's before the circle had it.
        if let (true, Json::List(done)) = (name == "circles_moves_done", &mut kept) {
            done.retain(|mark| was.list().unwrap().contains(mark));
        }
        same(&kept, was, name);
    }
    let circles = &device.core.circles;
    let claims: Vec<Json> = circles.owner_claims(&seed).iter().map(|key| key.as_str().into()).collect();
    assert_eq!(all.get("claims"), Some(&Json::List(claims)));
    let was = CircleKeys::read(&all.get("end").unwrap().to_string(), "", device.now).unwrap();
    let mine = circles.keys.as_ref().unwrap();
    assert_eq!(mine.current(&seed).map(|it| it.said()), was.current(&seed).map(|it| it.said()));

    // And what this version keeps of it is what it reads again, but for the relays: a grant of the old owner is over.
    let texts: Vec<_> = PARTS.iter().map(|name| device.kept(name).to_owned()).collect();
    device.open_again();
    device.turn(|core| circles_begin(core, Some(""), "", true));
    let parts = [Part::Seen, Part::Was, Part::LastJoin, Part::Notes, Part::Joins, Part::Relays, Part::Since, Part::Joined, Part::Left, Part::Gone];
    for (part, text) in parts.into_iter().chain([Part::Announce, Part::Folded, Part::Asks, Part::OwnerMoves, Part::Invites, Part::All]).zip(texts) {
        let now = device.core.circles.written(part);
        assert!(part == Part::Relays || now == text || text.is_empty() && now.len() == 2, "{}: {now} {text}", part.name());
    }
}
