//! The switchboard: which way an envelope goes to someone, and what is done with one that came.
//!
//! The ways to the account's and its friends' devices are its [`Route`]s, in the order the person has them. A relay's is
//! one of the [`links`]. Local links and radios are carried here too. A route the device runs itself is asked whether it
//! reaches someone and to carry the bytes.
//!
//! An envelope is sealed once and tried by one route after another, until the one it is for has answered. What nobody
//! answered is held for some minutes: a device of theirs that couldn't open it asks for it again.
use super::adapter::NetworkNotice;
use super::{Net, NetDevice, kinds, links, own};
use crate::files::hex;
use crate::packets::envelope::Envelope;
use crate::packets::packet::{Form, pieces, split, wrap};
use crate::packets::prekeys::SECRETS;
use crate::packets::{Came, Known, Name, Packets, Pass, What};
use crate::people::new_devices;
use crate::relays::link::Sent;
use crate::running::{Core, keep_secret, net_logged, route_reaches, route_send};
use crate::time::MINUTE;
use crate::{calls, friends, names, wire};
use std::collections::HashMap;

wire! {
    /// A way to other devices.
    pub struct RouteIs<'a> {
        pub id: &'a str,
        /// The link it goes by, for a relay's. Any other is asked to carry something with `route_send`.
        pub link: Option<u32>,
        /// Whether it carries anything now. Of a relay's its link says that.
        pub up: bool,
        /// The most bytes it takes in one, and in how many pieces it takes a packet that is longer.
        pub max_packet: u32,
        pub max_parts: u32,
        /// It costs the person something each time.
        pub metered: bool,
        /// An answer comes back by it within moments, and is waited for so many milliseconds.
        pub live: bool,
        pub answer_within: i64,
        /// It carries by connections to single devices, of which there may be none.
        pub links: bool,
        /// It wakes an app that is closed.
        pub wakes: bool,
        /// It carries only what is sent by its name.
        pub named: bool,
    }
    /// A route that reaches someone, and whether a connection of its to one of their devices is open now.
    pub struct RouteTo {
        pub id: String,
        pub linked: bool,
    }
    /// What became of what a route was asked to carry.
    pub struct RouteTook {
        pub how: RouteHow,
        /// Why it failed, in words to show.
        pub why: String,
    }
    /// What someone last went by, and what last came from them; 0 where nothing did.
    pub struct RouteUsed {
        pub who: String,
        pub sent_by: String,
        pub sent_at: i64,
        pub came_by: String,
        pub came_at: i64,
    }
    pub struct RoutesUsed {
        /// Whether this is all there is, and not only what changed.
        pub whole: bool,
        pub used: Vec<RouteUsed>,
    }
    /// What became of an envelope.
    pub struct NetWent {
        /// The route that took it first; none where none did.
        pub via: Option<String>,
        /// It is kept for them there, and was not handed to them.
        pub held: bool,
        pub acked: bool,
        pub tried: Vec<NetTry>,
    }
    pub struct NetTry {
        /// Empty where it came to no route.
        pub route: String,
        /// Why the route did not take it; none where it did.
        pub why: Option<NotSent>,
        /// The route's own words for that, with `Failed`.
        pub said: String,
    }
    /// An envelope that came, and the way it did.
    pub struct NetCame {
        pub from: String,
        pub notice: Option<NetworkNotice>,
        pub route: String,
        /// Which of the sender's devices it is from, where the relay says.
        pub device: Option<String>,
        /// Where it is from on a route that has addresses of its own, as a phone number.
        pub address: Option<String>,
        /// The connection of the route's it came on, by the number `route_came` gave; 0 where it said none.
        pub line: u32,
        /// As JSON.
        pub envelope: Vec<u8>,
    }
}

names! {
    /// How a route is to carry something.
    pub enum RouteBy {
        Any,
        /// The same, but nobody wrote it: no app is to be woken or anyone told.
        Quiet,
        /// Only by a connection to one of their devices that is open now.
        Linked,
        /// By the connection something came on, which it answers.
        Line,
    }

    pub enum RouteHow {
        /// Handed to them.
        Passed,
        /// Kept for them.
        Held,
        /// No connection to them is open.
        NotLinked,
        Failed,
    }

    /// What a ledger is told of an envelope: a route handed it to them or kept it for them; it came from them, or they have
    /// it; or something of theirs came that this device can't open.
    pub enum Logged { Passed, Held, Came, Answered, Unopened }

    /// Why something did not go.
    pub enum NotSent {
        NoRoute,
        DirectOff,
        DirectLong,
        DirectDenied,
        DirectUnknown,
        DirectUnreached,
        DirectClosed,
        /// They started over with new keys.
        StartedOver,
        /// This account did, on another device.
        OwnStartedOver,
        /// It was to be sealed, and no key is held for them.
        NoKey,
        NotConnected,
        /// The relay did not answer.
        Silent,
        /// The connection went first.
        Lost,
        /// Too much is held for them already.
        Full,
        /// Their relay can't be reached from this account's.
        Far,
        /// Their relay would not take it.
        Refused,
        /// The relay does not know yet where this account lives.
        NoHome,
        /// Too much was sent to other relays lately.
        Busy,
        /// The relay would not take it.
        NotTaken,
        /// The route says why.
        Failed,
        /// This device is not in the account's own room, or was not in time; or that is not where the others would find it.
        NotThere,
        NoOwnRoom,
        /// The room did not say that it keeps it.
        NotKept,
    }
}

calls! {
    now {
        /// That in words to show.
        pub fn not_sent_words(why: NotSent) -> String {
            why.words().into()
        }
    }
}

