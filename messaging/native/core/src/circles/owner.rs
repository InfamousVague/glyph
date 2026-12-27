//! A circle whose owner started over with new keys: its record goes on under the new one, and every member follows where
//! the old key says so. Where two say they are the owner now, the circle stands still until the person says which.
use super::change::Change;
use super::doing::{self, change, sign_draft};
use super::engine::{Circles, Due, SECOND, Signer, changed, put, tell_pair};
use super::kept::Part;
use super::outside::{circle_done, signed};
use super::people::fold;
use super::record::{Circle, Move, Record, owner_move_words};
use super::room;
use super::shown::CircleDid;
use crate::crypto::name_of;
use crate::files::{hex, unhex};
use crate::json;
use crate::json::Json;
use crate::net::moves;
use crate::running::Core;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

/// How long a circle's room is waited for, to say there that the account goes on under another key.
const WAITS: i64 = 20 * SECOND;
/// How many are remembered who say that a circle is theirs now.
const MOST_CLAIMS: usize = 20;

/// The moves of a circle's owner that this device followed.
#[derive(Default)]
pub(super) struct OwnerMoves {
    /// Each as the record had it, the first one first.
    hops: Vec<Json>,
    /// Each key that was left for another, and that one, as the hops say.
    path: BTreeMap<String, String>,
    /// The others that say the circle is theirs now: their keys, with their record where that was seen.
    others: BTreeMap<String, Json>,
    /// Those the person said it is not.
    refused: BTreeSet<String>,
}

impl OwnerMoves {
    pub(super) fn read(j: &Json) -> Self {
        let mut it = Self::default();
        j.get("h").and_then(Json::list).unwrap_or_default().iter().for_each(|hop| it.add(hop));
        it.others = j.get("x").and_then(Json::map).into_iter().flat_map(|all| all.0.iter().cloned()).collect();
        it.refused = j.get("r").and_then(Json::list).unwrap_or_default().iter().filter_map(Json::str).map(str::to_owned).collect();
        it
    }
    pub(super) fn write(&self) -> Json {
        let mut all = json!({"h": self.hops.clone()});
        if let Json::Map(all) = &mut all {
            if !self.others.is_empty() {
                all.set("x", json::Map(self.others.clone().into_iter().collect()));
            }
            if !self.refused.is_empty() {
                all.set("r", self.refused.iter().map(String::as_str).collect::<Vec<_>>());
            }
        }
        all
    }
    fn add(&mut self, hop: &Json) {
        let Some(made) = hop.get("mv").and_then(|made| Move::read(made, i64::MAX)) else { return };
        if let Entry::Vacant(place) = self.path.entry(made.from) {
            place.insert(made.to);
            self.hops.push(hop.clone());
        }
    }
}

impl Circles {
    /// The keys of those who say they are a circle's owner, the one it is held under first; none where nobody disputes it.
    pub(super) fn owner_claims(&self, seed: &str) -> Vec<String> {
        let others = self.owner_moves.get(seed).map(|moves| moves.others.keys()).into_iter().flatten().cloned();
        let held = self.held(seed).map(|circle| circle.owner.clone());
        if self.is_contested(seed) { held.into_iter().chain(others).collect() } else { vec![] }
    }
    fn is_contested(&self, seed: &str) -> bool {
        self.owner_moves.get(seed).is_some_and(|moves| !moves.others.is_empty())
    }
    fn owner_moves_changed(&mut self, seed: &str) {
        self.changed.insert(Part::OwnerMoves);
        self.fresh.of(seed, false).line = true;
    }
}

/// The circle under a record that was heard or just signed; none where it keeps the one it has.
pub(super) fn merged(core: &mut Core, seed: &str, record: Record) -> Option<Circle> {
    let now = core.now;
    let circles = &mut *core.circles;
    let have = circles.held(seed)?.clone();
    let contested = circles.is_contested(seed);
    if record.owner == have.owner || !record.has_owner_move() {
        return if contested { None } else { have.with(record, now) };
    }
    if circles.owner_moves.get(seed).is_some_and(|moves| moves.refused.contains(&record.owner)) {
        return None;
    }
    if let Some(next) = (!contested).then(|| have.with(record.clone(), now)).flatten() {
        took_owner(core, &have, &next);
        return Some(next);
    }
    claimed(core, &have, &record);
    None
}

