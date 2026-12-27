//! Who is in a circle: who was heard of there, who came in and who is out, who may have its keys, and who goes on under
//! another id.
use super::change::Change;
use super::doing::change;
use super::engine::{AdminAsk, Circles, Moved, People, finish};
use super::kept::Part;
use super::outside::circle_joined;
use super::record::{Circle, Record};
use super::shown::CircleDid;
use super::welcome::{CircleNews, Note};
use crate::json::Json;
use crate::net::moves;
use crate::running::Core;
use crate::signed::Move;
use crate::text::units;
use crate::time::{DAY, MINUTE};
use std::collections::{BTreeMap, BTreeSet};

/// How many people of a circle are remembered, and of how many it is kept when they came in.
const PEOPLE_KEPT: usize = 20_000;
const JOINS_KEPT: usize = 400;
const WAS_KEPT: usize = 500;
const LONGEST_NAME: usize = 100;

/// Someone who came in longer ago is no news.
pub(crate) const NEWS_FOR: i64 = 3 * DAY;
/// How far a clock may be ahead.
pub(super) const AHEAD: i64 = 10 * MINUTE;

/// A name as it is shown: without the `@` in front.
fn bare(name: &str) -> &str {
    units::cut(units::trim(units::trim(name).trim_start_matches('@')), LONGEST_NAME)
}

impl People {
    fn remember(&mut self, id: &str, name: &str) -> bool {
        let name = bare(name);
        match self.seen.get_mut(id) {
            Some(had) if name.is_empty() || had == name => false,
            Some(had) => {
                *had = name.into();
                true
            }
            None => !id.is_empty() && self.seen.len() < PEOPLE_KEPT && self.seen.insert(id.into(), name.into()).is_none(),
        }
    }
    fn knows(&self, id: &str) -> bool {
        self.seen.contains_key(id) || self.joins.contains_key(id) || self.last_join.contains_key(id)
    }
}

impl Circles {
    /// The id someone has now, where they said in a circle that they go on under another.
    pub(super) fn same<'a>(&'a self, id: &'a str) -> &'a str {
        let mut at = id;
        for _ in 0..8 {
            match self.was.get(at) {
                Some(next) if next != at && next != id => at = next,
                _ => break,
            }
        }
        at
    }

    pub(super) fn name_of(&self, seed: &str, id: &str) -> String {
        let seen = self.people.get(seed).map(|people| &people.seen);
        let name = |id: &str| seen?.get(id).filter(|name| !name.is_empty());
        name(id).or_else(|| name(self.same(id))).map(|name| bare(name).into()).unwrap_or_default()
    }

