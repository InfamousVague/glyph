//! A circle's own room on the relay, where its members hand each other the newest record, its keys and the words about
//! its relays, and say that they came in. Whoever comes back asks for what they lack; the one whose id comes first
//! answers at once, and each after them a step later, unless the answer was heard meanwhile.
use super::engine::{Circles, Due, SECOND, heard_record, look_on, put_out};
use super::inboxes::{Inbox, Inboxes, SaidInbox};
use super::kept::Part;
use super::keys::{self, Epoch, Purpose, hand_on};
use super::outside::{Then, circle_key, circle_room_send, read_access, signed};
use super::people::{AHEAD, heard_joined, heard_moved, heard_was};
use super::record::{Circle, Record};
use super::relays;
use super::{doing, owner};
use crate::crypto::{BOUND, name_of, random, seal, unseal, verify};
use crate::files::{hex, unhex};
use crate::json;
use crate::json::Json;
use crate::running::Core;
use crate::signed::Move;
use crate::time::MINUTE;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// How much later the next member answers, and after how many no later still.
const STEP: i64 = 250;
const STEPS: usize = 12;

/// What is held of a room at most: words that wait for a key, and people who asked for one.
const MOST_WAITING: usize = 100;
const MOST_UNREAD: usize = 200;
const MOST_ASKED: usize = 50;
const MOST_THERE: usize = 5_000;
const MOST_NOTED: usize = 1_000;

/// How often one device is answered that asks for the key, and one person is told that they are out.
const ASKED_EVERY: i64 = 10 * SECOND;
const TOLD_EVERY: i64 = MINUTE;

/// Something to be said in a room, unless another says it first.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Answer {
    /// The keys someone's device asked for.
    Key(String, String),
    /// That there is a newer key than someone has: its number.
    Newer(u32),
    /// The newest record, for someone.
    Record(String),
    /// What is known of the circle's relays, for someone.
    Relays(String),
    /// Two keys of this number were made at once: another one, for everyone.
    Settle(u32),
}

/// What a device that asked for the circle's keys is owed: those after the one it has, made after its person came back.
struct Owed {
    inbox: Inbox,
    since: i64,
    after: i64,
}

#[derive(Default)]
pub(super) struct Room {
    /// The join future and the carrier's roster event can answer the same request.
    pub roster_delivered: bool,
    /// Since when this device is in it; none while it is not.
    pub in_at: Option<i64>,
    /// Who else is.
    pub present: BTreeSet<String>,
    pub inboxes: Inboxes,
    /// This device's own inbox as it is said here, once it is signed.
    pub inbox: Option<Json>,
    /// What was said for the relay to keep while this device was not in, sealed.
    unsent: VecDeque<Vec<u8>>,
    /// Grants for the circle's relays are being signed.
    pub granting: bool,
    /// What the person said that waits for the newest key.
    pub waiting: VecDeque<(Json, bool)>,
    /// What was heard under a key this device lacks.
    unread: VecDeque<(String, Vec<u8>)>,
    asked: BTreeMap<(String, String), Owed>,
    /// Those who asked before they were known here: they may say next that they came in.
    unseen: VecDeque<(String, Json)>,
    /// When each device last asked, and when each person was last told that they are out.
    asked_at: BTreeMap<String, i64>,
    told_at: BTreeMap<String, i64>,
}

impl Room {
    pub(super) fn roster(&mut self, entered: bool) -> bool {
        std::mem::replace(&mut self.roster_delivered, entered) != entered
    }

    fn read_later(&mut self, from: &str, sealed: &[u8]) {
        self.unread.push_back((from.into(), sealed.to_vec()));
        self.unread.drain(..self.unread.len().saturating_sub(MOST_UNREAD));
    }
}

/// Whether `every` has gone by since `who` was last noted, who then is noted `now`.
fn is_time(noted: &mut BTreeMap<String, i64>, who: &str, every: i64, now: i64) -> bool {
    if noted.get(who).is_some_and(|at| (0..every).contains(&(now - at))) {
        return false;
    }
    if noted.len() >= MOST_NOTED {
        noted.retain(|_, at| now - *at < every);
    }
    noted.insert(who.into(), now);
    true
}