/// Notes by which moves a circle came to its new owner, and tells the account that they were made.
fn took_owner(core: &mut Core, have: &Circle, next: &Circle) {
    let seed = &have.seed;
    let moves = core.circles.owner_moves.entry(seed.clone()).or_default();
    next.record.hops().iter().for_each(|hop| moves.add(hop));
    core.circles.owner_moves_changed(seed);
    let all = next.record.owner_moves_from(&have.owner, seed, i64::MAX).unwrap_or_default();
    for hop in next.record.hops() {
        let made = hop.get("mv").and_then(|made| Move::read(made, i64::MAX));
        let (Some(made), Some(statement)) = (made.filter(|made| all.contains(made)), hop.get("mv")) else { continue };
        for other in moves::rivals(core, statement).into_iter().filter(|other| *other != made.to) {
            core.circles.owner_moves.entry(seed.clone()).or_default().others.entry(other).or_insert(Json::Null);
            core.circles.owner_moves_changed(seed);
        }
    }
    // Where the moves were known before, nothing else has the circle follow them.
    moves::tell_soon(core);
}

/// Another says the circle is theirs now, by a move of the same key that this device followed elsewhere.
fn claimed(core: &mut Core, have: &Circle, record: &Record) {
    let (now, seed) = (core.now, &have.seed);
    let Some(hops) = record.owner_moves(seed, now).filter(|_| record.trusted_for(&record.owner)) else { return };
    let Some(moves) = core.circles.owner_moves.get_mut(seed) else { return };
    let another = |made: &Move| moves.path.get(&made.from).is_some_and(|to| *to != made.to);
    let newer = moves.others.get(&record.owner).and_then(Record::read).is_none_or(|had| record.follows(&had, &record.owner));
    let room = moves.others.len() < MOST_CLAIMS || moves.others.contains_key(&record.owner);
    if !hops.iter().any(another) || !newer || !room {
        return;
    }
    moves.others.insert(record.owner.clone(), record.write());
    core.circles.owner_moves_changed(seed);
    for statement in record.hops().iter().filter_map(|hop| hop.get("mv")) {
        moves::hear(core, statement);
    }
}

/// The person says that the holder of `key` is the owner of a circle that more than one claim. Whether that can be.
pub(super) fn choose(core: &mut Core, seed: &str, key: &str) -> bool {
    let circles = &mut *core.circles;
    let Some(have) = circles.held(seed).filter(|_| circles.is_contested(seed)).cloned() else { return false };
    let moves = circles.owner_moves.get_mut(seed).expect("a contested circle has them");
    let mut next = None;
    if key != have.owner {
        let record =
            moves.others.get(key).and_then(Record::read).filter(|record| record.trusted_for(key) && record.owner_moves(seed, i64::MAX).is_some());
        let Some(record) = record else { return false };
        moves.refused.insert(have.owner.clone());
        (moves.hops, moves.path) = (vec![], BTreeMap::new());
        record.hops().iter().for_each(|hop| moves.add(hop));
        next = Some(Circle { owner: key.into(), record, ..have });
    }
    let others = std::mem::take(&mut moves.others).into_keys().filter(|other| other != key);
    moves.refused.extend(others);
    let made: Vec<Move> = moves.hops.iter().filter_map(|hop| Move::read(hop.get("mv")?, i64::MAX)).collect();
    circles.owner_moves_changed(seed);
    for made in made {
        if let [Some(old), Some(new)] = [&made.from, &made.to].map(|key| name_of(&unhex(key)?)) {
            moves::choose(core, &old, &new);
        }
    }
    match next {
        Some(next) => {
            put(core, next);
            tell_pair(core, seed);
            fold(core);
        }
        None => changed(core),
    }
    true
}

/// The account goes on under another key, which is to be said in every circle.
pub(super) struct Moving {
    work: u32,
    old: Signer,
    /// The move as both keys signed it. None where only the key this device spoke with in circles is another now.
    statement: Option<Json>,
    left: BTreeSet<String>,
    /// Those it is being said in.
    busy: BTreeSet<String>,
    told: Vec<String>,
}

/// Says in every circle but those in `done` that the holder of `old` goes on as the account that is signed in to: where
/// they own one, its record goes on under the new key. What came of it is told as the circles in which it was said.
pub(super) fn go_on(core: &mut Core, work: u32, old: Signer, statement: Option<Json>, done: &[&str]) {
    if statement.is_none() {
        let new = core.circles.my_id().to_owned();
        core.circles.goes_on_as(&old.id, &new);
    }
    let left = core.circles.seeds().into_iter().filter(|seed| !done.contains(&seed.as_str())).collect();
    if let Some(before) = core.circles.moving.replace(Moving { work, old, statement, left, busy: BTreeSet::new(), told: vec![] }) {
        circle_done(core, before.work, CircleDid::Refused, &before.told.join(" "));
    }
    let until = core.now + WAITS;
    core.circles.due.insert(Due::MoveOn, until);
    move_on(core, false);
}