impl NotSent {
    pub fn words(self) -> &'static str {
        match self {
            Self::DirectOff => "Direct is switched off",
            Self::DirectLong => "too long for a direct link",
            Self::DirectDenied => "this device does not link with them now",
            Self::DirectUnknown => "no device of theirs is known",
            Self::DirectUnreached => "none of their devices could be reached directly",
            Self::DirectClosed => "no link to them is open now",
            Self::NoRoute => "no route reaches them now",
            Self::StartedOver => "they started over with new keys",
            Self::OwnStartedOver => "this account started over with new keys on another device",
            Self::NoKey => "no key is held for them, and it was to be sealed",
            Self::NotConnected => "not connected to the relay server",
            Self::Silent => "the relay server did not answer",
            Self::Lost => "the connection was lost",
            Self::Full => "their relay, or yours, is holding too much for them already",
            Self::Far => "their relay can't be reached from yours",
            Self::Refused => "their relay would not take it",
            Self::NoHome => "your relay didn't know where you live yet; it has been told, and it goes again",
            Self::Busy => "you have sent a lot to other relays just now; it goes again in a while",
            Self::NotTaken | Self::Failed => "the relay server would not take it",
            Self::NotThere => "not in that room",
            Self::NoOwnRoom => "not in the account's own room",
            Self::NotKept => "the room did not confirm storage",
        }
    }
}

impl NetTry {
    /// Why the route did not take it, in words to show.
    pub fn words(&self) -> Option<&str> {
        self.why.map(|why| if why == NotSent::Failed { &*self.said } else { why.words() })
    }
}

impl NetWent {
    /// It went by no route.
    pub fn not(why: NotSent) -> Self {
        Self { via: None, held: false, acked: false, tried: vec![NetTry { route: String::new(), why: Some(why), said: String::new() }] }
    }
}

/// A route that takes no more than this at a time carries envelopes with nothing added to them.
pub(super) const SMALL: usize = 512;
/// The route of the account's own relay.
pub const RELAY: &str = "hub";

/// How long, and how many of, what nobody answered is held to be sent again.
const HELD: i64 = 5 * MINUTE;
const HELD_MOST: usize = 200;
/// What was answered this long ago goes again too: another of their devices may be the one that asks.
const LATE: i64 = 10_000;
/// The least time between two such sendings to one person. What is asked for sooner goes when it is over.
const AGAIN: i64 = 3_000;
/// How long a call rings.
const RINGS: i64 = 35_000;
/// How many people's last routes are held.
pub(super) const USED_MOST: usize = 200;
/// How many answers may be on their way by routes that are not a link's.
const ANSWERS_MOST: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RouteKind {
    Host,
    Direct,
    Lan,
    Lora,
}

#[derive(Clone, Debug)]
pub struct Route {
    pub kind: RouteKind,
    pub id: String,
    pub link: Option<u32>,
    pub up: bool,
    pub max_packet: usize,
    pub max_parts: usize,
    pub metered: bool,
    pub live: bool,
    pub answer_within: i64,
    pub links: bool,
    pub wakes: bool,
    pub named: bool,
    /// By the account's own room, and whether that is to keep it.
    pub own: Option<bool>,
}

impl Route {
    /// By the account's own room, which nobody else is in.
    pub fn own(id: &str, link: u32, keeps: bool, max_packet: usize) -> Self {
        let (live, up, metered, links, wakes) = (false, true, false, false, false);
        Self {
            kind: RouteKind::Host,
            id: id.into(),
            link: Some(link),
            up,
            max_packet,
            max_parts: 1,
            metered,
            live,
            answer_within: 0,
            links,
            wakes,
            named: true,
            own: Some(keeps),
        }
    }

    pub fn of(it: &RouteIs) -> Self {
        Self {
            kind: RouteKind::Host,
            id: it.id.into(),
            link: it.link,
            up: it.up,
            max_packet: it.max_packet as usize,
            max_parts: it.max_parts as usize,
            metered: it.metered,
            live: it.live,
            answer_within: it.answer_within,
            links: it.links,
            wakes: it.wakes,
            named: it.named,
            own: None,
        }
    }

    fn is_large(&self) -> bool {
        self.max_packet > SMALL
    }

    fn fits(&self, packet: &[u8]) -> bool {
        pieces(packet.len(), self.max_packet, self.max_parts).is_some()
    }
}

/// The way something came: by which route, from which device or address, on which of its connections.
#[derive(Clone, Debug, Default)]
pub struct Way {
    pub route: String,
    pub device: Option<String>,
    pub address: Option<String>,
    pub line: u32,
}

/// An envelope that is to go to someone, and how.
#[derive(Clone, Debug)]
pub struct Letter {
    pub to: Name,
    /// What it is sealed with; none for a greeting to someone whose key is not known.
    pub key: Option<[u8; 32]>,
    pub envelope: Envelope,
    pub sealed: bool,
    /// Whether it may go by a route that costs something.
    pub metered: bool,
    /// It goes on by the next route even where one keeps it for them.
    pub urgent: bool,
    /// Only by these routes.
    pub only: Option<Vec<String>>,
    /// By a route of connections only where one is open: nothing is dialled.
    pub links_only: bool,
    /// Nobody wrote it, though its kind doesn't say so.
    pub quiet: bool,
    /// The way of what it answers, by which it goes back.
    pub answers: Option<Way>,
}

impl Letter {
    pub fn new(to: Name, key: Option<[u8; 32]>, envelope: Envelope) -> Self {
        Self { to, key, envelope, sealed: true, metered: false, urgent: false, only: None, links_only: false, quiet: false, answers: None }
    }
}

