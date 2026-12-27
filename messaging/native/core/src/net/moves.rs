//! Who started over with new keys, as far as this device has heard: an account's old key signed that it goes on under
//! another.
//!
//! The first move heard for an account stands, for good. It is nobody any more, whatever it signs afterwards, and no move
//! may name it as new. A later one to another account makes it contested, since whoever copied its key may have signed
//! either: neither is taken for it until the person says which.
use crate::circles::{self, circles_moved};
use crate::files::hex;
use crate::json;
use crate::json::Json;
use crate::people::{self, outside::AccountKey, people_moved};
use crate::running::Core;
use crate::signed::{Move, MoveIs};
use crate::text::base64;
use crate::{calls, names, wire};
use std::collections::{BTreeMap, HashMap};

names! {
    /// What came of a move that was heard.
    pub enum MoveTook {
        /// The first for its account.
        First,
        /// To the same one as before.
        Repeat,
        Contested,
        /// It is no move, or one to an account that has moved itself.
        Refused,
    }
}

wire! {
    /// An account that moved.
    pub struct StartedOver {
        pub old: String,
        /// The first move, and then those to others in the order they were heard.
        pub claims: Vec<MoveIs>,
        /// When the first was heard, and the last that contests it; 0 where none does, or where that is not known.
        pub heard_at: i64,
        pub contested_at: i64,
        /// Where it went; none while it is contested.
        pub next: Option<String>,
        /// Who it is now, at the end of all its moves; none where one of them is contested. And with which key.
        pub now: Option<String>,
        pub key: Option<Vec<u8>>,
    }
    pub struct AllMoved {
        /// Whether these are all there are, and not only those that changed.
        pub whole: bool,
        pub moved: Vec<StartedOver>,
    }
}

calls! {
    turn {
        /// Begins with the moves that were kept.
        pub fn moves_begin(core: &mut Core) {
            let kept = Json::read(core.kept(KEPT));
            core.net.moves = Moves::read(kept.as_ref());
            tell_soon(core);
        }
        /// Moves were heard together, as JSON, from anywhere: each is known before anything is done about one. `old`: whose
        /// they are, where whoever passed them on said that. `checked`: when they were made has been looked at before, and
        /// may be ahead of the clock now.
        pub fn moves_heard(core: &mut Core, said: Vec<&str>, old: Option<&str>, checked: bool) -> Vec<MoveTook> {
            let by = if checked { i64::MAX } else { core.now };
            let took = said.into_iter().map(|said| Json::read(said).map_or(MoveTook::Refused, |said| take(core, &said, by, old))).collect();
            keep(core);
            took
        }
        /// The person says that `old` went to `to`, having compared a number with them. False where no such move was heard.
        pub fn move_chosen(core: &mut Core, old: &str, to: &str) -> bool {
            choose(core, old, to)
        }
    }
    feed {
        /// Everyone who moved.
        pub fn moved(core: &Core, first: bool) -> Option<AllMoved> {
            let moves = &core.net.moves;
            let whole = first || moves.whole;
            let moved: Vec<_> = moves.shown.iter().filter(|(_, new)| whole || *new).map(|(it, _)| it.clone()).collect();
            (whole || !moved.is_empty()).then_some(AllMoved { whole, moved })
        }
    }
}

const TOLD: &str = "net: who moved";
/// What they are kept under.
pub const KEPT: &str = "net_moves";

/// The most moves followed from one account to the next.
const HOPS: usize = 8;
/// How many others may be claimed for one account.
const CLAIMS: usize = 16;

pub(super) struct One {
    pub(super) claims: Vec<Move>,
    pub(super) heard_at: i64,
    pub(super) contested_at: i64,
    chosen: Option<String>,
}

#[derive(Default)]
pub struct Moves {
    /// In the order they were heard, and where each is.
    all: Vec<One>,
    at: HashMap<String, usize>,
    touched: bool,
    /// What the feed says of each, and whether that is new.
    shown: Vec<(StartedOver, bool)>,
    whole: bool,
}

