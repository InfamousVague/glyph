//! The account's own room: where its devices meet though each is on the relay nearest to it.
//!
//! A relay hands what an account sends its own name to the devices that are on it, and to no other relay. A room is kept in
//! one place by all of Uplink's relays, for a month. Its name and token are made of the key that the account's devices
//! share, and the relay lets into it only who signs in as the account.
//!
//! What a device puts there is `[1][n][its name, n bytes][a packet as the routes carry them]`, by one of two routes: the one
//! has the room keep it for whoever comes later, the other is for those that are there now. What the relay doesn't say is
//! from this account is not taken.
use super::board::{self, Letter, NetWent, NotSent, Route, Then, Way};
use super::{Net, links};
use crate::crypto::sha256;
use crate::files::{hex, unhex};
use crate::json;
use crate::json::{Json, Map};
use crate::packets::digits;
use crate::packets::envelope::Envelope;
use crate::packets::packet::MOST;
use crate::relays::link::{Join, Link, LinkPhase, News};
use crate::relays::wire::How;
use crate::running::{Core, Next, net_sent};
use crate::time::{DAY, HOUR, MINUTE, SECOND};
use crate::{calls, names, wire};
use std::collections::{HashMap, VecDeque};

wire! {
    /// Another device of the account, by the name its relay knows it by, and when it was last heard in the room.
    pub struct OwnDevice {
        pub device: String,
        pub at: i64,
    }
    pub struct OwnRoomNow {
        /// The room's name; empty where there is none.
        pub room: String,
        pub joined: bool,
        /// The room is still handing over what it kept for this device, or that is not taken in yet.
        pub handing: bool,
        /// The one heard last comes last.
        pub heard: Vec<OwnDevice>,
    }
    /// How long things are given, in milliseconds.
    pub struct OwnPace {
        /// For the room to say that it keeps something, and for the relay to answer the join on a new connection.
        pub kept: i64,
        pub join: i64,
        /// Between two times this device says that it is here, and before it says so again to a device it had not heard of or
        /// where the room did not keep it.
        pub hello: i64,
        pub again: i64,
    }
    /// An envelope for the account's other devices.
    pub struct OwnSend<'a> {
        /// `net_sent` says under this number what became of it.
        pub number: u32,
        /// What the account's devices share.
        pub key: &'a [u8],
        /// As JSON.
        pub envelope: &'a [u8],
        /// By the relay, and not straight to a device there is a connection to.
        pub relay_only: bool,
        /// By the room too; none where the relay is enough.
        pub room: Option<OwnHow>,
        /// By the room alone: it is for devices on other relays, or answers one that is there.
        pub room_only: bool,
    }
}

names! {
    /// Whom the room has something for.
    pub enum OwnHow {
        /// Those that come within the month too, where the account is known to have another device.
        Kept,
        /// Those that are there now.
        Live,
    }
}

calls! {
    turn {
        /// Goes into the room of the account whose devices share this key, over a link, as the device with this name; or with
        /// no link leaves the one there is. Its two routes are there after it.
        pub fn own_begin(core: &mut Core, link: Option<u32>, key: &[u8], device: &str, pace: Option<OwnPace>) {
            leave(core);
            let pace = pace.unwrap_or(PACE);
            let named = (1..=LONGEST_NAME).contains(&device.len());
            if let Some((link, key)) = link.zip(key.try_into().ok()).filter(|_| named) {
                begin(core, link, key, device, pace);
            }
        }
        /// Sends something to the account's other devices.
        pub fn own_send(core: &mut Core, it: OwnSend) {
            let number = it.number;
            let then = move |core: &mut Core, sent| net_sent(core, number, sent);
            match Envelope::read(it.envelope) {
                Some(envelope) => {
                    let (relay, room) = (if it.room_only { By::No } else if it.relay_only { By::Relay } else { By::Any }, it.room);
                    send(core, envelope, it.key.try_into().ok(), relay, room, Box::new(then));
                }
                None => then(core, NetWent::not(NotSent::NoRoute)),
            }
        }
    }
    feed {
        pub fn own_room(core: &Core, first: bool) -> Option<OwnRoomNow> {
            core.net.own.shown.clone().filter(|_| first || core.net.own.new)
        }
    }
}

