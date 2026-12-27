//! Devices that talk to each other by a relay, each with a core of its own, and the switchboard among routes of other
//! kinds. What the app's Dart did before the core had its network is done again in the tests of `packets` and `relays`.
mod living;
mod moves;
mod parts;

use super::board::{Logged, NetCame, NetTry, NetWent, NotSent, RouteBy, RouteHow, RouteTo, RouteTook};
use super::fallback::CircleHop;
use super::homes::homes_at;
use super::links::*;
use super::moves::moves_heard;
use super::outside::{CirclesReach, MayMove};
use super::using::{RelayNotAdded, RelayUse};
use super::visits::{RelayMet, RelayWhy};
use super::*;
use crate::crypto::{name_of, public_key, sha256, sign, verify};
use crate::files::{hex, unhex};
use crate::friends::outside::FriendRecord;
use crate::json;
use crate::json::{Json, Map};
use crate::people::outside::AccountKey;
use crate::relays::link::LinkPhase;
use crate::relays::wire::RoomNo;
use crate::running::QUESTIONS;
use crate::running::tests::Device;
use crate::signed::{move_signed, move_to_sign};
use crate::text::base64;
use crate::time::{DAY, HOUR, MINUTE};
use crate::wire::{In, Out, Put, Take};
use std::collections::{BTreeMap, BTreeSet};

/// 22 September 2026.
pub const NOW: i64 = 1_790_000_000_000;
const HUB: &str = "wss://relay.test/hub";

/// What an app was asked and told, as it reads it.
#[derive(Clone, Debug, PartialEq)]
pub enum Told {
    Dial(u32, u32, String),
    Say(u32, u32, String),
    SayBytes(u32, u32, Vec<u8>),
    Close(u32, u32),
    Sign(u32, Vec<u8>),
    Packet(u32, String, Option<String>, Vec<u8>),
    LinkSent(u32, LinkSent),
    Yes(u32, bool),
    Names(u32, String),
    News(u32, String, RoomNews),
    Room(u32, String, String, bool, Vec<u8>),
    Looked(u32, String, Vec<String>),
    Reaches(String),
    /// A route was to carry this: which, to whom, how, and by which connection.
    Carry(String, String, Vec<u8>, RouteBy, u32),
    Secret(String, String),
    Sent(u32, NetWent),
    /// For the ledger: what, of whom, its name and its route.
    Logged(Logged, String, String, String),
    Came(NetCame),
    Given(String, i64),
    Met(u32, RelayMet),
    HomesDone(u32),
    Measure(Vec<String>),
    Added(u32, Option<RelayNotAdded>, Option<RelayWhy>, Option<String>),
    MayMove,
    /// To move to a relay: which, why, and by which circle.
    Use(String, RelayUse, String),
    Circles,
    AskCircle(String),
    Hop(Option<CircleHop>),
    /// A question of another part of the core.
    Other(&'static str),
}

pub fn told(question: u32, given: &[u8]) -> Told {
    fn it<'a, T: Take<'a>>(from: &mut In<'a>) -> T {
        T::take(from).unwrap()
    }
    let f = &mut In::new(given);
    let told = match QUESTIONS[question as usize].name {
        "link_dial" => Told::Dial(it(f), it(f), it(f)),
        "link_say" => Told::Say(it(f), it(f), it(f)),
        "link_say_bytes" => Told::SayBytes(it(f), it(f), it(f)),
        "link_close" => Told::Close(it(f), it(f)),
        "link_sign" => Told::Sign(it(f), it(f)),
        "link_packet" => Told::Packet(it(f), it(f), it(f), it(f)),
        "link_sent" => Told::LinkSent(it(f), it(f)),
        "link_yes" => Told::Yes(it(f), it(f)),
        "link_names" => Told::Names(it(f), it(f)),
        "link_room_news" => Told::News(it(f), it(f), it(f)),
        "link_room_packet" => Told::Room(it(f), it(f), it(f), it(f), it(f)),
        "link_looked" => Told::Looked(it(f), it(f), it(f)),
        "route_reaches" => Told::Reaches(it(f)),
        "route_send" => Told::Carry(it(f), it(f), it(f), it(f), it(f)),
        "keep_secret" => Told::Secret(it(f), it(f)),
        "net_sent" => Told::Sent(it(f), it(f)),
        "net_logged" => Told::Logged(it(f), it(f), it(f), it(f)),
        "net_came" => Told::Came(it(f)),
        "link_given" => Told::Given(it(f), it(f)),
        "relay_met" => Told::Met(it(f), it(f)),
        "homes_done" => Told::HomesDone(it(f)),
        "relays_measure" => Told::Measure(it(f)),
        "relay_added" => Told::Added(it(f), it(f), it(f), it(f)),
        "may_move" => Told::MayMove,
        "relay_use" => Told::Use(it(f), it(f), it(f)),
        "circle_relays" => Told::Circles,
        "circle_ask" => Told::AskCircle(it(f)),
        "circle_hop" => Told::Hop(it(f)),
        other => return Told::Other(other),
    };
    assert!(f.finished());
    told
}

pub fn bytes(it: impl Put) -> Vec<u8> {
    let mut out = Out::default();
    it.put(&mut out);
    out.0
}

/// A feed, for [`Device::feed`].
macro_rules! feed {
    ($name:path) => {
        |core, first, _, out| $name(core, first).map_or(crate::calls::Outcome::Done, |said| crate::calls::Answer::write(said, out))
    };
}
pub(crate) use feed;

/// What a feed showed.
pub fn shown<T: for<'a> Take<'a>>(seen: &crate::running::Seen) -> T {
    let from = &mut In::new(&seen.what);
    let all = T::take(from).unwrap();
    assert!(from.finished());
    all
}

/// What a route of the app's says as it is asked to carry something.
#[derive(Clone, Copy, PartialEq)]
enum Says {
    Passed,
    Held,
    NotLinked,
    Broken,
    /// Nothing for now ([`Phone::waits`]).
    Later,
}

/// A device: its core, and the app that runs it.
struct Phone {
    it: Device,
    own: Vec<u8>,
    me: String,
    device: String,
    keys: BTreeMap<String, [u8; 32]>,
    /// Whether what is to be signed is signed at once, or waits ([`Phone::waits`]).
    signs: bool,
    /// The system's store: what is in it, and whether it takes anything.
    secrets: String,
    keeps: bool,
    /// The routes that are no relay's and reach everyone: with a connection open or not, and what each says.
    routes: BTreeMap<String, (bool, Says)>,
    waits: Vec<u32>,
    told: Vec<Told>,
    /// What the rest of the app says: whether it moves by itself (none where nothing is said), which circles have relays,
    /// and whether a move worked out (none: it did, though that is never said).
    may: Option<MayMove>,
    circles: CirclesReach,
    went: Option<bool>,
    /// Whom it is friends with, and who is in the directory of its relay ([`parts`]).
    friends: Vec<FriendRecord>,
    directory: Vec<(String, AccountKey)>,
}

fn may(picks: bool, in_call: bool) -> Option<MayMove> {
    Some(MayMove { picks, in_call })
}

fn pair(one: &str, other: &str) -> [u8; 32] {
    let mut two = [one, other];
    two.sort();
    sha256(two.concat().as_bytes()).try_into().unwrap()
}

/// The key of whoever this number stands for, and their name.
fn someone(n: u8) -> (Vec<u8>, String) {
    let own = sha256(&[n]);
    let name = name_of(&public_key(&own).unwrap()).unwrap();
    (own, name)
}

/// The words of one account that it goes on under the key of another.
fn move_of(old: u8, new: u8, at: i64) -> String {
    let ((old, _), (new, _)) = (someone(old), someone(new));
    let keys = (public_key(&old).unwrap(), public_key(&new).unwrap());
    let by_old = sign(&old, &move_to_sign(&keys.0, &keys.1, "", at, None).unwrap()).unwrap();
    let by_new = sign(&new, &move_to_sign(&keys.0, &keys.1, "", at, Some(&by_old)).unwrap()).unwrap();
    move_signed(&keys.0, &keys.1, "", at, &by_old, &by_new).unwrap().json
}

pub const ROUTE: RouteIs = RouteIs {
    id: "",
    link: None,
    up: true,
    max_packet: 61_440,
    max_parts: 1,
    metered: false,
    live: true,
    answer_within: 4_000,
    links: false,
    wakes: false,
    named: false,
};

const SEND: NetSend = NetSend {
    number: 0,
    to: "",
    key: None,
    envelope: &[],
    sealed: true,
    metered: false,
    urgent: false,
    only: None,
    links_only: false,
    quiet: false,
    answers: None,
    line: 0,
};

impl Phone {
    /// A device of `who`, who knows the others by their keys.
    fn new(who: u8, device: u8, others: &[u8]) -> Self {
        let (own, me) = someone(who);
        let keys = others.iter().chain([&who]).map(|it| someone(*it).1).map(|it| (it.clone(), pair(&me, &it))).collect();
        let mut it = Device::new([]);
        it.now = NOW;
        let device = hex(&[device; 16]);
        let (secrets, routes, waits, told) = Default::default();
        let (may, circles) = (may(true, false), CirclesReach { direct: true, circles: Vec::new() });
        let mut phone = Self {
            it,
            own,
            me,
            device,
            keys,
            signs: true,
            secrets,
            keeps: true,
            routes,
            waits,
            told,
            may,
            circles,
            went: Some(true),
            friends: Vec::new(),
            directory: Vec::new(),
        };
        phone.begin();
        phone
    }