/// What one says to be known by a key they had before.
pub fn was_words(seed: &str, now: &str) -> Vec<u8> {
    format!("ghost-circle was|{seed}|{now}").into_bytes()
}
/// What an admin signs to tell someone that they are out.
fn out_words(seed: &str, id: &str, at: i64) -> Vec<u8> {
    format!("ghost-circle out v1|{seed}|{id}|{at}").into_bytes()
}

/// The words that are taken from who has only the circle's link: each stands on a signature of its own, or asks.
const PLAIN: [&str; 12] = ["ik", "rk", "kb", "k?", "sync?", "circle", "joined", "out", "relay-offer", "relay-grant", "relay-withdraw", "relays"];

/// Says something in a circle's room under its newest key. Where that is still to come, it waits.
pub(super) fn say(core: &mut Core, seed: &str, what: &Json, keep: bool) {
    let circles = &mut *core.circles;
    let Some(circle) = circles.held(seed) else { return };
    let sealed = circles.keys.as_ref().and_then(|keys| keys.seal(seed, &circle.key(), Purpose::Circle, what.to_string().as_bytes()));
    if let Some(sealed) = sealed {
        return send(core, seed, sealed, keep);
    }
    let Some(room) = circles.rooms.get_mut(seed) else { return };
    room.waiting.push_back((what.clone(), keep));
    room.waiting.drain(..room.waiting.len().saturating_sub(MOST_WAITING));
    ask_key(core, seed);
}

/// Sends something to who is in a room, and to the relay for who comes later where it is to `keep` it: that waits for this
/// device to be in.
fn send(core: &mut Core, seed: &str, sealed: Vec<u8>, keep: bool) {
    let Some(room) = core.circles.rooms.get_mut(seed) else { return };
    if room.in_at.is_some() {
        circle_room_send(core, seed, &sealed, keep);
    } else if keep {
        room.unsent.push_back(sealed);
        room.unsent.drain(..room.unsent.len().saturating_sub(MOST_WAITING));
    }
}

/// Says one of [`PLAIN`], for everyone with the circle's link to read.
pub(super) fn say_plain(core: &mut Core, seed: &str, what: &Json, keep: bool) {
    let Some(circle) = core.circles.held(seed) else { return };
    let sealed = seal(&circle.key(), BOUND, what.to_string().as_bytes());
    send(core, seed, sealed, keep);
}

pub(super) fn say_record(core: &mut Core, seed: &str) {
    if let Some(circle) = core.circles.held(seed) {
        let what = json!({"t": "circle", "m": circle.record.write()});
        say_plain(core, seed, &what, true);
    }
}

/// Asks for a newer record than the one that is held.
fn ask_record(core: &mut Core, seed: &str) {
    let circles = &*core.circles;
    let Some(Circle { owner, record, .. }) = circles.held(seed) else { return };
    let key = circles.keys.as_ref().and_then(|keys| keys.current(seed)).map_or(0, |it| i64::from(it.number));
    let what = json!({"t": "sync?", "v": record.version, "gv": record.list, "o": owner.as_str(), "ke": key});
    say_plain(core, seed, &what, false);
}

/// Notes which key a circle's record says is the newest, and asks for it where it is not held.
pub(super) fn hint(core: &mut Core, seed: &str) {
    let now = core.now;
    let circles = &mut *core.circles;
    let number = circles.held(seed).filter(|circle| circle.record.signature.is_some()).map_or(0, |circle| circle.record.key_epoch());
    if circles.keys.as_mut().is_some_and(|keys| keys.hint(seed, number, now) && keys.lacking(seed)) {
        circles.fresh.of(seed, false).line = true;
        ask_key(core, seed);
    }
}

/// Asks everyone there for the circle's newest key, but not over and over.
pub(super) fn ask_key(core: &mut Core, seed: &str) {
    let now = core.now;
    let circles = &mut *core.circles;
    let open = circles.rooms.get(seed).is_some_and(|room| room.in_at.is_some());
    if open && circles.keys.as_mut().is_some_and(|keys| keys.may_ask(seed, now)) {
        with_inbox(core, seed, |core, seed, inbox| {
            let Some(what) = core.circles.keys.as_ref().map(|keys| keys.asking(seed, inbox)) else { return };
            say_plain(core, seed, &what, false);
        });
    }
}

