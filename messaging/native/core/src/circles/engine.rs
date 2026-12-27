//! Every circle of this device and what is known of each beside its record: who is in it, what happened there, and the
//! invites that wait. What a circle's own room brings is in room.rs, what the person changes in doing.rs, and what the
//! account's other devices say in paired.rs.
use super::kept::Part;
use super::keys::CircleKeys;
use super::outside::{circle_done, circle_put_out, circle_room_close, circle_room_open, keep_circle_keys, to_pair};
use super::owner::OwnerMoves;
use super::pay::Terms;
use super::record::{Circle, Record};
use super::relays::Relays;
use super::room::{self, Answer, Room};
use super::shown::{CircleDid, Fresh};
use super::welcome::{Note, news};
use super::{blends, doing, owner, paired, people};
use crate::account::profile::bare_name;
use crate::json;
use crate::json::{Json, Map};
use crate::running::{Core, Engine};
use crate::time::{HOUR, MINUTE};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const SECOND: i64 = 1000;

/// How long past words come in one after another before what they changed is kept and shown, all at once.
pub(super) const QUIET: i64 = 250;
/// How long the first of them is waited for.
pub(super) const FIRST_ANSWER: i64 = 800;
/// How long the first records of a circle may go on coming before it is shown as it is.
const MOST_LOADING: i64 = 4 * SECOND;
/// Someone who came in by a link may have been let back in since the first record they are sent, which says they are out.
const SETTLES: i64 = 3 * SECOND;

const INVITES_KEPT: usize = 20;
const GONE_KEPT: usize = 300;
const LEFT_KEPT: usize = 400;
pub(super) const NOTES_KEPT: usize = 200;

const LOOK_AT_KEYS: i64 = 30 * MINUTE;
const LOOK_AT_REST: i64 = 6 * HOUR;

/// An account that signs, by its id and its public key.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Signer {
    pub id: String,
    pub key: Vec<u8>,
}

/// What is known of the people of a circle. It stays when the circle is left, for when the person comes back.
#[derive(Default)]
pub(super) struct People {
    /// Everyone who was ever heard of there, with the name they last went by.
    pub seen: BTreeMap<String, String>,
    /// When each came in last, by their own word, and when they first did.
    pub last_join: BTreeMap<String, i64>,
    pub joins: BTreeMap<String, i64>,
    /// What happened there, the oldest first.
    pub notes: Vec<Note>,
    /// When this device came into it: what happened before is not news.
    pub since: Option<i64>,
}

/// An invite that waits for an answer.
#[derive(Clone, Debug)]
pub(super) struct Invited {
    pub circle: Circle,
    /// Who sent it; empty for a link.
    pub from: String,
    pub at: i64,
    pub later: bool,
    pub by_link: bool,
    /// It came in this run of the app, and the person has not seen it yet.
    pub fresh: bool,
}

/// An admin went on under another key, and only the owner can make them one again.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct AdminAsk {
    pub seed: String,
    pub old: String,
    pub now: String,
    /// The roles with an admin's rights they had.
    pub roles: Vec<String>,
}

/// An account that went on under another key.
pub struct Moved {
    /// The id it has now; none where that can't be said.
    pub now: Option<String>,
    /// More than one say they are it.
    pub contested: bool,
}

/// What is to be done, unless something comes before.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Due {
    /// To answer in a circle's room, where nobody else has.
    Answer(String, Answer),
    /// To leave a circle, where its record still says the person is out.
    PutOut(String),
    /// To show a circle whose first records have come.
    Loaded(String),
    /// To keep what past words changed, and to show it.
    Keep,
    RenewKeys,
    RenewInbox,
    RenewRelays,
    /// To give up on rooms that did not open, for an account that goes on under another key.
    MoveOn,
}

/// A circle whose first records are coming, and the work that waits for them.
pub(super) struct Loading {
    until: i64,
    works: Vec<u32>,
}

