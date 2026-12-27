//! A copy of every message with a friend by username, and of the person's notes, for the account's other devices: a friend's
//! message comes to those that are there, and what one device sent would be seen on no other.
//!
//! A device that takes one it has not seen keeps it, and passes it on once to those on its relay. The message's own name
//! tells copies of one from one another.
use super::outside::{NetSent, Way, again, envelope, is_one, is_true, number, one, says, says_some, to_own, tune};
use super::{is_name, resend_after, texts, waits_to_be_written, watch};
use crate::chats::{ChatState, chat_in, chat_out};
use crate::json;
use crate::json::{Json, Map};
use crate::packets::envelope::Envelope;
use crate::running::{Core, friend_notice};
use crate::time::MINUTE;

pub const COPY: &str = "mine";
pub const OUT: &str = "copies_out";
/// The most that are kept to be sent again. A device that missed more asks for it when it is back.
const MOST: usize = 300;
/// The longest a copy may be to fit a packet once it is sealed.
const LONGEST: usize = crate::packets::PACKET - 2048;
/// How long after it was first taken one that nobody answers is let go, once it has gone one more time.
const GIVE_UP: i64 = 30 * MINUTE;
/// How long one is news after it was sent on.
const NEWS: i64 = 10 * MINUTE;

#[derive(Default)]
pub struct Copies {
    waiting: Vec<Copy>,
    look: Option<Look>,
    /// Where the next look begins, after one that was broken off.
    from: usize,
}

struct Copy {
    /// Its envelope's name and time, the same each time it goes.
    id: String,
    first: i64,
    body: Map,
    /// How often a route took it, when it goes next, and when the first took it; 0 before that.
    tries: i64,
    next: i64,
    taken: i64,
    going: bool,
    /// A route came up while it was on its way: if that comes to nothing, it goes once more.
    again: bool,
}

/// One look through what waits, one copy after another.
struct Look {
    /// Eligibility and expiry are decided once at the start of this pass.
    now: i64,
    all: bool,
    ids: Vec<String>,
    at: usize,
    /// How many in a row no route took.
    refused: usize,
    /// Asked for once more meanwhile, and whether for all.
    again: Option<bool>,
}

/// What a copy says of its message.
#[derive(Default)]
pub struct Of {
    pub out: bool,
    /// It has just come from the friend, and is unread whatever its time says.
    pub news: bool,
    pub passed_on: bool,
    pub tune: Option<String>,
}

impl Copy {
    /// As it was kept. An old version kept the body alone.
    fn read(core: &Core, it: &Json) -> Option<Self> {
        let number = |key| number(it.get(key)).unwrap_or(0);
        let named = it.get("b").and_then(Json::map).zip(it.get("e").and_then(Json::text));
        let (id, body, first, tries, next, taken) = match named {
            Some((body, id)) => (id.into_owned(), body.clone(), number("f"), number("n"), number("x"), number("h")),
            // In a body kept on its own, n means the message was new.
            None => (envelope(core, COPY, Map::default().into()).id, it.map()?.clone(), 0, 0, 0, 0),
        };
        says(&body, "i")?;
        let first = if first > 0 { first } else { core.now };
        Some(Self { id, first, body, tries, next, taken, going: false, again: false })
    }
    fn write(&self) -> Json {
        json!({"e": self.id.as_str(), "b": self.body.clone(), "f": self.first, "n": self.tries, "x": self.next})
            .and("h", Some(self.taken).filter(|at| *at > 0))
    }
}

impl Copies {
    fn one(&mut self, id: &str) -> Option<&mut Copy> {
        self.waiting.iter_mut().find(|it| it.id == id)
    }
    /// Whether any was taken by a route and answered by nobody.
    pub fn waits(&self) -> bool {
        self.waiting.iter().any(|it| it.taken > 0)
    }
    pub fn due(&self) -> Option<i64> {
        self.waiting.iter().filter(|it| it.taken > 0 && !it.going).map(|it| it.next).min()
    }
}

pub fn load(core: &mut Core) {
    let mut all: Vec<Copy> = Vec::new();
    for one in Json::read(core.kept(OUT)).iter().filter_map(Json::list).flatten().filter_map(|it| Copy::read(core, it)) {
        if all.iter().all(|it| it.id != one.id && it.body.get("i") != one.body.get("i")) {
            all.push(one);
        }
    }
    // Older versions persisted the copy before checking the size. Treat a
    // restored copy just like a new one and let catch-up carry long messages.
    let before = all.len();
    all.retain(|one| again(&one.id, COPY, one.body.clone().into(), one.first).write().len() <= LONGEST);
    core.friends.copies = Copies { waiting: all, ..Default::default() };
    if core.friends.copies.waiting.len() != before {
        keep(core);
    }
}

pub fn keep(core: &mut Core) {
    if !waits_to_be_written(core, OUT, core.friends.copies.waiting.len(), keep) {
        let all: Vec<_> = core.friends.copies.waiting.iter().map(Copy::write).collect();
        core.keep(OUT, if all.is_empty() { String::new() } else { Json::from(all).to_string() });
    }
}