/// Goes on with this device's inbox as it is said in a circle's room.
fn with_inbox(core: &mut Core, seed: &str, then: impl FnOnce(&mut Core, &str, Json) + Send + 'static) {
    let circles = &*core.circles;
    if let Some(inbox) = circles.rooms.get(seed).and_then(|room| room.inbox.clone()) {
        return then(core, seed, inbox);
    }
    let inbox = circles.me.as_ref().and_then(|me| Some((me.id.clone(), circles.keys.as_ref()?.inbox(&me.key, circles.quantum)?)));
    let Some((me, inbox)) = inbox else { return };
    let (words, seed) = (inbox.words(seed), seed.to_owned());
    let by = me.clone();
    let then: Then<_> = Box::new(move |core, signatures| {
        // Another may be signed in to by now.
        if core.circles.my_id() != by {
            return;
        }
        let inbox = inbox.signed(signatures);
        if let Some(room) = core.circles.rooms.get_mut(&seed) {
            room.inbox = Some(inbox.clone());
        }
        then(core, &seed, inbox);
    });
    sign_all(core, me, words, vec![], then);
}

fn sign_all(core: &mut Core, by: String, words: Vec<String>, mut done: Vec<Vec<u8>>, then: Then<Vec<Vec<u8>>>) {
    let Some(next) = words.get(done.len()).cloned() else { return then(core, done) };
    signed(
        core,
        &by.clone(),
        next.as_bytes(),
        Box::new(move |core, signature| {
            if let Some(signature) = signature {
                done.push(signature);
                sign_all(core, by, words, done, then);
            }
        }),
    );
}

/// Says this device's inbox, for the circle's keys to be sealed to; once a day the relay keeps it.
pub(super) fn say_inbox(core: &mut Core, seed: &str) {
    with_inbox(core, seed, |core, seed, inbox| {
        let now = core.now;
        let Some(keys) = &mut core.circles.keys else { return };
        let keep = keys.keep_inbox_now(seed, now);
        if keep {
            keys.kept_inbox(seed, now);
        }
        say_plain(core, seed, &inbox, keep);
        if core.circles.keys.as_ref().is_some_and(|keys| keys.lacking(seed)) {
            ask_key(core, seed);
        }
    });
}

/// This device is in a circle's room, or in it again, with who else is.
pub(super) fn came_in(core: &mut Core, seed: &str, there: Vec<&str>) {
    let now = core.now;
    let circles = &mut *core.circles;
    let me = circles.my_id().to_owned();
    let Some(room) = circles.rooms.get_mut(seed) else { return };
    room.in_at = Some(now);
    room.present = there.into_iter().filter(|id| *id != me).take(MOST_THERE).map(str::to_owned).collect();
    let unsent = std::mem::take(&mut room.unsent);
    let fresh = circles.fresh.of(seed, false);
    (fresh.line, fresh.here) = (true, true);
    let announce = circles.announce.remove(seed);

    look_on(core);
    ask_record(core, seed);
    unsent.iter().for_each(|sealed| circle_room_send(core, seed, sealed, true));
    say_inbox(core, seed);
    if announce {
        let circles = &mut *core.circles;
        circles.changed.insert(Part::Announce);
        let at = circles.people.get(seed).and_then(|people| people.since).unwrap_or(now);
        let what = json!({"t": "joined", "n": circles.my_name.as_str(), "at": at});
        say_plain(core, seed, &what, true);
    }
    doing::renew_relays(core, seed);
    owner::move_on(core, false);
}

pub(super) fn went_out(core: &mut Core, seed: &str) {
    let circles = &mut *core.circles;
    let Some(room) = circles.rooms.get_mut(seed) else { return };
    room.in_at = None;
    room.present.clear();
    let fresh = circles.fresh.of(seed, false);
    (fresh.line, fresh.here) = (true, true);
}

pub(super) fn came(core: &mut Core, seed: &str, id: &str) {
    let circles = &mut *core.circles;
    let me = circles.my_id().to_owned();
    let Some(room) = circles.rooms.get_mut(seed) else { return };
    if id != me && room.present.len() < MOST_THERE && room.present.insert(id.into()) {
        circles.moved(seed, id, true);
    }
    if circles.held(seed).is_some_and(|circle| circle.record.signature.is_none()) {
        ask_record(core, seed);
    }
}

