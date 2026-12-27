//! Catching up: what a device asks the account's others for each time it comes back, which is all they have kept of the
//! conversations since it was last in step with each. Copies reach the devices that are there as something is said.
//!
//! Every device answers for itself, and says how far its answer goes by its own clock; the next asking says that back to
//! it. So no two clocks have to agree. An answer comes in rounds of parts, the newest first, and each round's end counts
//! its parts: nothing is taken to be had until an end says so and all of it has come.
use super::outside::{NetSent, Way, again, envelope, is_one, number, one, says, says_some, to_own, written};
use super::{Came, SECOND, SINCE, at_time, history, resend_after, watch};
use crate::chats::{HANDED, chat_keep_history};
use crate::json;
use crate::json::{Json, Map};
use crate::net::own::OwnHow;
use crate::packets::envelope::Envelope;
use crate::running::Core;
use crate::text::units;
use crate::time::{DAY, HOUR, MINUTE};
use std::collections::{BTreeMap, HashMap};

/// The asking, `{n, d, s, v, s0, by, g, b}`: its name, the asking device, the time a version of before answers from, 2, the
/// time a device answers from that is not in `by`, what each device that is said its last answer went up to; `g` where all is
/// asked for again, `b` where another device's asking is what brought it.
pub const ASK: &str = "mine-since";
/// The end of a round, `{n, e, c, d, t, k, u}`: 1, or 2 where there is more, which was kept before `u`; how many parts the
/// round had, the answering device, up to when its answer goes, and which round it was.
pub const END: &str = "mine-end";
/// Asks a device for the round after, `{n, d, to, k, u, v, s, s0, by}`.
pub const MORE: &str = "mine-more";

/// How far back a device's first asking goes, how often it asks at most, and how much earlier than its last asking it asks
/// a version of before from.
const BACK: i64 = 30 * DAY;
const EVERY: i64 = 10 * MINUTE;
pub const MARGIN: i64 = 2 * MINUTE;
/// How long an asking that the relay keeps stands before there is another; how many may be open, and how long.
const KEPT_FOR: i64 = 6 * HOUR;
const OPEN: usize = 6;
const OPEN_FOR: i64 = 35 * DAY;
/// The most rounds of one answer, and the most parts and rows of one conversation that an asking takes in.
pub const ROUNDS: i64 = 40;
const PARTS: usize = ROUNDS as usize * super::answers::PARTS * 2;
const ROWS: usize = HANDED * ROUNDS as usize * 12;
/// How long after its last part the answer of a version that says no end is whole; how long the parts an end counts may
/// still be on their way; how long after an asking was taken it is asked again where nothing comes of it, and how long
/// after an answer that fell short.
const QUIET: i64 = 60 * SECOND;
const GRACE: i64 = 3 * SECOND;
const NO_END: i64 = 150 * SECOND;
const SHORT: i64 = 125 * SECOND;
/// How often an asking goes, and how often a run asks again after an answer that fell short.
const TRIES: i64 = 4;
const SHORTS: u32 = 3;
/// Of how many devices it is kept how far their answers went.
const DEVICES: usize = 24;

#[derive(Default)]
pub struct Since {
    /// The askings an answer may still come for, the oldest first.
    askings: Vec<Asking>,
    /// This run's last, by its name, and when that was made.
    current: Option<String>,
    made: Option<i64>,
    /// Whether one is on its way, and whether the next is to be from the start.
    going: bool,
    from_start: bool,
    /// When to ask again, and whether whatever was asked meanwhile.
    later: Option<(i64, bool)>,
    /// Whether this run has asked again because nothing came, and how often because an answer fell short.
    retried: bool,
    shorts: u32,
}

/// Where an asking stands: a route took it, the relay keeps it for the others, one of them has it, one has answered it whole.
#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd)]
enum State {
    #[default]
    Sent,
    Kept,
    Got,
    End,
}
const STATES: [(State, &str); 4] = [(State::Sent, "sent"), (State::Kept, "kept"), (State::Got, "got"), (State::End, "end")];

