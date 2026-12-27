//! The connections to relays, several at once: the app's own, and beside it one for a move to another relay, for an agent's
//! voice, for a paired computer or for a relay the person runs. Each is a [`Link`] under a number that whoever runs the core
//! gave it. What one wants done is asked of them, or done here where it is for the switchboard.
use super::board::{self, NotSent, Way};
use super::moves::{self, MoveTook};
use super::{homes, own, using, visits};
use crate::json::Json;
use crate::packets::digits;
use crate::relays::address::host_of;
use crate::relays::link::{Do, Join, Link, LinkMode, LinkPace, LinkPhase, News, Sent, Trouble};
use crate::relays::wire::{How, Pass, RelayIs, RelayNo, RoomNo, Said};
use crate::running::{
    Core, link_close, link_dial, link_looked, link_names, link_packet, link_room_news, link_room_packet, link_say, link_say_bytes, link_sent,
    link_sign, link_yes,
};
use crate::{calls, names, wire};
use std::collections::{BTreeMap, HashMap, HashSet};

wire! {
    pub struct RelaySocketDelays {
        pub probe: u32,
        pub ping: u32,
        pub browser: u32,
    }

    pub struct LinkAbout<'a> {
        /// One that no link had before.
        pub link: u32,
        pub url: &'a str,
        /// Who signs in, and with which key: the account, or another name the app answers to.
        pub id: &'a str,
        pub key: &'a [u8],
        /// Which of the account's devices this is; empty where that is not to be said.
        pub device: &'a str,
        /// Whether it is kept how far its rooms were taken in.
        pub keeps: bool,
        pub pace: Option<LinkPace>,
    }
    pub struct LinkLimits {
        pub batch: u32,
        pub pause: u32,
        pub nudge: i64,
        pub mark: i64,
        pub alive: i64,
        pub places: Vec<String>,
    }
    pub struct LinkChange {
        pub id: String,
        pub here: bool,
        pub away: bool,
        pub busy: bool,
        pub seen: Option<i64>,
    }
    pub struct LinkUpdate {
        pub link: u32,
        pub presence: Vec<LinkChange>,
        pub deliveries: Vec<LinkPerson>,
    }
    /// A link as it stands, and what its relay last said of itself.
    pub struct LinkNow {
        pub link: u32,
        pub phase: LinkPhase,
        /// Why it is down, and what the relay said where that is for something it refused.
        pub trouble: Option<LinkTrouble>,
        pub said: Option<String>,
        pub relay: Option<RelayIs>,
        /// Where it is reached through Tor, to be checked before it is kept.
        pub onion: Option<String>,
        pub takes_reactions: bool,
        pub takes_admins_only: bool,
        pub takes_to_one: bool,
        /// It runs in someone's app.
        pub hosted: bool,
        pub asks_pass: bool,
        /// Where its rooms are: empty for the relay itself, none where it does not say.
        pub rooms: Option<String>,
        pub rooms_at: Option<String>,
        pub pass_refused: Option<String>,
        /// Addresses that help two devices find a way to each other.
        pub helpers: Vec<String>,
        /// By the clock here; 0 where that is not known.
        pub signed_in_at: i64,
        pub started_at: i64,
        /// A server for calls, as JSON.
        pub ice: Option<String>,
    }
    /// Someone as a relay has them.
    pub struct LinkPerson {
        pub link: u32,
        pub id: String,
        pub here: bool,
        /// With the app put away.
        pub away: bool,
        pub busy: bool,
        /// When they last used the app; 0 where that is not known.
        pub seen: i64,
        /// Of the last packet to them: it was passed on to another relay, waits for it, or was not taken.
        pub crossed: bool,
        pub waiting: bool,
        pub refused: Option<NotSent>,
    }
    /// What came on a connection: words, or a packet's bytes.
    pub struct LinkHeard<'a> {
        pub words: bool,
        pub what: &'a [u8],
    }
    /// What became of a packet for a name.
    pub struct LinkSent {
        pub why: Option<NotSent>,
        /// The relay handed it to them, or passed it on to their own; with neither it kept it for them.
        pub here: bool,
        pub crossed: bool,
        /// It waits for their relay to be reached.
        pub waiting: bool,
    }
    pub struct LinkJoin<'a> {
        pub room: &'a str,
        pub token: &'a str,
        /// Who may write in it and by whose word, as JSON, for one that is read only.
        pub ro: Option<&'a str>,
        /// The circle it is one of, by a name that says nothing.
        pub circle: Option<&'a str>,
        /// What it hands over is written down here, so it may hand over what it lost once.
        pub recover: bool,
        /// The room this account's devices share.
        pub own: bool,
    }
    pub struct RoomNews {
        pub what: RoomWord,
        /// Who is there, with `Joined`; who it is, with `Came` and `Went`.
        pub who: Vec<String>,
        pub why: Option<RoomNo>,
        /// With `CaughtUp`, for `link_room_kept`.
        pub tag: u32,
        /// With `Joined`: whether the relay says of a packet that the room keeps it.
        pub answers: bool,
        /// Whether it is joined on every connection to come.
        pub stays: bool,
    }
}