impl Moves {
    /// Those that were kept, each checked again. One that was made ahead of the clock then may be good now.
    pub(super) fn read(kept: Option<&Json>) -> Self {
        let mut it = Self { touched: true, whole: true, ..Self::default() };
        let list = |name| kept.and_then(|kept| kept.get(name)?.list()).unwrap_or_default().iter();
        let said = |one: &Json| Some((Move::check(one.get("m")?, i64::MAX, None)?, one.get("at").and_then(Json::int).unwrap_or(0)));
        for (first, at) in list("first").filter_map(said) {
            if !it.at.contains_key(&first.old) {
                it.add(first, at);
            }
        }
        for (other, at) in list("others").filter_map(said) {
            if let Some(one) = it.at.get(&other.old).map(|at| &mut it.all[*at])
                && !one.has(&other.new)
            {
                one.contested_at = at;
                one.claims.push(other);
            }
        }
        for (old, new) in kept.and_then(|kept| kept.get("chosen")).map(Json::members).unwrap_or_default() {
            it.choose(old, new.str().unwrap_or_default());
        }
        it
    }

    pub(super) fn kept(&self) -> String {
        let one = |it: &Move, at: i64| json!({"m": it.to_json(), "at": at});
        let first: Vec<_> = self.all.iter().map(|it| one(&it.claims[0], it.heard_at)).collect();
        let others: Vec<_> = self.all.iter().flat_map(|it| it.claims[1..].iter().map(|other| one(other, it.contested_at))).collect();
        let chosen = self.all.iter().filter_map(|it| Some((it.claims[0].old.clone(), Json::from(it.chosen.as_deref()?))));
        json!({"first": first, "others": others, "chosen": json::Map(chosen.collect())}).to_string()
    }

    fn add(&mut self, first: Move, heard_at: i64) {
        self.at.insert(first.old.clone(), self.all.len());
        self.all.push(One { claims: vec![first], heard_at, contested_at: 0, chosen: None });
    }

    /// Whether this account moved, and is nobody any more.
    pub fn retired(&self, id: &str) -> bool {
        self.at.contains_key(id)
    }

    /// Has it that someone moved whose keys a test does not have.
    #[cfg(test)]
    pub fn went(&mut self, id: &str) {
        self.at.insert(id.into(), 0);
    }

    pub(super) fn heard(&mut self, now: i64, it: Move) -> MoveTook {
        if self.retired(&it.new) {
            return MoveTook::Refused;
        }
        let Some(at) = self.at.get(&it.old) else {
            self.add(it, now);
            self.touched = true;
            return MoveTook::First;
        };
        let one = &mut self.all[*at];
        if one.claims[0].new == it.new {
            return MoveTook::Repeat;
        }
        if !one.has(&it.new) && one.claims.len() < CLAIMS {
            one.contested_at = now;
            one.claims.push(it);
            self.touched = true;
        }
        MoveTook::Contested
    }

    pub(super) fn choose(&mut self, old: &str, new: &str) -> bool {
        let one = self.at.get(old).map(|at| &mut self.all[*at]).filter(|one| one.has(new));
        let chosen = one.map(|one| one.chosen = Some(new.into())).is_some();
        self.touched |= chosen;
        chosen
    }

    pub(super) fn of(&self, old: &str) -> Option<&One> {
        self.at.get(old).map(|at| &self.all[*at])
    }

    pub(super) fn next(&self, old: &str) -> Option<&Move> {
        self.of(old)?.next()
    }

    /// The last move of all that began with this one's.
    pub(super) fn last(&self, old: &str) -> Option<&Move> {
        let mut it = self.next(old)?;
        for _ in 0..HOPS {
            if !self.retired(&it.new) {
                return Some(it);
            }
            it = self.next(&it.new)?;
        }
        None
    }