#[derive(Default)]
pub struct Circles {
    /// Whether they are those that were kept: none are known before.
    pub(super) begun: bool,
    /// Whose they are. Nobody's before the account's key is known.
    pub(super) me: Option<Signer>,
    /// The name the person goes by, said as they come into a circle.
    pub(super) my_name: String,
    /// Whether this device's inbox takes keys that are safe from a quantum computer too.
    pub(super) quantum: bool,
    pub(super) all: Vec<Circle>,
    pub(super) rooms: BTreeMap<String, Room>,
    /// None where they could not be read: then nothing is sealed, and nothing is written over them.
    pub(crate) keys: Option<CircleKeys>,
    pub(super) people: BTreeMap<String, People>,
    pub(super) relays: BTreeMap<String, Relays>,
    /// The last card this account made for each of its own relays. Never populated from a peer.
    pub(super) keeper_cards: BTreeMap<String, Json>,
    /// An old id, and the one that person has now, as they said in a circle.
    pub(super) was: BTreeMap<String, String>,
    /// Accounts known everywhere to have gone on under another key, and those of them, as `seed|id`, a circle has followed.
    pub(super) moves: BTreeMap<String, Moved>,
    pub(super) folded: BTreeSet<String>,
    pub(super) folding: BTreeSet<String>,
    pub(super) asks: Vec<AdminAsk>,
    pub(super) owner_moves: BTreeMap<String, OwnerMoves>,
    pub(super) moving: Option<owner::Moving>,
    pub(super) invites: Vec<Invited>,
    /// The circles that were left, the last one last, and when: below 0 where the person did not leave by themself.
    pub(super) gone: Vec<String>,
    pub(super) left: BTreeMap<String, i64>,
    /// When the person last came into each.
    pub(super) joined: BTreeMap<String, i64>,
    /// Where it is still to be said that they did.
    pub(super) announce: BTreeSet<String>,

    // Not kept.
    /// The circles joined by a link in this run.
    pub(super) by_link: BTreeSet<String>,
    /// Those whose people have all been gathered once.
    pub(super) gathered: BTreeSet<String>,
    pub(super) loading: BTreeMap<String, Loading>,
    /// Until when each has paid for a circle, in seconds, -1 for always.
    pub(super) access: BTreeMap<String, BTreeMap<String, i64>>,
    pub(super) renewing: BTreeSet<String>,
    pub(super) words: doing::Words,
    pub(super) due: BTreeMap<Due, i64>,
    /// What is to be kept at the end of this turn, and what once it is quiet, of which circles.
    pub(super) changed: BTreeSet<Part>,
    pub(super) late: BTreeSet<Part>,
    pub(super) late_in: BTreeSet<String>,
    /// Circles whose record changed in its looks alone while their first records come.
    pub(super) late_records: BTreeSet<String>,
    pub(super) fresh: Fresh,
    pub(super) visible: BTreeMap<String, super::shown::Visible>,
    /// Historical space seeds, for links already open on this device.
    pub(super) reseeded: BTreeMap<String, String>,
}

impl Engine for Circles {
    fn settle(&mut self) {
        self.remember_lines();
        self.fresh.clear();
    }
}

/// What a circle asks, where its owner signed that and this version can pay there.
pub fn terms_of(core: &Core, seed: &str) -> Option<Terms> {
    core.circles.held(seed)?.record.terms().cloned()
}
/// Whose circles these are.
pub fn my_id(core: &Core) -> String {
    core.circles.my_id().into()
}

/// Ends what a turn did here: has what changed kept, and sees to being woken.
pub(super) fn finish(core: &mut Core) {
    let now = core.now;
    let circles = &mut *core.circles;
    if !circles.changed.is_empty() {
        let late = std::mem::take(&mut circles.late);
        circles.changed.extend(late);
    }
    let texts: Vec<_> = std::mem::take(&mut circles.changed).into_iter().map(|part| (part.name(), circles.written(part))).collect();
    let keys = circles.keys.as_mut().and_then(CircleKeys::changed);
    let next = circles.due.values().min().copied();
    for (name, text) in texts {
        core.keep(name, text);
    }
    if let Some(keys) = keys {
        keep_circle_keys(core, &keys);
    }
    match next {
        Some(at) => core.later("circles", at - now, wake),
        None => core.not_later("circles"),
    }
}

