//! A relay answers in batches, about the ids and usernames it was asked about.
use super::outside;
use crate::account::profile::lookups::Badges;
use crate::json::Json;
use crate::running::Core;
use crate::text::fold;
use crate::wire;
use std::collections::{BTreeMap, HashMap, HashSet};

pub const KEYS: [&str; 4] = ["me_special", "me_packs", "me_owned", "me_showcase"];
const ORDER: [&str; 6] = ["team", "founder", "bughunter", "alpha", "helper", "supporter"];
const MOST: usize = 4096;

wire! {
    pub struct BadgeFace {
        pub id: String,
        pub username: String,
    }
    pub struct BadgeChanges {
        pub replace: bool,
        pub rows: Vec<FaceBadges>,
    }
    pub struct FaceBadges {
        pub face: BadgeFace,
        pub verified: Option<bool>,
        pub badges: Vec<String>,
        pub shown: Option<String>,
    }
    pub struct ProfileHeld {
        pub special: Vec<String>,
        pub showcase: Option<String>,
        pub shown: Option<String>,
        pub packs: Vec<String>,
        pub owned: Vec<String>,
        pub held: Vec<String>,
    }
}

type RankedBadges = (Vec<String>, Option<String>);

#[derive(Default)]
pub struct Book {
    numbers: Badges,
    extras: [HashMap<String, RankedBadges>; 2],
    faces: BTreeMap<(String, String), FaceBadges>,
    changed: Vec<(String, String)>,
    cleared: bool,
}

fn ranked(all: &[String], chosen: Option<&String>) -> RankedBadges {
    let badges: Vec<String> = ORDER.into_iter().filter(|id| all.iter().any(|it| it == id)).map(Into::into).collect();
    let shown = chosen.filter(|it| badges.contains(it)).or_else(|| badges.first()).cloned();
    (badges, shown)
}

impl Book {
    pub fn settle(&mut self) {
        self.changed.clear();
        self.cleared = false
    }
    pub fn fresh() -> Self {
        Self { cleared: true, ..Self::default() }
    }
    pub fn shown(&self, first: bool) -> Option<BadgeChanges> {
        if first || self.cleared {
            return Some(BadgeChanges { replace: true, rows: self.faces.values().cloned().collect() });
        }
        (!self.changed.is_empty())
            .then(|| BadgeChanges { replace: false, rows: self.changed.iter().filter_map(|key| self.faces.get(key).cloned()).collect() })
    }
    fn show(&mut self, face: BadgeFace, now: i64) {
        let id = &face.id;
        let username: String = fold(&face.username).collect();
        let verified = self.numbers.of(id, &username, now);
        let both = [self.extras[0].get(id), self.extras[1].get(&username)];
        let all: Vec<_> = both.iter().flatten().flat_map(|it| it.0.iter().cloned()).collect();
        let (badges, shown) = ranked(&all, both.iter().flatten().find_map(|it| it.1.as_ref()));
        let key = (id.clone(), face.username.clone());
        let next = FaceBadges { face, verified, badges, shown };
        if self.faces.get(&key) != Some(&next) {
            if self.faces.len() >= MOST && !self.faces.contains_key(&key) {
                self.faces.clear();
                self.cleared = true
            }
            self.changed.push(key.clone());
            self.faces.insert(key, next);
        }
    }
}
pub fn want(core: &mut Core, faces: Vec<BadgeFace>) {
    for face in faces.into_iter().take(MOST) {
        core.own_profile.badges.show(face, core.now)
    }
    ask(core);
}
fn ask(core: &mut Core) {
    if let Some(what) = core.own_profile.badges.numbers.ask() {
        outside::ask_badges(core, what)
    }
}
pub fn heard(core: &mut Core, said: Option<&Json>) {
    let book = &mut core.own_profile.badges;
    let Some(requested) = book.numbers.requested().cloned() else { return };
    book.numbers.heard(said, core.now);
    let Some(answer) = said else { return };
    for (n, keys) in requested.iter().enumerate() {
        let field = |name| {
            answer
                .get(name)
                .map(Json::members)
                .unwrap_or_default()
                .iter()
                .map(|(key, value)| (fold(key).collect::<String>(), value))
                .collect::<HashMap<_, _>>()
        };
        let special = field(["special", "specialNames"][n]);
        let shown = field(["show", "showNames"][n]);
        let known = &mut book.extras[n];
        if known.len() + keys.len() > MOST {
            known.clear()
        }
        for key in keys {
            let index = fold(key).collect::<String>();
            let all = special.get(&index).and_then(|it| it.list()).unwrap_or_default();
            let badges = ORDER.into_iter().filter(|id| all.iter().any(|it| it.str() == Some(id))).map(Into::into).collect();
            let chosen = shown.get(&index).and_then(|it| it.str()).map(Into::into);
            known.insert(key.clone(), (badges, chosen));
        }
    }
    let changed: Vec<_> = book
        .faces
        .values()
        .filter(|it| requested[0].contains(&it.face.id) || requested[1].contains(&fold(&it.face.username).collect()))
        .map(|it| it.face.clone())
        .collect();
    for face in changed {
        book.show(face, core.now)
    }
    ask(core)
}

fn kept(core: &Core, key: &str) -> Vec<String> {
    core.kept(key).split(',').filter(|it| !it.is_empty()).map(Into::into).collect()
}
fn unique(mut first: Vec<String>, second: Vec<String>) -> Vec<String> {
    first.extend(second);
    let mut had = HashSet::new();
    first.retain(|it| had.insert(it.clone()));
    first
}
pub fn held(core: &Core) -> ProfileHeld {
    let special = kept(core, "me_special");
    let packs = unique(special.clone(), kept(core, "me_packs"));
    let owned = kept(core, "me_owned");
    let held = unique(packs.clone(), owned.clone());
    let showcase = Some(core.kept("me_showcase")).filter(|it| !it.is_empty()).map(Into::into);
    let (special, shown) = ranked(&special, showcase.as_ref());
    ProfileHeld { special, showcase, shown, packs, owned, held }
}

pub fn holdings(core: &mut Core, said: &Json) {
    let list = |name| said.get(name).and_then(Json::list).map(|all| all.iter().filter_map(Json::str).collect::<Vec<_>>());
    if let Some(all) = list("owned") {
        core.keep("me_owned", all.join(","))
    }
    if let Some(all) = list("special") {
        core.keep("me_special", all.join(","));
        core.keep("me_showcase", said.get_text("show").unwrap_or_default());
    }
    if let Some(all) = list("packs") {
        let more = all
            .into_iter()
            .filter(|it| (1..=32).contains(&it.len()) && it.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-'));
        let packs = unique(kept(core, "me_packs"), more.map(Into::into).collect());
        core.keep("me_packs", packs.join(","))
    }
    core.own_profile.holdings_changed = true;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_to_one_face_does_not_evict_other_faces() {
        let mut book = Book::fresh();
        let face = |n: usize| BadgeFace { id: n.to_string(), username: String::new() };
        for n in 0..MOST {
            book.show(face(n), 0)
        }
        assert_eq!(book.shown(false).unwrap().rows.len(), MOST);
        book.settle();
        book.extras[0].insert("0".into(), (vec!["alpha".into()], None));
        book.show(face(0), 0);
        let one = book.shown(false).unwrap();
        assert!(!one.replace);
        assert_eq!(one.rows.len(), 1);
        book.show(face(MOST), 0);
        let next = book.shown(false).unwrap();
        assert!(next.replace);
        assert_eq!(next.rows.len(), 1);
    }
}