    /// Remembers people that were heard of in a circle, by id and name. `late`: it was in something of the past.
    pub(super) fn remember<'a>(&mut self, seed: &str, people: impl IntoIterator<Item = (&'a str, &'a str)>, late: bool, now: i64) {
        let had = self.people.entry(seed.into()).or_default();
        let new: Vec<&str> = people.into_iter().filter(|(id, name)| had.remember(id, name)).map(|(id, _)| id).collect();
        if !new.is_empty() {
            self.fresh.of(seed, late).people.extend(new.into_iter().map(str::to_owned));
            self.keep(Part::Seen, seed, late, now);
        }
    }

    /// Forgets people a circle turned out not to have, but for those who have a part in it or said they came in.
    pub(super) fn forget(&mut self, seed: &str, ids: Vec<&str>) {
        let ids: BTreeSet<String> = ids.into_iter().flat_map(|id| [id, self.same(id)]).map(str::to_owned).collect();
        let Some(record) = self.held(seed).map(|circle| &circle.record) else { return };
        let part = |id: &String| record.can_sign(id) || record.given.contains_key(id);
        let ids: Vec<String> = ids.into_iter().filter(|id| !part(id)).collect();
        let Some(people) = self.people.get_mut(seed) else { return };
        for id in ids {
            if !people.joins.contains_key(&id) && !people.last_join.contains_key(&id) && people.seen.remove(&id).is_some() {
                self.changed.insert(Part::Seen);
                self.fresh.of(seed, false).people.insert(id);
            }
        }
    }

    /// When someone last came in, by any id of theirs.
    fn came(&self, seed: &str, id: &str) -> i64 {
        let Some(people) = self.people.get(seed) else { return 0 };
        people.last_join.get(self.same(id)).or_else(|| people.last_join.get(id)).copied().unwrap_or(0)
    }
    /// When someone was put out who may come back.
    fn kicked(&self, record: &Record, id: &str) -> Option<i64> {
        record.kicked.get(id).or_else(|| record.kicked.get(self.same(id))).copied()
    }
    fn is_banned(&self, record: &Record, id: &str) -> bool {
        record.banned.contains(id) || record.banned.contains(self.same(id))
    }

    /// Whether someone is out of a circle: for good, or until they come in again.
    pub(super) fn is_out(&self, seed: &str, record: &Record, id: &str) -> bool {
        let here = |id| self.rooms.get(seed).is_some_and(|room| room.present.contains(id));
        self.is_banned(record, id) || self.kicked(record, id).is_some_and(|at| self.came(seed, id) <= at && !here(id) && !here(self.same(id)))
    }

    /// Let in without paying: those who may sign the record, and those the owner lets in for nothing.
    fn is_exempt(&self, record: &Record, id: &str) -> bool {
        let comped = record.comped();
        [id, self.same(id)].iter().any(|id| record.can_sign(id) || comped.contains(id))
    }
    /// Until when they paid for the circle, in milliseconds; none where that was not looked up.
    fn paid_until(&self, seed: &str, id: &str) -> Option<i64> {
        let all = self.access.get(seed)?;
        let until = |id| all.get(id).map(|until| if *until == -1 { i64::MAX } else { until.saturating_mul(1000) });
        until(id).max(until(self.same(id)))
    }
    /// Those of some people whose time in a paid circle has to be looked up.
    pub(super) fn payers<'a>(&self, seed: &str, ids: impl Iterator<Item = &'a str>) -> Vec<String> {
        let Some(record) = self.held(seed).map(|circle| &circle.record) else { return vec![] };
        if record.terms().is_none_or(|terms| !terms.sells_access()) {
            return vec![];
        }
        ids.filter(|id| !self.is_exempt(record, id)).map(str::to_owned).collect()
    }

    /// Whether someone is in a circle, paid or not. They have to have been seen there in the open: the seed alone is what
    /// someone who was put out has too.
    pub(super) fn belongs(&self, seed: &str, id: &str) -> bool {
        let Some(record) = self.held(seed).map(|circle| &circle.record) else { return false };
        let ids = [id, self.same(id)];
        let known = id == self.my_id() || ids.iter().any(|id| record.can_sign(id) || self.people.get(seed).is_some_and(|it| it.knows(id)));
        let out = self.is_banned(record, id) || self.kicked(record, id).is_some_and(|at| self.came(seed, id) <= at);
        known && !out && !self.moves.contains_key(id)
    }
    /// Whether someone may be handed a circle's keys.
    pub(super) fn may_have_key(&self, seed: &str, id: &str, now: i64) -> bool {
        let paid = |record: &Record| {
            let sells = record.terms().is_some_and(|terms| terms.sells_access());
            self.is_exempt(record, id) || !record.terms_broken() && (!sells || self.paid_until(seed, id).is_some_and(|until| until > now))
        };
        self.belongs(seed, id) && self.held(seed).is_some_and(|circle| paid(&circle.record))
    }
    /// Only the keys made after this are handed to them: what was said while they were out is not theirs to read.
    pub(super) fn keys_after(&self, seed: &str, id: &str) -> i64 {
        let kicked = self.held(seed).and_then(|circle| self.kicked(&circle.record, id));
        kicked.map_or(0, |_| self.came(seed, id))
    }

    /// Whether the time ran out of someone who paid, and who has the newest key.
    pub(super) fn has_lapsed(&self, seed: &str, holders: &[String], made: i64, now: i64) -> bool {
        self.payers(seed, holders.iter().map(String::as_str))
            .iter()
            .any(|id| self.paid_until(seed, id).is_some_and(|until| until > made && until <= now))
    }

    fn known_in(&self, seed: &str, circle: Option<&Circle>, id: &str) -> bool {
        let part = |circle: &Circle| circle.record.can_sign(id) || circle.record.given.contains_key(id);
        circle.is_some_and(part) || self.people.get(seed).is_some_and(|people| people.knows(id))
    }

    /// Everyone a circle knows of.
    fn knows(&self, seed: &str, id: &str) -> bool {
        self.known_in(seed, self.held(seed), id)
    }

    pub(crate) fn people_loaded(&self) -> bool {
        self.begun
    }

    /// People known in any circle still on this device.
    pub(crate) fn knows_person(&self, id: &str) -> bool {
        id == self.my_id() || self.all.iter().any(|circle| self.known_in(&circle.seed, Some(circle), id))
    }
}

