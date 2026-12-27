//! Answering a device of the account that has just been signed in on, or that is catching up: its conversations, in parts
//! that each fit a packet, and then an end that counts them.
//!
//! The device an asking names has to be the one that the relay says sent it, and one on the account's list. So nobody who
//! holds the account's key and is no longer on the list is answered in the place of one that is.
use super::history::{self, PAST};
use super::outside::{NetSent, Way, envelope, is_one, number, says_some, to_own};
use super::since::{self, MARGIN, ROUNDS};
use super::{ANSWERS, Came, HAND_ON, SECOND, at_time, is_name, marks};
use crate::chats::{CUT, HANDED, PastRow};
use crate::json;
use crate::json::{Json, Map};
use crate::net::own::OwnHow;
use crate::packets::envelope::Envelope;
use crate::running::{Core, device_vouch, history_sent};
use crate::time::{DAY, MINUTE};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

/// The most of a part, as the JSON that goes: a packet holds 60 KB sealed, with the envelope and all.
const PART: usize = 40 * 1024 - 512;
/// The most parts of a history: the relay holds two hundred packets for a device that is away.
const HISTORY: usize = 12;
/// The most one round of a catching up carries: rows, bytes and parts.
const ROUND_ROWS: usize = HISTORY * HANDED;
const ROUND_BYTES: usize = HISTORY * 40 * 1024;
pub const PARTS: usize = 64;
/// The pause between one part and the next, and after one that no route took, which goes three times.
const PACE: i64 = 150;
const AGAIN: i64 = 300;
const TRIES: i64 = 3;
/// How often one device is answered; how long an asking waits for others, counted from the last and from the first; how long
/// a cut answer can be carried on; and how long a device stays vouched for.
const EVERY: i64 = 2 * MINUTE;
const SETTLE: i64 = 500;
const SETTLE_MOST: i64 = 3 * SECOND;
const CUT_FOR: i64 = 30 * MINUTE;
const VOUCHED: i64 = 10 * MINUTE;
/// What was answered, whose names are kept so that none is twice.
const DONE: &str = "since_done";
const MOST_DONE: usize = 64;
/// The most devices anything is remembered of.
const DEVICES: usize = 32;

#[derive(Default)]
pub struct Answers {
    /// The askings that wait their turn, by the device and what the relay calls it: one for each, which stands for all.
    waiting: BTreeMap<(String, String), Asked>,
    /// The last answer each device was given.
    answered: HashMap<String, Answered>,
    /// The answers that were cut, by the asking.
    cut: HashMap<String, Cut>,
    vouched: HashMap<(String, String), i64>,
    /// The devices whose history is being answered, and what else is.
    busy: HashSet<String>,
    handing: Vec<Handing>,
}

/// An asking of what was missed.
#[derive(Clone)]
struct Asked {
    name: String,
    device: String,
    hub: String,
    /// What this device kept at or after this, and before that where a round is carried on.
    from: i64,
    before: Option<i64>,
    round: i64,
    /// Whether it asks as versions do that know rounds; and whether all is asked for again.
    rounds: bool,
    all: bool,
    /// When it was made, by the asking device's clock, and when the first and the last came that it stands for.
    at: i64,
    came: i64,
    last: i64,
    via: String,
}

struct Answered {
    at: i64,
    from: i64,
    /// Whether the device has all of it, or the relay keeps it for the device.
    whole: bool,
    rounds: bool,
    /// When all was last asked for again, and when the asking that was answered was made.
    all_at: i64,
    asked: i64,
}

struct Cut {
    device: String,
    hub: String,
    round: i64,
    before: i64,
    at: i64,
}

/// What goes to a device, one envelope after another.
struct Handing {
    left: VecDeque<Envelope>,
    way: Way,
    tries: i64,
    whole: bool,
    /// When the next goes; none while one is on its way.
    next: Option<i64>,
    then: Then,
}

