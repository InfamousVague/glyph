//! Who may do what in a circle. Its owner may do everything. An admin, made one by the owner's signature, may sign a
//! changed record. All else comes from what everyone may do, from the roles a person has, and from what one space says
//! of either.
use super::record::{HUES, Record, Space, SpaceKind};
use crate::json::{Json, Map};
use crate::text::units;
use crate::{json, names};
use std::collections::BTreeMap;

names! {
    /// What can be allowed in a circle.
    pub enum CircleRight { Circle, Spaces, Roles, Invite, Write, Voice, Files, Claude, Codex, Delegate }
}

/// Each right's letter in a record, in the order of the rights.
const LETTERS: &str = "csriwvfaxd";

/// What a space's exceptions call everyone.
pub const EVERYONE: &str = "@";

pub(crate) const MOST_ROLES: usize = 30;

/// Some of the rights.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rights(u16);

impl Rights {
    pub const ALL: Self = Self(0b11_1111_1111);
    /// What changes the record itself, so that only who may sign one can have it.
    pub const SIGNING: Self = Self(0b111);

    pub fn of(some: &[CircleRight]) -> Self {
        Self(some.iter().fold(0, |all, &one| all | 1 << one as u16))
    }
    /// What there is to allow in a space of this kind.
    pub fn in_space(kind: SpaceKind) -> Self {
        let own = if matches!(kind, SpaceKind::Text | SpaceKind::Files) { CircleRight::Files } else { CircleRight::Voice };
        Self::of(&[own, CircleRight::Write, CircleRight::Invite, CircleRight::Claude, CircleRight::Codex, CircleRight::Delegate])
    }
    /// Each as one bit, by its place in [`CircleRight`].
    pub fn bits(self) -> u32 {
        self.0.into()
    }
    pub fn of_bits(bits: u32) -> Self {
        Self(bits as u16 & Self::ALL.0)
    }
    pub fn has(self, one: CircleRight) -> bool {
        self.0 >> one as u16 & 1 == 1
    }
    pub fn and(self, more: Self) -> Self {
        Self(self.0 | more.0)
    }
    pub fn but(self, less: Self) -> Self {
        Self(self.0 & !less.0)
    }
    pub fn within(self, other: Self) -> bool {
        self.but(other) == Self::default()
    }
    pub fn signs(self) -> bool {
        self != self.but(Self::SIGNING)
    }
    pub(crate) fn only(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }

    pub fn letters(self) -> String {
        LETTERS.chars().zip(CircleRight::ALL).filter(|&(_, &one)| self.has(one)).map(|(letter, _)| letter).collect()
    }
    /// Those whose letters are in `letters`. A letter of a later version's is passed over.
    pub fn read(letters: &str) -> Self {
        Self(LETTERS.chars().enumerate().filter(|&(_, letter)| letters.contains(letter)).fold(0, |all, (i, _)| all | 1 << i))
    }
    pub(crate) fn list(self) -> Json {
        self.letters().chars().map(|letter| letter.to_string()).collect::<Vec<_>>().into()
    }
    fn read_list(list: &[Json]) -> Self {
        let one = |j: &Json| j.str().filter(|word| word.len() == 1).map_or(Self::default(), Self::read);
        list.iter().map(one).fold(Self::default(), Self::and)
    }
}

/// What a space allows and refuses one role, or everyone, whatever the circle says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Exception {
    pub allow: Rights,
    pub deny: Rights,
}

impl Exception {
    fn read(text: &str) -> Self {
        let (allow, deny) = text.split_once('/').unwrap_or_default();
        let deny = Rights::read(deny);
        Self { allow: Rights::read(allow).but(deny), deny }
    }
    pub(crate) fn write(self) -> String {
        format!("{}/{}", self.allow.letters(), self.deny.letters())
    }
    /// What it says of one right: allowed, refused, or nothing.
    pub fn of(self, one: CircleRight) -> Option<bool> {
        if self.deny.has(one) { Some(false) } else { self.allow.has(one).then_some(true) }
    }
    pub(super) fn with(self, one: CircleRight, state: Option<bool>) -> Self {
        let one = Rights::of(&[one]);
        let given = |yes| if state == Some(yes) { one } else { Rights::default() };
        Self { allow: self.allow.but(one).and(given(true)), deny: self.deny.but(one).and(given(false)) }
    }
}