pub(super) fn went(core: &mut Core, seed: &str, id: &str) {
    let circles = &mut *core.circles;
    if circles.rooms.get_mut(seed).is_some_and(|room| room.present.remove(id)) {
        circles.moved(seed, id, false);
        circles.never_mind(seed, Answer::Record(id.into()));
    }
}

impl Circles {
    /// Someone who was put out until they come back is in again while they are here.
    fn moved(&mut self, seed: &str, id: &str, here: bool) {
        let kicked = self.held(seed).is_some_and(|circle| !circle.record.kicked.is_empty());
        let fresh = self.fresh.of(seed, false);
        fresh.moved.insert(id.into(), here);
        fresh.line |= kicked;
    }
    fn never_mind(&mut self, seed: &str, answer: Answer) {
        self.due.remove(&Due::Answer(seed.into(), answer));
    }
    /// When it is this device's turn to answer `asker`, in place of the answer it had for them.
    fn answer_later(&mut self, seed: &str, asker: &str, answer: Answer, more: i64, now: i64) {
        let me = self.my_id();
        let before = self.rooms.get(seed).map_or(0, |room| room.present.iter().filter(|id| *id != asker && id.as_str() < me).count());
        self.due.insert(Due::Answer(seed.into(), answer), now + STEP * before.min(STEPS) as i64 + more);
    }
    /// Has the circle's key changed again a moment later, where this device made one of two at once and not the one that stands.
    pub(super) fn settle_later(&mut self, seed: &str, now: i64) {
        let Some(newest) = self.keys.as_ref().filter(|keys| keys.should_change_again(seed)).and_then(|keys| keys.newest(seed)) else { return };
        let wait = 300 + i64::from(u16::from_le_bytes(random())) % 2000;
        self.due.entry(Due::Answer(seed.into(), Answer::Settle(newest.number))).or_insert(now + wait);
    }
    /// Says that there is a newer key than the one of `number`, which `from` has.
    fn tell_newer(&mut self, seed: &str, from: &str, number: i64, now: i64) {
        let held = self.keys.as_ref().and_then(|keys| keys.current(seed)).map_or(0, |held| held.number);
        if i64::from(held) > number && self.may_have_key(seed, from, now) {
            self.answer_later(seed, from, Answer::Newer(held), 0, now);
        }
    }
}

/// Whether a record is newer than one of those two numbers.
fn is_newer(record: &Record, list: i64, version: i64) -> bool {
    (record.list, record.version) > (list, version)
}

/// Says what is owed, now that it is this device's turn.
pub(super) fn answer(core: &mut Core, seed: &str, what: Answer) {
    let circles = &mut *core.circles;
    let Some(circle) = circles.held(seed) else { return };
    match what {
        Answer::Key(id, device) => {
            let key = circle.key();
            let Some(owed) = circles.rooms.get_mut(seed).and_then(|room| room.asked.remove(&(id, device))) else { return };
            let all = circles.keys.as_ref().map(|keys| hand_on(&key, &keys.owed(seed, owed.since, owed.after), &owed.inbox)).unwrap_or_default();
            // They came back after they were put out, and no key was made since that they may have.
            if all.is_empty() && owed.after > 0 && circles.i_sign(seed) {
                doing::new_key(core, seed, Box::new(|_, _| ()));
            }
            all.iter().for_each(|one| say_plain(core, seed, one, false));
        }
        Answer::Newer(number) => {
            let Some(held) = circles.keys.as_ref().and_then(|keys| keys.current(seed)).filter(|held| held.number == number) else { return };
            let what = held.said();
            say_plain(core, seed, &what, false);
        }
        Answer::Record(to) => {
            let what = json!({"t": "circle", "to": to, "m": circle.record.write()});
            say_plain(core, seed, &what, false);
        }
        Answer::Relays(to) => {
            let all = circles.relays.get(seed).map(relays::said).into_iter().flatten();
            let what = json!({"t": "relays", "to": to, "m": all.take(relays::MOST_SAID).cloned().collect::<Vec<_>>()});
            say_plain(core, seed, &what, false);
        }
        Answer::Settle(number) => {
            let Some(keys) = &mut circles.keys else { return };
            if keys.should_change_again(seed) && keys.newest(seed).is_some_and(|newest| newest.number == number) {
                keys.changing_again(seed);
                doing::new_key(core, seed, Box::new(|_, _| ()));
            }
        }
    }
}