/// How the names begin that it keeps things under: the devices that were heard, and when this one said it is here.
pub const KEPT: [&str; 2] = ["own_room_heard|", "own_hello|"];
/// The two routes, for those that come later and for those that are there.
pub const LATER: &str = "own";
pub const LIVE: &str = "own-live";
/// What a device says as it comes in, so that the others know that the account has it.
const HELLO: &str = "mine-here";

const PACE: OwnPace = OwnPace { kept: 5 * SECOND, join: 5 * SECOND, hello: 7 * DAY, again: MINUTE };
/// How many devices are remembered, and for how long: as many as a relay holds of one account.
const HEARD_MOST: usize = 8;
const HEARD_FOR: i64 = 60 * DAY;
const LONGEST_NAME: usize = 64;
/// How many envelopes are remembered that the room keeps: none is put there twice.
const KEEPS_MOST: usize = 1000;

/// By which of the account's other routes something goes.
#[derive(Clone, Copy, PartialEq)]
pub enum By {
    No,
    Relay,
    Any,
}

struct Heard {
    device: String,
    at: i64,
    /// When that was last written down.
    kept_at: i64,
}

struct There {
    link: u32,
    key: [u8; 32],
    device: String,
    room: String,
    token: String,
    /// What the room's name is made of besides the account's key, and that key: the relay checks that it is the account's.
    base: String,
    owner: Vec<u8>,
    joined: bool,
    handing: bool,
    /// How far the room has handed over what it kept, until all of that is taken in here.
    handed: Option<u32>,
    heard: Vec<Heard>,
    keeps: VecDeque<String>,
    /// Those being put there to be kept now, and who waits for what becomes of them.
    keeping: HashMap<String, Vec<Then>>,
    /// What is done once the room is joined, or is not after all.
    waiting: Vec<(i64, Next)>,
    hello: Hello,
}

#[derive(Default)]
struct Hello {
    /// A device was heard for the first time while this one was not in the room.
    owed: bool,
    saying: bool,
    missed: u32,
    again: Option<i64>,
}

#[derive(Default)]
pub struct Own {
    there: Option<There>,
    pace: OwnPace,
    /// What went both by the relay and by the room, until it is known what became of it by each.
    both: Vec<Both>,
    numbers: u32,
    shown: Option<OwnRoomNow>,
    new: bool,
}

struct Both {
    number: u32,
    by_relay: Option<NetWent>,
    in_room: Option<NetWent>,
    then: Then,
}

impl Default for OwnPace {
    fn default() -> Self {
        PACE
    }
}

impl Own {
    pub fn wake(&self) -> Option<i64> {
        let it = self.there.as_ref()?;
        it.waiting.iter().map(|(until, _)| *until).chain(it.hello.again).min()
    }

    /// Has the feed see what changed.
    pub fn look(&mut self) {
        let heard = |it: &There| it.heard.iter().map(|it| OwnDevice { device: it.device.clone(), at: it.at }).collect();
        let now = self.there.as_ref().map_or(OwnRoomNow { room: String::new(), joined: false, handing: false, heard: Vec::new() }, |it| OwnRoomNow {
            room: it.room.clone(),
            joined: it.joined,
            handing: it.handing,
            heard: heard(it),
        });
        self.new = self.shown.as_ref() != Some(&now);
        self.shown = Some(now);
    }

    pub fn settle(&mut self) {
        self.new = false;
    }

    fn is(&self, link: u32) -> bool {
        self.there.as_ref().is_some_and(|it| it.link == link)
    }

    pub fn is_room(&self, link: u32, room: &str) -> bool {
        self.there.as_ref().is_some_and(|it| it.link == link && it.room == room)
    }
}

impl There {
    /// Lets go of the devices not heard for long, and of all but the latest.
    fn forget(&mut self, now: i64) {
        self.heard.retain(|it| now - it.at <= HEARD_FOR);
        self.heard.drain(..self.heard.len().saturating_sub(HEARD_MOST));
    }

    fn has_others(&mut self, now: i64) -> bool {
        self.forget(now);
        !self.heard.is_empty()
    }
}