/// What is to be noted once all of it went.
enum Then {
    History { device: String, hub: String, name: String, asking: String, any: bool },
    Since { asked: Asked, at: i64, cut: Option<i64> },
}

impl Then {
    fn busy(&self) -> String {
        match self {
            Self::History { device, .. } => device.clone(),
            Self::Since { asked, .. } => asked.busy(),
        }
    }
}

impl Asked {
    fn key(&self) -> (String, String) {
        (self.device.clone(), self.hub.clone())
    }
    fn busy(&self) -> String {
        if self.round > 0 { format!("more {} {}", self.name, self.round) } else { format!("since {}|{}", self.device, self.hub) }
    }
    /// What it is noted under once it is answered.
    fn done(&self) -> String {
        if self.round > 0 { format!("{}|{}", self.name, self.round) } else { self.name.clone() }
    }
}

// --- a new device's history

/// The answers given so far, `{device: {n, h, at, got}}`: the asking, what the relay calls the device, when, and whether it
/// said that it has it.
fn histories(core: &Core) -> Map {
    match Json::read(core.kept("history_answered")) {
        Some(Json::Map(all)) => all,
        _ => Map::default(),
    }
}

/// Another device of the account asks for the conversations. Each is answered once, or after a day where it never said that
/// it has them.
pub fn history_asked(core: &mut Core, came: &Came) {
    let body = &came.envelope.body;
    let (Some(asking), Some(device)) = (says_some(body, "n"), says_some(body, "d")) else { return };
    let me = core.friends.routes.device.clone();
    if came.device.is_empty() || !is_name(&asking) || !is_name(&device) || me.is_none_or(|me| *device == me) || *asking == history::my_name(core) {
        return;
    }
    let had = histories(core);
    let had = had.get(&device);
    let lately = had.and_then(|it| number(it.get("at"))).is_some_and(|at| core.now - at < DAY);
    if lately || had.is_some_and(|it| super::is_true(it.get("got"))) || !core.friends.answers.busy.insert(device.clone().into()) {
        return;
    }
    let way = Way::back(came.via, OwnHow::Kept);
    let (device, hub, asking) = (device.into_owned(), came.device.to_owned(), asking.into_owned());
    device_vouch(core, &device.clone(), &hub.clone(), move |core, name| {
        let Some(name) = name.flatten().filter(|_| core.friends.open) else {
            core.friends.answers.busy.remove(&device);
            return;
        };
        let (parts, cut) = history_parts(core, &asking);
        let me = core.friends.routes.device.clone().unwrap_or_default();
        let end = json!({"n": asking.as_str(), "e": if cut { 2 } else { 1 }, "c": parts.len() as i64, "d": me});
        let any = !parts.is_empty();
        let all = parts.into_iter().chain([end]).map(|body| envelope(core, PAST, body)).collect();
        hand(core, all, way, Then::History { device, hub, name, asking, any });
    });
}

/// The newest rows of every conversation in parts, the one that was written in last first; and whether there are more.
fn history_parts(core: &mut Core, asking: &str) -> (Vec<Json>, bool) {
    let mut chats = core.chats.history(HANDED, i64::MIN, i64::MAX);
    chats.sort_by_key(|chat| std::cmp::Reverse(chat.rows.last().map_or(0, |row| row.at)));
    let marks = marks_of(core);
    let mut parts = Vec::new();
    for chat in chats {
        let mut part = Part::new(&chat.address);
        for row in chat.rows {
            let (row, size) = fitting(&row);
            if part.size + size > PART && !part.rows.is_empty() {
                parts.push(std::mem::replace(&mut part, Part::new(&chat.address)));
            }
            part.put(row, size, 0, 0);
        }
        parts.push(part);
        // No more go than so many, and one past them says that it was cut.
        if parts.len() > HISTORY {
            break;
        }
    }
    let cut = parts.len() > HISTORY;
    parts.truncate(HISTORY);
    (parts.into_iter().map(|part| part.body(json!({"n": asking}), &marks)).collect(), cut)
}

