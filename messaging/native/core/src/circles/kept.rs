//! What is kept of the circles from one run to the next, each thing under a name of its own as JSON. Every version of the
//! app reads and writes the same.
use super::engine::{AdminAsk, Circles, Invited, NOTES_KEPT, People};
use super::owner::OwnerMoves;
use super::record::Circle;
use super::welcome::Note;
use super::{relays, relays::Relays};
use crate::json;
use crate::json::{Json, Map};
use crate::running::Core;
use std::collections::{BTreeMap, BTreeSet};

/// Each of them, in the order in which they are written: who is known in a circle goes before the circles, and what
/// happened there before who has come, or a run that ends between the two would never tell of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Part {
    Seen,
    Was,
    LastJoin,
    Notes,
    Joins,
    Relays,
    Since,
    Joined,
    Left,
    Gone,
    Announce,
    Folded,
    Asks,
    OwnerMoves,
    Invites,
    All,
}

const NAMES: [&str; 16] = [
    "circles_seen",
    "circles_was",
    "circles_last_join",
    "circles_system",
    "circles_joins",
    "circle_relays",
    "circles_joined_at",
    "circles_joined",
    "circles_left_at",
    "circles_gone",
    "circles_announce",
    "circles_moves_done",
    "circles_admin_asks",
    "circles_owner_moves",
    "circle_invites",
    "circles",
];

impl Part {
    pub fn name(self) -> &'static str {
        NAMES[self as usize]
    }
}

fn entries(kept: &Json) -> impl Iterator<Item = (&String, &Json)> {
    kept.members().iter().map(|(key, one)| (key, one))
}
fn each<T>(kept: &Json, read: impl Fn(&Json) -> Option<T>) -> impl Iterator<Item = T> {
    kept.list().unwrap_or_default().iter().filter_map(read)
}
fn text(j: &Json) -> Option<String> {
    j.str().map(str::to_owned)
}
fn times(kept: &Json) -> BTreeMap<String, i64> {
    entries(kept).filter_map(|(key, at)| Some((key.clone(), at.int()?))).collect()
}
fn texts(kept: &Json) -> BTreeMap<String, String> {
    entries(kept).filter_map(|(key, one)| Some((key.clone(), text(one)?))).collect()
}

fn map<'a, T: Into<Json>>(all: impl IntoIterator<Item = (&'a String, T)>) -> Json {
    Map(all.into_iter().map(|(key, one)| (key.clone(), one.into())).collect()).into()
}
fn list<T: Into<Json>>(all: impl IntoIterator<Item = T>) -> Json {
    all.into_iter().map(Into::into).collect::<Vec<Json>>().into()
}

impl Circles {
    /// The circles as they were kept.
    pub(super) fn kept(core: &Core) -> Self {
        let now = core.now;
        let kept = |part: Part| Json::read(core.kept(part.name())).unwrap_or(Json::Null);
        let mut circles = Self {
            all: each(&kept(Part::All), Circle::read).collect(),
            was: texts(&kept(Part::Was)),
            left: times(&kept(Part::Left)).into_iter().filter(|(_, at)| *at > i64::MIN).collect(),
            gone: each(&kept(Part::Gone), text).collect(),
            joined: times(&kept(Part::Joined)),
            announce: each(&kept(Part::Announce), text).collect(),
            folded: each(&kept(Part::Folded), text).collect(),
            asks: each(&kept(Part::Asks), AdminAsk::read).collect(),
            owner_moves: entries(&kept(Part::OwnerMoves)).map(|(seed, one)| (seed.clone(), OwnerMoves::read(one))).collect(),
            ..Self::default()
        };
        let mut people = |part: Part, put: &dyn Fn(&mut People, &Json)| {
            entries(&kept(part)).for_each(|(seed, one)| put(circles.people.entry(seed.clone()).or_default(), one));
        };
        people(Part::Seen, &|it, one| it.seen = texts(one));
        people(Part::LastJoin, &|it, one| it.last_join = times(one));
        people(Part::Joins, &|it, one| it.joins = times(one));
        people(Part::Notes, &|it, one| it.notes = each(one, Note::read).take(NOTES_KEPT).collect());
        people(Part::Since, &|it, one| it.since = one.int());

        let known = |people: &People| !people.seen.is_empty();
        circles.gathered = circles.people.iter().filter(|(_, it)| known(it)).map(|(seed, _)| seed.clone()).collect();
        circles.invites = each(&kept(Part::Invites), Invited::read).filter(|it| circles.held(&it.circle.seed).is_none()).collect();
        let words = kept(Part::Relays);
        for circle in &circles.all {
            // Read anew, so that nothing is taken that would not be taken today.
            let mut all = Relays::new();
            for word in words.get(&circle.seed).and_then(Json::list).unwrap_or_default() {
                relays::hear(&mut all, circle, word, now, |_| String::new());
            }
            circles.relays.insert(circle.seed.clone(), all);
            let since = &mut circles.people.entry(circle.seed.clone()).or_default().since;
            if since.is_none() {
                *since = Some(now);
                circles.changed.insert(Part::Since);
            }
        }
        // Left by a version that did not note when: before anything that comes now.
        for seed in &circles.gone {
            if !circles.left.contains_key(seed) {
                circles.left.insert(seed.clone(), -now);
                circles.changed.insert(Part::Left);
            }
        }
        circles
    }