names! {
    pub enum LinkTrouble {
        Unreached,
        Lost,
        /// Another relay answered than the one the address names.
        WrongRelay,
        Refused,
        PassNeeded,
        PassWrong,
        /// Too many wrong pass phrases came lately. It is tried again later.
        PassBusy,
        /// This account has new keys on another device, and these are good no more.
        StartedOver,
    }

    /// Who in a room a packet is for, and what becomes of it.
    pub enum RoomHow { Now, Kept, Reaction, ToOne }

    pub enum RoomWord {
        Joined,
        /// It is not joined again, unless the relay said that it may be.
        Refused,
        /// No answer to a join. It is asked for again on the next connection.
        Unanswered,
        Came,
        Went,
        /// All it kept has been handed over.
        CaughtUp,
        /// Put out by the relay: this account is not among those it is for.
        Out,
        /// The connection went.
        Gone,
        /// The same, to another run of the app on this device.
        Replaced,
    }
}

calls! {
    now {
        pub fn link_limits() -> LinkLimits {
            let pace = crate::relays::link::PACE;
            LinkLimits {
                batch: 64, pause: 512, nudge: pace.nudge, mark: pace.mark,
                alive: 5 * crate::time::SECOND, places: PLACES.map(String::from).to_vec(),
            }
        }
        pub fn link_mode_named(mode: &str) -> LinkMode {
            match mode {
                "away" => LinkMode::Away,
                "busy" => LinkMode::Busy,
                "invisible" => LinkMode::Invisible,
                _ => LinkMode::Online,
            }
        }
        pub fn link_latest(heard: i64, at: i64, current: bool, up: bool) -> i64 {
            if current && up { heard.max(at) } else { heard }
        }
        pub fn link_can_send_room(up: bool, joins: bool) -> bool {
            up && joins
        }
        /// Carry the latest grants over to a new connection without replacing
        /// the original token or forgetting earlier grants.
        pub fn link_join_grants(previous: Option<&str>, grants: &str) -> Option<String> {
            let Json::Map(mut ro) = Json::read(previous?)? else { return None };
            let Json::Map(more) = Json::read(grants)? else { return None };
            for (name, value) in more.0 {
                ro.set(&name, value);
            }
            Some(Json::Map(ro).to_string())
        }
        /// The host that a sign-in at this address is bound to.
        pub fn relay_socket_delays() -> RelaySocketDelays {
            RelaySocketDelays { probe: 8_000, ping: 25_000, browser: 10_000 }
        }
        pub fn link_host(url: &str) -> String {
            host_of(url)
        }
    }
    turn {
        /// Makes a link. It dials once it is started.
        pub fn link_make(core: &mut Core, about: LinkAbout) {
            make(core, about, |_| {});
        }
        /// Ends a link, and forgets it.
        pub fn link_drop(core: &mut Core, link: u32) {
            let_go(core, link);
        }
        pub fn link_start(core: &mut Core, link: u32) {
            with(core, link, |it, _| it.start());
        }
        pub fn link_stop(core: &mut Core, link: u32) {
            with(core, link, |it, _| it.stop());
        }
        /// The app is in use again, after `away` milliseconds. A dial that waits is made now, and a connection held for long
        /// is asked whether it is there.
        pub fn link_nudge(core: &mut Core, link: u32, away: i64) {
            with(core, link, |it, now| it.nudge(now, away));
        }
        /// Dials anew: the way out is another now.
        pub fn link_dial_again(core: &mut Core, link: u32) {
            with(core, link, |it, _| it.dial_now());
        }
        /// The pass phrase for its relay. A link that is down for want of one dials.
        pub fn link_pass(core: &mut Core, link: u32, phrase: &str) {
            with(core, link, |it, _| match (&it.trouble, it.state) {
                (Some(Trouble::Pass(..)), LinkPhase::Down) => it.pass_is(phrase),
                _ => it.pass = Some(phrase.into()),
            });
        }
        /// A new phrase from the user is tried at once. A phrase from the store
        /// goes through link_pass instead, so a dial in progress is left alone.
        pub fn link_pass_again(core: &mut Core, link: u32, phrase: &str) {
            with(core, link, |it, _| it.pass_is(phrase));
        }
        /// Whether the app is put away.
        pub fn link_away(core: &mut Core, link: u32, away: bool) {
            with(core, link, |it, _| it.away_is(away));
        }
        pub fn link_mode(core: &mut Core, link: u32, mode: LinkMode) {
            with(core, link, |it, _| it.mode_is(mode));
        }
        /// How the relay wakes this app when it is closed, as JSON.
        pub fn link_push(core: &mut Core, link: u32, push: Option<&str>) {
            with(core, link, |it, _| it.push_is(push.and_then(Json::read)));
        }
        /// Asks to be told when these come and go, now and on every connection to come.
        pub fn link_watch(core: &mut Core, link: u32, ids: Vec<String>) {
            with(core, link, |it, _| it.watch(&ids));
        }
        /// Says something to the relay's keeper of names, as JSON. False where the link is not up.
        pub fn link_tell(core: &mut Core, link: u32, what: &str) -> bool {
            tell(core, link, what)
        }
        /// Asks whether the connection is there, and with `rooms` the relay that keeps the rooms: `link_yes` answers under
        /// `number`, within so many milliseconds.
        pub fn link_ask(core: &mut Core, link: u32, number: u32, within: i64, rooms: bool) {
            let asked = with(core, link, |it, now| it.ask(now, within, rooms)).flatten();
            wait(core, link, asked.map(Asked::There), Box::new(move |core, yes| link_yes(core, number, yes)));
        }
        /// Sends a packet to a name: `link_sent` says under `number` what became of it. A quiet one wakes no app that is closed.
        pub fn link_send(core: &mut Core, link: u32, number: u32, to: &str, packet: &[u8], quiet: bool) {
            send(core, link, to, packet, quiet, Box::new(move |core, how| link_sent(core, number, became(how))));
        }

        /// The connection with this number is there. For a relay in someone's app, `node` is the device it was found on, as
        /// the way there proved.
        pub fn link_opened(core: &mut Core, link: u32, line: u32, node: Option<&str>) {
            if core.net.visits.has(link) {
                visits::opened(core, link);
                return;
            }
            with(core, link, |it, _| it.opened(line, node));
        }
        /// What came on it, in order. Much that came at once is best told at once.
        pub fn link_heard(core: &mut Core, link: u32, line: u32, all: Vec<LinkHeard>) {
            let said = |one: LinkHeard| match str::from_utf8(one.what) {
                _ if !one.words => Some(Said::Bytes(one.what.into())),
                words => words.ok().map(|words| Said::Words(words.into())),
            };
            let all = all.into_iter().filter_map(said);
            if core.net.visits.has(link) {
                all.for_each(|one| visits::heard(core, link, &one));
                return;
            }
            with(core, link, |it, now| all.for_each(|one| it.heard(now, line, &one)));
        }
        /// A connection ended, with the code the relay closed it with.
        pub fn link_closed(core: &mut Core, link: u32, line: u32, code: Option<u16>) {
            ended(core, link, line, code, None);
        }
        /// A dial failed, and why in the words of the way there.
        pub fn link_failed(core: &mut Core, link: u32, line: u32, why: &str) {
            ended(core, link, line, None, Some(why));
        }

        /// Joins a room, now and on every connection to come, until it is left.
        pub fn link_join(core: &mut Core, link: u32, join: LinkJoin) {
            let ro = join.ro.map(|ro| Json::read(ro).and_then(|it| if let Json::Map(it) = it { Some(it) } else { None }));
            // Never one that is read only as though anyone might write in it.
            let Some(ro) = ro.map_or(Some(None), |it| it.map(Some)) else { return };
            let (room, token, circle) = (join.room.into(), join.token.into(), join.circle.map(str::to_owned));
            with(core, link, |it, now| it.join(now, Join { room, token, ro, circle, recover: join.recover, own: join.own }));
        }
        pub fn link_leave(core: &mut Core, link: u32, room: &str) {
            with(core, link, |it, _| it.leave(room));
        }
        /// The newer list of who may write in a room that is read only, as JSON.
        pub fn link_anchor(core: &mut Core, link: u32, room: &str, grants: &str) {
            if let Some(Json::Map(grants)) = Json::read(grants) {
                with(core, link, |it, _| it.anchor(room, &grants));
            }
        }
        /// Sends a packet to a room, or with `ToOne` to one who is there. False where it can't be sent now.
        pub fn link_room_send(core: &mut Core, link: u32, room: &str, packet: &[u8], how: RoomHow, to: Option<&str>) -> bool {
            let how = match how {
                RoomHow::Now => How::Now,
                RoomHow::Kept => How::Kept,
                RoomHow::Reaction => How::Reaction,
                RoomHow::ToOne => How::To(to.unwrap_or_default()),
            };
            with(core, link, |it, _| it.send_room(room, packet, how)).unwrap_or_default()
        }
        /// Sends a packet for a room to keep. `link_yes` says under `number`, within so many milliseconds, whether it does.
        pub fn link_room_keep(core: &mut Core, link: u32, number: u32, room: &str, packet: &[u8], within: i64) {
            keep(core, link, room, packet, within, Box::new(move |core, yes| link_yes(core, number, yes)));
        }
        /// All that a room handed over up to `CaughtUp` with this number is written down.
        pub fn link_room_kept(core: &mut Core, link: u32, room: &str, tag: u32) {
            with(core, link, |it, _| it.room_kept(room, tag));
        }
        /// Has the next join of a room hand over all it keeps: what came before is here no more.
        pub fn link_room_afresh(core: &mut Core, link: u32, room: &str) {
            with(core, link, |it, _| it.forget_place(room));
        }
        /// Asks who is in a room without being in it, now and on every connection to come.
        pub fn link_look(core: &mut Core, link: u32, room: &str, token: &str) {
            with(core, link, |it, _| it.look(room, token));
        }
        pub fn link_unlook(core: &mut Core, link: u32, room: &str) {
            with(core, link, |it, _| it.unlook(room));
        }
    }
    feed {
        /// Every link there is.
        pub fn links(core: &Core, first: bool) -> Option<Vec<LinkNow>> {
            let news = |one: &One| first || one.touched;
            let all: Vec<_> = core.net.links.all.values().filter(|one| news(one)).filter_map(|one| one.shown.clone()).collect();
            (first || !all.is_empty()).then_some(all)
        }
        /// A send receipt alone must not notify the presence listeners.
        pub fn link_updates(core: &Core, first: bool) -> Option<Vec<LinkUpdate>> {
            let mut all = vec![];
            for (&link, one) in &core.net.links.all {
                let ids: Vec<_> = if first { one.link.people().collect() } else { one.people.iter().collect() };
                let deliveries: Vec<_> = ids.into_iter().filter_map(|id| person(link, &one.link, id)).collect();
                if deliveries.is_empty() { continue; }
                let presence = deliveries.iter().filter_map(|row| {
                    let before = if first { None } else { one.visible.get(&row.id).copied() };
                    change(before.unwrap_or_default(), row)
                }).collect();
                all.push(LinkUpdate { link, presence, deliveries });
            }
            (!all.is_empty()).then_some(all)
        }
        /// Everyone a relay was asked about, or something was sent to.
        pub fn link_people(core: &Core, first: bool) -> Option<Vec<LinkPerson>> {
            let mut all = Vec::new();
            for (link, one) in &core.net.links.all {
                let ids: Vec<_> = if first { one.link.people().collect() } else { one.people.iter().collect() };
                all.extend(ids.into_iter().filter_map(|id| person(*link, &one.link, id)));
            }
            (first || !all.is_empty()).then_some(all)
        }
    }
}