/// What is done once it is known what became of a letter.
pub type Then = Box<dyn FnOnce(&mut Core, NetWent) + Send>;

/// A letter on its way.
struct Job {
    number: u64,
    letter: Letter,
    then: Then,
    /// The letter as it goes by routes of large packets, and by the others.
    large: Vec<u8>,
    small: Vec<u8>,
    /// The routes left to try, the next one last, and those with a connection open to them as it set out.
    left: Vec<Route>,
    linked: Vec<String>,
    /// A route before only kept it, or passed it on and no answer came.
    slow: bool,
    /// The first that took it, and whether it kept it.
    first: Option<(String, bool)>,
    tried: Vec<NetTry>,
}

impl Job {
    fn packet(&self, route: &Route) -> &[u8] {
        if route.is_large() { &self.large } else { &self.small }
    }

    /// What a route made of it; with no route, why none was tried.
    fn note(&mut self, route: &str, why: Option<NotSent>, said: String) {
        self.tried.push(NetTry { route: route.into(), why, said });
    }
}

/// An answer that is waited for. Once the letter is out the job stands by for it, until some time.
struct Awaited {
    job: u64,
    to: Name,
    id: String,
    came: bool,
    stands: Option<(i64, Route, Job)>,
}

/// Something that went and that nobody answered.
#[derive(Clone)]
struct Held {
    letter: Letter,
    at: i64,
    /// Whether it went among the routes, and by which of those that carry only what is sent by their name.
    among: bool,
    named: Vec<String>,
}

#[derive(Default)]
struct Use {
    sent: Option<(String, i64)>,
    came: Option<(String, i64)>,
    changed: bool,
}

pub struct Board {
    me: Name,
    pub packets: Packets,
    /// What is sealed with for everyone whose key is held, this account's own among them.
    pub keys: HashMap<Name, [u8; 32]>,
    /// In the order they are tried.
    routes: Vec<Route>,
    order: Vec<String>,
    off: Vec<String>,
    jobs: u64,
    /// The last job from before this account was begun with ([`begin`]).
    before: u64,
    /// Letters that wait for this device's new keys to be kept.
    renewing: Option<Vec<Job>>,
    awaited: Vec<Awaited>,
    answers: usize,
    held: Vec<Held>,
    /// Those that were answered, and when.
    late: Vec<(Held, i64)>,
    /// When someone was last sent everything again, and whether they asked for it since.
    again: HashMap<Name, (i64, bool)>,
    /// The one longest quiet first.
    used: Vec<(Name, Use)>,
    /// Whether all of these are news.
    all_used: bool,
    /// What came and waits for the part it is for.
    pub waits: kinds::Line,
    /// Whether someone keeps a ledger of what goes and comes.
    pub logs: bool,
}

impl Default for Board {
    fn default() -> Self {
        Self::new(Name::default(), Packets::read(Name::default(), Name::default(), 0, |_| ""))
    }
}

impl Board {
    pub fn new(me: Name, packets: Packets) -> Self {
        Self {
            me,
            packets,
            keys: HashMap::new(),
            routes: Vec::new(),
            order: Vec::new(),
            off: Vec::new(),
            jobs: 0,
            before: 0,
            renewing: None,
            awaited: Vec::new(),
            answers: 0,
            held: Vec::new(),
            late: Vec::new(),
            again: HashMap::new(),
            used: Vec::new(),
            all_used: false,
            waits: kinds::Line::default(),
            logs: false,
        }
    }

    /// The account's other devices that something is sealed for.
    pub fn devices(&self, now: i64) -> Vec<NetDevice> {
        let all = self.packets.prekeys.devices(now, &self.me);
        all.into_iter().map(|it| NetDevice { device: hex(&it.device), made: it.made, wants_pq: it.wants }).collect()
    }

    /// Whose it is; no name's before it is told.
    pub fn me(&self) -> Name {
        self.me
    }

    /// Whether the network of an account has begun.
    pub fn is_begun(&self) -> bool {
        self.me != Name::default()
    }

    pub(super) fn nearby(&mut self, id: &str, kind: RouteKind, up: bool) {
        let lan = kind == RouteKind::Lan;
        self.route_is(Route {
            kind,
            id: id.into(),
            link: None,
            up,
            max_packet: if lan { crate::packets::packet::MOST } else { super::lora::PACKET },
            max_parts: if lan { 1 } else { super::lora::PARTS },
            metered: false,
            live: lan,
            answer_within: 4_000,
            links: lan,
            wakes: false,
            named: false,
            own: None,
        });
    }

    pub(super) fn recent(&self, who: &Name) -> i64 {
        let Some((_, it)) = self.used.iter().find(|(id, _)| id == who) else { return 0 };
        it.sent.iter().chain(&it.came).map(|(_, at)| *at).max().unwrap_or_default()
    }

    /// Adds a route, or puts it as it is now.
    pub fn route_is(&mut self, route: Route) {
        match self.routes.iter_mut().find(|it| it.id == route.id) {
            Some(it) => *it = route,
            None => self.routes.push(route),
        }
        self.sort();
    }

    pub fn route_gone(&mut self, id: &str) {
        self.routes.retain(|it| it.id != id);
    }

    pub fn routes_are(&mut self, order: Vec<String>, off: Vec<String>) {
        (self.order, self.off) = (order, off);
        self.sort();
    }

    fn sort(&mut self) {
        self.routes.sort_by_key(|it| rank(&self.order, &it.id));
    }

    pub fn route(&self, id: &str) -> Option<&Route> {
        self.routes.iter().find(|it| it.id == id)
    }

    // What nobody answered.