/// A device says that it has its answer: taken for the asking that was answered, and only from the device it went to.
pub fn history_had(core: &mut Core, came: &Came) {
    let body = &came.envelope.body;
    let (Some(device), Some(asking)) = (says_some(body, "d"), says_some(body, "n")) else { return };
    let mut all = histories(core);
    let Some(Json::Map(mut had)) = all.get(&device).cloned() else { return };
    let is = |key: &str, what: &str| had.get(key).and_then(Json::str) == Some(what);
    if is("n", &asking) && is("h", came.device) {
        had.set("got", true);
        all.set(&device, had);
        core.keep("history_answered", Json::Map(all).to_string());
    }
}

// --- what a device missed

/// Another device of the account is catching up, or, for `more`, goes on with an answer that was cut.
///
/// Each is answered once in a while, and those that came meanwhile wait: of all that wait the newest is answered, from the
/// earliest time any of them named. The askings a computer made while this device was away are all handed over at once,
/// and it takes an answer to its newest.
pub fn since_asked(core: &mut Core, came: &Came, more: bool) {
    let (now, body) = (core.now, &came.envelope.body);
    let (Some(name), Some(device), Some(since)) = (says_some(body, "n"), says_some(body, "d"), number(body.get("s"))) else { return };
    let Some(me) = core.friends.routes.device.clone().filter(|me| **me != *device) else { return };
    if came.device.is_empty() || !is_name(&name) || !is_name(&device) || core.friends.since.is_mine(&name) {
        return;
    }
    // It is here, and may have been away: this device's asking goes to it again, and what it holds may be news here too.
    since::ask_again(core, false, true);
    if !more && !is_one(body.get("b")) {
        since::ask(core, false, true);
    }
    let rounds = number(body.get("v")).is_some_and(|v| v >= 2);
    let mut from = since;
    if rounds {
        // By this device's own clock, where the asking says back what it said last. A time ahead of that clock is none it
        // gave: it was put back since.
        let mine = number(body.get("by").and_then(|by| by.get(&me))).filter(|at| *at <= now + MARGIN);
        from = mine.or_else(|| number(body.get("s0"))).unwrap_or(since);
    }
    let mut asked = Asked {
        name: name.into_owned(),
        device: device.into_owned(),
        hub: came.device.into(),
        from,
        before: None,
        round: 0,
        rounds,
        all: is_one(body.get("g")),
        at: came.envelope.at,
        came: now,
        last: now,
        via: came.via.into(),
    };
    if more {
        let (Some(round), Some(before)) = (number(body.get("k")), number(body.get("u"))) else { return };
        (asked.round, asked.before, asked.all) = (round, Some(before), false);
        let to_me = says_some(body, "to").is_some_and(|to| *to == me);
        let is_cut = |it: &Cut| (&it.device, &it.hub, it.round, it.before) == (&asked.device, &asked.hub, round, before) && now - it.at <= CUT_FOR;
        if rounds
            && to_me
            && (1..ROUNDS).contains(&round)
            && !is_done(core, &asked.done())
            && core.friends.answers.cut.get(&asked.name).is_some_and(is_cut)
        {
            answer(core, asked);
        }
        return;
    }
    if is_done(core, &asked.name) {
        return;
    }
    let waiting = &mut core.friends.answers.waiting;
    let key = asked.key();
    if let Some(had) = waiting.remove(&key) {
        let (from, all, came) = (asked.from.min(had.from), asked.all || had.all, had.came);
        if had.at > asked.at {
            asked = had;
        }
        (asked.from, asked.all, asked.came, asked.last) = (from, all, came, now);
    } else if waiting.len() >= DEVICES {
        return;
    }
    waiting.insert(key, asked);
    take_turns(core);
}

fn is_done(core: &Core, name: &str) -> bool {
    core.kept(DONE).split(',').any(|it| it == name)
}