/// Does what is due.
fn wake(core: &mut Core) {
    let now = core.now;
    let next = |core: &mut Core| {
        let due = &mut core.circles.due;
        let what = due.iter().filter(|(_, at)| **at <= now).min_by_key(|(_, at)| **at)?.0.clone();
        due.remove(&what);
        Some(what)
    };
    while let Some(what) = next(core) {
        match what {
            Due::Answer(seed, answer) => room::answer(core, &seed, answer),
            Due::PutOut(seed) => {
                if core.circles.is_put_out(&seed) {
                    put_out(core, &seed, None);
                }
            }
            Due::Loaded(seed) => loaded(core, &seed),
            Due::Keep => keep_late(core),
            Due::RenewKeys => {
                core.circles.due.insert(Due::RenewKeys, now + LOOK_AT_KEYS);
                doing::renew_keys(core);
            }
            Due::RenewInbox => {
                core.circles.due.insert(Due::RenewInbox, now + LOOK_AT_REST);
                doing::renew_inbox(core);
            }
            Due::RenewRelays => {
                core.circles.due.insert(Due::RenewRelays, now + LOOK_AT_REST);
                for seed in core.circles.seeds() {
                    // Some may have run out.
                    core.circles.fresh.of(&seed, false).relays = true;
                    doing::renew_relays(core, &seed);
                }
            }
            Due::MoveOn => owner::move_on(core, true),
        }
    }
    finish(core);
}

/// Begins with what was kept, and the keys as the system's key store had them: at first, and again where another part of
/// the app has put something else in the place of what was kept.
pub(super) fn begin(core: &mut Core, keys: Option<&str>, device: &str, quantum: bool) {
    let now = core.now;
    core.not_later("blend sweep");
    *core.circle_pages = Default::default();
    let before = std::mem::take(&mut *core.circles);
    before.rooms.keys().for_each(|seed| circle_room_close(core, seed));
    let mut circles = Circles::kept(core);
    (circles.me, circles.my_name, circles.moves, circles.quantum) = (before.me, before.my_name, before.moves, quantum);
    circles.keys = keys.and_then(|keys| CircleKeys::read(keys, device, now));
    circles.fresh = Fresh::all(&circles.all);
    circles.begun = true;
    *core.circles = circles;
    enter(core);
}

/// From the first circle's room that this device is in, it looks now and then at what is to be made new.
pub(super) fn look_on(core: &mut Core) {
    let (now, circles) = (core.now, &mut *core.circles);
    if circles.due.contains_key(&Due::RenewKeys) {
        return;
    }
    if let Some(keys) = &mut circles.keys {
        keys.renew_inbox(now);
    }
    circles.due.extend([(Due::RenewKeys, now + LOOK_AT_KEYS), (Due::RenewInbox, now + LOOK_AT_REST), (Due::RenewRelays, now + LOOK_AT_REST)]);
}

impl Circles {
    /// Whether it is known whose they are.
    pub fn is_somebodys(&self) -> bool {
        self.me.is_some()
    }

