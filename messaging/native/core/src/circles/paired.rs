//! The circles on the account's other devices, and on the phone or the computer this one is paired with: what each says
//! of those it is in and those it left, and what is said back.
use super::engine::{Circles, changed, drop_circle, leave, put, tell_pair};
use super::kept::Part;
use super::owner::merged;
use super::record::{Circle, Record, hue_of_seed, words};
use crate::crypto::is_key;
use crate::files::is_hex;
use crate::json;
use crate::json::Json;
use crate::running::Core;
use std::collections::BTreeMap;

/// What another device of the account says of the circles that were left, and of those it is in, each with when.
pub(super) fn take_standings(core: &mut Core, left: Vec<(String, i64)>, held: Vec<(Circle, i64)>) {
    let now = core.now;
    for (seed, at) in left {
        let circles = &mut *core.circles;
        let here = circles.held(&seed).is_some();
        if here && circles.joined_at(&seed) > at {
            continue;
        }
        if !circles.left_since(&seed, at) {
            circles.mark_gone(&seed, Some(at), true, now);
        }
        circles.answered(&seed);
        if here {
            drop_circle(core, &seed, false);
        }
    }
    let mut added = false;
    for (circle, at) in held {
        let circles = &mut *core.circles;
        if circles.left_since(&circle.seed, at) {
            continue;
        }
        circles.unmark_gone(&circle.seed);
        if at > circles.joined_at(&circle.seed) {
            circles.joined.insert(circle.seed.clone(), at);
            circles.changed.insert(Part::Joined);
        }
        if circles.held(&circle.seed).is_none() {
            circles.answered(&circle.seed);
            circles.add(circle, now);
            added = true;
        }
    }
    if added {
        changed(core);
    }
}

/// The circles another device of the account has, taken in where they are news and were not left here. How many are new.
pub(super) fn take_all(core: &mut Core, all: Vec<Circle>) -> u32 {
    let mut added = 0;
    for circle in all {
        if core.circles.gone.contains(&circle.seed) {
            continue;
        }
        added += u32::from(take_one(core, circle));
    }
    if added > 0 {
        changed(core);
    }
    added
}
/// Whether it is new here.
fn take_one(core: &mut Core, circle: Circle) -> bool {
    core.circles.answered(&circle.seed);
    if core.circles.held(&circle.seed).is_none() {
        let now = core.now;
        core.circles.add(circle, now);
        return true;
    }
    if let Some(next) = merged(core, &circle.seed.clone(), circle.record) {
        put(core, next);
    }
    false
}

/// What the paired computer says of one circle: that it made or changed it, joined it, or left it; and what it is
/// answered. One that was left here is not taken.
pub(super) fn pair_says(core: &mut Core, what: &Json) -> Json {
    let op = what.get_str("op").unwrap_or_default();
    let now = core.now;
    if op == "circle-forget" {
        let Some(seed) = what.get_str("s") else { return json!({"ok": true}) };
        if core.circles.held(seed).is_some() {
            leave(core, seed);
        } else {
            core.circles.mark_gone(seed, None, true, now);
            core.circles.answered(seed);
        }
        return json!({"ok": true});
    }
    let Some(circle) = what.get("c").and_then(Circle::read) else { return json!({"ok": false}) };
    if op == "circle-join" {
        core.circles.unmark_gone(&circle.seed);
    }
    if core.circles.gone.contains(&circle.seed) {
        return json!({"ok": false, "gone": true});
    }
    if take_one(core, Circle { mine: true, ..circle }) {
        changed(core);
    }
    json!({"ok": true})
}

/// All that the paired phone has: the circles, and those that were left. What it lacks, or has an older record of, goes
/// back to it.
pub(super) fn pair_has(core: &mut Core, said: &Json) {
    let now = core.now;
    let all = circles(said.get("circles"));
    let gone = said.get("circles_gone").and_then(Json::list).unwrap_or_default().iter().filter_map(Json::str);
    for seed in gone {
        let circles = &mut *core.circles;
        if !circles.gone.iter().any(|one| one == seed) {
            circles.mark_gone(seed, None, false, now);
        }
        circles.answered(seed);
        drop_circle(core, seed, false);
    }
    let number = |circle: &Circle| (circle.record.list, circle.record.version);
    let theirs: BTreeMap<_, _> = all.iter().map(|circle| (circle.seed.clone(), number(circle))).collect();
    let mut added = false;
    for circle in all {
        core.circles.unmark_gone(&circle.seed);
        added |= take_one(core, circle);
    }
    if added {
        changed(core);
    }
    let newer = |circle: &&Circle| theirs.get(&circle.seed).is_none_or(|theirs| number(circle) > *theirs);
    let back: Vec<String> = core.circles.all.iter().filter(newer).map(|circle| circle.seed.clone()).collect();
    back.iter().for_each(|seed| tell_pair(core, seed));
}

/// Circles in a list as JSON; what is none is passed over.
pub(super) fn circles(all: Option<&Json>) -> Vec<Circle> {
    all.and_then(Json::list).unwrap_or_default().iter().filter_map(Circle::read).collect()
}

impl Circles {
    /// All there is to tell the paired computer of circles.
    pub(super) fn for_pair(&self) -> Json {
        json!({"circles": self.all.iter().map(Circle::write).collect::<Vec<_>>(), "circles_gone": self.gone.clone()})
    }

    /// The invite to a circle, as it goes to a friend. `by`: the name the person goes by.
    pub(super) fn invite_to(&self, seed: &str, by: &str) -> Option<Json> {
        let Circle { owner, record, .. } = self.held(seed)?;
        Some(json!({"t": "circle", "s": seed, "o": owner.as_str(), "n": record.name.as_str(), "m": record.write(), "by": by}))
    }
}

/// The circle in an invite a friend sent. A record its owner did not sign is left out, and comes from the circle's room.
pub(super) fn invited(body: &Json) -> Option<Circle> {
    let text = |key| body.get_str(key);
    let seed = text("s").filter(|seed| text("t") == Some("circle") && is_hex(seed, 64))?;
    let owner = text("o").filter(|owner| is_key(owner)).unwrap_or_default();
    let record = body.get("m").and_then(Record::read);
    let name = words(body.get("n").cloned(), usize::MAX).or_else(|| Some(record.as_ref()?.name.clone()));
    let blank = || Record::blank(owner, name.as_deref().unwrap_or("Circle"), hue_of_seed(seed));
    let record = record.filter(|record| record.owner == owner && record.trusted_for(owner)).unwrap_or_else(blank);
    Some(Circle { seed: seed.into(), owner: owner.into(), record, mine: false })
}