    fn hold(&mut self, now: i64, letter: &Letter) {
        self.held.retain(|it| now - it.at <= HELD);
        let is_named = |id: &String| self.route(id).is_some_and(|it| it.named);
        let named = letter.only.clone().filter(|only| !only.is_empty() && only.iter().all(is_named));
        let letter = Letter { urgent: false, links_only: false, answers: None, ..letter.clone() };
        let had = self.held.iter_mut().find(|it| it.letter.to == letter.to && it.letter.envelope.id == letter.envelope.id);
        match (had, named) {
            (Some(had), Some(named)) => named.into_iter().for_each(|id| {
                if !had.named.contains(&id) {
                    had.named.push(id);
                }
            }),
            (Some(had), None) => (had.letter, had.among) = (letter, true),
            (None, Some(named)) => self.held.push(Held { letter: Letter { only: None, ..letter }, at: now, among: false, named }),
            (None, None) => self.held.push(Held { letter, at: now, among: true, named: Vec::new() }),
        }
        if self.held.len() > HELD_MOST {
            self.held.remove(0);
        }
    }

    fn unhold(&mut self, who: &Name, id: &str) -> Option<Held> {
        let at = self.held.iter().position(|it| it.letter.to == *who && it.letter.envelope.id == id)?;
        Some(self.held.remove(at))
    }

    /// Whether a call it says is one that rings no more, or was called off.
    fn rang_out(&self, now: i64, held: &Held) -> bool {
        let call = |it: &Envelope, what| it.kind == "voice" && it.says("t") == Some(what);
        let (to, envelope) = (&held.letter.to, &held.letter.envelope);
        let ends =
            |it: &Held| it.letter.to == *to && call(&it.letter.envelope, "cancel") && it.letter.envelope.body.get("i") == envelope.body.get("i");
        call(envelope, "call") && (now - envelope.at > RINGS || self.held.iter().chain(self.late.iter().map(|(it, _)| it)).any(ends))
    }

    /// Something of this name to them that they haven't answered, while it may still be sent again.
    pub fn unanswered(&self, now: i64, who: &Name, id: &str) -> Option<&Envelope> {
        let held = self.held.iter().find(|it| it.letter.to == *who && it.letter.envelope.id == id)?;
        (now - held.at <= HELD && !self.rang_out(now, held)).then_some(&held.letter.envelope)
    }

    fn goes_again(&mut self, now: i64, who: &Name) -> Vec<Held> {
        let late = self.late.iter().filter(|(_, at)| now - at <= LATE).map(|(it, _)| it);
        let mut all: Vec<_> = late.chain(&self.held).filter(|it| it.letter.to == *who && now - it.at <= HELD).cloned().collect();
        for it in all.extract_if(.., |it| self.rang_out(now, it)).collect::<Vec<_>>() {
            self.unhold(who, &it.letter.envelope.id);
        }
        all
    }

    // What everyone was last reached by.

    fn uses(&mut self, who: &Name) -> &mut Use {
        let at = self.used.iter().position(|(it, _)| it == who);
        let mut it = at.map_or_else(|| (*who, Use::default()), |at| self.used.remove(at));
        it.1.changed = true;
        if self.used.len() == USED_MOST {
            self.used.remove(0);
            // The next view replaces the old one so every host also drops the evicted entry.
            self.all_used = true;
        }
        self.used.push(it);
        &mut self.used.last_mut().expect("the one just added").1
    }

    /// What was kept of it from the last run. What is known already is newer.
    pub fn used_before(&mut self, kept: Vec<(Name, RouteUsed)>) {
        self.all_used |= !kept.is_empty();
        let mut now = std::mem::take(&mut self.used);
        for (who, had) in kept {
            let one = |route: String, at| (!route.is_empty()).then_some((route, at));
            let (sent, came) = (one(had.sent_by, had.sent_at), one(had.came_by, had.came_at));
            match now.iter_mut().find(|(it, _)| *it == who) {
                Some((_, it)) => (it.sent, it.came) = (it.sent.take().or(sent), it.came.take().or(came)),
                None => self.used.push((who, Use { sent, came, changed: false })),
            }
        }
        self.used.append(&mut now);
        self.used.drain(..self.used.len().saturating_sub(USED_MOST));
    }

    pub fn forget_used(&mut self) {
        self.used.clear();
        self.all_used = true;
    }

    pub fn used(&self, first: bool) -> Option<RoutesUsed> {
        let whole = first || self.all_used;
        let one = |(who, it): &(Name, Use)| {
            let part = |it: &Option<(String, i64)>| it.clone().unwrap_or_default();
            let ((sent_by, sent_at), (came_by, came_at)) = (part(&it.sent), part(&it.came));
            RouteUsed { who: hex(who), sent_by, sent_at, came_by, came_at }
        };
        let used: Vec<_> = self.used.iter().filter(|(_, it)| whole || it.changed).map(one).collect();
        (whole || !used.is_empty()).then_some(RoutesUsed { whole, used })
    }

    pub fn settle(&mut self) {
        self.all_used = false;
        self.used.iter_mut().for_each(|(_, it)| it.changed = false);
    }

    /// When it wants to be woken.
    pub fn wake(&self) -> Option<i64> {
        let stands = self.awaited.iter().filter_map(|it| it.stands.as_ref()).map(|(until, ..)| *until);
        let again = self.again.values().filter(|(_, asked)| *asked).map(|(at, _)| at + AGAIN);
        stands.chain(again).chain(self.packets.save_at()).min()
    }
}

pub(super) fn rank(order: &[String], id: &str) -> usize {
    order.iter().position(|it| it == id).unwrap_or(order.len())
}