    pub(super) fn held(&self, seed: &str) -> Option<&Circle> {
        self.all.iter().find(|circle| circle.seed == seed)
    }
    pub(super) fn seeds(&self) -> Vec<String> {
        self.all.iter().map(|circle| circle.seed.clone()).collect()
    }
    pub(super) fn my_id(&self) -> &str {
        self.me.as_ref().map_or("", |me| &me.id)
    }
    /// Whether the person may sign a circle's record.
    pub(super) fn i_sign(&self, seed: &str) -> bool {
        self.held(seed).is_some_and(|circle| circle.record.can_sign(self.my_id()))
    }
    pub(super) fn is_loading(&self, circle: &Circle) -> bool {
        circle.is_waiting() || self.loading.contains_key(&circle.seed)
    }
    /// Lines for the account's record: of those the person left when, and of those they are in since when, with the end of its
    /// link. None before they are known.
    pub fn standings(&self) -> Option<Map> {
        let left = self.left.iter().filter(|(_, at)| **at > 0).map(|(seed, at)| (seed.clone(), json!({"gone": *at})));
        let line = |circle: &Circle| {
            let link = circle.link(None);
            let mut line = Map(vec![("at".into(), self.joined_at(&circle.seed).into())]);
            line.set("l", link.split_once("#c.").map_or("", |(_, end)| end));
            if circle.mine {
                line.set("mine", 1_i64);
            }
            (circle.seed.clone(), line.into())
        };
        self.begun.then(|| Map(left.chain(self.all.iter().map(line)).collect()))
    }
    pub(super) fn joined_at(&self, seed: &str) -> i64 {
        self.joined.get(seed).copied().unwrap_or(0)
    }

    /// Has a part kept at the end of this turn, or, where it is of the past and more of that may come, once it is quiet.
    pub(super) fn keep(&mut self, part: Part, seed: &str, late: bool, now: i64) {
        if late {
            self.late.insert(part);
            self.wait(seed, now);
        } else {
            self.changed.insert(part);
        }
    }
    fn wait(&mut self, seed: &str, now: i64) {
        self.late_in.insert(seed.into());
        self.due.entry(Due::Keep).or_insert(now + QUIET);
    }

    /// Adds what happened in a circle to what is told of it.
    pub(super) fn note(&mut self, seed: &str, notes: Vec<Note>, late: bool, now: i64) {
        let all = &mut self.people.entry(seed.into()).or_default().notes;
        let had = all.len();
        for note in notes {
            if !all.contains(&note) {
                all.push(note);
            }
        }
        if all.len() == had {
            return;
        }
        all.sort_by_key(|note| note.at);
        all.drain(..all.len().saturating_sub(NOTES_KEPT));
        self.keep(Part::Notes, seed, late, now);
        self.fresh.of(seed, late).notes = true;
    }

    fn is_put_out(&self, seed: &str) -> bool {
        self.held(seed).is_some_and(|circle| circle.record.signature.is_some() && circle.record.banned.contains(self.my_id()))
    }

    /// Whether the person left it, or was put out, at `at` or later.
    pub fn left_since(&self, seed: &str, at: i64) -> bool {
        self.left.get(seed).is_some_and(|left| left.abs() >= at)
    }

    pub(super) fn mark_gone(&mut self, seed: &str, at: Option<i64>, mine: bool, now: i64) {
        self.relays.remove(seed);
        let when = at.unwrap_or_else(|| now.max(self.joined_at(seed).saturating_add(1))).max(0);
        if self.left.get(seed).is_none_or(|had| had.abs() <= when) {
            self.left.insert(seed.into(), if mine { when } else { -when });
            if self.left.len() > LEFT_KEPT {
                let oldest = self.left.iter().min_by_key(|(_, at)| at.abs()).map(|(seed, _)| seed.clone());
                self.left.remove(&oldest.unwrap_or_default());
            }
        }
        self.gone.retain(|one| one != seed);
        self.gone.push(seed.into());
        self.gone.drain(..self.gone.len().saturating_sub(GONE_KEPT));
        self.changed.extend([Part::Relays, Part::Left, Part::Gone]);
        self.fresh.left = true;
    }
    pub(super) fn unmark_gone(&mut self, seed: &str) {
        let had = self.gone.len();
        self.gone.retain(|one| one != seed);
        if self.gone.len() < had {
            self.changed.insert(Part::Gone);
            self.fresh.left = true;
        }
    }

    pub(super) fn invite(&self, seed: &str) -> Option<&Invited> {
        self.invites.iter().find(|invite| invite.circle.seed == seed)
    }
    /// Lets go of an invite that was answered.
    pub(super) fn answered(&mut self, seed: &str) -> Option<Invited> {
        let at = self.invites.iter().position(|invite| invite.circle.seed == seed)?;
        self.invites_changed();
        Some(self.invites.remove(at))
    }
    pub(super) fn invites_changed(&mut self) {
        self.changed.insert(Part::Invites);
        self.fresh.invites = true;
    }