/// The room's name and token, and what the name is made of.
pub(super) fn names_of(key: &[u8; 32], owner: &[u8]) -> (String, String, String) {
    let mark = |mark: &[u8]| hex(&sha256(&[mark, key].concat()));
    let base = mark(b"uplink own devices room v1")[..32].to_owned();
    let room = sha256(&[b"ghost-adm|", &unhex(&base).unwrap_or_default()[..], owner].concat());
    (hex(&room[..16]), mark(b"uplink own devices token v1"), base)
}

fn begin(core: &mut Core, link: u32, key: [u8; 32], device: &str, pace: OwnPace) {
    let Some(owner) = core.net.links.link(link).map(|it| it.key.clone()) else { return };
    let (room, token, base) = names_of(&key, &owner);
    let kept = Json::read(core.kept(&heard_name(&room)));
    let mut heard: Vec<_> =
        kept.iter().flat_map(Json::members).filter_map(|(name, at)| Some((name, at.int()?))).filter(|(name, _)| *name != device).collect();
    heard.sort_by_key(|(_, at)| *at);
    let heard = heard.into_iter().map(|(name, at)| Heard { device: name.clone(), at, kept_at: at }).collect();
    let (keeps, keeping, waiting, hello) = Default::default();
    let device = device.to_owned();
    let mut there =
        There { link, key, device, room, token, base, owner, joined: false, handing: false, handed: None, heard, keeps, keeping, waiting, hello };
    there.forget(core.now);
    let own = &mut core.net.own;
    (own.there, own.pace) = (Some(there), pace);
    for (id, keeps) in [(LATER, true), (LIVE, false)] {
        core.net.board.route_is(Route::own(id, link, keeps, MOST));
    }
    join(core);
    changed(core);
}

fn leave(core: &mut Core) {
    core.net.board.route_gone(LATER);
    core.net.board.route_gone(LIVE);
    let Some(it) = core.net.own.there.take() else { return };
    links::with(core, it.link, |link, _| link.leave(&it.room));
    let gone = NetWent::not(NotSent::NotThere);
    it.keeping.into_values().flatten().for_each(|then| then(core, gone.clone()));
    it.waiting.into_iter().for_each(|(_, then)| then(core));
}

fn heard_name(room: &str) -> String {
    format!("{}{room}", KEPT[0])
}

fn join(core: &mut Core) {
    let Some(it) = &core.net.own.there else { return };
    let ro = json!({"base": it.base.as_str(), "owner": hex(&it.owner), "only": true}).into_map();
    let one = Join { room: it.room.clone(), token: it.token.clone(), ro: Some(ro), circle: None, recover: false, own: true };
    links::with(core, it.link, |link, now| link.join(now, one));
}

fn link(core: &Core) -> Option<(&There, &Link)> {
    let it = core.net.own.there.as_ref()?;
    Some((it, core.net.links.link(it.link)?))
}

fn is_up(core: &Core) -> bool {
    link(core).is_some_and(|(_, link)| link.state == LinkPhase::Up)
}

/// Whether the relay has yet to answer the join on a connection that has just signed in.
fn coming(core: &Core) -> bool {
    link(core).is_some_and(|(it, link)| !it.joined && link.state == LinkPhase::Up && link.joins(&it.room))
}

/// Whether a route of the room takes anything now. Where the relay keeps the rooms itself since it can't reach their relay,
/// what is kept there never comes to the account's devices on others.
pub fn is_open(net: &Net, keeps: bool) -> bool {
    let Some(it) = net.own.there.as_ref().filter(|it| it.joined) else { return false };
    net.links.link(it.link).is_some_and(|link| link.state == LinkPhase::Up && !(keeps && link.welcome.rooms.as_deref() == Some("")))
}

/// The state of a link changed.
pub fn state(core: &mut Core, of: u32, now: LinkPhase) {
    if !core.net.own.is(of) {
        return;
    }
    let up = now == LinkPhase::Up;
    if let Some(it) = &mut core.net.own.there {
        // The relay hands over what the room kept as it is signed in to.
        (it.joined, it.handing) = (it.joined && up, up);
    }
    // A room that was refused is asked for again on the next connection.
    if up && link(core).is_some_and(|(it, link)| !link.joins(&it.room)) {
        join(core);
    }
    changed(core);
}