#[derive(Default)]
struct Asking {
    name: String,
    /// Its envelope's name.
    id: String,
    at: i64,
    /// What it asked for: `s`, `by`, `g` and `b` of [`ASK`].
    since: i64,
    by: BTreeMap<String, i64>,
    from_start: bool,
    in_turn: bool,
    relay: String,
    state: State,
    tries: i64,
    next: i64,
    // The rest is known to this run alone.
    /// What each device has answered, and the rows that came of each conversation.
    answers: HashMap<String, Answer>,
    rows: HashMap<String, usize>,
    parts: usize,
    last: i64,
    /// When the answer of a version that names no device, and says no end, is whole.
    quiet: Option<i64>,
}

#[derive(Default)]
struct Answer {
    /// The round it is at, and how many parts of that have come.
    round: i64,
    parts: usize,
    /// Up to when it goes, by that device's clock.
    up_to: i64,
    whole: bool,
    /// The end of the round, where parts are still to come.
    end: Option<End>,
}

struct End {
    parts: usize,
    /// Whether there is more, which is what that device kept before then.
    cut: bool,
    before: Option<i64>,
    via: String,
    until: i64,
}

impl Asking {
    fn read(it: &Json) -> Option<Self> {
        let it = it.map()?;
        let number = |key| number(it.get(key));
        let state = it.get("st").and_then(Json::str);
        Some(Self {
            id: says(it, "e")?.into_owned(),
            by: times(it.get("by")),
            from_start: is_one(it.get("g")),
            in_turn: is_one(it.get("b")),
            relay: says(it, "r").unwrap_or_default().into_owned(),
            state: STATES.iter().find(|(_, name)| Some(*name) == state).map_or(State::Sent, |(state, _)| *state),
            name: says_some(it, "n")?.into_owned(),
            at: number("at")?,
            since: number("s")?,
            ..Self::default()
        })
    }
    fn write(&self) -> Json {
        let it = json!({"n": self.name.as_str(), "e": self.id.as_str(), "at": self.at, "s": self.since});
        let relay = Some(self.relay.as_str()).filter(|it| !it.is_empty());
        self.say(it).and("r", relay).and("st", Some(STATES[self.state as usize].1))
    }
    /// What it asks for beside when from.
    fn say(&self, it: Json) -> Json {
        it.and("by", self.say_by()).and("g", one(self.from_start)).and("b", one(self.in_turn))
    }
    fn say_by(&self) -> Option<Json> {
        (!self.by.is_empty()).then(|| written(&self.by))
    }
    fn envelope(&self, device: &str) -> Envelope {
        let body = json!({"n": self.name.as_str(), "d": device, "s": self.since, "v": 2, "s0": self.at - BACK});
        again(&self.id, ASK, self.say(body), self.at)
    }
    /// What a device has answered; none for a name that is none, or one more than an account has.
    fn answer(&mut self, who: &str) -> Option<&mut Answer> {
        let room = self.answers.len() < 64 || self.answers.contains_key(who);
        (room && units::length(who) <= 64).then(|| self.answers.entry(who.into()).or_default())
    }
    /// Moves it on to a state it is not at yet. Whether it moved.
    fn raise(&mut self, state: State) -> bool {
        let further = state > self.state;
        if further {
            self.state = state;
        }
        further
    }
    fn went(&mut self, sent: &NetSent) {
        self.raise(if sent.acked {
            State::Got
        } else if sent.held {
            State::Kept
        } else {
            State::Sent
        });
    }
}

/// Times by device. A kept or hostile list is read no further than an account has devices.
fn times(it: Option<&Json>) -> BTreeMap<String, i64> {
    let all = it.and_then(Json::map).map(|it| it.0.as_slice()).unwrap_or_default();
    all.iter().take(64).filter_map(|(who, at)| Some((who.clone(), number(Some(at)).filter(|at| *at > 0)?))).collect()
}

impl Since {
    fn one(&mut self, name: &str) -> Option<&mut Asking> {
        self.askings.iter_mut().find(|it| it.name == name)
    }
    pub fn is_mine(&self, name: &str) -> bool {
        self.askings.iter().any(|it| it.name == name)
    }
    fn latest(&self) -> Option<&Asking> {
        let name = self.current.as_ref()?;
        self.askings.iter().find(|it| it.name == *name)
    }
    /// When this run's asking is to be looked at again.
    pub fn due(&self) -> Option<i64> {
        let it = self.latest().filter(|_| !self.going)?;
        match it.state {
            State::Sent if it.tries < TRIES => Some(it.next),
            State::Got if !self.retried => Some(it.at.max(it.last) + NO_END),
            _ => None,
        }
    }
}