    /// Begins, as an app does each time it starts.
    fn begin(&mut self) {
        self.begin_locked();
        let secrets = self.secrets.clone();
        self.turn(|core| net_unlock(core, &secrets));
    }

    fn begin_locked(&mut self) {
        self.it.open_again();
        self.waits.clear();
        let (me, device, keys) = (self.me.clone(), self.device.clone(), self.keys.clone());
        assert!(self.turn(|core| net_begin(core, &me, &device, None, 0)));
        self.turn(|core| net_log(core, true));
        self.turn(|core| net_keys(core, true, keys.iter().map(|(who, key)| NetKey { who, key: Some(key) }).collect()));
    }

    /// Has a link to the relay from now on, which is a route.
    fn link(&mut self) {
        let (me, device, key) = (self.me.clone(), self.device.clone(), public_key(&self.own).unwrap());
        self.turn(|core| {
            link_make(core, LinkAbout { link: 1, url: HUB, id: &me, key: &key, device: &device, keeps: true, pace: None });
            route_is(core, RouteIs { id: "hub", link: Some(1), wakes: true, ..ROUTE });
            link_start(core, 1);
        });
    }

    fn route(&mut self, route: RouteIs, linked: bool, says: Says) {
        self.routes.insert(route.id.into(), (linked, says));
        self.turn(|core| route_is(core, route));
    }

    fn turn<T>(&mut self, what: impl FnOnce(&mut Core) -> T) -> T {
        let said = self.it.turn(what);
        self.hear();
        said
    }

    /// Answers what an app answers by itself, and notes everything.
    fn hear(&mut self) {
        while !self.it.asked.is_empty() {
            for one in std::mem::take(&mut self.it.asked) {
                let what = told(one.question, &one.given);
                let said = match &what {
                    Told::Sign(..) if !self.signs => {
                        self.waits.push(one.ticket);
                        None
                    }
                    Told::Sign(_, message) => Some(bytes(sign(&self.own, message).unwrap())),
                    // This fixture never starts Direct, but leaving an account must
                    // erase Direct's secrets even if the route was never started.
                    Told::Secret(name, value) if matches!(name.as_str(), "p2p_node" | "p2p_where") => {
                        assert!(value.is_empty());
                        Some(bytes(self.keeps))
                    }
                    Told::Secret(name, value) => {
                        assert_eq!(name, "fs_prekeys");
                        if self.keeps {
                            self.secrets.clone_from(value);
                        }
                        Some(bytes(self.keeps))
                    }
                    Told::Reaches(_) => {
                        Some(bytes(self.routes.iter().map(|(id, (linked, _))| RouteTo { id: id.clone(), linked: *linked }).collect::<Vec<_>>()))
                    }
                    Told::Carry(route, .., by, _) => {
                        let (linked, says) = self.routes[route];
                        let how = match says {
                            _ if *by == RouteBy::Linked && !linked => RouteHow::NotLinked,
                            Says::Passed => RouteHow::Passed,
                            Says::Held => RouteHow::Held,
                            Says::NotLinked => RouteHow::NotLinked,
                            Says::Broken => RouteHow::Failed,
                            Says::Later => {
                                self.waits.push(one.ticket);
                                self.told.push(what);
                                continue;
                            }
                        };
                        Some(bytes(RouteTook { how, why: if how == RouteHow::Failed { "it broke".into() } else { String::new() } }))
                    }
                    Told::Given(_, within) => Some(bytes(*within)),
                    Told::MayMove => {
                        let may = self.may.as_ref().map(|it| bytes(it.clone()));
                        self.told.push(what);
                        self.it.answer(one.ticket, may.as_deref());
                        continue;
                    }
                    Told::Circles => Some(bytes(self.circles.clone())),
                    Told::Use(hub, ..) => {
                        if self.went != Some(false) {
                            self.uses(hub);
                        }
                        let went = self.went.map(bytes);
                        self.told.push(what);
                        self.it.answer(one.ticket, went.as_deref());
                        continue;
                    }
                    Told::Other(name) => {
                        let said = self.answers_a_part(name, &one.given);
                        self.told.push(what);
                        self.it.answer(one.ticket, said.as_deref());
                        continue;
                    }
                    _ => None,
                };
                self.told.push(what);
                if let Some(said) = said {
                    self.it.answer(one.ticket, Some(&said));
                }
            }
        }
    }

    /// Has the account's link be to this relay, as an app that moves does.
    fn uses(&mut self, url: &str) {
        let (me, device, key) = (self.me.clone(), self.device.clone(), public_key(&self.own).unwrap());
        self.turn(|core| {
            link_drop(core, 1);
            link_make(core, LinkAbout { link: 1, url, id: &me, key: &key, device: &device, keeps: true, pace: None });
            homes_at(core, Some(1));
            link_start(core, 1);
        });
    }

    fn wait(&mut self, ms: i64) {
        let until = self.it.now + ms;
        while let Some(at) = self.it.wake.filter(|at| *at <= until) {
            self.it.now = self.it.now.max(at);
            self.turn(|_| {});
        }
        self.it.now = until;
    }

    fn send(&mut self, number: u32, to: &str, envelope: &Envelope, how: impl FnOnce(&mut NetSend)) {
        let (key, envelope) = (self.keys.get(to).copied(), envelope.write());
        let mut it = NetSend { number, to, key: key.as_ref().map(|it| &it[..]), envelope: &envelope, ..SEND };
        how(&mut it);
        self.turn(|core| net_send(core, it));
    }

    /// What was told since this was last asked.
    fn told(&mut self) -> Vec<Told> {
        std::mem::take(&mut self.told)
    }

    /// The packets that routes were given since, and by which and how.
    fn carried(&mut self) -> Vec<(String, RouteBy, Vec<u8>)> {
        self.told()
            .into_iter()
            .filter_map(|it| if let Told::Carry(route, _, packet, by, _) = it { Some((route, by, packet)) } else { None })
            .collect()
    }

    /// What became of what was sent under this number.
    fn sent(&self, number: u32) -> Option<&NetWent> {
        self.told.iter().find_map(|it| if let Told::Sent(it, how) = it { Some(how).filter(|_| *it == number) } else { None })
    }

    /// What the ledger was told since this was last asked.
    fn logged(&mut self) -> Vec<(Logged, String, String, String)> {
        let is = |it: &mut Told| matches!(it, Told::Logged(..));
        let one = |it| if let Told::Logged(what, who, id, route) = it { (what, who, id, route) } else { unreachable!() };
        self.told.extract_if(.., is).map(one).collect()
    }

    /// Whether something is sealed for a device of theirs that said its name.
    fn knows_device_of(&self, who: &str) -> bool {
        !self.it.core.net.board.packets.prekeys.devices(self.it.now, &digits(who).unwrap()).is_empty()
    }