/// Something of the room.
pub fn news(core: &mut Core, news: News) {
    let up = is_up(core);
    let Some(it) = &mut core.net.own.there else { return };
    let was = it.joined;
    match news {
        News::Packet { from, bytes } => return came(core, &from, &bytes),
        News::CaughtUp(tag) => return caught_up(core, tag),
        News::Joined(_) => it.joined = up,
        News::Gone { .. } | News::Out => it.joined = false,
        _ => {}
    }
    let comes = it.joined && !was;
    changed(core);
    if comes {
        say_here(core, false);
    }
}

/// All that the room kept for this device has come.
fn caught_up(core: &mut Core, tag: u32) {
    if let Some(it) = &mut core.net.own.there {
        it.handed = Some(tag);
    }
    taken_in(core);
}

/// The place the room is asked from next moves on once nothing of what it handed over waits any more. Where some of that
/// found no room to wait, the room is gone into anew, and hands it all over again.
pub fn taken_in(core: &mut Core) {
    let Net { board, own, .. } = &mut *core.net;
    let Some(it) = own.there.as_mut().filter(|_| !board.waits.has_of(&board.me())) else { return };
    let Some(tag) = it.handed.take() else { return };
    it.handing = std::mem::take(&mut board.waits.full);
    let (link, room, again) = (it.link, it.room.clone(), it.handing);
    it.joined &= !again;
    if again {
        links::with(core, link, |it, _| it.leave(&room));
        join(core);
    } else {
        links::with(core, link, |it, _| it.room_kept(&room, tag));
    }
}

/// Goes on with what waited for the join.
fn changed(core: &mut Core) {
    if !coming(core)
        && let Some(it) = &mut core.net.own.there
    {
        std::mem::take(&mut it.waiting).into_iter().for_each(|(_, then)| then(core));
    }
}

/// Does something once this device is in the room, or it is known that it won't be soon.
fn when_in(core: &mut Core, then: Next) {
    let until = core.now + core.net.own.pace.join;
    let coming = coming(core);
    match &mut core.net.own.there {
        Some(it) if coming => it.waiting.push((until, then)),
        _ => then(core),
    }
}

pub fn woke(core: &mut Core) {
    let now = core.now;
    let Some(it) = &mut core.net.own.there else { return };
    let late: Vec<_> = it.waiting.extract_if(.., |(until, _)| *until <= now).collect();
    let again = it.hello.again.take_if(|at| *at <= now).is_some();
    late.into_iter().for_each(|(_, then)| then(core));
    if again {
        say_here(core, true);
    }
}

// What comes.

fn came(core: &mut Core, from: &str, frame: &[u8]) {
    let Some(me) = digits(from).filter(|_| link(core).is_some_and(|(_, link)| link.id == from)) else { return };
    let Some((name, packet)) = unframe(frame) else { return };
    // What this device put there is handed back to it as it joins.
    if core.net.own.there.as_ref().is_none_or(|it| it.device == name) {
        return;
    }
    let first = heard(core, name);
    board::came(core, Some(me), Way { route: LIVE.into(), device: Some(name.into()), ..Way::default() }, packet);
    if first {
        say_here(core, true);
    }
}

fn unframe(frame: &[u8]) -> Option<(&str, &[u8])> {
    let ([1, n], rest) = frame.split_first_chunk()? else { return None };
    let (name, packet) = rest.split_at_checked((*n).into()).filter(|_| (1..=LONGEST_NAME).contains(&(*n).into()))?;
    Some((str::from_utf8(name).ok()?, packet)).filter(|_| !packet.is_empty())
}