/// Writes down a copy of a message in the conversation with `address`, and sends it.
pub fn add(core: &mut Core, address: &str, id: &str, words: &str, at: i64, of: Of) {
    let copies = &core.friends.copies;
    if !address.starts_with('@') || copies.waiting.iter().any(|it| says(&it.body, "i").as_deref() == Some(id)) {
        return;
    }
    let body =
        json!({"a": address, "t": words, "i": id, "at": at, "o": of.out}).and("cs", of.tune).and("n", one(of.news)).and("p", one(of.passed_on));
    let first = envelope(core, COPY, body);
    // Too long for any route: the other devices are given it, cut to fit, when they catch up.
    if first.write().len() > LONGEST {
        return;
    }
    let copy = Copy { id: first.id, first: first.at, body: first.body, tries: 0, next: 0, taken: 0, going: false, again: false };
    let id = copy.id.clone();
    let waiting = &mut core.friends.copies.waiting;
    waiting.push(copy);
    waiting.drain(..waiting.len().saturating_sub(MOST));
    keep(core);
    go(core, &id, false);
}

/// Sends one. `looked`: the look goes on from it.
fn go(core: &mut Core, id: &str, looked: bool) {
    let one = core.friends.copies.one(id).expect("one that waits");
    one.going = true;
    let envelope = again(&one.id, COPY, one.body.clone().into(), one.first);
    // One that is passed on goes to this relay's devices alone: that which it was made from is kept for the rest.
    let way = if is_one(one.body.get("p")) { Way::HERE } else { Way::KEPT };
    let id = id.to_owned();
    to_own(core, envelope, false, way, move |core, sent| went(core, &id, &sent, looked));
}

fn went(core: &mut Core, id: &str, sent: &NetSent, looked: bool) {
    let now = core.now;
    let began = core.friends.copies.look.as_ref().filter(|_| looked).map(|look| look.now);
    if let Some(one) = core.friends.copies.one(id) {
        one.going = false;
        let again = std::mem::take(&mut one.again) && !sent.is_safe();
        let late = began.is_some_and(|at| one.is_late(at));
        if sent.sent {
            // It may have gone into a connection that had died, so it goes again when its turn comes.
            one.taken = if one.taken == 0 { now } else { one.taken };
            one.tries += 1;
            one.next = now + resend_after(one.tries);
        }
        if sent.is_safe() || (late && sent.sent) {
            came(core, id);
        } else {
            keep(core);
            if again {
                go(core, id, false);
            }
        }
    }
    if looked && let Some(look) = &mut core.friends.copies.look {
        look.refused = if sent.sent { 0 } else { look.refused + 1 };
        look_on(core);
    }
    watch(core);
}

impl Copy {
    fn is_late(&self, now: i64) -> bool {
        self.taken > 0 && now - self.taken > GIVE_UP
    }
}

/// One of the account's devices has the one of that name, or the relay keeps it for them.
pub fn came(core: &mut Core, id: &str) {
    let waiting = &mut core.friends.copies.waiting;
    if let Some(at) = waiting.iter().position(|it| it.id == id) {
        waiting.remove(at);
        keep(core);
    }
}

/// Sends those no route has taken yet and those that are due, or `all`. Where two in a row are refused no route is up, and
/// the next look begins with the rest.
pub fn look(core: &mut Core, all: bool) {
    let copies = &mut core.friends.copies;
    if let Some(look) = &mut copies.look {
        look.again = Some(all || look.again == Some(true));
        return;
    }
    if copies.waiting.is_empty() {
        return;
    }
    let mut ids: Vec<_> = copies.waiting.iter().map(|it| it.id.clone()).collect();
    let from = std::mem::take(&mut copies.from) % ids.len();
    ids.rotate_left(from);
    copies.look = Some(Look { now: core.now, all, ids, at: 0, refused: 0, again: None });
    look_on(core);
}

fn look_on(core: &mut Core) {
    let copies = &mut core.friends.copies;
    let Some(look) = &mut copies.look else { return };
    while look.refused < 2
        && let Some(id) = look.ids.get(look.at)
    {
        look.at += 1;
        let Some(one) = copies.waiting.iter_mut().find(|it| it.id == *id) else { continue };
        if one.going {
            one.again |= look.all;
        } else if look.all || one.taken == 0 || one.is_late(look.now) || look.now >= one.next {
            let id = id.clone();
            return go(core, &id, true);
        }
    }
    let look = copies.look.take().expect("the look that goes on");
    if look.refused >= 2 {
        // Counted in what still waits, of which some went meanwhile.
        let rest = look.ids.get(look.at);
        copies.from = rest.and_then(|id| copies.waiting.iter().position(|it| it.id == *id)).unwrap_or(0);
    }
    if let Some(all) = look.again {
        self::look(core, all);
    }
}

/// A copy from another of the account's devices.
pub fn take(core: &mut Core, envelope: &Envelope) {
    let body = &envelope.body;
    let address = says(body, "a").filter(|it| it.starts_with('@'));
    let (Some(address), Some(words), Some(id), Some(at)) = (address, says_some(body, "t"), says(body, "i"), number(body.get("at"))) else { return };
    if !is_name(&id) || core.friends.texts.has_seen(&id) {
        return;
    }
    texts::see(core, &id);
    let out = is_true(body.get("o"));
    if !out && core.friends.people.is_blocked(&address) {
        return;
    }
    let tune = tune(body).filter(|_| !out);
    if out {
        chat_out(core, &address, &words, Some(at), Some(&id), Some(ChatState::Sent));
    } else {
        // It is news where it has only just come, and no other device has read past it.
        let news = is_one(body.get("n")) && (core.now - envelope.at).abs() <= NEWS && at > core.friends.marks.heard(&address);
        let kept = chat_in(core, &address, &words, at, news, Some(&id));
        if kept.tell {
            friend_notice(core, kept.thread, &words, tune.as_deref());
        }
    }
    if !is_one(body.get("p")) {
        add(core, &address, &id, &words, at, Of { out, passed_on: true, tune, ..Default::default() });
    }
}