    fn came(&mut self, route: &str, from: Option<&str>, line: u32, packet: &[u8]) {
        self.turn(|core| route_came(core, RouteCame { route, from, device: None, address: None, line, packet }));
    }
}

/// What a relay says.
fn says(phone: &mut Phone, line: u32, what: Json) {
    let words = what.to_string();
    phone.turn(|core| link_heard(core, 1, line, vec![LinkHeard { words: true, what: words.as_bytes() }]));
}

fn words(id: &str, at: i64) -> Envelope {
    Envelope::read(json!({"i": id, "k": "vault.v1", "a": at, "b": json!({"t": "hello"})}).to_string().as_bytes()).unwrap()
}

/// As the app shows it: a route's name where it took something, and with why where it didn't.
fn tried(sent: &NetWent) -> Vec<String> {
    let one = |it: &NetTry| match it.why {
        None => it.route.clone(),
        Some(why) if it.route.is_empty() => format!("{why:?}"),
        Some(why) => format!("{}: {why:?}{}", it.route, it.said),
    };
    sent.tried.iter().map(one).collect()
}

/// A relay, as far as devices talk by it: it asks for a signature, hands on, and keeps what is for a device that is away.
#[derive(Default)]
struct Relay {
    /// By phone: the connection, and who signed in on it.
    lines: BTreeMap<usize, (u32, Option<(String, String)>)>,
    kept: BTreeMap<(String, String), Vec<Vec<u8>>>,
    down: bool,
}

struct World {
    phones: Vec<Phone>,
    relay: Relay,
    now: i64,
}

impl World {
    fn new(phones: Vec<Phone>) -> Self {
        let mut world = Self { phones, relay: Relay::default(), now: NOW };
        for phone in &mut world.phones {
            phone.link();
        }
        world.go();
        world
    }

    fn heard(&mut self, phone: usize, all: Vec<(bool, Vec<u8>)>) {
        let line = self.relay.lines[&phone].0;
        let all = all.iter().map(|(words, what)| LinkHeard { words: *words, what }).collect();
        self.phones[phone].turn(|core| link_heard(core, 1, line, all));
    }