/// Another device was heard. True for the first time.
fn heard(core: &mut Core, name: &str) -> bool {
    let now = core.now;
    let Some(it) = &mut core.net.own.there else { return false };
    it.forget(now);
    let had = it.heard.iter().position(|it| it.device == name).map(|at| it.heard.remove(at));
    let first = had.is_none();
    let kept_at = had.map(|it| it.kept_at).filter(|at| now - at < HOUR);
    it.heard.push(Heard { device: name.into(), at: now, kept_at: kept_at.unwrap_or(now) });
    it.forget(now);
    if kept_at.is_none() {
        let all = it.heard.iter().map(|it| (it.device.clone(), Json::Int(it.at))).collect();
        let name = heard_name(&it.room);
        core.keep(&name, Json::Map(Map(all)).to_string());
    }
    first
}

// What goes.

/// Has the room take a packet: to keep, or for whoever is there.
pub fn put(core: &mut Core, keeps: bool, packet: &[u8], then: impl FnOnce(&mut Core, Result<bool, NotSent>) + Send + 'static) {
    let up = is_up(core);
    let Some(it) = core.net.own.there.as_ref().filter(|_| is_open(&core.net, keeps)) else {
        return then(core, Err(if up { NotSent::NotThere } else { NotSent::NotConnected }));
    };
    let frame = [&[1, it.device.len() as u8], it.device.as_bytes(), packet].concat();
    let (link, room, within) = (it.link, it.room.clone(), core.net.own.pace.kept);
    if keeps {
        links::keep(core, link, &room, &frame, within, Box::new(|core, kept| then(core, if kept { Ok(true) } else { Err(NotSent::NotKept) })));
    } else {
        let went = links::with(core, link, |it, _| it.send_room(&room, &frame, How::Now));
        then(core, if went == Some(true) { Ok(false) } else { Err(NotSent::NotThere) });
    }
}

/// Whether the account's devices are handing messages over to each other.
pub fn is_handing(core: &Core) -> bool {
    core.net.own.there.as_ref().is_some_and(|it| it.handing)
}

/// Sends an envelope to the account's other devices, with the key they share.
pub fn tell(core: &mut Core, envelope: Envelope, by: By, room: Option<OwnHow>, then: impl FnOnce(&mut Core, NetWent) + Send + 'static) {
    let board = &core.net.board;
    let key = board.keys.get(&board.me()).copied();
    send(core, envelope, key, by, room, Box::new(then));
}

/// Sends an envelope to the account's other devices: by the relay, which keeps it for those that are away from it; and by
/// the room where that is asked for, which has it for those on other relays too. The room failing never makes what the relay
/// took look unsent; but what only the relay keeps, where the room was to, is said to have been passed on and not kept, and
/// goes again until a device says that it has it.
fn send(core: &mut Core, envelope: Envelope, key: Option<[u8; 32]>, by: By, room: Option<OwnHow>, then: Then) {
    let now = core.now;
    let coming = coming(core);
    let there = core.net.own.there.as_mut();
    let (is_in, others) = there.map_or((false, false), |it| (it.joined || coming, it.has_others(now) || envelope.kind == HELLO));
    let keeping = room == Some(OwnHow::Kept) && others;
    let in_room = is_in && (keeping || room == Some(OwnHow::Live));
    let only_relay = move |sent: NetWent| {
        let held = sent.held && (sent.acked || !keeping);
        NetWent { held, ..sent }
    };
    let letter = |core: &Core, only: &[&str]| {
        let only = Some(only.iter().map(|it| (*it).into()).collect());
        Letter { only, ..Letter::new(core.net.board.me(), key, envelope.clone()) }
    };
    let routes: &[&str] = if by == By::Relay { &["hub"] } else { &["hub", "p2p", "lan"] };
    if !in_room {
        return if by == By::No {
            then(core, NetWent::not(NotSent::NoOwnRoom));
        } else {
            let letter = letter(core, routes);
            board::send(core, letter, Box::new(move |core, sent| then(core, only_relay(sent))));
        };
    }
    let route = if keeping { LATER } else { LIVE };
    let to_room = letter(core, &[route]);
    if by == By::No {
        return by_room(core, to_room, keeping, then);
    }
    let own = &mut core.net.own;
    own.numbers += 1;
    let number = own.numbers;
    own.both.push(Both { number, by_relay: None, in_room: None, then });
    by_room(core, to_room, keeping, Box::new(move |core, sent| went(core, number, |both| both.in_room = Some(sent), only_relay)));
    let letter = letter(core, routes);
    board::send(core, letter, Box::new(move |core, sent| went(core, number, |both| both.by_relay = Some(sent), only_relay)));
}