/// A packet from `from` in a circle's room.
pub(super) fn heard(core: &mut Core, seed: &str, from: &str, sealed: &[u8]) {
    let now = core.now;
    let circles = &mut *core.circles;
    let Some(circle) = circles.held(seed) else { return };
    let opened = match &circles.keys {
        Some(keys) => keys.open(seed, &circle.key(), Purpose::Circle, sealed, now),
        None => keys::Opened { clear: unseal(&circle.key(), BOUND, sealed), ..Default::default() },
    };
    let Some(clear) = opened.clear else {
        if let Some(room) = circles.rooms.get_mut(seed).filter(|_| opened.unknown) {
            room.read_later(from, sealed);
            ask_key(core, seed);
        }
        return;
    };
    let Some(said) = std::str::from_utf8(&clear).ok().and_then(Json::read) else { return };
    let kind = said.get_str("t").unwrap_or_default();
    if opened.stale && !PLAIN.contains(&kind) {
        return;
    }
    let (text, number) = (|key: &str| said.get_str(key), |key: &str| said.get(key).and_then(Json::int));
    match kind {
        "sync?" => heard_sync(core, seed, from, &said),
        "circle" => {
            let Some(record) = said.get("m").and_then(Record::read) else { return };
            // Someone else has answered, with nothing older than what is held here.
            if let Some(to) = text("to").filter(|_| !is_newer(&circle.record, record.list, record.version)) {
                circles.never_mind(seed, Answer::Record(to.into()));
            }
            heard_record(core, seed, record);
        }
        "ik" => {
            let changes = circles.i_sign(seed);
            if let (Some(inbox), Some(room)) = (SaidInbox::read(from, &said), circles.rooms.get_mut(seed)) {
                room.inboxes.heard(seed, inbox, changes);
            }
        }
        "k?" => heard_asking(core, seed, from, &said),
        "rk" | "kb" => heard_key(core, seed, from, &said),
        "joined" => {
            heard_joined(core, seed, from, &said.get_text("n").unwrap_or_default(), number("at").unwrap_or(0));
            let circles = &mut *core.circles;
            circles.tell_newer(seed, from, 0, now);
            let Some(room) = circles.rooms.get_mut(seed) else { return };
            let (theirs, others) = std::mem::take(&mut room.unseen).into_iter().partition(|(who, _)| who == from);
            room.unseen = others;
            answer_unseen(core, seed, theirs);
        }
        "was" => {
            let moved = said.get("mv").and_then(|made| Some((Move::check(made, now, None)?, made))).filter(|(moved, _)| moved.new == from);
            if let Some((moved, statement)) = moved {
                return heard_moved(core, seed, &moved, statement);
            }
            let (Some(key), Some(signature)) = (text("k").and_then(unhex), text("sig").and_then(unhex)) else { return };
            if let Some(old) = name_of(&key).filter(|_| verify(&key, &was_words(seed, from), &signature)) {
                heard_was(core, seed, &old, from);
            }
        }
        "out" => {
            let (Some(key), Some(signature), Some(at)) = (text("k").and_then(unhex), text("sig").and_then(unhex), number("at")) else { return };
            let me = circles.my_id();
            let theirs = name_of(&key).as_deref() == Some(from) && circle.record.can_sign(from);
            let mine = text("to") == Some(me) && now.abs_diff(at) <= AHEAD as u64;
            if mine && theirs && verify(&key, &out_words(seed, me, at), &signature) {
                put_out(core, seed, None);
            }
        }
        "relays" => {
            circles.never_mind(seed, Answer::Relays(text("to").unwrap_or_default().into()));
            for word in said.get("m").and_then(Json::list).unwrap_or_default().iter().take(relays::MOST_SAID) {
                heard_relay(core, seed, word);
            }
        }
        "relay-offer" | "relay-grant" | "relay-withdraw" => {
            heard_relay(core, seed, &said);
        }
        _ => {}
    }
}

/// A word about one of the circle's relays. Whether it is taken.
pub(super) fn heard_relay(core: &mut Core, seed: &str, said: &Json) -> bool {
    let now = core.now;
    let circles = &mut *core.circles;
    let mut all = circles.relays.remove(seed).unwrap_or_default();
    let heard = circles.held(seed).and_then(|circle| relays::hear(&mut all, circle, said, now, |id| circles.name_of(seed, id)));
    circles.relays.insert(seed.into(), all);
    let Some(note) = heard else { return false };
    circles.keep(Part::Relays, seed, false, now);
    circles.fresh.of(seed, false).relays = true;
    circles.note(seed, note.into_iter().collect(), false, now);
    if said.get_str("t") == Some("relay-grant") {
        doing::renew_relays(core, seed);
    }
    true
}