    /// Has everything that is on its way arrive.
    fn go(&mut self) {
        while let Some(i) = self
            .phones
            .iter()
            .position(|it| it.told.iter().any(|it| matches!(it, Told::Dial(..) | Told::Say(..) | Told::SayBytes(..) | Told::Close(..))))
        {
            let all = self.phones[i].told();
            for one in all {
                match one {
                    Told::Dial(_, line, _) if self.relay.down => self.phones[i].turn(|core| link_closed(core, 1, line, None)),
                    Told::Dial(_, line, url) => {
                        assert_eq!(url, HUB);
                        self.relay.lines.insert(i, (line, None));
                        self.phones[i].turn(|core| link_opened(core, 1, line, None));
                        self.heard(i, vec![(true, format!(r#"{{"hello":"{}","v2":true}}"#, "ab".repeat(32)).into_bytes())]);
                    }
                    Told::Close(_, line) => self.relay.lines.retain(|at, it| *at != i || it.0 != line),
                    Told::Say(_, _, words) => self.signs_in(i, &words),
                    Told::SayBytes(_, _, packet) => self.passes_on(i, &packet),
                    other => self.phones[i].told.push(other),
                }
            }
        }
    }

    fn signs_in(&mut self, i: usize, words: &str) {
        let said = Json::read(words).unwrap();
        let text = |key: &str| said.get(key).and_then(Json::str).unwrap_or_default();
        if text("sig").is_empty() {
            return;
        }
        let message = [&b"ghost-hub v2 \x0arelay.test"[..], &[0xab; 32]].concat();
        let key = base64::decode(text("key")).unwrap();
        assert!(verify(&key, &message, &base64::decode(text("sig")).unwrap()) && name_of(&key).unwrap() == text("id"));
        let who = (text("id").to_owned(), text("device").to_owned());
        let kept = self.relay.kept.insert(who.clone(), Vec::new()).unwrap_or_default();
        self.relay.lines.get_mut(&i).unwrap().1 = Some(who);
        let ok = json!({"ok": true, "held": kept.len() as i64}).to_string().into_bytes();
        self.heard(i, [(true, ok)].into_iter().chain(kept.into_iter().map(|it| (false, it))).collect());
    }

    fn passes_on(&mut self, i: usize, said: &[u8]) {
        let (id, device) = self.relay.lines[&i].1.clone().unwrap();
        let (number, to, packet) = (&said[1..5], hex(&said[5..21]), &said[21..]);
        assert!([1, 8].contains(&said[0]));
        let frame = if to == id {
            [&[7], &unhex(&id).unwrap()[..], &[device.len() as u8], device.as_bytes(), packet].concat()
        } else {
            [&[1], &unhex(&id).unwrap()[..], packet].concat()
        };
        let mut here = false;
        for (who, kept) in self.relay.kept.iter_mut().filter(|(who, _)| who.0 == to && **who != (id.clone(), device.clone())) {
            match self.relay.lines.iter().find(|(_, it)| it.1.as_ref() == Some(who)) {
                Some((at, (line, _))) => {
                    here = true;
                    let (at, line) = (*at, *line);
                    self.phones[at].turn(|core| link_heard(core, 1, line, vec![LinkHeard { words: false, what: &frame }]));
                }
                None => kept.push(frame.clone()),
            }
        }
        let number = u32::from_be_bytes(number.try_into().unwrap());
        self.heard(i, vec![(true, json!({"ack": i64::from(number), "here": here}).to_string().into_bytes())]);
    }

    /// The connection of a phone goes, and it is not told: the app was closed.
    fn close(&mut self, i: usize) {
        self.relay.lines.remove(&i);
    }

    fn open(&mut self, i: usize) {
        self.phones[i].begin();
        self.phones[i].link();
        self.go();
    }

    fn wait(&mut self, ms: i64) {
        let until = self.now + ms;
        while let Some(at) = self.phones.iter().filter_map(|it| it.it.wake).min().filter(|at| *at <= until) {
            self.now = self.now.max(at);
            for phone in &mut self.phones {
                phone.it.now = self.now;
                if phone.it.wake.is_some_and(|at| at <= self.now) {
                    phone.turn(|_| {});
                }
            }
            self.go();
        }
        self.now = until;
        self.phones.iter_mut().for_each(|it| it.it.now = until);
    }

    fn send(&mut self, from: usize, number: u32, to: &str, id: &str) {
        let now = self.now;
        self.phones[from].send(number, to, &words(id, now), |_| {});
        self.go();
    }

    /// The names of what came to a phone since this was last asked.
    fn came(&mut self, i: usize) -> Vec<String> {
        self.phones[i]
            .told()
            .into_iter()
            .filter_map(|it| if let Told::Came(it) = it { Some(Envelope::read(&it.envelope).unwrap().id) } else { None })
            .collect()
    }
}

#[test]
fn two_people_talk_by_a_relay() {
    let mut world = World::new(vec![Phone::new(1, 0x11, &[2]), Phone::new(2, 0x22, &[1])]);
    let (ann, ben) = (world.phones[0].me.clone(), world.phones[1].me.clone());
    world.send(0, 7, &ben, "m1");
    let sent =
        NetWent { via: Some("hub".into()), held: false, acked: true, tried: vec![NetTry { route: "hub".into(), why: None, said: String::new() }] };
    assert_eq!(world.phones[0].sent(7), Some(&sent));
    let one = |what, who: &String, route: &str| (what, who.clone(), "m1".to_owned(), route.to_owned());
    assert_eq!(world.phones[0].logged(), [one(Logged::Passed, &ben, "hub"), one(Logged::Answered, &ben, "")]);
    assert_eq!(world.phones[1].logged(), [one(Logged::Came, &ann, "hub")]);
    // It was sealed the old way, since nothing was known of their devices yet. The answer said that.
    assert!(world.phones[0].knows_device_of(&ben));
    let told = world.phones[1].told();
    let Some(Told::Came(came)) = told.iter().find(|it| matches!(it, Told::Came(_))) else { panic!("{told:?}") };
    assert_eq!((&came.from, &*came.route, came.device.as_deref()), (&ann, "hub", None));
    assert_eq!(Envelope::read(&came.envelope), Some(words("m1", NOW)));
    // From now on both ways are sealed for devices.
    world.send(1, 1, &ann, "m2");
    assert_eq!(world.came(0), ["m2"]);
    assert!(world.phones[1].sent(1).unwrap().acked);

    // Ben's app is closed. The relay keeps it for him, and that is enough.
    world.close(1);
    world.wait(MINUTE);
    world.phones[0].told();
    world.send(0, 8, &ben, "m3");
    let sent = world.phones[0].sent(8).unwrap();
    assert!(sent.held && !sent.acked && tried(sent) == ["hub"]);
    assert_eq!(world.phones[0].logged(), [(Logged::Held, ben.clone(), "m3".into(), "hub".into())]);
    world.wait(HOUR);
    world.open(1);
    assert_eq!(world.came(1), ["m3"]);
    assert_eq!(world.phones[0].logged(), [(Logged::Answered, ben, "m3".into(), String::new())]);
}

#[test]
fn a_relay_that_is_away_is_said_and_dialled_again() {
    let mut world = World::new(vec![Phone::new(1, 0x11, &[2]), Phone::new(2, 0x22, &[1])]);
    let ben = world.phones[1].me.clone();
    let phase = |world: &World| links(&world.phones[0].it.core, true).unwrap()[0].clone();
    assert_eq!((phase(&world).phase, phase(&world).signed_in_at), (LinkPhase::Up, NOW));
    world.relay.down = true;
    let line = world.relay.lines[&0].0;
    world.phones[0].turn(|core| link_closed(core, 1, line, None));
    assert_eq!((phase(&world).phase, phase(&world).trouble), (LinkPhase::Down, Some(LinkTrouble::Lost)));
    world.send(0, 1, &ben, "m1");
    assert_eq!(tried(world.phones[0].sent(1).unwrap()), ["NoRoute"]);
    world.wait(MINUTE);
    assert_eq!((phase(&world).phase, phase(&world).trouble), (LinkPhase::Down, Some(LinkTrouble::Unreached)));
    world.relay.down = false;
    world.wait(MINUTE);
    assert_eq!((phase(&world).phase, phase(&world).trouble), (LinkPhase::Up, None));
    world.send(0, 2, &ben, "m2");
    assert_eq!(world.came(1), ["m2"]);
}

#[test]
fn a_phone_woken_in_a_pocket_is_not_shown_as_in_use() {
    let mut world = World::new(vec![Phone::new(1, 0x11, &[2])]);
    let phone = &mut world.phones[0];
    let says_away = |phone: &mut Phone| -> Vec<bool> {
        let said = phone.told().into_iter().filter_map(|it| if let Told::Say(_, _, words) = it { Json::read(&words) } else { None });
        said.filter_map(|it| it.get("away").map(|away| *away == Json::Bool(true) || away.is_one())).collect()
    };
    phone.turn(|core| homes_at(core, Some(1)));
    phone.told();
    phone.turn(|core| link_away(core, 1, true));
    assert_eq!(says_away(phone), [true]);
    phone.turn(|core| crate::start::woken(core, HOUR));
    assert!(says_away(phone).is_empty(), "nobody is in front of it");
    phone.turn(|core| crate::start::seen(core, HOUR));
    assert_eq!(says_away(phone), [false]);
}

#[test]
fn the_accounts_other_devices_are_shown_as_each_last_said_of_itself() {
    let mut world = World::new(vec![Phone::new(1, 0x11, &[]), Phone::new(1, 0x12, &[])]);
    let me = world.phones[0].me.clone();
    world.phones[0].it.feed(1, feed!(net_devices));
    let seen = |world: &mut World| std::mem::take(&mut world.phones[0].it.seen).iter().map(shown::<Vec<NetDevice>>).collect::<Vec<_>>();
    seen(&mut world);
    world.send(1, 1, &me, "m1");
    let all = seen(&mut world);
    let first = all[0][0].clone();
    assert_eq!((all.len(), &*first.device, first.wants_pq), (1, &*"12".repeat(16), false));
    world.phones[1].turn(|core| net_post_quantum(core, true));
    world.send(1, 2, &me, "m2");
    world.send(1, 3, &me, "m3");
    assert_eq!(seen(&mut world), [[NetDevice { wants_pq: true, ..first }]]);
    // One that has been quiet for as long as a key is sealed to is not counted any more.
    world.close(1);
    world.wait(8 * DAY);
    world.send(0, 4, &me, "m4");
    assert_eq!(seen(&mut world), [[]; 1]);
}

#[test]
fn for_days_everything_comes_once_to_each_device() {
    let mut world = World::new(vec![Phone::new(1, 0x11, &[2]), Phone::new(1, 0x12, &[2]), Phone::new(2, 0x22, &[1]), Phone::new(2, 0x23, &[1])]);
    let names = [someone(1).1, someone(2).1];
    let (mut open, mut dice) = ([true; 4], sha256(b"days"));
    // None is closed for a week: one that is quiet that long is no longer sealed for.
    let mut closed = [NOW; 4];
    let (mut said, mut came) = (Vec::new(), vec![Vec::new(); 4]);
    for n in 0..400u32 {
        dice = sha256(&dice);
        let long = (0..4).find(|i| !open[*i] && world.now - closed[*i] > 4 * DAY);
        let (i, what) = long.map_or((usize::from(dice[0] % 4), dice[1] % 10), |i| (i, 0));
        match what {
            // An app is closed, or opened again from what it kept.
            0 | 1 if open.iter().filter(|it| **it).count() > 1 || !open[i] => {
                (open[i], closed[i]) = (!open[i], world.now);
                if open[i] { world.open(i) } else { world.close(i) }
            }
            _ if open[i] => {
                let id = format!("m{n}");
                let to = 1 - i / 2;
                world.send(i, n + 1, &names[to], &id);
                said.push((to, id));
            }
            _ => {}
        }
        for (i, came) in came.iter_mut().enumerate() {
            came.extend(world.came(i));
        }
        // One that is closed has no clock that runs.
        (0..4).filter(|i| !open[*i]).for_each(|i| world.phones[i].it.wake = None);
        world.wait(i64::from(dice[2]) * MINUTE / 2 * i64::from(1 + dice[3] % 4));
    }
    (0..4).filter(|i| !open[*i]).for_each(|i| world.open(i));
    world.wait(HOUR);
    for (i, mut came) in came.into_iter().enumerate() {
        came.extend(world.came(i));
        let once: BTreeSet<_> = came.iter().collect();
        assert_eq!(once.len(), came.len(), "each once");
        let due: BTreeSet<_> = said.iter().filter(|(to, _)| *to == i / 2).map(|(_, id)| id).collect();
        assert_eq!(due.difference(&once).collect::<Vec<_>>(), [&&""; 0], "nothing is lost on the way to {i}");
    }
    assert!(world.now - NOW > 14 * DAY && said.len() > 100);
}

/// Ann, whose routes are all the app's own.
fn ann() -> (Phone, String) {
    (Phone::new(1, 0x11, &[2]), someone(2).1)
}

const DIRECT: RouteIs = RouteIs { id: "p2p", links: true, ..ROUTE };
const NEAR: RouteIs = RouteIs { id: "lan", links: true, answer_within: 1_000, ..ROUTE };
const RELAY: RouteIs = RouteIs { id: "hub", wakes: true, ..ROUTE };
const TEXT: RouteIs = RouteIs { id: "sms", max_packet: 133, max_parts: 6, metered: true, live: false, wakes: true, ..ROUTE };
const ROOM: RouteIs = RouteIs { id: "own", live: false, named: true, ..ROUTE };

/// Sends something, and what each route was asked to carry then, without the packets.
fn goes(phone: &mut Phone, how: impl FnOnce(&mut NetSend)) -> Vec<(String, RouteBy)> {
    phone.told();
    let (ben, now) = (someone(2).1, phone.it.now);
    phone.send(1, &ben, &words("m1", now), how);
    phone.told.iter().filter_map(|it| if let Told::Carry(route, _, _, by, _) = it { Some((route.clone(), *by)) } else { None }).collect()
}

fn by(all: &[(&str, RouteBy)]) -> Vec<(String, RouteBy)> {
    all.iter().map(|(route, by)| (route.to_string(), *by)).collect()
}

#[test]
fn routes_are_tried_in_their_order_until_one_is_answered() {
    let (mut phone, ben) = ann();
    phone.turn(|core| routes_are(core, ["lan", "p2p", "hub", "sms"].map(String::from).into(), vec![]));
    phone.route(TEXT, false, Says::Passed);
    phone.route(ROOM, false, Says::Passed);
    phone.route(RELAY, false, Says::Passed);
    phone.route(DIRECT, false, Says::Broken);
    phone.route(NEAR, true, Says::Passed);
    // The nearest takes it, and nothing more is tried while the answer may come.
    assert_eq!(goes(&mut phone, |_| {}), by(&[("lan", RouteBy::Any)]));
    assert_eq!(phone.sent(1), None);
    phone.told();
    phone.wait(999);
    assert_eq!(phone.told(), []);
    // It doesn't. A route of connections that has none open is then passed over, and one that costs is never asked.
    phone.wait(1);
    let told = phone.told();
    let [Told::Carry(first, _, _, RouteBy::Linked, _), Told::Carry(next, _, _, RouteBy::Any, _), Told::Logged(..)] = &told[..] else {
        panic!("{told:?}")
    };
    assert_eq!((&**first, &**next), ("p2p", "hub"));
    phone.turn(|core| net_has(core, &ben, "m1"));
    let sent = phone.sent(1).unwrap();
    assert_eq!((sent.via.as_deref(), sent.held, sent.acked, tried(sent)), (Some("hub"), false, true, vec!["lan".into(), "hub".into()]));

    // Nobody answers at all.
    goes(&mut phone, |_| {});
    phone.wait(MINUTE);
    let sent = phone.sent(1).unwrap();
    assert_eq!((sent.via.as_deref(), sent.held, sent.acked, tried(sent)), (Some("lan"), false, false, vec!["lan".into(), "hub".into()]));

    // One that is said again keeps its place among those that no order names.
    phone.turn(|core| routes_are(core, vec![], vec!["sms".into(), "own".into()]));
    phone.route(TEXT, false, Says::Passed);
    let first = goes(&mut phone, |_| {});
    phone.route(RouteIs { up: true, ..RELAY }, false, Says::Passed);
    assert_eq!(goes(&mut phone, |_| {}), first);

    // One that breaks says so, and one that is turned off or down is not tried.
    phone.turn(|core| routes_are(core, ["lan", "p2p", "hub", "sms"].map(String::from).into(), vec!["lan".into()]));
    phone.route(RouteIs { up: false, ..RELAY }, false, Says::Passed);
    assert_eq!(goes(&mut phone, |it| it.metered = true), by(&[("p2p", RouteBy::Any), ("sms", RouteBy::Any)]));
    assert_eq!(tried(phone.sent(1).unwrap()), ["p2p: Failedit broke", "sms"]);
    assert_eq!(goes(&mut phone, |it| it.only = Some(vec!["own".into()])), by(&[("own", RouteBy::Any)]));
    assert_eq!(goes(&mut phone, |it| it.only = Some(vec!["hub".into()])), []);
    assert_eq!(tried(phone.sent(1).unwrap()), ["NoRoute"]);
    // Too long for a text.
    let long = Envelope { body: Map(vec![("t".into(), "x".repeat(2_000).as_str().into())]), ..words("long", NOW) };
    phone.send(2, &ben, &long, |it| (it.metered, it.only) = (true, Some(vec!["sms".into()])));
    assert_eq!(tried(phone.sent(2).unwrap()), ["NoRoute"]);

    // Another order holds from then on.
    phone.route(RELAY, false, Says::Passed);
    phone.turn(|core| routes_are(core, vec!["hub".into()], vec![]));
    assert_eq!(goes(&mut phone, |_| {}), by(&[("hub", RouteBy::Any)]));
}

#[test]
fn only_what_is_to_be_answered_is_logged() {
    let (mut phone, ben) = ann();
    phone.route(RELAY, false, Says::Passed);
    let test = Envelope { kind: "ping".into(), ..words("p1", NOW) };
    for it in [words("m1", NOW), test, Envelope { ack: false, ..words("t1", NOW) }, words(&"x".repeat(33), NOW)] {
        phone.send(0, &ben, &it, |_| {});
    }
    assert_eq!(phone.logged(), [(Logged::Passed, ben, "m1".into(), "hub".into())]);
}

#[test]
fn what_is_kept_for_them_goes_by_an_open_connection_too() {
    let (mut phone, _) = ann();
    phone.turn(|core| routes_are(core, ["hub", "lan", "p2p", "sms"].map(String::from).into(), vec![]));
    phone.route(RELAY, false, Says::Held);
    phone.route(NEAR, false, Says::Passed);
    phone.route(DIRECT, true, Says::Later);
    assert_eq!(goes(&mut phone, |_| {}), by(&[("hub", RouteBy::Any), ("p2p", RouteBy::Linked)]));
    let sent = phone.sent(1).unwrap();
    assert_eq!((sent.via.as_deref(), sent.held, tried(sent)), (Some("hub"), true, vec!["hub".into(), "p2p".into()]));

    // Something urgent goes on instead. While a route that wakes a closed app is to come nothing is dialled for it.
    phone.route(TEXT, false, Says::Passed);
    phone.route(DIRECT, true, Says::Passed);
    let said = goes(&mut phone, |it| (it.urgent, it.metered) = (true, true));
    assert_eq!(said, by(&[("hub", RouteBy::Any), ("lan", RouteBy::Linked), ("p2p", RouteBy::Linked)]));
    phone.wait(MINUTE);
    let sent = phone.sent(1).unwrap();
    assert_eq!((sent.via.as_deref(), sent.held, tried(sent)), (Some("sms"), false, vec!["hub".into(), "p2p".into(), "sms".into()]));
    phone.turn(|core| routes_are(core, ["lan", "hub", "p2p"].map(String::from).into(), vec![]));
    phone.route(NEAR, false, Says::NotLinked);
    assert_eq!(goes(&mut phone, |it| it.urgent = true)[0], ("lan".into(), RouteBy::Linked));
    // Only by what is open.
    assert_eq!(goes(&mut phone, |it| (it.links_only, it.only) = (true, Some(vec!["lan".into()]))), by(&[("lan", RouteBy::Linked)]));
    assert!(phone.sent(1).unwrap().tried.is_empty());
    // What nobody wrote wakes no one.
    let ben = someone(2).1;
    phone.told();
    for (kind, quiet) in [("typing", false), ("vault.v1", true)] {
        let envelope = Envelope { kind: kind.into(), ack: false, ..words("t1", NOW) };
        phone.send(2, &ben, &envelope, |it| (it.only, it.quiet) = (Some(vec!["hub".into()]), quiet));
        assert!(matches!(&phone.told()[..], [Told::Reaches(_), Told::Carry(_, _, _, RouteBy::Quiet, 0), Told::Sent(2, _)]));
    }
}

#[test]
fn what_cannot_be_sealed_or_is_for_nobody_does_not_go() {
    let (mut phone, ben) = ann();
    phone.route(RELAY, false, Says::Passed);
    let stranger = someone(9).1;
    phone.send(1, &stranger, &words("m1", NOW), |_| {});
    assert_eq!(phone.sent(1), Some(&NetWent::not(NotSent::NoKey)));
    // In the clear it waits for no answer, since none can come.
    phone.send(2, &stranger, &Envelope { kind: "hello".into(), ..words("h1", NOW) }, |it| it.sealed = false);
    assert_eq!(phone.sent(2).map(|it| (it.via.as_deref(), it.acked)), Some((Some("hub"), false)));
    phone.turn(|core| moves_heard(core, vec![&move_of(2, 5, NOW)], None, false));
    phone.send(3, &ben, &words("m1", NOW), |_| {});
    assert_eq!(phone.sent(3), Some(&NetWent::not(NotSent::StartedOver)));
    let (mut phone, ben) = ann();
    phone.route(RELAY, false, Says::Passed);
    phone.turn(|core| moves_heard(core, vec![&move_of(1, 6, NOW)], None, false));
    phone.send(4, &ben, &words("m1", NOW), |_| {});
    assert_eq!(phone.sent(4), Some(&NetWent::not(NotSent::OwnStartedOver)));
    phone.turn(|core| {
        net_send(
            core,
            NetSend {
                number: 5,
                to: "nobody",
                key: None,
                envelope: b"{",
                sealed: true,
                metered: false,
                urgent: false,
                only: None,
                links_only: false,
                quiet: false,
                answers: None,
                line: 0,
            },
        )
    });
    assert_eq!(phone.sent(5), Some(&NetWent::not(NotSent::NoRoute)));
}

#[test]
fn nothing_is_sealed_with_a_key_the_store_does_not_have() {
    let mut phone = Phone::new(1, 0x11, &[2]);
    let ben = someone(2).1;
    (phone.keeps, phone.secrets) = (false, String::new());
    phone.begin();
    phone.route(RELAY, false, Says::Passed);
    let offers = |phone: &mut Phone| {
        let packet = phone.carried().pop().unwrap().2;
        let mut other = Phone::new(2, 0x22, &[1]);
        other.came("hub", None, 0, &packet);
        other.knows_device_of(&someone(1).1)
    };
    // The store takes nothing, and they go without. The next one tries it again.
    phone.told();
    phone.send(1, &ben, &words("m1", NOW), |_| {});
    assert_eq!(phone.told.iter().filter(|it| matches!(it, Told::Secret(..))).count(), 1);
    assert!(!offers(&mut phone));
    phone.keeps = true;
    phone.send(2, &ben, &words("m2", NOW), |_| {});
    assert!(offers(&mut phone) && phone.secrets.len() > 100);
    phone.send(3, &ben, &words("m3", NOW), |_| {});
    assert!(!phone.told.iter().any(|it| matches!(it, Told::Secret(..))));
    // And a store that can't be read is not written over.
    let had = phone.secrets.clone();
    phone.begin_locked();
    phone.route(RELAY, false, Says::Passed);
    phone.send(4, &ben, &words("m4", NOW), |_| {});
    assert!(!offers(&mut phone) && phone.secrets == had);
}

/// Hands packets to the one they are for, and says which envelopes came of them.
fn opened(by: &mut Phone, packets: Vec<(String, RouteBy, Vec<u8>)>) -> Vec<String> {
    packets.iter().for_each(|(route, _, packet)| by.came(route, None, 0, packet));
    by.told().into_iter().filter_map(|it| if let Told::Came(it) = it { Some(Envelope::read(&it.envelope).unwrap().id) } else { None }).collect()
}

#[test]
fn what_nobody_answered_goes_again_when_it_is_asked_for_and_not_too_often() {
    let (mut ann, mut ben) = (Phone::new(1, 0x11, &[2]), Phone::new(2, 0x22, &[1]));
    let (me, him) = (ann.me.clone(), ben.me.clone());
    ann.route(RELAY, false, Says::Held);
    ann.route(ROOM, false, Says::Passed);
    ben.route(RELAY, false, Says::Passed);
    let ring =
        |id: &str, t: &str| Envelope { kind: "voice".into(), body: Map(vec![("t".into(), t.into()), ("i".into(), "c1".into())]), ..words(id, NOW) };
    ann.send(0, &him, &words("m1", NOW), |_| {});
    ann.send(0, &him, &words("m1", NOW), |it| it.only = Some(vec!["own".into()]));
    ann.send(0, &him, &ring("r1", "call"), |_| {});
    ann.send(0, &him, &Envelope { ack: false, ..words("quiet", NOW) }, |_| {});
    let asks = |ben: &mut Phone, n: u8| {
        let ask = Envelope { kind: "fsk".into(), body: Map::default(), ack: false, ..words(&format!("a{n}"), ben.it.now) };
        ben.told();
        ben.send(0, &me, &ask, |_| {});
        ben.carried().pop().unwrap().2
    };
    let ask = asks(&mut ben, 0);
    ann.told();
    ann.came("hub", None, 0, &ask);
    // As it went: among the routes, and by the one that was named.
    let again = ann.carried();
    assert_eq!(again.iter().map(|(route, ..)| &**route).collect::<Vec<_>>(), ["own", "hub", "hub"]);
    assert_eq!(opened(&mut ben, again), ["m1", "r1"]);
    // Whoever asks and asks has it once in three seconds.
    for n in 1..50 {
        let ask = asks(&mut ben, n);
        ann.came("hub", None, 0, &ask);
    }
    assert_eq!(ann.carried().len(), 0);
    ann.wait(10_000);
    assert_eq!(ann.carried().len(), 3);

    // What was just answered goes too, since another of his devices may be the one that asks; a ring that was called off
    // does not, and nothing does after five minutes.
    assert!(ann.turn(|core| net_unanswered(core, &him, "r1")).is_some());
    ann.send(0, &him, &ring("r2", "cancel"), |_| {});
    assert_eq!(ann.turn(|core| net_unanswered(core, &him, "r1")), None);
    ann.turn(|core| net_has(core, &him, "m1"));
    assert_eq!(ann.turn(|core| net_unanswered(core, &him, "m1")), None);
    ben.it.now = ann.it.now;
    ann.told();
    let ask = asks(&mut ben, 60);
    ann.came("hub", None, 0, &ask);
    ben.begin();
    ben.route(RELAY, false, Says::Passed);
    let again = ann.carried();
    assert_eq!((again.len(), opened(&mut ben, again)), (3, vec!["r2".to_owned()]));
    assert!(ann.turn(|core| net_unanswered(core, &him, "r2")).is_some());
    ann.wait(6 * MINUTE);
    assert_eq!(ann.turn(|core| net_unanswered(core, &him, "r2")), None);
    ben.it.now = ann.it.now;
    let ask = asks(&mut ben, 61);
    ann.told();
    ann.came("hub", None, 0, &ask);
    assert_eq!(ann.carried().len(), 0);

    // Nor does a call that rings no more.
    ann.send(0, &him, &Envelope { at: ann.it.now, ..ring("r3", "call") }, |_| {});
    assert!(ann.turn(|core| net_unanswered(core, &him, "r3")).is_some());
    ann.wait(36_000);
    assert_eq!(ann.turn(|core| net_unanswered(core, &him, "r3")), None);
    ben.it.now = ann.it.now;
    let ask = asks(&mut ben, 62);
    ann.told();
    ann.came("hub", None, 0, &ask);
    assert_eq!(ann.carried().len(), 0);

    // Nor to someone who is let go of; and whoever waits for him hears at once.
    ann.route(RELAY, false, Says::Passed);
    ann.send(7, &him, &words("m2", ann.it.now), |_| {});
    assert_eq!(ann.sent(7), None);
    ann.turn(|core| net_let_go(core, &him));
    assert!(ann.sent(7).is_some() && ann.turn(|core| net_unanswered(core, &him, "m2")).is_none());
}

#[test]
fn a_device_that_cannot_open_something_asks_for_it_and_passes_it_on() {
    let (mut ann, mut ben) = (Phone::new(1, 0x11, &[2]), Phone::new(2, 0x22, &[1]));
    let him = ben.me.clone();
    ann.route(RELAY, false, Says::Passed);
    ben.route(RELAY, false, Says::Passed);
    // Ann knows of one device of his.
    ann.send(0, &him, &words("m1", NOW), |_| {});
    assert_eq!(opened(&mut ben, ann.carried()), ["m1"]);
    ann.told();
    let me = ann.me.clone();
    ben.send(0, &me, &words("b1", NOW), |_| {});
    assert_eq!(opened(&mut ann, ben.carried()), ["b1"]);
    ann.told();
    ann.send(0, &him, &words("m2", NOW), |_| {});
    let packet = ann.carried().pop().unwrap().2;

    let mut other = Phone::new(2, 0x23, &[1]);
    other.route(RELAY, false, Says::Passed);
    other.route(DIRECT, true, Says::Passed);
    other.came("p2p", Some(&me), 7, &packet);
    let told = other.told();
    assert!(told.contains(&Told::Logged(Logged::Unopened, me.clone(), String::new(), "p2p".into())));
    let carried: Vec<_> = told
        .iter()
        .filter_map(|it| if let Told::Carry(route, to, packet, by, line) = it { Some((&**route, &**to, packet.clone(), *by, *line)) } else { None })
        .collect();
    // To the account's own devices by the relay, and to her by the connection it came on.
    let [(relay, to_him, passed, RouteBy::Any, 0), (direct, to_her, ask, RouteBy::Line, 7)] = &carried[..] else { panic!("{carried:?}") };
    assert_eq!((*relay, *to_him, *direct, *to_her), ("hub", &*him, "p2p", &*me));
    ben.told();
    ben.came("hub", Some(&him), 0, passed);
    assert!(ben.told().iter().any(|it| matches!(it, Told::Came(_))), "it is the other's to open");
    ann.came("p2p", Some(&him), 0, ask);
    assert!(ann.carried().iter().any(|(_, _, packet)| {
        other.came("hub", None, 0, packet);
        other.told().iter().any(|it| matches!(it, Told::Came(_)))
    }));

    // Once each.
    other.came("hub", None, 0, &packet);
    assert_eq!(other.carried().len(), 0);
}

#[test]
fn nothing_that_comes_from_outside_can_break_or_fill_it() {
    let mut phone = Phone::new(1, 0x11, &[2]);
    let (ben, me) = (someone(2).1, phone.me.clone());
    phone.link();
    phone.route(DIRECT, true, Says::Later);
    let line = phone.told().into_iter().find_map(|it| if let Told::Dial(_, line, _) = it { Some(line) } else { None }).unwrap();
    phone.turn(|core| link_opened(core, 1, line, None));
    let mut ben_phone = Phone::new(2, 0x22, &[1]);
    ben_phone.route(DIRECT, true, Says::Passed);
    ben_phone.send(0, &me, &words("m1", NOW), |_| {});
    let good = ben_phone.carried().pop().unwrap().2;
    let mut dice = sha256(b"junk");
    for n in 0..4_000usize {
        dice = sha256(&dice);
        let mut packet = good.clone();
        match n % 4 {
            0 => packet.truncate(usize::from(dice[0]) % good.len()),
            1 => (0..3).for_each(|i| packet[usize::from(dice[i]) % good.len()] ^= dice[i + 3] | 1),
            2 => packet = dice.repeat(1 + usize::from(dice[1]) % 40),
            _ => packet[..17].copy_from_slice(&dice[..17]),
        }
        if let Some(first) = packet.first_mut().filter(|_| n % 3 > 0) {
            *first = 0x10 | *first & 15;
        }
        phone.came("p2p", Some(&ben).filter(|_| n % 2 == 0).map(|it| &**it), 1, &packet);
        let words = [
            String::from_utf8_lossy(&packet).into_owned(),
            format!(r#"{{"hello":"{}"}}"#, "ab".repeat(n % 80)),
            format!(r#"{{"ack":{n},"room":"{ben}","ok":false}}"#),
        ];
        let all = [
            LinkHeard { words: false, what: &packet },
            LinkHeard { words: true, what: words[n % 3].as_bytes() },
            LinkHeard { words: true, what: &packet },
        ];
        phone.turn(|core| link_heard(core, 1, line, all.into()));
        phone.told.retain(|it| matches!(it, Told::Came(_)));
    }
    assert_eq!(phone.told(), [], "nothing is from whoever only says that it is");
    // Answers that a slow route never takes are not piled up.
    phone.waits.clear();
    for n in 0..500 {
        ben_phone.send(0, &me, &words(&format!("n{n}"), NOW), |_| {});
        let packet = ben_phone.carried().pop().unwrap().2;
        phone.came("p2p", Some(&ben), 1, &packet);
    }
    assert!((100..200).contains(&phone.waits.len()), "{}", phone.waits.len());
    phone.wait(MINUTE + 1);
    phone.waits.clear();
    ben_phone.send(0, &me, &words("later", NOW), |_| {});
    let packet = ben_phone.carried().pop().unwrap().2;
    phone.came("p2p", Some(&ben), 1, &packet);
    assert_eq!(phone.waits.len(), 1);
}

/// A phone whose link is in, and its connection.
fn in_a_relay(phone: &mut Phone) -> u32 {
    phone.told();
    phone.link();
    let line = phone.told().into_iter().find_map(|it| if let Told::Dial(_, line, _) = it { Some(line) } else { None }).unwrap();
    phone.turn(|core| link_opened(core, 1, line, None));
    says(phone, line, json!({"hello": "ab".repeat(32), "v2": true}));
    says(phone, line, json!({"ok": true, "held": 0, "shared": ""}));
    line
}

#[test]
fn a_room_goes_on_from_where_it_was_taken_in() {
    let mut phone = Phone::new(1, 0x11, &[]);
    let (room, him) = ("cd".repeat(16), someone(2).1);
    // Joins, and is handed all there is. Where that began, what the relay said, and the number for `link_room_kept`.
    let joins = |phone: &mut Phone| {
        let line = in_a_relay(phone);
        phone.told();
        phone.turn(|core| link_join(core, 1, LinkJoin { room: &room, token: "t", ro: None, circle: None, recover: true, own: false }));
        let said = phone.told().into_iter().find_map(|it| if let Told::Say(_, _, words) = it { Json::read(&words) } else { None }).unwrap();
        let replay = said.get("replay").and_then(Json::int).unwrap();
        says(phone, line, json!({"room": &*room, "ok": true, "replay": replay, "members": json!([him.clone()]), "at": NOW, "count": 1}));
        let packet = [&[2][..], &unhex(&room).unwrap(), &unhex(&him).unwrap(), b"old"].concat();
        let end = [&[10][..], &unhex(&room).unwrap(), &(replay as u32).to_be_bytes()].concat();
        phone.turn(|core| link_heard(core, 1, line, [&packet, &end].map(|what| LinkHeard { words: false, what }).into()));
        let told = phone.told();
        let [Told::News(1, _, joined), Told::Room(1, _, from, false, packet), Told::News(1, _, end)] = &told[..] else { panic!("{told:?}") };
        assert_eq!((joined.what, joined.answers, &joined.who[..]), (RoomWord::Joined, true, &[him.clone()][..]));
        assert_eq!((from, &packet[..], end.what), (&him, &b"old"[..], RoomWord::CaughtUp));
        (said.get("after").and_then(Json::int).unwrap(), end.tag)
    };
    assert_eq!(joins(&mut phone).0, 0);
    // Only what is written down is not asked for again.
    phone.begin();
    let (after, tag) = joins(&mut phone);
    assert_eq!(after, 0);
    phone.turn(|core| link_room_kept(core, 1, &room, tag));
    phone.begin();
    let (after, _) = joins(&mut phone);
    assert!((NOW - MINUTE..NOW).contains(&after));
    // Unless it is to be had again whole.
    phone.turn(|core| link_room_afresh(core, 1, &room));
    phone.begin();
    assert_eq!(joins(&mut phone).0, 0);
}

#[test]
fn a_room_that_refused_says_whether_it_is_asked_again() {
    let (mut phone, room) = (Phone::new(1, 0x11, &[]), "cd".repeat(16));
    let line = in_a_relay(&mut phone);
    for again in [true, false] {
        phone.turn(|core| link_join(core, 1, LinkJoin { room: &room, token: "t", ro: None, circle: None, recover: false, own: false }));
        phone.told();
        says(&mut phone, line, json!({"room": &*room, "ok": false, "err": "full", "retry": again}));
        let told = phone.told();
        let [Told::News(1, _, news)] = &told[..] else { panic!("{told:?}") };
        assert_eq!((news.what, news.why, news.stays), (RoomWord::Refused, Some(RoomNo::Full), again));
    }
}

#[test]
fn a_pass_phrase_said_as_the_link_dials_makes_no_second_dial() {
    let mut phone = Phone::new(1, 0x11, &[]);
    phone.link();
    phone.turn(|core| link_opened(core, 1, 1, None));
    says(&mut phone, 1, json!({"hello": "ab".repeat(32), "v2": true}));
    says(&mut phone, 1, json!({"ok": false, "pass": "busy", "wait": 60}));
    phone.told();
    phone.wait(MINUTE);
    phone.turn(|core| link_pass(core, 1, "a phrase"));
    assert_eq!(phone.told(), [Told::Dial(1, 2, HUB.into())]);
    // One that is given while the link is down for want of it is tried at once.
    phone.turn(|core| link_opened(core, 1, 2, None));
    says(&mut phone, 2, json!({"hello": "ab".repeat(32), "v2": true}));
    says(&mut phone, 2, json!({"ok": false, "pass": "wrong"}));
    phone.told();
    phone.turn(|core| link_pass(core, 1, "another"));
    assert_eq!(phone.told(), [Told::Dial(1, 3, HUB.into())]);
    // A user replacing a phrase triggers exactly one new attempt, even mid-dial.
    phone.turn(|core| link_pass_again(core, 1, "changed"));
    assert_eq!(phone.told().iter().filter(|it| matches!(it, Told::Dial(..))).count(), 1);
}

#[test]
fn a_link_that_is_let_go_leaves_nobody_waiting() {
    let mut phone = Phone::new(1, 0x11, &[2]);
    let him = someone(2).1;
    in_a_relay(&mut phone);
    phone.it.feed(1, feed!(links));
    phone.it.feed(2, feed!(link_people));
    let all = std::mem::take(&mut phone.it.seen);
    assert_eq!((shown::<Vec<LinkNow>>(&all[0])[0].phase, shown::<Vec<LinkPerson>>(&all[1]).len()), (LinkPhase::Up, 0));
    phone.turn(|core| {
        link_send(core, 1, 5, &him, b"packet", false);
        link_ask(core, 1, 6, 5_000, false);
        net_post_quantum(core, false);
    });
    phone.told();
    phone.send(7, &him, &words("m1", NOW), |_| {});
    // Nothing that is shown of the link changed.
    assert!(phone.it.seen.is_empty());
    phone.told();
    phone.turn(|core| link_drop(core, 1));
    let told = phone.told();
    assert!(told.iter().any(|it| matches!(it, Told::LinkSent(5, LinkSent { why: Some(NotSent::Lost), .. }))), "{told:?}");
    assert!(told.contains(&Told::Yes(6, false)));
    assert!(told.iter().any(|it| matches!(it, Told::Sent(7, NetWent { via: None, .. }))));
    phone.turn(|core| {
        link_send(core, 1, 8, &him, b"packet", false);
        link_room_keep(core, 1, 9, "cd", b"packet", 1_000);
        assert!(!link_tell(core, 1, "{}"));
    });
    assert!(matches!(&phone.told()[..], [Told::LinkSent(8, LinkSent { why: Some(NotSent::NotConnected), .. }), Told::Yes(9, false)]));
}

#[test]
fn what_someone_was_reached_by_is_known_from_the_last_run() {
    let (mut phone, ben) = (Phone::new(1, 0x11, &[2, 3]), someone(2).1);
    let used = |who: &str, at| RouteUsed { who: who.into(), sent_by: "lan".into(), sent_at: at, came_by: String::new(), came_at: 0 };
    phone.it.feed(1, feed!(routes_used));
    phone.it.seen.clear();
    phone.turn(|core| {
        routes_used_before(core, (0..300).map(|n| used(&hex(&[7, n as u8, (n >> 8) as u8].repeat(6)[..16]), n)).chain([used(&ben, 400)]).collect())
    });
    let all = shown::<RoutesUsed>(phone.it.seen.last().unwrap());
    assert_eq!((all.used.len(), all.used.last().map(|it| &it.who)), (200, Some(&ben)));
    phone.it.seen.clear();
    phone.turn(|core| routes_used_before(core, vec![]));
    assert!(phone.it.seen.is_empty());
    phone.route(RELAY, false, Says::Passed);
    phone.send(1, &ben, &words("m1", NOW), |_| {});
    let news = shown::<RoutesUsed>(phone.it.seen.last().unwrap());
    assert!(!news.whole);
    assert_eq!(news.used.iter().map(|it| (&it.who, &*it.sent_by, it.sent_at)).collect::<Vec<_>>(), [(&ben, "hub", NOW)]);
    let next = someone(3).1;
    phone.send(2, &next, &words("m2", NOW), |_| {});
    let after = shown::<RoutesUsed>(phone.it.seen.last().unwrap());
    assert!(after.whole);
    assert_eq!(after.used.len(), 200);
    assert_eq!(after.used.last().unwrap().who, next);
    assert!(!after.used.iter().any(|it| it.who == all.used[0].who));
    phone.turn(routes_used_forget);
    let none = shown::<RoutesUsed>(phone.it.seen.last().unwrap());
    assert!(none.whole && none.used.is_empty());
}

fn assert_erased_secrets(told: &[Told]) {
    let mut erased: Vec<_> = told
        .iter()
        .filter_map(|it| match it {
            Told::Secret(name, value) if value.is_empty() => Some(name.as_str()),
            _ => None,
        })
        .collect();
    erased.sort_unstable();
    assert_eq!(erased, ["fs_prekeys", "p2p_node", "p2p_where"]);
}

#[test]
fn forget_erases_all_network_secrets_before_any_route_starts() {
    let mut it = Device::new([]);
    it.turn(net_forget);
    let asked: Vec<_> = it.asked.iter().map(|one| told(one.question, &one.given)).collect();
    assert_erased_secrets(&asked);
}

/// A device that is off its account's list forgets its keys, and its app goes on.
#[test]
fn friends_are_still_reached_after_the_keys_are_forgotten() {
    let (mut phone, ben) = ann();
    phone.route(NEAR, true, Says::Passed);
    phone.turn(|core| routes_are(core, vec!["lan".into()], vec![]));
    phone.send(1, &ben, &words("m1", NOW), |_| {});
    let before = phone.secrets.clone();
    assert!(!before.is_empty() && phone.carried().len() == 1);

    phone.turn(net_forget);
    assert_eq!(phone.secrets, "");
    phone.told();
    phone.send(2, &ben, &words("m2", phone.it.now), |_| {});
    assert_eq!(phone.carried().len(), 1, "it goes by the route that was there");
    assert!(!phone.secrets.is_empty() && phone.secrets != before, "sealed with new keys");
    let me = phone.me.clone();
    let mut ben_phone = Phone::new(2, 0x22, &[1]);
    ben_phone.route(NEAR, true, Says::Passed);
    ben_phone.send(1, &me, &words("b1", NOW), |_| {});
    let packet = ben_phone.carried().pop().unwrap().2;
    phone.told();
    phone.came("lan", Some(&ben), 1, &packet);
    assert!(phone.told().iter().any(|it| matches!(it, Told::Came(..))), "and what a friend says comes");
}

#[test]
fn nothing_new_goes_out_for_an_account_that_was_left() {
    let (mut phone, ben) = ann();
    phone.route(NEAR, false, Says::Passed);
    phone.route(DIRECT, false, Says::Later);
    phone.turn(|core| routes_are(core, ["lan", "p2p"].map(String::from).into(), vec![]));
    // One waits for its answer, and one for a route to say whether it took it.
    phone.send(1, &ben, &words("m1", NOW), |_| {});
    phone.send(2, &ben, &words("m2", NOW), |it| it.only = Some(vec!["p2p".into()]));
    let mut ben_phone = Phone::new(2, 0x22, &[1]);
    ben_phone.route(DIRECT, true, Says::Passed);
    let me = phone.me.clone();
    ben_phone.send(0, &me, &words("b1", NOW), |_| {});
    let packet = ben_phone.carried().pop().unwrap().2;
    phone.came("p2p", Some(&ben), 1, &packet);
    let waits = std::mem::take(&mut phone.waits);
    assert_eq!(waits.len(), 2);
    phone.turn(net_save);
    assert!(["fs_peers", "seen_env_tail"].iter().all(|it| phone.it.kept.get(*it).is_some_and(|it| !it.is_empty())), "{:?}", phone.it.kept);
    phone.told();

    phone.turn(net_forget);
    assert_erased_secrets(&phone.told);
    assert_eq!((phone.secrets.as_str(), phone.sent(1), phone.sent(2)), ("", None, None));
    // What people noted of a friend's devices is theirs to forget.
    phone.it.kept.remove("friend_devices");
    assert!(phone.it.kept.values().all(String::is_empty), "{:?}", phone.it.kept);
    for ticket in waits {
        phone.it.answer(ticket, Some(&bytes(RouteTook { how: RouteHow::NotLinked, why: String::new() })));
        phone.hear();
    }
    assert!(phone.sent(2).is_some_and(|it| it.via.is_none()));
    // What was on its way still goes by the route that is left, and then no more.
    phone.wait(DAY);
    phone.told();
    phone.wait(DAY);
    assert_eq!(phone.carried(), []);

    // Nor by the routes of the next account, where it was not known yet which of them reach whom.
    phone.begin();
    phone.route(NEAR, false, Says::Passed);
    phone.told();
    let (key, envelope, device) = (phone.keys[&ben], words("m3", phone.it.now).write(), phone.device.clone());
    phone.it.turn(|core| net_send(core, NetSend { number: 3, to: &ben, key: Some(&key), envelope: &envelope, ..SEND }));
    phone.it.turn(|core| {
        net_begin(core, &ben, &device, None, 0);
        route_is(core, NEAR);
    });
    phone.hear();
    assert!(phone.sent(3).is_some_and(|it| it.via.is_none()) && phone.carried().is_empty());
}