    /// This device comes into a circle: what happened there before is not news.
    pub(super) fn add(&mut self, circle: Circle, now: i64) {
        self.people.entry(circle.seed.clone()).or_default().since = Some(now);
        self.changed.insert(Part::Since);
        if circle.record.signature.is_none() {
            self.by_link.insert(circle.seed.clone());
        }
        self.fresh.order = true;
        self.fresh.whole(&circle.seed);
        self.all.push(circle);
    }
}

/// Has the list of circles kept as it now is, and does what follows from that.
pub(super) fn changed(core: &mut Core) {
    let circles = &mut *core.circles;
    circles.changed.insert(Part::All);
    let late = std::mem::take(&mut circles.late_records);
    late.iter().for_each(|seed| tell_pair(core, seed));
    enter(core);
    blends::greet_own(core);
}

/// Keeps what past words changed, and shows it.
fn keep_late(core: &mut Core) {
    let circles = &mut *core.circles;
    circles.due.remove(&Due::Keep);
    circles.late_in.clear();
    circles.fresh.show();
    let late = std::mem::take(&mut circles.late);
    circles.changed.extend(late);
    if !circles.late_records.is_empty() {
        changed(core);
    }
}

/// The same before the relay's place in the room of `seed` is noted, or in any: what came before that place does not
/// come again.
pub(super) fn keep_now(core: &mut Core, seed: Option<&str>) {
    if seed.is_none_or(|seed| core.circles.late_in.contains(seed)) {
        keep_late(core);
    }
}

/// Goes into a circle's room, where the account is known.
fn open_room(core: &mut Core, seed: &str) {
    let circles = &mut *core.circles;
    if circles.me.is_none() || circles.rooms.contains_key(seed) {
        return;
    }
    let Some(circle) = circles.held(seed) else { return };
    let (room, token) = (circle.room(), circle.token());
    circles.rooms.insert(seed.into(), Room::default());
    let fresh = circles.fresh.of(seed, false);
    (fresh.line, fresh.here) = (true, true);
    circle_room_open(core, seed, &room, &token);
}

/// Another account, or a new name for it. With another key every room is gone into anew.
pub(super) fn signed_in(core: &mut Core, me: Option<Signer>, name: &str) {
    core.circles.my_name = name.into();
    if core.circles.me == me {
        return;
    }
    let circles = &mut *core.circles;
    circles.me = me;
    circles.keeper_cards.clear();
    circles.fresh.rights = true;
    let rooms = std::mem::take(&mut circles.rooms);
    circles.due.retain(|due, _| !matches!(due, Due::Answer(..)));
    rooms.keys().for_each(|seed| circle_room_close(core, seed));
    enter(core);
    people::fold(core);
}

/// Sees that each circle has its room, and knows its newest key.
fn enter(core: &mut Core) {
    for seed in core.circles.seeds() {
        open_room(core, &seed);
        room::hint(core, &seed);
    }
}

pub(super) fn tell_pair(core: &mut Core, seed: &str) {
    if let Some(circle) = core.circles.held(seed) {
        let what = json!({"op": "circle", "c": circle.write()});
        to_pair(core, &what);
    }
}

/// A record from a circle's room.
pub(super) fn heard_record(core: &mut Core, seed: &str, record: Record) {
    let now = core.now;
    let Some(next) = owner::merged(core, seed, record) else { return };
    let circles = &mut *core.circles;
    let Some(at) = circles.all.iter().position(|circle| circle.seed == seed) else { return };
    if circles.all[at].is_waiting() {
        circles.load(seed, QUIET, None, now);
    } else if circles.loading.contains_key(seed) {
        circles.load(seed, QUIET, None, now);
        // Fifty changes of a picture in a month are shown and kept as the last of them.
        if only_looks(&circles.all[at].record, &next.record, circles.my_id()) {
            circles.fresh.record(seed, &circles.all[at].record, &next.record, true);
            circles.all[at] = next;
            circles.late_records.insert(seed.into());
            return circles.wait(seed, now);
        }
    }
    circles.late_records.remove(seed);
    put(core, next);
    tell_pair(core, seed);
}