pub(super) fn allows(id: &str, named: bool, metered: bool, paid: bool, only: Option<&[String]>) -> bool {
    only.map_or(!named, |only| only.iter().any(|selected| selected == id)) && (paid || !metered)
}

impl Net {
    fn is_up(&self, route: &Route) -> bool {
        match route.own {
            Some(keeps) => own::is_open(self, keeps),
            None => route.link.map_or(route.up, |link| self.links.is_up(link)),
        }
    }

    /// The routes a letter may go by, as far as is known here.
    fn open_to(&self, letter: &Letter) -> impl Iterator<Item = &Route> {
        let board = &self.board;
        let may = move |it: &&Route| allows(&it.id, it.named, it.metered, letter.metered, letter.only.as_deref());
        let theirs = move |it: &&Route| it.own.is_none() || letter.to == board.me;
        board.routes.iter().filter(may).filter(theirs).filter(|it| !board.off.contains(&it.id) && self.is_up(it))
    }
}

/// The routes that something goes by which is to reach them though one of them be the one at fault: those that cost nothing
/// and carry what is large.
pub fn free(core: &Core) -> Vec<String> {
    let net = &core.net;
    let open = |it: &&Route| !it.named && !it.metered && it.is_large() && !net.board.off.contains(&it.id) && net.is_up(it);
    net.board.routes.iter().filter(open).map(|it| it.id.clone()).collect()
}

/// Tells whoever keeps a ledger.
pub fn log(core: &mut Core, what: Logged, who: &Name, id: &str, route: &str) {
    super::ledger::log(core, what, who, id, route);
    if core.net.board.logs {
        net_logged(core, what, &hex(who), id, route);
    }
}

/// The route that goes by a link.
pub fn route_of(core: &Core, link: u32) -> Option<String> {
    core.net.board.routes.iter().find(|it| it.link == Some(link) && it.own.is_none()).map(|it| it.id.clone())
}

/// Nothing but the time.
pub fn woke(core: &mut Core) {
    let now = core.now;
    if core.net.board.packets.save_at().is_some_and(|at| at <= now) {
        save(core);
    }
    let due = |it: &mut Awaited| it.stands.as_ref().is_some_and(|(until, ..)| *until <= now);
    for it in core.net.board.awaited.extract_if(.., due).collect::<Vec<_>>() {
        if let Some((_, route, mut job)) = it.stands {
            job.slow = true;
            job.first.get_or_insert((route.id, false));
            go_on(core, job);
        }
    }
    let again: Vec<_> = core.net.board.again.extract_if(|_, (at, asked)| *asked && *at + AGAIN <= now).collect();
    again.into_iter().for_each(|(who, _)| send_again(core, who));
}

/// Keeps what changed.
pub fn save(core: &mut Core) {
    let now = core.now;
    core.net.board.packets.save(now).into_iter().for_each(|(name, value)| core.keep(&name, value));
}

/// Begins with an account. What was on its way for the one before goes no further.
pub fn begin(core: &mut Core, board: Board) {
    super::start::reset(core);
    super::ledger::reset(core);
    super::direct::reset(core);
    let Board { jobs: before, logs, .. } = core.net.board;
    let old = std::mem::replace(&mut core.net.board, Board { jobs: before, before, logs, ..board });
    super::lan::end(core);
    super::lora::end(core);
    let stood = old.awaited.into_iter().filter_map(|it| it.stands).map(|(.., job)| job);
    old.renewing.into_iter().flatten().chain(stood).collect::<Vec<_>>().into_iter().for_each(|job| end(core, job));
}

// What goes.

/// Sends a letter by the first route that brings it to them, and then does `then`.
pub fn send(core: &mut Core, mut letter: Letter, then: Then) {
    let now = core.now;
    if let Some(way) = &letter.answers {
        letter.only = Some(vec![way.route.clone()]);
    }
    let Net { board, moves, .. } = &mut *core.net;
    let not = if moves.retired(&hex(&letter.to)) {
        Some(NotSent::StartedOver)
    } else if moves.retired(&hex(&board.me)) {
        // Whoever has this account's old key could be anyone who copied it.
        Some(NotSent::OwnStartedOver)
    } else {
        (letter.sealed && letter.key.is_none()).then_some(NotSent::NoKey)
    };
    board.jobs += 1;
    let (large, small, left, linked, tried) = Default::default();
    let mut job = Job { number: board.jobs, letter, then, large, small, left, linked, slow: false, first: None, tried };
    if not.is_some() {
        job.note("", not, String::new());
        return end(core, job);
    }
    if !job.letter.sealed {
        return ask_routes(core, job);
    }
    if job.letter.envelope.ack {
        board.hold(now, &job.letter);
    }
    renew(core);
    match &mut core.net.board.renewing {
        Some(waiting) => waiting.push(job),
        None => ask_routes(core, job),
    }
}

/// Forgets this device's keys and what it knows of others' devices. New keys are made with the next letter, once the
/// store has let go of the old: until then it seals as a device whose keys can't be read.
pub fn forget(core: &mut Core) {
    let board = &mut core.net.board;
    let wants_pq = board.packets.prekeys.wants_pq;
    let kept = board.packets.forget();
    board.packets.prekeys.wants_pq = wants_pq;
    let before = board.before;
    for (name, value) in kept {
        core.keep(&name, value);
    }
    keep_secret(core, SECRETS, "", move |core, kept| {
        let board = &mut core.net.board;
        if board.before == before && kept == Some(true) && board.packets.prekeys.locked() {
            board.packets.prekeys.unlock("");
        }
    });
}