/// What each space excepts: by the space's seed, then by the role's id or [`EVERYONE`].
pub type Exceptions = BTreeMap<String, BTreeMap<String, Exception>>;

/// Rights under a name. The first in a circle's list is the highest.
#[derive(Clone, Debug, PartialEq)]
pub struct Role {
    pub id: String,
    pub name: String,
    /// A circle's colour, or `none`.
    pub hue: String,
    pub rights: Rights,
}

impl Role {
    pub fn read(j: &Json) -> Option<Self> {
        let name = j.get("n")?.text()?;
        let name = units::trim(&name);
        (1..=40).contains(&units::length(name)).then_some(())?;
        let hue = j.get("h").and_then(Json::str).filter(|hue| HUES.contains(hue) || *hue == "none");
        Some(Self {
            id: j.get("id")?.str()?.into(),
            name: name.into(),
            hue: hue.unwrap_or("blue").into(),
            rights: Rights::read_list(j.get("p").and_then(Json::list).unwrap_or_default()),
        })
    }
    pub fn write(&self) -> Json {
        json!({"id": self.id.as_str(), "n": self.name.as_str(), "h": self.hue.as_str(), "p": self.rights.list()})
    }
}

pub(super) fn roles(rest: &Map) -> Vec<Role> {
    let mut all: Vec<Role> = vec![];
    for role in rest.get("ro").and_then(Json::list).unwrap_or_default().iter().take(MOST_ROLES).filter_map(Role::read) {
        if all.iter().all(|had| had.id != role.id) {
            all.push(role);
        }
    }
    all
}

/// Who has which roles, of those there are.
pub(super) fn given(rest: &Map, roles: &[Role]) -> BTreeMap<String, Vec<String>> {
    let known = |j: &Json| j.str().filter(|id| roles.iter().any(|role| role.id == *id)).map(str::to_owned);
    let all = rest.get("ra").into_iter().flat_map(Json::members);
    let read = all.map(|(id, roles)| (id.clone(), roles.list().unwrap_or_default().iter().filter_map(known).collect()));
    read.filter(|(_, roles): &(_, Vec<_>)| !roles.is_empty()).collect()
}

pub(super) fn exceptions(rest: &Map, roles: &[Role]) -> Exceptions {
    let known = |id: &str| id == EVERYONE || roles.iter().any(|role| role.id == id);
    let of = |per: &Map| -> BTreeMap<_, _> {
        let all = per.0.iter().map(|(id, one)| (id.clone(), Exception::read(one.str().unwrap_or_default())));
        all.filter(|(id, one)| known(id) && *one != Exception::default()).collect()
    };
    let all = rest.get("po").into_iter().flat_map(Json::members);
    all.filter_map(|(seed, per)| Some((seed.clone(), of(per.map()?)))).filter(|(_, per)| !per.is_empty()).collect()
}

impl Record {
    /// What everyone in it may do.
    pub fn everyone(&self) -> Rights {
        self.rest.get("re").and_then(Json::list).map_or(Rights::ALL.but(Rights::SIGNING), Rights::read_list)
    }

    /// Someone's roles, the highest first.
    pub fn roles_of(&self, id: &str) -> impl Iterator<Item = &Role> {
        let mine = self.given.get(id).map_or(&[][..], Vec::as_slice);
        self.roles.iter().filter(|role| mine.contains(&role.id))
    }

    /// What someone may do in the circle.
    pub fn rights_of(&self, id: &str) -> Rights {
        if id.is_empty() || self.banned.contains(id) {
            return Rights::default();
        }
        let admin = self.is_admin(id);
        if id == self.owner_id || admin && self.roles_of(id).next().is_none() {
            return Rights::ALL;
        }
        let all = self.roles_of(id).fold(self.everyone(), |all, role| all.and(role.rights));
        if admin { all } else { all.but(Rights::SIGNING) }
    }