/// Whether nothing is another in it but how it looks: nobody's rights, and nothing that a room is opened with.
fn only_looks(was: &Record, now: &Record, me: &str) -> bool {
    let looks = |key: &str| ["gp", "bn", "bf", "pf"].contains(&key);
    let rest = |record: &Record| -> Vec<_> { record.rest.0.iter().filter(|(key, _)| !looks(key)).cloned().collect() };
    let spaces = |record: &Record| -> Vec<_> {
        let odd = record.spaces.iter().filter(|space| !space.rest.0.is_empty());
        odd.map(|space| (space.seed.clone(), space.kind, space.odd_kind.clone(), space.rest.clone())).collect()
    };
    was.signature.is_some()
        && !now.banned.contains(me)
        && !now.kicked.contains_key(me)
        && (&was.owner, was.list, &was.list_signature, &was.admins) == (&now.owner, now.list, &now.list_signature, &now.admins)
        && rest(was) == rest(now)
        && spaces(was) == spaces(now)
}

impl Circles {
    /// More of a circle's first records are to come, for `wait` at least. `work` is told when they have.
    pub(super) fn load(&mut self, seed: &str, wait: i64, work: Option<u32>, now: i64) {
        let loading = self.loading.entry(seed.into()).or_insert(Loading { until: now + MOST_LOADING, works: vec![] });
        loading.works.extend(work);
        self.due.insert(Due::Loaded(seed.into()), loading.until.min(now + wait));
        self.fresh.of(seed, false).line = true;
    }
}

fn loaded(core: &mut Core, seed: &str) {
    let Some(loading) = core.circles.loading.remove(seed) else { return };
    core.circles.fresh.of(seed, false).line = true;
    keep_late(core);
    loading.works.into_iter().for_each(|work| circle_done(core, work, CircleDid::Done, ""));
}

/// Puts a circle in the place of what is held of it, and follows what is new in it: what happened, and whether the
/// person is still in it.
pub(super) fn put(core: &mut Core, next: Circle) {
    let now = core.now;
    let circles = &mut *core.circles;
    let Some(at) = circles.all.iter().position(|circle| circle.seed == next.seed) else { return };
    let was = std::mem::replace(&mut circles.all[at], next.clone());
    let (seed, record) = (&next.seed, &next.record);
    if was.record.signature.is_some() && record.signature.is_some() {
        let notes = news(&was.record, record, |id| circles.name_of(seed, id), now);
        circles.note(seed, notes, false, now);
    }
    if was.record.terms() != record.terms() {
        circles.access.remove(seed);
    }
    circles.fresh.record(seed, &was.record, record, false);
    changed(core);

    let circles = &mut *core.circles;
    let me = circles.my_id();
    let kicked = record.kicked.get(me).copied().filter(|at| record.signature.is_some() && *at > circles.joined_at(seed));
    let waits = circles.due.contains_key(&Due::PutOut(seed.clone()));
    let settling = circles.by_link.contains(seed) && circles.rooms.get(seed).is_some_and(|room| room.in_at.is_none_or(|at| now - at < SETTLES));
    if !circles.is_put_out(seed) {
        if kicked.is_some() {
            put_out(core, seed, kicked);
        }
    } else if waits || settling {
        circles.due.entry(Due::PutOut(seed.clone())).or_insert(now + SETTLES);
    } else {
        put_out(core, seed, None);
    }
}

/// Someone who may put the person out of a circle has, at `at` where that is known.
pub(super) fn put_out(core: &mut Core, seed: &str, at: Option<i64>) {
    let Some(name) = core.circles.held(seed).map(|circle| circle.record.name.clone()) else { return };
    circle_put_out(core, &name);
    let now = core.now;
    core.circles.mark_gone(seed, at, false, now);
    drop_circle(core, seed, true);
}