/// `from` came in, or back, and says what they have.
fn heard_sync(core: &mut Core, seed: &str, from: &str, said: &Json) {
    let now = core.now;
    let circles = &mut *core.circles;
    let number = |key: &str| said.get(key).and_then(Json::int);
    if circles.relays.get(seed).is_some_and(|all| !all.is_empty()) {
        circles.answer_later(seed, from, Answer::Relays(from.into()), STEP, now);
    }
    if let Some(theirs) = number("ke") {
        circles.tell_newer(seed, from, theirs, now);
    }
    let Some(circle) = circles.held(seed).filter(|circle| circle.record.signature.is_some()) else { return };
    let (record, owner) = (&circle.record, said.get_str("o"));
    let moved = |theirs: &str| theirs != circle.owner && record.owner_moves_from(theirs, seed, now).is_some();
    let behind = is_newer(record, number("gv").unwrap_or(record.list), number("v").unwrap_or(0)) || owner.is_some_and(moved);
    let out = record.banned.contains(from) && circles.i_sign(seed);
    if behind {
        circles.answer_later(seed, from, Answer::Record(from.into()), 0, now);
    }
    if out && circles.rooms.get_mut(seed).is_some_and(|room| is_time(&mut room.told_at, from, TOLD_EVERY, now)) {
        tell_out(core, seed, from);
    }
}

/// Tells someone that they are out: they may hold a record from before.
fn tell_out(core: &mut Core, seed: &str, id: &str) {
    let Some(me) = core.circles.me.clone() else { return };
    let (seed, id, at) = (seed.to_owned(), id.to_owned(), core.now);
    signed(
        core,
        &me.id,
        &out_words(&seed, &id, at),
        Box::new(move |core, signature| {
            let Some(signature) = signature else { return };
            say_plain(core, &seed, &json!({"t": "out", "to": id, "at": at, "k": hex(&me.key), "sig": hex(&signature)}), false);
        }),
    );
}

/// A device asks for the circle's keys.
fn heard_asking(core: &mut Core, seed: &str, from: &str, said: &Json) {
    let now = core.now;
    let circles = &mut *core.circles;
    let Some(inbox) = said.get("ik").and_then(|inbox| SaidInbox::read(from, inbox)) else { return };
    let Some(room) = circles.rooms.get_mut(seed) else { return };
    if !is_time(&mut room.asked_at, &format!("{from}:{}", inbox.device), ASKED_EVERY, now) {
        return;
    }
    let Some(inbox) = inbox.check(seed) else { return };
    room.inboxes.keep(Some(inbox.clone()));
    if !circles.may_have_key(seed, from, now) {
        let who = circles.payers(seed, std::iter::once(from).filter(|from| circles.belongs(seed, from)));
        let room = circles.rooms.get_mut(seed).expect("it was there");
        let device = |said: &Json| said.get("ik").and_then(|inbox| inbox.get("d")).cloned();
        room.unseen.retain(|(who, had)| who != from || device(had) != device(said));
        room.unseen.push_back((from.into(), said.clone()));
        room.unseen.drain(..room.unseen.len().saturating_sub(MOST_ASKED));
        if !who.is_empty() {
            read_access(core, seed, who);
        }
        return;
    }
    let owed = Owed { since: said.get("ke").and_then(Json::int).unwrap_or(0), after: circles.keys_after(seed, from), inbox };
    owe(circles, seed, from, owed, 0, now);
}

/// Hands on the keys someone is owed when it is this device's turn, or once it has them itself.
fn owe(circles: &mut Circles, seed: &str, from: &str, owed: Owed, more: i64, now: i64) {
    let who = (from.to_owned(), owed.inbox.device.clone());
    let holds = circles.keys.as_ref().is_some_and(|keys| keys.current(seed).is_some() && !keys.lacking(seed));
    let Some(room) = circles.rooms.get_mut(seed) else { return };
    if holds || room.asked.len() < MOST_ASKED || room.asked.contains_key(&who) {
        room.asked.insert(who.clone(), owed);
        if holds {
            circles.answer_later(seed, from, Answer::Key(who.0, who.1), more, now);
        }
    }
}