/// Answers each asking whose turn has come, and sets when the next one's does.
fn take_turns(core: &mut Core) {
    let now = core.now;
    let answers = &mut core.friends.answers;
    let (mut next, mut turn) = (None, Vec::new());
    answers.waiting.retain(|_, asked| {
        if answers.busy.contains(&asked.busy()) {
            return true;
        }
        let had = answers.answered.get(&asked.device);
        let mut due = asked.came.saturating_add(SETTLE_MOST).min(asked.last + SETTLE);
        if let Some(had) = had.filter(|had| now - had.at < EVERY) {
            if asked.all {
                due = due.max(had.all_at + EVERY);
            } else if asked.rounds && had.whole && asked.from >= had.from && asked.at <= had.asked {
                // All that it asks for went to it a moment ago, for an asking no older than this.
                return false;
            } else {
                due = due.max(had.at + EVERY);
            }
        }
        if due > now {
            next = Some(next.map_or(due, |next: i64| next.min(due)));
            return true;
        }
        let mut asked = asked.clone();
        if let Some(had) = had.filter(|had| !asked.rounds && !had.rounds && now - had.at < EVERY * 2) {
            // Such a version takes parts for its newest asking alone: what went to it under the last goes once more.
            asked.from = asked.from.min(had.from);
        }
        turn.push(asked);
        false
    });
    at_time(core, ANSWERS, next, take_turns);
    turn.into_iter().for_each(|asked| answer(core, asked));
}

/// Answers one, once the account's list vouches for the device.
fn answer(core: &mut Core, asked: Asked) {
    let (now, answers) = (core.now, &mut core.friends.answers);
    if !answers.busy.insert(asked.busy()) {
        return;
    }
    if answers.vouched.get(&asked.key()).is_some_and(|at| now - at < VOUCHED) {
        return give(core, asked);
    }
    device_vouch(core, &asked.device.clone(), &asked.hub.clone(), move |core, name| {
        if !core.friends.open {
            return;
        }
        if name.flatten().is_none() {
            return over(core, &asked.busy());
        }
        let vouched = &mut core.friends.answers.vouched;
        if vouched.len() >= DEVICES {
            vouched.clear();
        }
        vouched.insert(asked.key(), core.now);
        give(core, asked);
    });
}

fn over(core: &mut Core, busy: &str) {
    core.friends.answers.busy.remove(busy);
    take_turns(core);
}

/// Gives what this device has kept since the time an asking names. In the first round every mark goes with it, however long
/// ago it was read: a conversation read here meanwhile may have nothing new in it.
fn give(core: &mut Core, asked: Asked) {
    let now = core.now;
    // The round before may be asked for again hours after it was cut, and one that is carried on is asked for by a device
    // that is there.
    let way = Way::back(&asked.via, if asked.round == 0 { OwnHow::Kept } else { OwnHow::Live });
    if asked.round == 0 {
        marks::send_all(core, way);
        let answered = &mut core.friends.answers.answered;
        if answered.len() >= DEVICES {
            answered.retain(|_, it| now - it.at < EVERY * 2);
        }
        let all_at = if asked.all { now } else { answered.get(&asked.device).map_or(0, |had| had.all_at) };
        let given = Answered { at: now, from: asked.from, whole: false, rounds: asked.rounds, all_at, asked: asked.at };
        answered.insert(asked.device.clone(), given);
    }
    let rows = core.chats.kept_between(asked.from, asked.before.unwrap_or(i64::MAX), ROUND_ROWS + 1);
    let (parts, cut) = round_of(rows);
    let (marks, me) = (marks_of(core), core.friends.routes.device.clone().unwrap_or_default());
    let head = json!({"n": asked.name.as_str(), "d": me.as_str(), "k": asked.round});
    let end = json!({
        "n": asked.name.as_str(), "e": if cut.is_some() { 2 } else { 1 }, "c": parts.len() as i64, "d": me, "t": now - MARGIN, "k": asked.round,
    });
    let mut all: VecDeque<_> = parts.into_iter().map(|part| envelope(core, PAST, part.body(head.clone(), &marks))).collect();
    all.push_back(envelope(core, since::END, end.and("u", cut)));
    hand(core, all, way, Then::Since { asked, at: now, cut });
}