/// Makes this device's keys new where they are due. A key is offered and used only once the system's store has it, and what
/// is to be sealed waits for that. Where the store takes nothing it goes without.
pub fn renew(core: &mut Core) {
    let now = core.now;
    let board = &mut core.net.board;
    if board.renewing.is_some() {
        return;
    }
    let Some(secrets) = board.packets.prekeys.renew(now) else { return };
    board.renewing = Some(Vec::new());
    let before = board.before;
    keep_secret(core, SECRETS, &secrets, move |core, kept| {
        let now = core.now;
        let board = &mut core.net.board;
        if board.before != before {
            return;
        }
        if kept == Some(true) {
            board.packets.prekeys.renewed(now);
        }
        board.renewing.take().into_iter().flatten().for_each(|job| ask_routes(core, job));
    });
}

/// Which routes reach them is for whoever runs those to say. The one that brought what is answered does.
fn ask_routes(core: &mut Core, job: Job) {
    if job.letter.answers.is_some() || core.net.open_to(&job.letter).all(|it| it.link.is_some() || it.kind != RouteKind::Host) {
        return set_out(core, job, Vec::new());
    }
    route_reaches(core, &hex(&job.letter.to), |core, said| {
        set_out(core, job, said.unwrap_or_default());
    });
}

fn set_out(core: &mut Core, mut job: Job, mut reached: Vec<RouteTo>) {
    let now = core.now;
    if job.number <= core.net.board.before {
        return end(core, job);
    }
    let to = &job.letter.to;
    for route in core.net.open_to(&job.letter) {
        let linked = match route.kind {
            RouteKind::Host => continue,
            RouteKind::Direct => super::direct::to(core, &hex(to)).map(|r| r.linked),
            RouteKind::Lan => core.net.lan.reaches(to, now),
            RouteKind::Lora => job.letter.key.is_some().then_some(false),
        };
        reached.retain(|it| it.id != route.id);
        if let Some(linked) = linked {
            reached.push(RouteTo { id: route.id.clone(), linked });
        }
    }
    let reaches = |it: &&Route| it.link.is_some() || job.letter.answers.is_some() || reached.iter().any(|to| to.id == it.id);
    let mut routes: Vec<_> = core.net.open_to(&job.letter).filter(reaches).cloned().collect();
    let board = &mut core.net.board;
    let mut copy = None;
    if let (true, Some(key)) = (job.letter.sealed, &job.letter.key) {
        let Letter { to, envelope, .. } = &job.letter;
        if routes.iter().any(Route::is_large) {
            let room = board.routes.iter().map(|it| it.max_packet).max().unwrap_or_default();
            (job.large, copy) = board.packets.seal(now, to, key, envelope, room);
        }
        if !routes.iter().all(Route::is_large) {
            job.small = board.packets.seal_small(now, to, key, envelope);
        }
    } else {
        job.small = wrap(&board.me, Form::Clear, &job.letter.envelope.write());
        job.large.clone_from(&job.small);
    }
    routes.retain(|it| it.fits(job.packet(it)));
    if routes.is_empty() {
        job.note("", Some(NotSent::NoRoute), String::new());
    }
    // For a device of theirs that can't open the other. Whether it went is not waited for by anyone.
    let first = copy.and_then(|copy| Some((routes.iter().find(|it| it.is_large() && it.fits(&copy))?.clone(), copy)));
    routes.reverse();
    job.left = routes;
    job.linked = reached.into_iter().filter(|it| it.linked).map(|it| it.id).collect();
    match first {
        Some((route, copy)) => carry(core, Hand::new(&route, job.letter.to, RouteBy::Any, &copy), Box::new(|core, _| go_on(core, job))),
        None => go_on(core, job),
    }
}

/// Tries the next route.
fn go_on(core: &mut Core, mut job: Job) {
    let over = job.number <= core.net.board.before;
    let Some(route) = job.left.pop().filter(|_| !over) else { return end(core, job) };
    let letter = &job.letter;
    // Nothing is dialled for someone who is away or whose app is slow to answer; nor for something urgent while a route
    // that wakes a closed app is still to come.
    let spares = letter.links_only || job.slow || letter.urgent && job.left.iter().any(|it| it.wakes);
    let by = match &letter.answers {
        Some(_) if route.links => RouteBy::Line,
        None if route.links && spares => RouteBy::Linked,
        _ if letter.quiet || letter.envelope.nobody_wrote() => RouteBy::Quiet,
        _ => RouteBy::Any,
    };
    // Nobody answers what is not sealed.
    let waits = letter.sealed && letter.envelope.ack && route.live;
    if waits && !core.net.board.awaited.iter().any(|it| it.job == job.number) {
        let awaited = Awaited { job: job.number, to: letter.to, id: letter.envelope.id.clone(), came: false, stands: None };
        core.net.board.awaited.push(awaited);
    }
    let line = letter.answers.as_ref().map_or(0, |way| way.line);
    let hand = Hand { line, ..Hand::new(&route, letter.to, by, job.packet(&route)) };
    carry(core, hand, Box::new(move |core, took| carried(core, job, route, waits, took)));
}