/// Those who could not be told apart from strangers may be members after all.
pub(super) fn answer_unseen(core: &mut Core, seed: &str, theirs: VecDeque<(String, Json)>) {
    for (from, said) in theirs {
        if let Some(room) = core.circles.rooms.get_mut(seed) {
            room.asked_at.retain(|who, _| !who.starts_with(&*from));
        }
        heard_asking(core, seed, &from, &said);
    }
}

/// The time some people paid for is known now.
pub(super) fn heard_access(core: &mut Core, seed: &str, id: String, until: i64) {
    let now = core.now;
    let circles = &mut *core.circles;
    if circles.held(seed).is_none() {
        return;
    }
    circles.access.entry(seed.into()).or_default().insert(id, until);
    let Some(room) = circles.rooms.get_mut(seed) else { return };
    let unseen = std::mem::take(&mut room.unseen);
    // Whoever didn't pay isn't looked up again for that.
    let (paid, others) = unseen.into_iter().partition(|(who, _)| circles.may_have_key(seed, who, now));
    circles.rooms.get_mut(seed).expect("it was there").unseen = others;
    answer_unseen(core, seed, paid);
}

/// A key is handed out, to this device or to others.
fn heard_key(core: &mut Core, seed: &str, from: &str, said: &Json) {
    let now = core.now;
    let circles = &mut *core.circles;
    let may = circles.may_have_key(seed, from, now);
    let (signs, me) = (circles.i_sign(seed), circles.my_id().to_owned());
    let Circles { all, keys: Some(keys), rooms, due, .. } = &mut *circles else { return };
    let (Some(circle), Some(room)) = (all.iter().find(|circle| circle.seed == seed), rooms.get_mut(seed)) else { return };
    let (key, admins) = (circle.key(), circle.record.signers());
    if may {
        // Whoever is handed a key here needs none from this device any more.
        let newest = said.get("h").and_then(|header| header.get("e")?.int()) >= Some(keys.newest(seed).map_or(0, |it| i64::from(it.number)));
        for one in said.get("x").and_then(Json::list).unwrap_or_default() {
            let part = |key| one.get_str(key).unwrap_or_default().to_owned();
            let who = (part("i"), part("d"));
            let answers = due.remove(&Due::Answer(seed.into(), Answer::Key(who.0.clone(), who.1.clone()))).is_some();
            if answers || newest {
                room.asked.remove(&who);
            }
        }
        if let Some(epoch) = said.get("h").and_then(Epoch::read).filter(|epoch| epoch.trusted(&admins)) {
            due.retain(|due, _| !matches!(due, Due::Answer(of, Answer::Newer(number)) if of == seed && *number <= epoch.number));
        }
    }
    let taken = keys.take(&keys::Circle { seed, key: &key, admins: &admins, generation: circle.record.list }, &me, said, now);
    let lacking = keys.lacking(seed);
    if signs {
        circles.settle_later(seed, now);
    }
    if taken.news {
        circles.fresh.of(seed, false).line = true;
    }
    if taken.key {
        circle_key(core, seed);
        key_came(core, seed);
    }
    if lacking {
        ask_key(core, seed);
    }
}

/// This device holds the newest key: what waited for it is said and read, and handed on to who asked.
pub(super) fn key_came(core: &mut Core, seed: &str) {
    let now = core.now;
    let circles = &mut *core.circles;
    if circles.keys.as_ref().is_none_or(|keys| keys.lacking(seed)) {
        return;
    }
    circles.fresh.of(seed, false).line = true;
    let Some(room) = circles.rooms.get_mut(seed) else { return };
    let (waiting, unread, asked) = (std::mem::take(&mut room.waiting), std::mem::take(&mut room.unread), std::mem::take(&mut room.asked));
    for ((id, _), owed) in asked {
        if circles.may_have_key(seed, &id, now) {
            owe(circles, seed, &id, owed, i64::from(random::<1>()[0]), now);
        }
    }
    waiting.into_iter().for_each(|(what, keep)| say(core, seed, &what, keep));
    unread.into_iter().for_each(|(from, sealed)| heard(core, seed, &from, &sealed));
}