/// How the names begin that a room's place is kept under.
pub const PLACES: [&str; 2] = ["hub_room_at|", "own_room_at|"];

/// What is done once it is known what became of a packet; with none it couldn't be sent.
pub type Then = Box<dyn FnOnce(&mut Core, Option<Sent>) + Send>;
/// What is done once a relay said yes, or did not.
type Yes = Box<dyn FnOnce(&mut Core, bool) + Send>;

#[derive(Default)]
pub struct Links {
    all: BTreeMap<u32, One>,
    /// Packets a relay has not answered for, by link and number there.
    sent: HashMap<(u32, u32), Then>,
    asked: HashMap<(u32, Asked), Yes>,
}

type Visible = (bool, bool, bool, i64);

fn change(was: Visible, row: &LinkPerson) -> Option<LinkChange> {
    let seen = (row.seen > 0 && row.seen != was.3).then_some(row.seen);
    if (row.here, row.away, row.busy) == (was.0, was.1, was.2) && seen.is_none() {
        return None;
    }
    Some(LinkChange { id: row.id.clone(), here: row.here, away: row.away, busy: row.busy, seen })
}

struct One {
    link: Link,
    keeps: bool,
    /// Whether anything happened to it since it was last looked at, and from then to the end of the turn whether what is
    /// shown of it changed.
    touched: bool,
    shown: Option<LinkNow>,
    people: HashSet<String>,
    visible: HashMap<String, Visible>,
}