fn carried(core: &mut Core, mut job: Job, route: Route, waits: bool, took: Took) {
    let now = core.now;
    if job.number <= core.net.board.before {
        return end(core, job);
    }
    let held = match took {
        Took::Passed => false,
        Took::Held => true,
        Took::NotLinked => return go_on(core, job),
        Took::Failed(why, said) => {
            job.note(&route.id, Some(why), said);
            return go_on(core, job);
        }
    };
    job.note(&route.id, None, String::new());
    let Letter { to, envelope, sealed, urgent, .. } = &job.letter;
    if *sealed {
        if !route.named {
            core.net.board.uses(to).sent = Some((route.id.clone(), now));
        }
        if is_listed(envelope) {
            let (to, id) = (*to, envelope.id.clone());
            log(core, if held { Logged::Held } else { Logged::Passed }, &to, &id, &route.id);
        }
    }
    if held {
        job.slow = true;
        let urgent = *urgent;
        if !urgent {
            by_open_connection(core, &mut job);
        }
        job.first.get_or_insert((route.id, true));
        return if urgent { go_on(core, job) } else { end(core, job) };
    }
    if !waits {
        return done(core, job, Some((route.id, false)), false);
    }
    match core.net.board.awaited.iter_mut().find(|it| it.job == job.number) {
        Some(it) if !it.came => it.stands = Some((now + route.answer_within, route, job)),
        _ => done(core, job, Some((route.id, false)), true),
    }
}

/// Kept for them is enough. But where a connection to one of their devices is open it goes by that too.
fn by_open_connection(core: &mut Core, job: &mut Job) {
    let Some(route) = job.left.iter().rev().find(|it| it.links && job.linked.contains(&it.id)).cloned() else { return };
    let hand = Hand::new(&route, job.letter.to, RouteBy::Linked, job.packet(&route));
    job.note(&route.id, None, String::new());
    carry(core, hand, Box::new(|_, _| {}));
}

/// No route is left, or none is needed any more.
fn end(core: &mut Core, job: Job) {
    let first = job.first.clone();
    done(core, job, first, false);
}

fn done(core: &mut Core, job: Job, via: Option<(String, bool)>, acked: bool) {
    core.net.board.awaited.retain(|it| it.job != job.number);
    let held = via.as_ref().is_some_and(|(_, held)| *held);
    let went = NetWent { via: via.map(|(route, _)| route), held, acked, tried: job.tried };
    core.soon(|core| (job.then)(core, went));
}

/// Whether a ledger lists it: what is to be answered and is no test, under a name like those the app makes.
pub fn is_listed(envelope: &Envelope) -> bool {
    envelope.ack && envelope.kind != "ping" && envelope.id.len() <= LISTED_ID
}
const LISTED_ID: usize = 32;

/// A packet that a route is to carry, in the pieces left of it.
struct Hand {
    route: Route,
    to: Name,
    by: RouteBy,
    line: u32,
    pieces: std::vec::IntoIter<Vec<u8>>,
    held: bool,
}

impl Hand {
    fn new(route: &Route, to: Name, by: RouteBy, packet: &[u8]) -> Self {
        let pieces = split(packet, route.max_packet, route.max_parts).unwrap_or_default().into_iter();
        Self { route: route.clone(), to, by, line: 0, pieces, held: false }
    }
}

pub(super) enum Took {
    Passed,
    Held,
    NotLinked,
    Failed(NotSent, String),
}

/// What is done once a route has taken a packet, or has not.
pub(super) type Next = Box<dyn FnOnce(&mut Core, Took) + Send>;

/// Has a route carry a packet, one piece after another.
fn carry(core: &mut Core, mut hand: Hand, then: Next) {
    let Some(piece) = hand.pieces.next() else { return then(core, if hand.held { Took::Held } else { Took::Passed }) };
    let (route, link, to, by, line) = (hand.route.id.clone(), hand.route.link, hex(&hand.to), hand.by, hand.line);
    let hand_own = hand.route.own;
    let (kind, peer) = (hand.route.kind, hand.to);
    let next = |core: &mut Core, took: Took| match took {
        Took::Passed | Took::Held => {
            hand.held |= matches!(took, Took::Held);
            carry(core, hand, then);
        }
        not => then(core, not),
    };
    match kind {
        RouteKind::Direct => return super::direct::send(core, &to, piece, by, line, Box::new(next)),
        RouteKind::Lan => return super::lan::send(core, peer, by, line, piece, Box::new(next)),
        RouteKind::Lora => return super::lora::send(core, peer, piece, Box::new(next)),
        RouteKind::Host => {}
    }
    if let Some(keeps) = hand_own {
        // What nobody wrote is worth no month in the room.
        return own::put(core, keeps && by != RouteBy::Quiet, &piece, |core, went| {
            next(core, went.map_or_else(|why| Took::Failed(why, String::new()), |held| if held { Took::Held } else { Took::Passed }));
        });
    }
    let Some(link) = link else {
        return route_send(core, &route, &to, &piece, by, line, |core, said| {
            let took = match said.map(|it| (it.how, it.why)) {
                Some((RouteHow::Passed, _)) => Took::Passed,
                Some((RouteHow::Held, _)) => Took::Held,
                Some((RouteHow::NotLinked, _)) => Took::NotLinked,
                Some((RouteHow::Failed, why)) => Took::Failed(NotSent::Failed, why),
                None => Took::Failed(NotSent::Silent, String::new()),
            };
            next(core, took);
        });
    };
    let answered = |core: &mut Core, how| {
        let took = match (links::why(how), how) {
            (Some(why), _) => Took::Failed(why, String::new()),
            (None, Some(Sent::Taken { here: true, .. })) => Took::Passed,
            _ => Took::Held,
        };
        next(core, took);
    };
    links::send(core, link, &to, &piece, by == RouteBy::Quiet, Box::new(answered));
}

// What comes.