/// Goes on where the rooms are open now. `over`: those that are not were waited for long enough.
pub(super) fn move_on(core: &mut Core, over: bool) {
    let circles = &mut *core.circles;
    let Some(moving) = &mut circles.moving else { return };
    let open = |seed: &String| circles.rooms.get(seed).is_some_and(|room| room.in_at.is_some());
    let ready: Vec<String> = moving.left.iter().filter(|seed| open(seed)).cloned().collect();
    moving.left.retain(|seed| !over && !open(seed));
    moving.busy.extend(ready.iter().cloned());
    let (old, statement) = (moving.old.clone(), moving.statement.clone());
    if moving.left.is_empty() && moving.busy.is_empty() {
        let (work, told) = (moving.work, moving.told.join(" "));
        circles.moving = None;
        circles.due.remove(&Due::MoveOn);
        return circle_done(core, work, CircleDid::Done, &told);
    }
    for seed in ready {
        let then = {
            let seed = seed.clone();
            move |core: &mut Core, said| {
                if let Some(moving) = &mut core.circles.moving {
                    moving.busy.remove(&seed);
                    moving.told.extend(Some(seed).filter(|_| said));
                }
                move_on(core, false);
            }
        };
        say_in(core, seed, old.clone(), statement.clone(), then);
    }
}

fn say_in(core: &mut Core, seed: String, old: Signer, statement: Option<Json>, then: impl FnOnce(&mut Core, bool) + Send + 'static) {
    let me = core.circles.me.clone();
    let (Some(circle), Some(me)) = (core.circles.held(&seed).cloned(), me) else { return then(core, false) };
    let by = old.clone();
    let say = {
        let (seed, statement, me) = (seed.clone(), statement.clone(), me.id.clone());
        move |core: &mut Core, went: bool| {
            if !went {
                return then(core, false);
            }
            let words = room::was_words(&seed, &me);
            signed(
                core,
                &by.id.clone(),
                &words,
                Box::new(move |core, signature| {
                    let Some(signature) = signature else { return then(core, false) };
                    let mut what = json!({"t": "was"});
                    if let Json::Map(what) = &mut what {
                        statement.into_iter().for_each(|statement| what.set("mv", statement));
                        what.set("k", hex(&by.key));
                        what.set("sig", hex(&signature));
                    }
                    room::say(core, &seed, &what, true);
                    then(core, true);
                }),
            );
        }
    };
    if circle.owner != hex(&old.key) {
        return say(core, true);
    }
    match statement {
        Some(statement) => hand_over(core, circle, old, me, &statement, say),
        None if circle.record.can_sign(&me.id) => say(core, true),
        // The new key is made an admin's by the old one, which stays the owner's.
        None => doing::change_as(core, &seed, old, Change::Admin { id: me.id, on: true }, move |core, did| say(core, did != CircleDid::Refused)),
    }
}

/// Puts a circle's record under the new key of its owner, and puts the old one out of it.
fn hand_over(core: &mut Core, circle: Circle, old: Signer, me: Signer, statement: &Json, then: impl FnOnce(&mut Core, bool) + Send + 'static) {
    let (statement, words) = (statement.clone(), owner_move_words(&circle.seed, &me.key));
    let by = old.id.clone();
    signed(
        core,
        &by,
        &words,
        Box::new(move |core, word| {
            let draft = word.and_then(|word| circle.hand_over(&statement, &word, &me.key));
            let Some(draft) = draft else { return then(core, false) };
            sign_draft(
                core,
                me.id.clone(),
                draft,
                Box::new(move |core, record| {
                    // Another change may have come while it was being signed: the next time the account says so it goes on from that.
                    let same = |held: &Circle| held.record.signature == circle.record.signature;
                    let record = record.filter(|_| core.circles.held(&circle.seed).is_some_and(same));
                    if !record.is_some_and(|record| doing::publish(core, &circle.seed, record)) {
                        return then(core, false);
                    }
                    change(core, &circle.seed, Change::Ban(old.id), |core, _| {
                        fold(core);
                        then(core, true);
                    });
                }),
            );
        }),
    );
}