/// What a relay was asked: whether a packet is kept, or whether the connection is there.
#[derive(PartialEq, Eq, Hash)]
enum Asked {
    Receipt(u32),
    There(String),
}

impl Links {
    pub fn link(&self, link: u32) -> Option<&Link> {
        self.all.get(&link).map(|one| &one.link)
    }

    pub fn is_up(&self, link: u32) -> bool {
        self.link(link).is_some_and(|it| it.state == LinkPhase::Up)
    }

    #[cfg(test)]
    pub fn one_mut(&mut self, link: u32) -> &mut Link {
        &mut self.all.get_mut(&link).unwrap().link
    }

    fn get(&mut self, link: u32) -> Option<&mut Link> {
        let one = self.all.get_mut(&link)?;
        one.touched = true;
        Some(&mut one.link)
    }

    pub fn wake(&self) -> Option<i64> {
        self.all.values().filter_map(|one| one.link.wake()).min()
    }

    pub fn woke(&mut self, now: i64) {
        for one in self.all.values_mut().filter(|one| one.link.wake().is_some_and(|at| at <= now)) {
            one.touched = true;
            one.link.woke(now);
        }
    }

    /// Has the feeds see what changed.
    pub fn look(&mut self) {
        for (number, one) in self.all.iter_mut().filter(|(_, one)| one.touched) {
            one.people.extend(one.link.changed());
            let now = Some(shown(*number, &one.link));
            one.touched = one.shown != now;
            one.shown = now;
        }
    }