/// The person leaves a circle.
pub(super) fn leave(core: &mut Core, seed: &str) {
    let now = core.now;
    core.circles.mark_gone(seed, None, true, now);
    drop_circle(core, seed, true);
}

pub(super) fn drop_circle(core: &mut Core, seed: &str, tell: bool) {
    let circles = &mut *core.circles;
    let had = circles.all.len();
    circles.all.retain(|circle| circle.seed != seed);
    if circles.all.len() == had {
        return;
    }
    circles.due.retain(|due, _| !matches!(due, Due::Answer(of, _) | Due::PutOut(of) | Due::Loaded(of) if of == seed));
    circles.by_link.remove(seed);
    circles.gathered.remove(seed);
    circles.late_records.remove(seed);
    circles.access.remove(seed);
    circles.fresh.order = true;
    circles.fresh.forget(seed);
    if let Some(keys) = &mut circles.keys {
        keys.forget(seed);
    }
    circles.answered(seed);
    let waited = circles.loading.remove(seed);
    if circles.rooms.remove(seed).is_some() {
        circle_room_close(core, seed);
    }
    if tell {
        to_pair(core, &json!({"op": "circle-forget", "s": seed}));
    }
    changed(core);
    waited.into_iter().flat_map(|it| it.works).for_each(|work| circle_done(core, work, CircleDid::Refused, ""));
}

/// Comes into a circle, or takes in what a link or an invite has of one that is held.
pub(super) fn join(core: &mut Core, circle: Circle) {
    let (now, seed) = (core.now, circle.seed.clone());
    let circles = &mut *core.circles;
    circles.unmark_gone(&seed);
    circles.answered(&seed);
    if circles.held(&seed).is_some() {
        if let Some(next) = owner::merged(core, &seed, circle.record) {
            put(core, next);
        }
        return;
    }
    let came = now.max(circles.left.get(&seed).map_or(0, |left| left.abs().saturating_add(1)));
    circles.joined.insert(seed.clone(), came);
    circles.announce.insert(seed.clone());
    circles.changed.extend([Part::Joined, Part::Announce]);
    let what = json!({"op": "circle-join", "c": circle.write()});
    circles.add(circle, now);
    changed(core);
    to_pair(core, &what);
}

/// The account `from` sent an invite to a circle, sealed. It waits for the person where that is a friend.
pub fn invited(core: &mut Core, from: &str, body: &Json) {
    let name = core.people.friend(from).map(|it| bare_name(if it.name.is_empty() { &it.username } else { &it.name }).to_owned());
    if let Some((name, circle)) = name.zip(paired::invited(body)) {
        offer(core, circle, &name, false);
        finish(core);
    }
}

/// Holds an invite for the person to answer, from a friend or a link; what is known of a circle that is held is taken in.
/// Whether it now waits.
pub(super) fn offer(core: &mut Core, circle: Circle, from: &str, by_link: bool) -> bool {
    let now = core.now;
    let circles = &mut *core.circles;
    if circles.held(&circle.seed).is_some() {
        join(core, circle);
        return false;
    }
    let mut next = Invited { circle, from: from.into(), at: now, later: false, by_link, fresh: true };
    if let Some(had) = circles.answered(&next.circle.seed) {
        if had.circle.owner == next.circle.owner {
            let either = next.circle.with(had.circle.record.clone(), now).or_else(|| had.circle.with(next.circle.record.clone(), now));
            let signed = |circle: &Circle| circle.record.signature.is_some();
            next.circle = either.unwrap_or(if signed(&next.circle) || !signed(&had.circle) { next.circle } else { had.circle });
            next.by_link |= had.by_link;
        } else if had.by_link && !by_link {
            // A link names the owner, and a friend can't say it is another.
            (next.circle, next.by_link) = (had.circle, true);
        }
        if next.from.is_empty() {
            next.from = had.from;
        }
    }
    circles.invites.insert(0, next);
    circles.invites.truncate(INVITES_KEPT);
    circles.invites_changed();
    true
}