fn marks_of(core: &mut Core) -> HashMap<String, i64> {
    core.chats.read_marks().map(|(address, at)| (address.to_owned(), at)).collect()
}

/// Rows of one conversation that go together, each with when it was written and when it was kept.
pub struct Part {
    address: String,
    rows: Vec<(i64, i64, Json)>,
    size: usize,
}

impl Part {
    fn new(address: &str) -> Self {
        Self { address: address.into(), rows: Vec::new(), size: 0 }
    }
    fn put(&mut self, row: Json, size: usize, at: i64, kept: i64) {
        self.rows.push((at, kept, row));
        self.size += size;
    }
    /// What goes: `head`, the conversation, its rows and how far it has been read.
    fn body(mut self, head: Json, marks: &HashMap<String, i64>) -> Json {
        self.rows.sort_by_key(|(at, kept, _)| (*at, *kept));
        let rows: Vec<_> = self.rows.into_iter().map(|(_, _, row)| row).collect();
        let read = marks.get(&self.address).copied().unwrap_or(0);
        head.and("a", Some(self.address)).and("r", Some(rows)).and("ra", Some(read))
    }
}

/// One round of `rows`, which are the newest kept first, and before when the rest was kept, where there is more.
///
/// Rows kept in one moment are not divided between two rounds, for the next begins before a moment. Only where that moment
/// alone is more than a round, it goes as far as it goes.
pub fn round_of(rows: Vec<(String, PastRow)>) -> (Vec<Part>, Option<i64>) {
    let rows: Vec<_> = rows.into_iter().map(|(address, row)| (address, row.at, row.kept, fitting(&row))).collect();
    let mut taken = taken(&rows);
    if taken == rows.len() {
        return (parts_of(&rows), None);
    }
    let mut before = rows[taken - 1].2;
    if rows[taken].2 == before
        && let Some(whole) = rows[..taken].iter().rposition(|it| it.2 != before)
    {
        taken = whole + 1;
        before = rows[whole].2;
    }
    (parts_of(&rows[..taken]), Some(before))
}

type Fitted = (String, i64, i64, (Json, usize));

/// How many of the rows go into a round.
fn taken(rows: &[Fitted]) -> usize {
    let mut open: HashMap<&str, (usize, usize)> = HashMap::new();
    let (mut parts, mut bytes) = (0, 0);
    for (n, (address, _, _, (_, size))) in rows.iter().enumerate() {
        bytes += size;
        let (held, room) = open.entry(address).or_insert((HANDED, 0));
        let new = *held >= HANDED || *room + size > PART;
        if n >= ROUND_ROWS || bytes > ROUND_BYTES || (new && parts >= PARTS) {
            return n;
        }
        parts += usize::from(new);
        (*held, *room) = if new { (1, *size) } else { (*held + 1, *room + size) };
    }
    rows.len()
}

/// The parts of a round, each of one conversation, which no device keeps more than so many rows of at a time.
fn parts_of(rows: &[Fitted]) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    let mut open: HashMap<&str, usize> = HashMap::new();
    for (address, at, kept, (row, size)) in rows {
        let place = open.get(address.as_str()).copied().filter(|&it| parts[it].rows.len() < HANDED && parts[it].size + size <= PART);
        let place = place.unwrap_or_else(|| {
            parts.push(Part::new(address));
            parts.len() - 1
        });
        open.insert(address, place);
        parts[place].put(row.clone(), *size, *at, *kept);
    }
    parts
}