    pub fn settle(&mut self) {
        for one in self.all.values_mut() {
            one.touched = false;
            for id in one.people.drain() {
                if let Some(person) = one.link.person(&id) {
                    let seen = if person.seen > 0 { person.seen } else { one.visible.get(&id).map_or(0, |it| it.3) };
                    one.visible.insert(id, (person.here, person.away, person.busy, seen));
                }
            }
        }
    }
}

pub fn make(core: &mut Core, about: LinkAbout, set: impl FnOnce(&mut Link)) {
    if core.net.homes.link() == Some(about.link) {
        using::is(core, Some(about.url));
    }
    let mut link = Link::new(about.url, about.id, about.key, about.device);
    link.pace = about.pace;
    if about.keeps {
        let places = PLACES.iter().flat_map(|name| core.kept_under(name));
        link.places = places.filter_map(|(name, at)| Some((name.into(), at.parse().ok()?))).collect();
    }
    set(&mut link);
    let one = One { link, keeps: about.keeps, touched: true, shown: None, people: HashSet::new(), visible: HashMap::new() };
    core.net.links.all.insert(about.link, one);
}

/// Ends a link, and forgets it.
pub fn let_go(core: &mut Core, link: u32) {
    with(core, link, |it, _| it.stop());
    // Those who wait for something of it are told while it is there.
    work(core);
    core.net.links.all.remove(&link);
}