/// It is known what became of something by the relay, or by the room; and once both are, of it.
fn went(core: &mut Core, number: u32, which: impl FnOnce(&mut Both), only_relay: impl Fn(NetWent) -> NetWent) {
    let both = &mut core.net.own.both;
    let Some(at) = both.iter().position(|it| it.number == number) else { return };
    which(&mut both[at]);
    if both[at].by_relay.is_none() || both[at].in_room.is_none() {
        return;
    }
    let Both { by_relay: Some(by_relay), in_room: Some(in_room), then, .. } = both.remove(at) else { return };
    let kept = in_room.via.is_some() && in_room.held;
    let sent = match by_relay.via {
        Some(_) if by_relay.acked || (kept && by_relay.held) => by_relay,
        Some(_) if !kept => only_relay(by_relay),
        None if in_room.via.is_none() => NetWent { tried: [by_relay.tried, in_room.tried].concat(), ..in_room },
        _ => in_room,
    };
    then(core, sent);
}

/// By the room alone, once this device is in it. What is to be kept is put there once, however often it is sent.
fn by_room(core: &mut Core, letter: Letter, keep: bool, then: Then) {
    let id = letter.envelope.id.clone();
    let Some(it) = core.net.own.there.as_mut().filter(|_| keep) else {
        return when_in(core, Box::new(|core| board::send(core, letter, then)));
    };
    if it.keeps.contains(&id) {
        return then(
            core,
            NetWent {
                via: Some(LATER.into()),
                held: true,
                acked: false,
                tried: vec![board::NetTry { route: LATER.into(), why: None, said: String::new() }],
            },
        );
    }
    let waiting = it.keeping.entry(id.clone()).or_default();
    waiting.push(then);
    if waiting.len() > 1 {
        return;
    }
    let room = it.room.clone();
    when_in(
        core,
        Box::new(move |core| {
            board::send(
                core,
                letter,
                Box::new(move |core, sent| {
                    let Some(it) = core.net.own.there.as_mut().filter(|it| it.room == room) else { return };
                    if sent.held && sent.via.is_some() {
                        it.keeps.push_back(id.clone());
                        it.keeps.drain(..it.keeps.len().saturating_sub(KEEPS_MOST));
                    }
                    it.keeping.remove(&id).into_iter().flatten().for_each(|then| then(core, sent.clone()));
                }),
            );
        }),
    );
}

/// Says to the room that this device is here, for it to keep: as it comes in, once a week; and to a device heard for the
/// first time, or where it was not kept, soon (`soon`), though not within a minute of the last time.
fn say_here(core: &mut Core, soon: bool) {
    let now = core.now;
    let Some((it, link)) = link(core) else { return };
    let name = format!("{}{}|{}|{}", KEPT[1], it.device, link.rooms_at(), it.room);
    let (last, device, key) = (core.kept(&name).parse().unwrap_or(0), it.device.clone(), it.key);
    let own = &mut core.net.own;
    let pace = own.pace.clone();
    let Some(it) = &mut own.there else { return };
    if !it.joined {
        it.hello.owed |= soon;
        return;
    }
    let every = if soon || it.hello.owed { pace.again } else { pace.hello };
    // A time ahead of the clock is from before it was set back.
    if it.hello.saying || (last <= now && now - last < every) {
        return;
    }
    it.hello.saying = true;
    let room = it.room.clone();
    let hello = Envelope { ack: false, ..Envelope::new(HELLO, json!({"d": device}).into_map(), now) };
    let then = move |core: &mut Core, sent: NetWent| {
        let Some(it) = core.net.own.there.as_mut().filter(|it| it.room == room) else { return };
        it.hello.saying = false;
        if sent.via.is_some() && sent.held {
            it.hello = Hello::default();
            core.keep(&name, now.to_string());
        } else {
            it.hello.again = Some(core.now + (pace.again << it.hello.missed.min(6)));
            it.hello.missed += 1;
        }
    };
    send(core, hello, Some(key), By::No, Some(OwnHow::Kept), Box::new(then));
}