    /// One part as it is kept.
    pub(super) fn written(&self, part: Part) -> String {
        let people = |of: &dyn Fn(&People) -> Option<Json>| map(self.people.iter().filter_map(|(seed, it)| Some((seed, of(it)?))));
        let some = |empty: bool, it: Json| (!empty).then_some(it);
        let times = |all: &BTreeMap<String, i64>| map(all.iter().map(|(key, at)| (key, *at)));
        let texts = |all: &BTreeMap<String, String>| map(all.iter().map(|(key, one)| (key, one.as_str())));
        let set = |all: &BTreeSet<String>| list(all.iter().map(String::as_str));
        let it = match part {
            Part::Seen => people(&|it| some(it.seen.is_empty(), texts(&it.seen))),
            Part::Was => texts(&self.was),
            Part::LastJoin => people(&|it| some(it.last_join.is_empty(), times(&it.last_join))),
            Part::Notes => people(&|it| some(it.notes.is_empty(), list(it.notes.iter().map(Note::write)))),
            Part::Joins => people(&|it| some(it.joins.is_empty(), times(&it.joins))),
            Part::Relays => map(self.relays.iter().filter(|(_, all)| !all.is_empty()).map(|(seed, all)| (seed, list(relays::said(all).cloned())))),
            Part::Since => people(&|it| it.since.map(Json::Int)),
            Part::Joined => times(&self.joined),
            Part::Left => times(&self.left),
            Part::Gone => list(self.gone.iter().map(String::as_str)),
            Part::Announce => set(&self.announce),
            Part::Folded => set(&self.folded),
            Part::Asks => list(self.asks.iter().map(AdminAsk::write)),
            Part::OwnerMoves => map(self.owner_moves.iter().map(|(seed, one)| (seed, one.write()))),
            Part::Invites => list(self.invites.iter().map(Invited::write)),
            Part::All => list(self.all.iter().map(Circle::write)),
        };
        it.to_string()
    }
}

impl AdminAsk {
    fn read(j: &Json) -> Option<Self> {
        let of = |key| text(j.get(key)?);
        Some(Self { seed: of("s")?, old: of("o")?, now: of("n")?, roles: j.get("r").into_iter().flat_map(|it| each(it, text)).collect() })
    }
    fn write(&self) -> Json {
        let mut all = json!({"s": self.seed.as_str(), "o": self.old.as_str(), "n": self.now.as_str()});
        if let (Json::Map(all), false) = (&mut all, self.roles.is_empty()) {
            all.set("r", list(self.roles.iter().map(String::as_str)));
        }
        all
    }
}

impl Invited {
    fn read(j: &Json) -> Option<Self> {
        let on = |key| j.get(key).and_then(Json::int) == Some(1);
        let from = j.get("f").and_then(text).unwrap_or_default();
        let at = j.get("at").and_then(Json::int).unwrap_or(0);
        Some(Self { circle: Circle::read(j.get("c")?)?, from, at, later: on("l"), by_link: on("k"), fresh: false })
    }
    fn write(&self) -> Json {
        let mut all = json!({"c": self.circle.write(), "f": self.from.as_str(), "at": self.at});
        if let Json::Map(all) = &mut all {
            [("l", self.later), ("k", self.by_link)].iter().filter(|(_, on)| *on).for_each(|(key, _)| all.set(key, 1));
        }
        all
    }
}