/// Takes in a packet that a route brought; `from` is who sent it, where the route vouches for that.
pub fn came(core: &mut Core, from: Option<Name>, way: Way, bytes: &[u8]) {
    let now = core.now;
    let route = core.net.board.route(&way.route);
    let (small, named) = route.map_or((true, false), |it| (!it.is_large(), it.named));
    let passes = !named && !to_pass_by(core, &way.route).is_empty();
    let Net { board: Board { packets, keys, .. }, moves, .. } = &mut *core.net;
    let known = |who: &Name| keys.get(who).map(|key| Known { key: *key, gone: moves.retired(&hex(who)) });
    let Some(taken) = packets.take(now, &Came { bytes, from, small, passes }, known) else { return };
    let from = taken.from;
    // The account's own are watched by others.
    if from != core.net.board.me {
        let who = hex(&from);
        if let Some(it) = taken.device {
            new_devices::heard(core, &who, &hex(&it.device), it.replaces.map(|it| hex(&it)).as_deref(), it.unnamed_old);
        }
        if taken.unnamed {
            new_devices::heard_unnamed(core, &who);
        }
    }
    if !named && !matches!(taken.what, What::Shut { .. } | What::Greeting(_)) {
        core.net.board.uses(&from).came = Some((way.route.clone(), now));
    }
    match taken.what {
        What::Shut { ask, pass } => {
            log(core, Logged::Unopened, &from, "", &way.route);
            if let Some(pass) = pass {
                pass_on(core, to_pass_by(core, &way.route), pass);
            }
            if let Some(ask) = ask {
                answer(core, from, way, ask);
            }
        }
        What::Greeting(envelope) => kinds::greeted(core, from, way, envelope),
        What::Again => match core.net.board.again.get_mut(&from) {
            Some((at, asked)) if now - *at < AGAIN => *asked = true,
            _ => send_again(core, from),
        },
        What::Answered(id) => answered(core, &from, &id),
        What::Said { envelope, new: true } => kinds::came(core, from, way, envelope, taken.once),
        What::Said { envelope, .. } => say_it_came(core, from, way, &envelope),
        What::Dropped => {}
    }
}

/// Answers an envelope, where it is to be.
pub fn say_it_came(core: &mut Core, to: Name, way: Way, envelope: &Envelope) {
    if let Some(it) = envelope.answer(core.now) {
        answer(core, to, way, it);
    }
}

/// Answers something by the way it came.
fn answer(core: &mut Core, to: Name, way: Way, envelope: Envelope) {
    let board = &mut core.net.board;
    let counted = board.route(&way.route).is_some_and(|it| it.link.is_none());
    if counted && board.answers == ANSWERS_MOST {
        return;
    }
    board.answers += usize::from(counted);
    let letter = Letter { answers: Some(way), ..Letter::new(to, board.keys.get(&to).copied(), envelope) };
    send(
        core,
        letter,
        Box::new(move |core, _| {
            let answers = &mut core.net.board.answers;
            *answers = answers.saturating_sub(usize::from(counted));
        }),
    );
}

/// They have the envelope of this id.
pub fn answered(core: &mut Core, who: &Name, id: &str) {
    let now = core.now;
    let board = &mut core.net.board;
    board.late.retain(|(_, at)| now - at <= LATE);
    if let Some(held) = board.unhold(who, id)
        && board.late.len() < HELD_MOST
    {
        board.late.push((held, now));
    }
    no_longer_awaited(core, |it| it.to == *who && it.id == id);
    log(core, Logged::Answered, who, id, "");
    friends::acked(core, &hex(who), *who == core.net.board.me(), id);
}

/// Lets go of all that is held for someone, who is no friend any more.
pub fn let_go(core: &mut Core, who: &Name) {
    let board = &mut core.net.board;
    board.held.retain(|it| it.letter.to != *who);
    board.late.retain(|(it, _)| it.letter.to != *who);
    no_longer_awaited(core, |it| it.to == *who);
}

fn no_longer_awaited(core: &mut Core, which: impl Fn(&Awaited) -> bool) {
    let mut stood = Vec::new();
    for it in core.net.board.awaited.iter_mut().filter(|it| which(it)) {
        it.came = true;
        stood.extend(it.stands.take());
    }
    stood.into_iter().for_each(|(_, route, job)| done(core, job, Some((route.id, false)), true));
}

/// Someone has a device that couldn't open something: what they haven't answered goes again, sealed for it too.
fn send_again(core: &mut Core, who: Name) {
    let now = core.now;
    let board = &mut core.net.board;
    board.again.retain(|_, (at, asked)| *asked || now - *at < AGAIN);
    board.again.insert(who, (now, false));
    for Held { letter, among, named, .. } in board.goes_again(now, &who) {
        for id in named {
            send(core, Letter { only: Some(vec![id]), metered: false, ..letter.clone() }, Box::new(|_, _| {}));
        }
        if among {
            send(core, letter, Box::new(|_, _| {}));
        }
    }
}

/// The routes by which something for the account's other devices goes on to them, the first one last: the relay, which keeps
/// it for one that is away, or else the way it came.
fn to_pass_by(core: &Core, came: &str) -> Vec<Route> {
    let net = &core.net;
    let ids = [Some(came).filter(|it| *it != RELAY), Some(RELAY)];
    ids.into_iter().flatten().filter_map(|id| net.board.route(id)).filter(|it| it.is_large() && net.is_up(it)).cloned().collect()
}

fn pass_on(core: &mut Core, mut left: Vec<Route>, pass: Pass) {
    let now = core.now;
    let Some(route) = left.pop() else { return core.net.board.packets.passed(now, pass.tag, false) };
    if !route.fits(&pass.packet) {
        return pass_on(core, left, pass);
    }
    let hand = Hand::new(&route, core.net.board.me, RouteBy::Any, &pass.packet);
    carry(
        core,
        hand,
        Box::new(move |core, took| {
            let now = core.now;
            match took {
                Took::Passed | Took::Held => core.net.board.packets.passed(now, pass.tag, true),
                _ => pass_on(core, left, pass),
            }
        }),
    );
}