    /// Has the feed see what changed.
    pub fn look(&mut self) {
        if !std::mem::take(&mut self.touched) {
            return;
        }
        let now = |one: &One| {
            let old = &one.claims[0].old;
            let last = self.last(old);
            StartedOver {
                old: old.clone(),
                claims: one.claims.iter().cloned().map(Into::into).collect(),
                heard_at: one.heard_at,
                contested_at: one.contested_at,
                next: one.next().map(|it| it.new.clone()),
                now: last.map(|it| it.new.clone()),
                key: last.map(|it| it.new_key.into()),
            }
        };
        let is_new = |at: usize, it: &StartedOver| self.shown.get(at).is_none_or(|(was, _)| was != it);
        self.shown = self.all.iter().map(now).enumerate().map(|(at, it)| (is_new(at, &it), it)).map(|(new, it)| (it, new)).collect();
    }

    pub fn settle(&mut self) {
        self.whole = false;
        self.shown.iter_mut().for_each(|(_, new)| *new = false);
    }
}

impl One {
    fn has(&self, new: &str) -> bool {
        self.claims.iter().any(|it| it.new == new)
    }

    /// The move that stands; none while it is contested.
    pub(super) fn next(&self) -> Option<&Move> {
        match &self.chosen {
            Some(new) => self.claims.iter().find(|it| it.new == *new),
            None => self.claims.first().filter(|_| self.claims.len() == 1),
        }
    }
}

/// Takes in a move, where it holds at the time `by`.
fn take(core: &mut Core, said: &Json, by: i64, old: Option<&str>) -> MoveTook {
    let now = core.now;
    Move::check(said, by, old).map_or(MoveTook::Refused, |it| core.net.moves.heard(now, it))
}

/// Takes in what was checked where it was heard, which may have been long after it was made.
pub fn hear(core: &mut Core, said: &Json) {
    heard(core, said, i64::MAX, None);
}

/// Takes one in like that. The keys, in hex, of the others who are said to go on for the same account, as long as the person
/// has not said which it is.
pub fn rivals(core: &mut Core, said: &Json) -> Vec<String> {
    hear(core, said);
    let (old, new) = (said.get_str("o").unwrap_or_default(), said.get_str("n").unwrap_or_default());
    let one = core.net.moves.of(old).filter(|one| one.next().is_none());
    let others = one.iter().flat_map(|one| &one.claims).filter(|other| other.new != new);
    others.map(|other| hex(&other.new_key)).collect()
}

/// The person says that `old` went to `new`, having compared a number with them. False where no such move was heard.
pub fn choose(core: &mut Core, old: &str, new: &str) -> bool {
    let chosen = core.net.moves.choose(old, new);
    keep(core);
    chosen
}

/// Has the friends and the circles go by who moved, in a moment: once however many were heard.
pub fn tell_soon(core: &mut Core) {
    core.later(TOLD, 0, tell);
}

fn tell(core: &mut Core) {
    let moves = &core.net.moves;
    let key = |it: &Move| AccountKey { id: it.new.clone(), key: base64::encode(&it.new_key) };
    let (mut friends, mut circles) = (Vec::new(), BTreeMap::new());
    for one in &moves.all {
        let (old, last, contested) = (&one.claims[0].old, moves.last(&one.claims[0].old), one.next().is_none());
        let claims = if contested { one.claims.iter().map(key).collect() } else { Vec::new() };
        friends.push(people::outside::Moved { old: old.clone(), to: last.map(key), claims });
        circles.insert(old.clone(), circles::Moved { now: last.map(|it| it.new.clone()), contested });
    }
    people_moved(core, friends);
    circles_moved(core, circles);
}

/// The same of one that a relay said.
pub fn heard(core: &mut Core, said: &Json, by: i64, old: Option<&str>) -> MoveTook {
    let took = take(core, said, by, old);
    keep(core);
    took
}

fn keep(core: &mut Core) {
    if core.net.moves.touched {
        let kept = core.net.moves.kept();
        core.keep(KEPT, kept);
        tell_soon(core);
    }
}