/// Says something to a relay's keeper of names and homes, as JSON. False where the link is not up.
pub fn tell(core: &mut Core, link: u32, what: &str) -> bool {
    with(core, link, |it, _| it.tell(what)).unwrap_or_default()
}

/// Sends a packet for a room to keep, and does `then` with whether it does.
pub fn keep(core: &mut Core, link: u32, room: &str, packet: &[u8], within: i64, then: Yes) {
    let asked = with(core, link, |it, now| it.keep(now, room, packet, within)).flatten();
    wait(core, link, asked.map(Asked::Receipt), then);
}

fn ended(core: &mut Core, link: u32, line: u32, code: Option<u16>, why: Option<&str>) {
    if core.net.visits.has(link) {
        visits::closed(core, link, why);
        return;
    }
    with(core, link, |it, now| it.closed(now, line, code));
}

/// Does something to a link. What comes of it is done as the turn ends.
pub fn with<T>(core: &mut Core, link: u32, what: impl FnOnce(&mut Link, i64) -> T) -> Option<T> {
    let now = core.now;
    core.net.links.get(link).map(|it| what(it, now))
}

/// Does `then` once the relay has answered; now where nothing was asked.
fn wait(core: &mut Core, link: u32, asked: Option<Asked>, then: Yes) {
    match asked {
        Some(asked) => _ = core.net.links.asked.insert((link, asked), then),
        None => then(core, false),
    }
}

fn answered(core: &mut Core, link: u32, asked: Asked, yes: bool) {
    if let Some(then) = core.net.links.asked.remove(&(link, asked)) {
        then(core, yes);
    }
}

/// Sends a packet to a name, by the way of one link.
pub fn send(core: &mut Core, link: u32, to: &str, packet: &[u8], quiet: bool, then: Then) {
    let now = core.now;
    match core.net.links.get(link).and_then(|it| it.send(now, to, packet, quiet)) {
        Some(number) => _ = core.net.links.sent.insert((link, number), then),
        None => then(core, None),
    }
}

/// Does what the links want done, and what comes of that.
pub fn work(core: &mut Core) {
    let more = |links: &mut Links| {
        let all = links.all.iter_mut().map(|(number, one)| (*number, one.link.todo()));
        all.filter(|(_, todo)| !todo.is_empty()).collect::<Vec<_>>()
    };
    loop {
        let all = more(&mut core.net.links);
        if all.is_empty() {
            return;
        }
        for (link, todo) in all {
            todo.into_iter().for_each(|one| act(core, link, one));
        }
    }
}