    /// What someone may do in one space. Nothing a space says holds an admin.
    pub fn rights_in(&self, id: &str, seed: &str) -> Rights {
        let mut all = self.rights_of(id);
        let Some(space) = self.space(seed).filter(|_| !(id.is_empty() || self.banned.contains(id) || self.can_sign(id))) else { return all };
        if let Some(said) = self.exceptions.get(seed) {
            let open = Rights::in_space(space.kind);
            let mut put = |one: Exception| all = all.but(one.deny.only(open)).and(one.allow.only(open));
            put(said.get(EVERYONE).copied().unwrap_or_default());
            // Where one of their roles is allowed what another is refused, it is allowed.
            let mine = self.roles_of(id).filter_map(|role| said.get(&role.id));
            put(mine.fold(Exception::default(), |a, b| Exception { allow: a.allow.and(b.allow), deny: a.deny.and(b.deny) }));
        }
        all = all.and(self.direct(id, space));
        if space.admins_only() { all.but(Rights::of(&[CircleRight::Voice])) } else { all }
    }

    pub fn may(&self, id: &str, space: Option<&str>, right: CircleRight) -> bool {
        space.map_or_else(|| self.rights_of(id), |seed| self.rights_in(id, seed)).has(right)
    }

    /// What someone was given in one space by name. A blend has none: whose admins would have given it?
    pub fn direct(&self, id: &str, space: &Space) -> Rights {
        let letters = self.rest.get("mg1").and_then(|all| all.get(&space.seed)?.get(id)?.str()).unwrap_or_default();
        if letters.is_empty() || space.is_blend() { Rights::default() } else { Rights::read(letters).only(Rights::in_space(space.kind)) }
    }

    /// Where someone stands, the highest the least: the owner, an admin with no role, then by the highest role.
    pub fn rank(&self, id: &str) -> i32 {
        if !id.is_empty() && id == self.owner_id {
            return -2;
        }
        let mine = self.roles_of(id).next().and_then(|mine| self.roles.iter().position(|role| role.id == mine.id));
        mine.map_or_else(|| if self.is_admin(id) { -1 } else { self.roles.len() as i32 }, |at| at as i32)
    }

    /// Whether `actor` may change a role and give it: one below their own, or one that is not there yet.
    pub fn may_manage(&self, actor: &str, role: &str) -> bool {
        let below = || self.roles.iter().position(|one| one.id == role).is_none_or(|at| self.rank(actor) < at as i32);
        !actor.is_empty() && (actor == self.owner_id || self.rights_of(actor).has(CircleRight::Roles) && below())
    }

    /// Whether `by` may put `id` out. The owner puts out an admin, and nobody the owner.
    pub fn may_remove(&self, by: &str, id: &str) -> bool {
        if id.is_empty() || by == id || id == self.owner_id || !self.can_sign(by) {
            return false;
        }
        by == self.owner_id || !self.is_admin(id) && self.rank(by) < self.rank(id)
    }

    /// Whether `actor` may change what `member` may do. That they are here at all, only the caller knows.
    pub fn may_edit(&self, actor: &str, member: &str) -> bool {
        let others = !member.is_empty() && member != actor && member != self.owner_id && !self.banned.contains(member);
        others && self.rights_of(actor).has(CircleRight::Roles) && self.rank(actor) < self.rank(member)
    }

    /// The same for the short menu beside a name, which never touches the owner's trust.
    pub fn may_edit_quickly(&self, actor: &str, member: &str) -> bool {
        self.may_edit(actor, member) && !self.can_sign(member) && !self.roles_of(member).any(|role| role.rights.signs())
    }

    pub fn holders(&self, role: &str) -> usize {
        self.given.values().filter(|roles| roles.iter().any(|one| one == role)).count()
    }

    /// The colour of someone's name: that of their highest role with one.
    pub fn hue_of(&self, id: &str) -> Option<&str> {
        self.roles_of(id).map(|role| role.hue.as_str()).find(|hue| *hue != "none")
    }
}