pub fn load(core: &mut Core) {
    let mut all: Vec<Asking> = Vec::new();
    for it in Json::read(core.kept("since_asks")).iter().filter_map(Json::list).flatten().filter_map(Asking::read) {
        if core.now - it.at < OPEN_FOR && all.iter().all(|had| had.name != it.name) {
            all.push(it);
        }
    }
    let from_start = core.kept("since_again") == "1";
    core.friends.since = Since { askings: all, from_start, ..Default::default() };
}

fn keep(core: &mut Core) {
    let all: Vec<_> = core.friends.since.askings.iter().map(Asking::write).collect();
    core.keep("since_asks", if all.is_empty() { String::new() } else { Json::from(all).to_string() });
}

fn kept_time(core: &Core, name: &str) -> i64 {
    core.kept(name).parse().unwrap_or(0)
}

fn answers_so_far(core: &Core) -> BTreeMap<String, i64> {
    times(Json::read(core.kept("since_by")).as_ref())
}

/// The next asking is for all there is, now or as soon as one can go.
pub fn from_the_start(core: &mut Core) {
    core.friends.since.from_start = true;
    core.keep("since_again", "1".into());
    ask(core, true, false);
}

/// Asks what was missed, where that is due; `now`, whenever it was asked last. `in_turn`: because another device asked.
pub fn ask(core: &mut Core, now: bool, in_turn: bool) {
    let Some(device) = core.friends.asks_as() else { return };
    let time = core.now;
    let friends = &mut *core.friends;
    let since = &mut friends.since;
    if since.going {
        return;
    }
    if !now && !since.from_start {
        if let Some(made) = since.made.filter(|made| time - made < EVERY) {
            // What was said while this device was away went to those that were there alone, so it is asked for later.
            if friends.away && since.later.is_none() {
                since.later = Some((made + EVERY, false));
                wake(core);
            }
            return;
        }
        // The relay still keeps the last for the others: none has been there to take it.
        let stands = |it: &Asking| it.state == State::Kept && it.relay == friends.routes.relay && time - it.at < KEPT_FOR;
        if !friends.away && since.latest().is_some_and(stands) {
            return;
        }
    }
    let from_start = since.from_start;
    let relay = friends.routes.relay.clone();
    if from_start {
        core.keep("since_last", String::new());
        core.keep("since_by", String::new());
        core.keep("since_reset", time.to_string());
    }
    let (last, floor) = (kept_time(core, "since_last"), time - BACK);
    let asking = Asking {
        id: envelope(core, ASK, json!({})).id,
        by: answers_so_far(core),
        from_start,
        in_turn,
        relay,
        name: history::new_name(),
        at: time,
        since: if last > 0 { floor.max(last - MARGIN) } else { floor },
        tries: 1,
        ..Asking::default()
    };
    let since = &mut core.friends.since;
    since.made = Some(time);
    since.going = true;
    let (name, envelope) = (asking.name.clone(), asking.envelope(&device));
    // Open before it goes: an answer may come before the routes say what became of it.
    since.askings.push(asking);
    to_own(core, envelope, true, Way::KEPT, move |core, sent| asked(core, &name, &sent));
}

fn asked(core: &mut Core, name: &str, sent: &NetSent) {
    let now = core.now;
    let friends = &mut *core.friends;
    let since = &mut friends.since;
    let Some(asking) = since.one(name) else { return };
    let from_start = asking.from_start;
    if sent.sent {
        asking.went(sent);
        asking.next = now + resend_after(1);
        since.current = Some(name.into());
        since.later = None;
        since.askings.drain(..since.askings.len().saturating_sub(OPEN));
        friends.away = false;
    } else {
        // Asked again as the routes change.
        since.askings.retain(|it| it.name != name);
        since.made = None;
    }
    since.going = false;
    if !sent.sent {
        return;
    }
    let again = !from_start && since.from_start;
    if from_start {
        since.from_start = false;
        core.keep("since_again", String::new());
    }
    keep(core);
    wake(core);
    watch(core);
    if again {
        ask(core, true, false);
    }
}