/// `from` says in a circle that they came in, at `at`.
pub(super) fn heard_joined(core: &mut Core, seed: &str, from: &str, name: &str, at: i64) {
    let now = core.now;
    let circles = &mut *core.circles;
    let Some(record) = circles.held(seed).map(|circle| &circle.record) else { return };
    let id = circles.same(from).to_owned();
    let is = |set: &dyn Fn(&str) -> bool| set(&id) || set(from);
    let (at, name) = (at.min(now + AHEAD), bare(name));
    let old = at <= circles.people.get(seed).and_then(|people| people.since).unwrap_or(now) || now.saturating_sub(at) > NEWS_FOR;
    let late = old && !is(&|id| record.kicked.contains_key(id));
    let counts = !is(&|id| id == circles.my_id() || record.banned.contains(id));
    let (some_kicked, owns) = (!record.kicked.is_empty(), id == record.owner_id);

    let last = &mut circles.people.entry(seed.into()).or_default().last_join;
    if at > last.get(&id).copied().unwrap_or(0) {
        note_time(last, &id, at);
        circles.fresh.of(seed, late).line |= some_kicked;
        circles.keep(Part::LastJoin, seed, late, now);
    }
    if !counts {
        return;
    }
    if !name.is_empty() {
        circles.remember(seed, [(&*id, name)], late, now);
    }
    if circles.people.get(seed).is_some_and(|people| people.joins.contains_key(&id)) {
        return;
    }
    if !late {
        circles.fresh.show_joins(seed);
    }
    circles.note(seed, vec![Note { news: CircleNews::Joined, id: id.clone(), name: name.into(), more: String::new(), at }], late, now);
    note_time(&mut circles.people.entry(seed.into()).or_default().joins, &id, at);
    circles.keep(Part::Joins, seed, late, now);
    if !old && !owns {
        circle_joined(core, seed, &id, name);
    }
}

/// Notes when someone came in, and forgets whoever came the longest ago where that is one too many.
fn note_time(all: &mut BTreeMap<String, i64>, id: &str, at: i64) {
    all.insert(id.into(), at);
    if all.len() > JOINS_KEPT {
        let oldest = all.iter().min_by_key(|(_, at)| **at).map(|(id, _)| id.clone());
        all.remove(&oldest.unwrap_or_default());
    }
}

/// Someone who may prove it goes on under another id in a circle.
pub(super) fn heard_was(core: &mut Core, seed: &str, old: &str, new: &str) {
    let circles = &mut *core.circles;
    let known = circles.people.get(seed).is_some_and(|people| people.seen.contains_key(old)) || circles.knows(seed, old);
    let room = circles.was.len() < WAS_KEPT || circles.was.contains_key(old);
    if known && room && !circles.moves.contains_key(old) {
        circles.goes_on_as(old, new);
    }
}

impl Circles {
    pub(super) fn goes_on_as(&mut self, old: &str, new: &str) {
        if old.is_empty() || new.is_empty() || old == new || self.was.get(old).is_some_and(|had| had == new) {
            return;
        }
        self.was.insert(old.into(), new.into());
        self.changed.insert(Part::Was);
        self.fresh.same = true;
        // Someone who was put out until they come back may be in again by that.
        for circle in self.all.iter().filter(|circle| !circle.record.kicked.is_empty()) {
            self.fresh.of(&circle.seed, false).line = true;
        }
        for (seed, people) in &mut self.people {
            if people.seen.remove(old).is_some() {
                self.changed.insert(Part::Seen);
                self.fresh.of(seed, false).people.insert(old.into());
            }
        }
    }
}

/// A move that both keys signed was heard in a circle that knows the old one.
pub(super) fn heard_moved(core: &mut Core, seed: &str, moved: &Move, statement: &Json) {
    if core.circles.knows(seed, &moved.old) {
        moves::hear(core, statement);
    }
}

/// All accounts that are known to have gone on under another key.
pub fn circles_moved(core: &mut Core, all: BTreeMap<String, Moved>) {
    core.circles.moves = all;
    fold(core);
    finish(core);
}