fn act(core: &mut Core, link: u32, what: Do) {
    match what {
        Do::Dial(line) => {
            let url = core.net.links.all.get(&link).map(|one| one.link.url.clone()).unwrap_or_default();
            link_dial(core, link, line, &url);
        }
        Do::Say(line, Said::Words(words)) => link_say(core, link, line, &words),
        Do::Say(line, Said::Bytes(bytes)) => link_say_bytes(core, link, line, &bytes),
        Do::Close(line) => link_close(core, link, line),
        Do::Sign(line, message) => link_sign(core, link, &message, move |core, signature| {
            let first = homes::first(core, link);
            with(core, link, |it, now| match signature {
                Some(signature) => {
                    if let Some(first) = first {
                        it.first = first;
                    }
                    it.signed(line, &signature);
                }
                None => it.closed(now, line, None),
            });
        }),
        Do::State(now) => {
            own::state(core, link, now);
            homes::state(core, link, now);
            super::direct::presence(core, link, false);
            crate::me::outside::state(core, link, now);
        }
        Do::Greeted => super::direct::presence(core, link, true),
        Do::Presence => super::direct::presence(core, link, false),
        Do::Packet { from, device, bytes } => {
            let home = core.net.homes.stands_for(link);
            match board::route_of(core, home.unwrap_or(link)) {
                Some(route) => {
                    let from = digits(&from);
                    board::came(core, from, Way { route, device, ..Way::default() }, &bytes);
                }
                None => link_packet(core, home.unwrap_or(link), &from, device.as_deref(), &bytes),
            }
            if home.is_some() {
                homes::arrived(core);
            }
        }
        Do::Sent { number, to, how } => {
            match how {
                Sent::Taken { here: false, crossed: false, .. } => homes::kept_here(core, link, &to),
                Sent::No(RelayNo::Home) => homes::no_home(core, link),
                _ => {}
            }
            if let Some(then) = core.net.links.sent.remove(&(link, number)) {
                then(core, Some(how));
            }
        }
        Do::Room(room, news) if core.net.own.is_room(link, &room) => own::news(core, news),
        Do::Room(room, News::Packet { from, bytes }) => link_room_packet(core, link, &room, &from, false, &bytes),
        Do::Room(room, News::Reaction { from, bytes }) => link_room_packet(core, link, &room, &from, true, &bytes),
        Do::Room(room, news) => {
            super::start::pair_news(core, link, &room, &news);
            let (answers, stays) = core.net.links.all.get(&link).map_or((false, false), |one| (one.link.answers(&room), one.link.joins(&room)));
            link_room_news(core, link, &room, RoomNews { stays, ..news_of(news, answers) });
        }
        Do::Looked(room, members) => link_looked(core, link, &room, members),
        Do::Receipt(tag, kept) => answered(core, link, Asked::Receipt(tag), kept),
        Do::There(name, there) => answered(core, link, Asked::There(name), there),
        Do::Directory(words) => {
            crate::account::invites::turns::heard(core, link, &words);
            if !homes::named(core, link, &words) && !crate::me::outside::heard(core, link, &words) {
                link_names(core, link, &words);
            }
        }
        Do::Home(words) => homes::heard(core, link, &words),
        Do::Moved { old, statement } => {
            if moves::heard(core, &statement, core.now, Some(&old)) != MoveTook::Refused {
                with(core, link, |it, _| it.moved(&old));
            }
        }
        Do::Keep(name, at) => {
            if core.net.links.all.get(&link).is_some_and(|one| one.keeps) {
                core.keep(&name, at.to_string());
            }
        }
    }
}

fn news_of(news: News, answers: bool) -> RoomNews {
    let one = |what, who| RoomNews { what, who, why: None, tag: 0, answers: false, stays: false };
    let word = |what| one(what, Vec::new());
    match news {
        News::Joined(members) => RoomNews { answers, ..one(RoomWord::Joined, members) },
        News::Refused(why) => RoomNews { why: Some(why), ..word(RoomWord::Refused) },
        News::Unanswered => word(RoomWord::Unanswered),
        News::Came(id) => one(RoomWord::Came, vec![id]),
        News::Went(id) => one(RoomWord::Went, vec![id]),
        News::CaughtUp(tag) => RoomNews { tag, ..word(RoomWord::CaughtUp) },
        News::Gone { replaced: true } => word(RoomWord::Replaced),
        News::Gone { .. } => word(RoomWord::Gone),
        // A packet is told by itself.
        News::Out | News::Packet { .. } | News::Reaction { .. } => word(RoomWord::Out),
    }
}

/// Why a link did not take a packet; none where it did.
pub fn why(how: Option<Sent>) -> Option<NotSent> {
    Some(match how {
        None => NotSent::NotConnected,
        Some(Sent::Taken { .. }) => return None,
        Some(Sent::Unanswered) => NotSent::Silent,
        Some(Sent::Lost) => NotSent::Lost,
        Some(Sent::No(why)) => no(why),
    })
}

pub fn no(why: RelayNo) -> NotSent {
    match why {
        RelayNo::Full => NotSent::Full,
        RelayNo::Far => NotSent::Far,
        RelayNo::Refused => NotSent::Refused,
        RelayNo::Home => NotSent::NoHome,
        RelayNo::Busy => NotSent::Busy,
        RelayNo::Moved => NotSent::StartedOver,
        RelayNo::Other => NotSent::NotTaken,
    }
}

fn became(how: Option<Sent>) -> LinkSent {
    let Some(Sent::Taken { here, crossed, waiting }) = how else {
        return LinkSent { why: why(how), here: false, crossed: false, waiting: false };
    };
    LinkSent { why: None, here, crossed, waiting }
}