/// Sends this run's asking once more, the same: where a route took it and no device has it, once that is due, or now for
/// `all`; and, as a device has `shown` itself, where the relay keeps it. What the relay hands over it hands over once, to a
/// connection that may be dying.
pub fn ask_again(core: &mut Core, all: bool, shown: bool) {
    let Some(device) = core.friends.asks_as() else { return };
    let (now, since) = (core.now, &mut core.friends.since);
    let Some(name) = since.current.clone().filter(|_| !since.going) else { return };
    let Some(asking) = since.one(&name) else { return };
    let kept = shown && asking.state == State::Kept;
    if !(kept || (asking.state == State::Sent && asking.tries < TRIES)) {
        return;
    }
    if !all && now < asking.next && !(kept && asking.tries == 1) {
        return;
    }
    asking.tries += 1;
    asking.next = now + resend_after(asking.tries);
    let envelope = asking.envelope(&device);
    since.going = true;
    to_own(core, envelope, true, Way::KEPT, move |core, sent| {
        let since = &mut core.friends.since;
        let Some(asking) = since.one(&name) else { return };
        if sent.sent {
            asking.went(&sent);
        }
        since.going = false;
        keep(core);
        watch(core);
    });
}

/// Looks at this run's asking: it goes again, or where a device has had it for a while and nothing came of it, there is
/// another.
pub fn go_on(core: &mut Core, all: bool) {
    let (now, since) = (core.now, &mut core.friends.since);
    let Some(asking) = since.latest().filter(|_| !since.going) else { return };
    match asking.state {
        State::Sent => ask_again(core, all, false),
        State::Got if !since.retried && now - asking.at.max(asking.last) >= NO_END => {
            since.retried = true;
            ask(core, true, false);
        }
        _ => {}
    }
}

/// A device has the envelope of that name.
pub fn came(core: &mut Core, id: &str) {
    let mut asked = core.friends.since.askings.iter_mut().filter(|it| it.id == id);
    if asked.any(|it| it.raise(State::Got)) {
        keep(core);
    }
}

/// Sets when the next of these is due: asking again, an answer being whole, an end whose parts did not come.
fn wake(core: &mut Core) {
    let since = &core.friends.since;
    let ends = since.askings.iter().flat_map(|it| it.answers.values().filter_map(|it| Some(it.end.as_ref()?.until)).chain(it.quiet));
    let at = ends.chain(since.later.map(|(at, _)| at)).min();
    at_time(core, SINCE, at, |core| {
        let (now, since) = (core.now, &mut core.friends.since);
        let (mut quiet, mut short) = (Vec::new(), 0);
        for asking in &mut since.askings {
            quiet.extend(asking.quiet.take_if(|at| *at <= now).map(|_| asking.name.clone()));
            short += asking.answers.values_mut().filter_map(|it| it.end.take_if(|end| end.until <= now)).count();
        }
        let later = since.later.take_if(|(at, _)| *at <= now);
        quiet.iter().for_each(|name| whole(core, name, None));
        (0..short).for_each(|_| fell_short(core));
        if let Some((_, whatever)) = later {
            ask(core, whatever, false);
        }
        wake(core);
    });
}

/// A part of an answer to one of these askings: kept, each message once, and past, so that nothing is made unread that the
/// answering device has read. Whether it was one.
pub fn take_part(core: &mut Core, name: &str, body: &Map) -> bool {
    let now = core.now;
    let Some(asking) = core.friends.since.one(name) else { return false };
    let who = says(body, "d").unwrap_or_default();
    let names_a_chat = says(body, "a").is_some_and(|it| it.starts_with('@')) && body.get("r").and_then(Json::list).is_some();
    asking.parts += usize::from(names_a_chat);
    if !names_a_chat || asking.parts > PARTS {
        return true;
    }
    // Counted whatever of it is kept, since an end counts what was sent.
    if let Some(answer) = asking.answer(&who).filter(|it| it.round == number(body.get("k")).unwrap_or(0)) {
        answer.parts += 1;
    }
    asking.last = now;
    if who.is_empty() {
        asking.quiet = Some(now + QUIET);
    }
    let moved = asking.raise(State::Got);
    if let Some((address, rows)) = history::part(body, |address| ROWS - asking.rows.get(address).copied().unwrap_or(0)) {
        *asking.rows.entry(address.clone()).or_default() += rows.len();
        // A device keeps no more than so many of one handover, and an old version puts more in a part.
        let mut rows = rows.into_iter().peekable();
        while rows.peek().is_some() {
            let some = rows.by_ref().take(HANDED).collect();
            chat_keep_history(core, &address, some, history::read_at(body));
        }
    }
    if moved {
        keep(core);
    }
    end_if_all_came(core, name, &who);
    wake(core);
    true
}