/// Has each circle follow the accounts that go on under another key: the new id takes the name and the roles of the old
/// one, which is put out.
pub(super) fn fold(core: &mut Core) {
    let circles = &mut *core.circles;
    let mut found = vec![];
    for (old, moved) in &circles.moves {
        let Some(now) = moved.now.as_ref().filter(|now| !moved.contested && *now != old) else { continue };
        for circle in &circles.all {
            let mark = format!("{}|{old}", circle.seed);
            if !circles.folded.contains(&mark) && !circles.folding.contains(&mark) && circles.knows(&circle.seed, old) {
                found.push((mark, circle.seed.clone(), old.clone(), now.clone()));
            }
        }
    }
    let time = core.now;
    for (mark, seed, old, now) in found {
        let circles = &mut *core.circles;
        if circles.name_of(&seed, &now).is_empty() {
            let name = circles.name_of(&seed, &old);
            circles.remember(&seed, [(&*now, &*name)], false, time);
        }
        circles.goes_on_as(&old, &now);
        circles.folding.insert(mark.clone());
        carry(core, &seed, &old, &now, move |core, done| {
            core.circles.folding.remove(&mark);
            if done {
                core.circles.folded.insert(mark);
                core.circles.changed.insert(Part::Folded);
            }
        });
    }
}

/// `then` has whether there is nothing more to do for them in this circle.
fn carry(core: &mut Core, seed: &str, old: &str, now: &str, then: impl FnOnce(&mut Core, bool) + Send + 'static) {
    let circles = &*core.circles;
    let (me, record) = (circles.my_id(), &circles.held(seed).expect("a circle that was just found").record);
    if old == record.owner_id {
        return then(core, false);
    }
    if record.signature.is_none() || !record.may_remove(me, old) {
        return then(core, true);
    }
    let signing: Vec<String> = record.roles_of(old).filter(|role| role.rights.signs()).map(|role| role.id.clone()).collect();
    let was_admin = record.is_admin(old) || !signing.is_empty();
    let ask = AdminAsk { seed: seed.into(), old: old.into(), now: now.into(), roles: signing };
    change(core, seed, Change::CarryRoles { from: old.into(), to: now.into() }, move |core, _| {
        let (seed, old) = (ask.seed.clone(), ask.old.clone());
        let ends = move |core: &mut Core, did| {
            let circles = &mut *core.circles;
            let owner = |circle: &Circle| circle.record.owner_id == circles.my_id() && !circle.record.is_admin(&ask.now);
            if did != CircleDid::Refused && was_admin && circles.held(&ask.seed).is_some_and(owner) && !circles.asks.contains(&ask) {
                circles.asks.push(ask);
                circles.asks_changed();
            }
            then(core, did != CircleDid::Refused);
        };
        // A record that has it already isn't signed and sent once more.
        if core.circles.held(&seed).is_some_and(|circle| circle.record.banned.contains(&old)) {
            return ends(core, CircleDid::Done);
        }
        change(core, &seed, Change::Ban(old), ends);
    });
}

impl Circles {
    fn asks_changed(&mut self) {
        self.changed.insert(Part::Asks);
        self.fresh.asks = true;
    }
    pub(super) fn drop_ask(&mut self, ask: &AdminAsk) {
        self.asks.retain(|one| one != ask);
        self.asks_changed();
    }
}

/// The owner makes someone an admin again who goes on under another key.
pub(super) fn make_admin_again(core: &mut Core, ask: AdminAsk, then: impl FnOnce(&mut Core, CircleDid) + Send + 'static) {
    let Some(record) = core.circles.held(&ask.seed).map(|circle| &circle.record) else { return then(core, CircleDid::Refused) };
    let had = record.given.get(&ask.now).into_iter().flatten().chain(&ask.roles);
    let roles: Vec<String> = had.filter(|id| record.roles.iter().any(|role| role.id == **id)).cloned().collect();
    let (seed, id) = (ask.seed.clone(), ask.now.clone());
    let trust = Change::Admin { id: id.clone(), on: true };
    let first = if ask.roles.is_empty() { trust.clone() } else { Change::RolesOf { id: id.clone(), roles } };
    change(core, &seed.clone(), first, move |core, did| {
        let is = |core: &Core| core.circles.held(&seed).is_some_and(|circle| circle.record.is_admin(&id));
        let end = move |core: &mut Core, did| {
            if did != CircleDid::Refused {
                core.circles.drop_ask(&ask);
            }
            then(core, did);
        };
        if did == CircleDid::Refused || is(core) { end(core, did) } else { change(core, &seed, trust, end) }
    });
}