fn shown(number: u32, link: &Link) -> LinkNow {
    let (hello, welcome) = (&link.hello, &link.welcome);
    let trouble = link.trouble.as_ref().map(|why| match why {
        Trouble::Unreached => LinkTrouble::Unreached,
        Trouble::Lost => LinkTrouble::Lost,
        Trouble::WrongRelay => LinkTrouble::WrongRelay,
        Trouble::Refused(_) => LinkTrouble::Refused,
        Trouble::Pass(Pass::Needed, _) => LinkTrouble::PassNeeded,
        Trouble::Pass(Pass::Wrong, _) => LinkTrouble::PassWrong,
        Trouble::Pass(Pass::Busy, _) => LinkTrouble::PassBusy,
        Trouble::StartedOver => LinkTrouble::StartedOver,
    });
    LinkNow {
        link: number,
        phase: link.state,
        trouble,
        said: link.trouble.as_ref().and_then(|it| if let Trouble::Refused(said) | Trouble::Pass(_, said) = it { said.clone() } else { None }),
        relay: hello.relay.clone(),
        onion: hello.onion.clone(),
        takes_reactions: hello.takes_reactions,
        takes_admins_only: hello.takes_admins_only,
        takes_to_one: hello.takes_to_one,
        hosted: hello.hosted,
        asks_pass: hello.asks_pass,
        rooms: welcome.rooms.clone(),
        rooms_at: welcome.rooms.as_ref().map(|s| if s.is_empty() { link.url.clone() } else { s.clone() }),
        pass_refused: match trouble {
            Some(LinkTrouble::PassNeeded) => Some("needed".into()),
            Some(LinkTrouble::PassWrong) => Some("wrong".into()),
            Some(LinkTrouble::PassBusy) => Some("busy".into()),
            _ => None,
        },
        helpers: welcome.helpers.clone(),
        signed_in_at: link.signed_in_at,
        started_at: link.started_at,
        ice: link.ice.as_ref().map(Json::to_string),
    }
}

fn person(link: u32, on: &Link, id: &str) -> Option<LinkPerson> {
    let it = on.person(id)?;
    let (here, away, busy, seen, crossed, waiting, refused) = (it.here, it.away, it.busy, it.seen, it.crossed, it.waiting, it.refused.map(no));
    Some(LinkPerson { link, id: id.into(), here, away, busy, seen, crossed, waiting, refused })
}

#[test]
fn only_a_change_in_presence_notifies_the_phone() {
    use crate::json;
    let recorded = Json::read(include_str!("../../vectors/hub_presence_v1.json")).unwrap();
    let mut visible = BTreeMap::<String, Visible>::new();
    let mut count = 0i64;
    for pair in recorded.list().unwrap() {
        let [input, expected] = pair.list().unwrap() else { panic!() };
        let [id, here, away, busy, seen, crossed, waiting, refused] = input.list().unwrap() else { panic!() };
        let id = id.str().unwrap().to_owned();
        let row = LinkPerson {
            link: 1,
            id: id.clone(),
            here: here.bool().unwrap(),
            away: away.bool().unwrap(),
            busy: busy.bool().unwrap(),
            seen: seen.int().unwrap(),
            crossed: crossed.bool().unwrap(),
            waiting: waiting.bool().unwrap(),
            refused: refused.str().map(|_| NotSent::Busy),
        };
        let was = visible.get(&id).copied().unwrap_or_default();
        if let Some(next) = change(was, &row) {
            visible.insert(id.clone(), (next.here, next.away, next.busy, next.seen.unwrap_or(was.3)));
            count += 1;
        }
        let selected = |f: fn(&Visible) -> bool| visible.iter().filter(|(_, state)| f(state)).map(|(id, _)| id.clone()).collect::<Vec<_>>();
        let seen = visible.get(&id).map(|it| it.3).filter(|&at| at > 0);
        let actual = json!([
            count,
            selected(|it| it.0),
            selected(|it| it.1),
            selected(|it| it.2),
            seen,
            row.crossed,
            row.waiting,
            row.refused.map(|_| "busy")
        ]);
        assert_eq!(actual, *expected);
    }
    assert_eq!(link_latest(300, 500, false, true), 300);
    assert_eq!(link_latest(300, 200, true, true), 300);
    assert_eq!(link_join_grants(Some(r#"{"old":1,"a":1}"#), r#"{"a":2}"#).as_deref(), Some(r#"{"old":1,"a":2}"#));
}