/// A device says that a round of its answer has ended.
pub fn take_end(core: &mut Core, came: &Came) {
    let (now, body) = (core.now, &came.envelope.body);
    let Some(name) = says(body, "n") else { return };
    let end = number(body.get("e"));
    let Some(asking) = core.friends.since.one(&name).filter(|_| matches!(end, Some(1 | 2))) else { return };
    let Some(who) = says_some(body, "d") else { return };
    let Some(answer) = asking.answer(&who) else { return };
    if answer.whole || answer.end.is_some() || answer.round != number(body.get("k")).unwrap_or(0) {
        return;
    }
    if answer.round == 0 {
        answer.up_to = number(body.get("t")).unwrap_or(0);
    }
    // Its parts may have gone another way, and still come.
    let parts = number(body.get("c")).unwrap_or(0).max(0) as usize;
    answer.end = Some(End { parts, cut: end == Some(2), before: number(body.get("u")), via: came.via.into(), until: now + GRACE });
    // A repeat of the same end isn't progress and doesn't postpone asking again.
    asking.last = now;
    if asking.raise(State::Got) {
        keep(core);
    }
    end_if_all_came(core, &name, &who);
    wake(core);
}

/// Goes on from the end of a round once all of its parts are here.
fn end_if_all_came(core: &mut Core, name: &str, who: &str) {
    let friends = &mut *core.friends;
    let Some(asking) = friends.since.one(name) else { return };
    let Some(answer) = asking.answers.get_mut(who) else { return };
    let Some(end) = answer.end.take_if(|end| end.parts <= answer.parts) else { return };
    if !end.cut {
        answer.whole = true;
        return whole(core, name, Some(who));
    }
    (answer.round, answer.parts) = (answer.round + 1, 0);
    let round = answer.round;
    // Where it can't be carried on it is not whole, and is not to be taken for it.
    let (Some(before), Some(me)) = (end.before.filter(|_| round < ROUNDS), friends.routes.device.as_deref()) else { return fell_short(core) };
    let body = json!({
        "n": name, "d": me, "to": who, "k": round, "u": before, "v": 2, "s": asking.since, "s0": asking.at - BACK,
    });
    let body = body.and("by", asking.say_by());
    let more = envelope(core, MORE, body);
    to_own(core, more, true, Way::back(&end.via, OwnHow::Live), |core, sent| {
        if !sent.sent {
            fell_short(core);
        }
    });
}

/// The answer of `who` is whole, or that of a version that names nobody. What it said that it goes up to is what the next
/// asking says back to it: never earlier than one said before, and only where this asking went on from the last that came
/// from there.
fn whole(core: &mut Core, name: &str, who: Option<&str>) {
    let reset = kept_time(core, "since_reset");
    let mut by = answers_so_far(core);
    let Some(asking) = core.friends.since.one(name) else { return };
    asking.raise(State::End);
    let (at, since) = (asking.at, asking.since);
    // One from before all was asked for again says nothing about that.
    if at >= reset {
        if let Some((who, up_to)) = who.and_then(|who| Some((who, asking.answers.get(who)?.up_to))) {
            let (asked, had) = (asking.by.get(who).copied(), by.get(who).copied());
            if up_to > had.unwrap_or(0) && asked.is_none_or(|asked| had.is_some_and(|had| asked <= had)) {
                by.insert(who.into(), up_to);
                while by.len() > DEVICES
                    && let Some(oldest) = by.iter().min_by_key(|(_, at)| **at).map(|(who, _)| who.clone())
                {
                    by.remove(&oldest);
                }
                core.keep("since_by", written(&by).to_string());
            }
        }
        let (last, floor) = (kept_time(core, "since_last"), core.now - BACK);
        if at > last && since <= if last > 0 { floor.max(last - MARGIN) } else { floor } {
            core.keep("since_last", at.to_string());
        }
    }
    keep(core);
    watch(core);
}

/// An answer fell short of what its end counted, or can't be carried on. Nothing was moved by it, and all is asked for again
/// once the other device answers anew.
fn fell_short(core: &mut Core) {
    let (now, friends) = (core.now, &mut *core.friends);
    if friends.open && friends.since.shorts < SHORTS {
        friends.since.shorts += 1;
        friends.since.later = Some((now + SHORT, true));
        wake(core);
    }
}