/// A row as it goes, `[words, when, 1 where ours, its name]`, and its size there. One too long for a part of its own is cut
/// between two letters, and says so.
fn fitting(row: &PastRow) -> (Json, usize) {
    let made = |words: &str| {
        let mut all = vec![Json::from(words), Json::Int(row.at), Json::Int(row.out.into())];
        if !row.mid.is_empty() {
            all.push(row.mid.as_str().into());
        }
        let row = Json::List(all);
        let size = row.to_string().len() + 1;
        (row, size)
    };
    let whole = made(&row.body);
    if whole.1 <= PART {
        return whole;
    }
    let mut letters = row.body.chars().count();
    while letters > 0 {
        letters = letters * 3 / 4;
        let end = row.body.char_indices().nth(letters).map_or(row.body.len(), |(at, _)| at);
        let cut = made(&format!("{}{CUT}", &row.body[..end]));
        if cut.1 <= PART {
            return cut;
        }
    }
    made(CUT)
}

// --- handing it over

fn hand(core: &mut Core, left: VecDeque<Envelope>, way: Way, then: Then) {
    let next = Some(core.now);
    core.friends.answers.handing.push(Handing { left, way, tries: 0, whole: true, next, then });
    hand_on(core);
}

/// Hands over what is due, and sets when the next is.
fn hand_on(core: &mut Core) {
    let now = core.now;
    let due = core.friends.answers.handing.iter_mut().filter(|it| it.next.is_some_and(|at| at <= now));
    let due: Vec<_> = due.filter_map(|it| (it.next = None, Some((it.left.front()?.clone(), it.way))).1).collect();
    for (one, way) in due {
        let id = one.id.clone();
        to_own(core, one, false, way, move |core, sent| went(core, &id, &sent));
    }
    let next = core.friends.answers.handing.iter().filter_map(|it| it.next).min();
    at_time(core, HAND_ON, next, hand_on);
}

fn went(core: &mut Core, id: &str, sent: &NetSent) {
    let now = core.now;
    let handing = &mut core.friends.answers.handing;
    let Some(at) = handing.iter().position(|it| it.left.front().is_some_and(|it| it.id == id)) else { return };
    let it = &mut handing[at];
    if sent.sent {
        it.whole &= sent.is_safe();
        it.left.pop_front();
        it.tries = 0;
    } else {
        it.tries += 1;
    }
    it.next = Some(now + if sent.sent { PACE } else { AGAIN * it.tries });
    if it.left.is_empty() || it.tries == TRIES {
        let it = handing.remove(at);
        handed(core, it);
    }
    hand_on(core);
}

/// All of it went, or a part of it was refused for good.
fn handed(core: &mut Core, it: Handing) {
    let busy = it.then.busy();
    if it.left.is_empty() {
        match it.then {
            Then::History { device, hub, name, asking, any } => {
                let mut all = histories(core);
                all.set(&device, json!({"n": asking, "h": hub, "at": core.now}));
                core.keep("history_answered", Json::Map(all).to_string());
                if any {
                    history_sent(core, &name);
                }
            }
            Then::Since { asked, at, cut } => since_handed(core, &asked, at, cut, it.whole),
        }
    }
    over(core, &busy);
}

fn since_handed(core: &mut Core, asked: &Asked, at: i64, cut: Option<i64>, whole: bool) {
    let done = asked.done();
    let mut all: Vec<_> = core.kept(DONE).split(',').filter(|it| !it.is_empty()).chain([done.as_str()]).collect();
    all.drain(..all.len().saturating_sub(MOST_DONE));
    let all = all.join(",");
    core.keep(DONE, all);
    let answers = &mut core.friends.answers;
    answers.cut.retain(|name, it| *name != asked.name && at - it.at <= CUT_FOR);
    if let Some(before) = cut {
        if answers.cut.len() >= MOST_DONE {
            answers.cut.clear();
        }
        let it = Cut { device: asked.device.clone(), hub: asked.hub.clone(), round: asked.round + 1, before, at };
        answers.cut.insert(asked.name.clone(), it);
    }
    if let Some(said) = answers.answered.get_mut(&asked.device).filter(|said| asked.round == 0 && said.at == at) {
        said.whole = whole;
    }
}
