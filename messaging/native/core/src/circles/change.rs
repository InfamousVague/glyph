//! Every change the app makes to a circle's record, and the way of one to a signed record.
//!
//! A change says only what is to be different, and is made to the newest record held, so two people who change two things
//! at once lose nothing of either's but the later. Private keys are not handed in: a [`Draft`] gives out what there is to
//! sign, piece by piece, for a change to the list of admins needs the owner's word for each of them and for the list too.
use super::blend::Host;
use super::links::Invite;
use super::pay::Terms;
use super::record::{
    Circle, HUES, LONGEST_BANNER, LONGEST_PICTURE, MOST_GROUPINGS, Record, Space, SpaceKind, SpaceWriters, TOP, admin_words, by_key, picture_mark,
};
use super::rights::{CircleRight, EVERYONE, Exception, Exceptions, MOST_ROLES, Rights, Role};
use super::welcome::{LONGEST_WELCOME, NOWHERE, SLOW};
use crate::crypto::name_of;
use crate::files::hex;
use crate::json::{Json, Map};
use crate::text::units;
use crate::{json, names};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// A small picture for the record itself, and where the whole one is. Without a small one, it is taken away.
#[derive(Clone, Debug, Default)]
pub struct Picture {
    pub small: Option<String>,
    pub file: Option<Map>,
}

names! {
    /// One step with a role in the short menu beside a name.
    pub enum RoleStep {
        Add, Remove,
        /// To a role above their highest, in place of that one.
        Promote,
        /// To one below it, or to none.
        Demote,
    }
}

/// A space is named by its seed, a role and a person by their id. Seeds, ids, keys and times are the caller's to make.
#[derive(Clone, Debug)]
pub enum Change {
    // The circle's own.
    Look { name: Option<String>, hue: Option<String>, icon: Option<String>, picture: Option<Picture>, banner: Option<Picture> },
    // The word it is found by, once a relay holds it for the circle.
    Word(Option<String>),
    // The automod's rules, as it writes them.
    Automod(Json),
    Welcome { text: String, space: Option<String> },
    // Where newcomers are greeted; none for nowhere.
    GreetSpace(Option<String>),
    // Where the circle's own news is told.
    SystemSpace(Option<String>),
    Plugin { id: String, on: bool, choices: Map },

    // Its spaces.
    AddSpace { seed: String, name: String, kind: SpaceKind, grouping: Option<String>, rest: Map },
    // `grouping`: another one, or none any more.
    EditSpace { space: String, name: Option<String>, kind: Option<SpaceKind>, grouping: Option<Option<String>> },
    SlowMode { space: String, seconds: i64 },
    ReadOnly { space: String, on: bool },
    Writers { space: String, who: SpaceWriters },
    AdminsOnly { space: String, on: bool },
    // Opens a space to the web under a fresh seed, so that nothing said before is there to read. The circle needs a key
    // of its own first.
    OpenToWeb { space: String, fresh: String, at: i64 },
    CloseToWeb(String),
    // A blend is ended first (`Blend`), so that its guests hear of it.
    RemoveSpace(String),
    Empty,
    // To a place among all the spaces.
    MoveSpace { space: String, to: usize },
    // Under a heading or none, before another space there or last.
    PlaceSpace { space: String, grouping: Option<String>, before: Option<String> },
    AddGrouping(String),
    RenameGrouping { from: String, to: String },
    RemoveGrouping(String),
    MoveGrouping { name: String, to: usize },
    // A blend's record at its host: made, changed, or ended.
    Blend { space: String, host: Option<Host> },
    // Another circle's blend, taken in as a space of this one.
    JoinBlend { invite: Invite, grouping: Option<String>, now: i64 },

    // Its roles.
    // A new role goes last. A role that signs comes with the owner's trust, so only the owner makes or gives one.
    SaveRole(Role),
    DeleteRole(String),
    MoveRole { role: String, to: usize },
    Everyone(Rights),
    // What a space says of one right for a role or `EVERYONE`: allowed, refused, or nothing of its own.
    Except { space: String, role: String, right: CircleRight, state: Option<bool> },
    ClearExceptions { space: String, role: String },

    // Its people. The caller refuses what gives something to one who was put out and has not come back.
    RolesOf { id: String, roles: Vec<String> },
    // The short menu's change for several people at once, for all of them or none.
    Step { ids: BTreeSet<String>, step: RoleStep, role: String },
    Direct { id: String, space: String, right: CircleRight, on: bool },
    Admin { id: String, on: bool },
    // Puts someone out for good; an admin is none any more with it. A new key for the circle follows, as after a kick.
    Ban(String),
    LetBack(String),
    Kick { id: String, at: i64 },
    // Someone started over with new keys: the roles they had go to the new id, but for those that sign.
    CarryRoles { from: String, to: String },
    // The number of the key the circle's words are now sealed with.
    KeyEpoch(i64),
    // What the owner asks for being in it; the signature is made on the way.
    Pay(Option<Terms>),
    Comped { id: String, on: bool },
}

/// Why nothing came of a change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Not {
    /// Not theirs to make, or of something that is not there.
    Allowed,
    /// It is so already.
    Needed,
}

fn allow(yes: bool) -> Result<(), Not> {
    if yes { Ok(()) } else { Err(Not::Allowed) }
}
fn need(yes: bool) -> Result<(), Not> {
    if yes { Ok(()) } else { Err(Not::Needed) }
}

/// The release clamps the destination after removing the row. Keep a
/// negative index at the start and let the current list supply its end.
pub(super) fn destination(index: i64) -> usize {
    usize::try_from(index.max(0)).unwrap_or(usize::MAX)
}

/// A name as it is kept: with no gaps around it and at most 100 long. None where nothing is left.
fn heading(name: &str) -> Option<String> {
    Some(units::trim(units::cut(units::trim(name), 100))).filter(|name| !name.is_empty()).map(Into::into)
}

impl Change {
    /// What whoever makes it must be allowed. The rest of what is asked of them depends on whom or what it is about.
    fn needs(&self) -> Rights {
        use Change::*;
        Rights::of(match self {
            Look { .. } | Word(_) | Automod(_) | Welcome { .. } | GreetSpace(_) | Plugin { .. } => &[CircleRight::Circle],
            SystemSpace(_) => &[CircleRight::Circle, CircleRight::Spaces],
            SaveRole(_) | DeleteRole(_) | MoveRole { .. } | Everyone(_) | RolesOf { .. } | Step { .. } | Direct { .. } => &[CircleRight::Roles],
            Admin { .. } | Ban(_) | LetBack(_) | Kick { .. } | CarryRoles { .. } | KeyEpoch(_) | Pay(_) | Comped { .. } => &[],
            _ => &[CircleRight::Spaces],
        })
    }
}

/// A change on its way: the record as it is, who changes it, and what comes of it.
struct Making<'a> {
    was: &'a Record,
    me: String,
    /// They are the owner, whom nothing holds back.
    owner: bool,
    mine: Rights,
    next: Record,
    /// Who becomes an admin with it, or stops being one.
    admins: Vec<(String, bool)>,
    /// Those whose roles it changes, or changes one of.
    holders: Vec<String>,
    terms: Option<Terms>,
}

impl Record {
    /// The record after a change by the holder of `key`, still to be signed.
    pub fn apply(&self, key: &[u8], change: Change) -> Result<Draft, Not> {
        // Never over what only a link said of the circle: that would be signed over all it really has.
        let me = name_of(key).filter(|_| self.signature.is_some()).ok_or(Not::Allowed)?;
        let making = self.making(me, change)?;

        // Numbered to the top, by someone who meant to be the last to change it, only the owner can begin again.
        let (owner, mut next, full) = (making.owner, making.next, self.version + 1 >= TOP);
        allow(!full || owner)?;
        next.version += 1;
        let relisted = full || !making.admins.is_empty();
        allow(!relisted || self.list + 1 < TOP)?;
        Ok(Draft::new(next, key, relisted, making.admins, making.terms))
    }

    fn making(&self, me: String, change: Change) -> Result<Making<'_>, Not> {
        let (owner, mine) = (me == self.owner_id, self.rights_of(&me));
        allow(self.can_sign(&me) && change.needs().within(mine))?;
        let mut making = Making { was: self, me, owner, mine, next: self.clone(), admins: vec![], holders: vec![], terms: None };
        making.make(change)?;
        making.trust()?;
        Ok(making)
    }

    /// As a change by `me` would leave it, for them to look at before they make it.
    pub fn after(&self, me: &str, change: Change) -> Option<Self> {
        let mut after = self.making(me.into(), change).ok()?.next;
        after.write_text();
        Some(after)
    }
}

impl Making<'_> {
    fn make(&mut self, change: Change) -> Result<(), Not> {
        let (was, next) = (self.was, &mut self.next);
        match change {
            Change::Look { name, hue, icon, picture, banner } => {
                let fits = |it: &Option<Picture>, most| it.as_ref().and_then(|it| it.small.as_ref()).is_none_or(|it| units::length(it) <= most);
                allow(hue.as_deref().is_none_or(|hue| HUES.contains(&hue)) && fits(&picture, LONGEST_PICTURE) && fits(&banner, LONGEST_BANNER))?;
                if let Some(name) = name.as_deref().and_then(heading) {
                    next.name = name;
                }
                next.hue = hue.unwrap_or_else(|| was.hue.clone());
                next.icon = icon.unwrap_or_else(|| was.icon.clone());
                if let Some(Picture { small, file }) = banner {
                    let file = file.filter(|_| small.is_some());
                    next.put("bn", small.map(Json::from));
                    next.put("bf", file.map(Json::from));
                }
                if let Some(Picture { small, file }) = picture {
                    let file = small.as_deref().zip(file).map(|(small, mut file)| {
                        file.set("of", picture_mark(small));
                        file
                    });
                    next.put("pf", file.map(Json::from));
                    next.picture = small;
                }
            }
            Change::Word(word) => next.put("iw", word.map(Json::from)),
            Change::Automod(rules) => next.rest.set("am", rules),
            Change::Welcome { text, space } => {
                allow(space.as_ref().is_none_or(|seed| was.space(seed).is_some()))?;
                let (text, mut said) = (units::cut(units::trim(&text), LONGEST_WELCOME), Map::default());
                if !text.is_empty() {
                    said.set("t", text);
                }
                if let Some(space) = space {
                    said.set("s", space);
                }
                next.put("wl", (!said.0.is_empty()).then(|| said.into()));
            }
            Change::GreetSpace(space) => {
                allow(space.as_ref().is_none_or(|seed| was.space(seed).is_some()))?;
                next.rest.set("gr", space.unwrap_or_else(|| NOWHERE.into()));
            }
            Change::SystemSpace(space) => {
                if let Some(seed) = &space {
                    let space = next.space_mut(seed)?;
                    allow(space.writers() != SpaceWriters::Agents)?;
                    space.rest.set("rdo", true);
                }
                next.put("sy", space.map(Json::from));
            }
            Change::Plugin { id, on, choices } => {
                let mut all = was.rest.get("pl").and_then(Json::map).cloned().unwrap_or_default();
                all.0.retain(|(_, one)| one.map().is_some());
                let mut one = was.plugin(&id).cloned().unwrap_or_default();
                choices.0.into_iter().for_each(|(key, choice)| one.set(&key, choice));
                one.set("on", on);
                all.set(&id, one);
                next.rest.set("pl", by_key(all));
            }

            Change::AddSpace { seed, name, kind, grouping, rest } => {
                allow(was.space(&seed).is_none())?;
                let usual = ["Chat and voice", "Texting", "Files", "Open space"][kind as usize];
                let mut space = Space::new(&seed, &heading(&name).unwrap_or_else(|| usual.into()), kind, was.last_place());
                (space.grouping, space.rest) = (grouping.as_deref().and_then(heading), rest);
                next.spaces.push(space);
            }
            Change::EditSpace { space, name, kind, grouping } => {
                let space = next.space_mut(&space)?;
                if let Some(name) = name.as_deref().and_then(heading) {
                    space.name = name;
                }
                if let Some(kind) = kind {
                    (space.kind, space.odd_kind) = (kind, None);
                }
                if let Some(grouping) = grouping {
                    space.grouping = grouping.as_deref().and_then(heading);
                }
            }
            Change::SlowMode { space, seconds } => {
                allow(SLOW.contains(&seconds))?;
                let space = next.space_mut(&space)?;
                space.rest.set("slow", seconds);
                if seconds == 0 {
                    space.rest.remove("slow");
                }
            }
            Change::ReadOnly { space: seed, on } => {
                let space = next.space_mut(&seed)?;
                allow(!on || space.writers() != SpaceWriters::Agents)?;
                space.flag("rdo", on);
                if !on && was.system_space() == Some(&seed) {
                    next.put("sy", None);
                }
            }
            Change::Writers { space, who } => self.set_writers(&space, who)?,
            Change::AdminsOnly { space, on } => next.space_mut(&space)?.flag("adm", on),
            Change::OpenToWeb { space: seed, fresh, at } => {
                let space = next.space_mut(&seed)?;
                allow(space.may_be_on_web() && was.rest.get("pay").is_none_or(Json::is_null))?;
                need(!space.is_on_web())?;
                space.rest.set("web", at);
                space.seed.clone_from(&fresh);
                // Whatever else of the circle's names the space follows it.
                next.rest.0.iter_mut().for_each(|(_, one)| rename(one, &seed, &fresh));
            }
            Change::CloseToWeb(space) => {
                let space = next.space_mut(&space)?;
                need(space.is_on_web())?;
                space.rest.set("web", 0);
            }
            Change::Empty => {
                allow(self.owner && was.spaces.iter().all(|s| s.host().is_none()))?;
                need(!was.spaces.is_empty())?;
                next.spaces.clear();
                next.put_exceptions(&was.exceptions);
                next.drop_direct(|_, _| true);
            }
            Change::RemoveSpace(seed) => {
                allow(next.space_mut(&seed)?.host().is_none())?;
                next.spaces.retain(|space| space.seed != seed);
                next.put_exceptions(&was.exceptions);
                next.drop_direct(|space, _| space == seed);
            }
            Change::MoveSpace { space, to } => next.arrange(&space, |space, all| all.insert(to.min(all.len()), space))?,
            Change::PlaceSpace { space, grouping, before } => {
                allow(before.as_ref() != Some(&space))?;
                next.arrange(&space, |mut space, all| {
                    space.grouping = grouping;
                    let ahead = all.iter().position(|one| Some(&one.seed) == before.as_ref() && one.grouping == space.grouping);
                    let last = || all.iter().rposition(|one| one.grouping == space.grouping).map(|last| last + 1);
                    all.insert(ahead.or_else(last).unwrap_or(all.len()), space);
                })?;
                // Every heading by its name, so that one just left empty stays where it was.
                next.put_groupings(was.groupings());
            }
            Change::AddGrouping(name) => {
                let (name, mut all) = (heading(&name).ok_or(Not::Allowed)?, was.groupings());
                allow(!all.contains(&name) && all.len() < MOST_GROUPINGS)?;
                all.push(name);
                next.put_groupings(all);
            }
            Change::RenameGrouping { from, to } => {
                let (to, mut all) = (heading(&to).ok_or(Not::Allowed)?, was.groupings());
                allow(!all.contains(&to))?;
                all.iter_mut().filter(|name| **name == from).for_each(|name| name.clone_from(&to));
                next.regroup(&from, Some(&to));
                next.put_groupings(all);
            }
            Change::RemoveGrouping(name) => {
                let mut all = was.groupings();
                allow(all.contains(&name))?;
                all.retain(|one| *one != name);
                next.regroup(&name, None);
                next.put_groupings(all);
            }
            Change::MoveGrouping { name, to } => {
                let mut all = was.groupings();
                let at = all.iter().position(|one| *one == name).ok_or(Not::Allowed)?;
                all.remove(at);
                all.insert(to.min(all.len()), name);
                next.put_groupings(all);
            }
            Change::Blend { space, host } => {
                let space = next.space_mut(&space)?;
                allow(space.host().is_some() || host.is_some() && !space.is_blend() && space.writers() == SpaceWriters::Both)?;
                match host {
                    Some(host) => space.rest.set("bl", host.write()),
                    None => drop(space.rest.remove("bl")),
                }
            }
            Change::JoinBlend { invite, grouping, now } => {
                allow(!invite.lapsed(now) && was.space(&invite.seed).is_none())?;
                let mut space = Space::new(&invite.seed, &invite.name, invite.kind, was.last_place());
                space.grouping = grouping;
                space.rest.set("bg", invite.guest().write());
                next.spaces.push(space);
            }

            Change::SaveRole(role) => self.save_role(role)?,
            Change::DeleteRole(role) => {
                allow(was.may_manage(&self.me, &role))?;
                allow(self.owner || was.roles.iter().all(|one| one.id != role || !one.rights.signs()))?;
                self.holders = was.holding(&role);
                next.roles.retain(|one| one.id != role);
                next.given.values_mut().for_each(|roles| roles.retain(|one| *one != role));
                next.put_roles();
                next.put_given();
                // What each space said of it goes with it.
                if was.exceptions.values().any(|per| per.contains_key(&role)) {
                    next.put_exceptions(&was.exceptions);
                }
            }
            Change::MoveRole { role, to } => {
                let at = was.roles.iter().position(|one| one.id == role).ok_or(Not::Allowed)?;
                let to = to.min(was.roles.len() - 1);
                need(at != to)?;
                // Neither their own highest role nor one above it moves.
                allow(self.owner || at.min(to) as i32 > was.rank(&self.me))?;
                let role = next.roles.remove(at);
                next.roles.insert(to, role);
                next.put_roles();
            }
            Change::Everyone(rights) => {
                allow(rights.but(was.everyone()).within(self.mine))?;
                next.rest.set("re", rights.but(Rights::SIGNING).list());
            }
            Change::Except { space, role, right, state } => {
                allow(Rights::in_space(was.space(&space).ok_or(Not::Allowed)?.kind).has(right))?;
                allow(role == EVERYONE || was.roles.iter().any(|one| one.id == role) && was.may_manage(&self.me, &role))?;
                let mut all = was.exceptions.clone();
                let one = all.entry(space).or_default().entry(role).or_default();
                need(one.of(right) != state)?;
                *one = one.with(right, state);
                next.put_exceptions(&all);
            }
            Change::ClearExceptions { space, role } => {
                allow(was.space(&space).is_some() && (role == EVERYONE || was.may_manage(&self.me, &role)))?;
                let mut all = was.exceptions.clone();
                need(all.get_mut(&space).is_some_and(|per| per.remove(&role).is_some()))?;
                next.put_exceptions(&all);
            }

            Change::RolesOf { id, roles } => self.set_roles(id, &roles)?,
            Change::Step { ids, step, role } => {
                allow(!ids.is_empty())?;
                for id in ids {
                    let after = was.after_step(&self.me, &id, step, &role).ok_or(Not::Allowed)?;
                    next.given.insert(id, after);
                }
                next.put_given();
            }
            Change::Direct { id, space, right, on } => {
                allow(was.may_give(&self.me, &id, &space, right, on))?;
                next.put_direct(&id, &space, right, on);
            }
            Change::Admin { id, on } => {
                allow(self.owner && !(on && was.banned.contains(&id)))?;
                self.admins.push((id, on));
            }
            Change::Ban(id) => {
                allow(was.may_remove(&self.me, &id))?;
                next.drop_direct(|_, member| member == id);
                self.admins.extend(was.is_admin(&id).then(|| (id.clone(), false)));
                next.banned.insert(id);
                next.put_banned();
            }
            Change::LetBack(id) => {
                next.banned.remove(&id);
                next.put_banned();
            }
            Change::Kick { id, at } => {
                allow(was.may_remove(&self.me, &id))?;
                next.drop_direct(|_, member| member == id);
                self.admins.extend(was.is_admin(&id).then(|| (id.clone(), false)));
                next.kicked.insert(id, at);
                let all = next.kicked.iter().map(|(id, at)| (id.clone(), (*at).into())).collect();
                next.rest.set("kk", by_key(Map(all)));
            }
            Change::CarryRoles { from, to } => {
                allow(was.may_remove(&self.me, &from) && self.mine.has(CircleRight::Roles))?;
                let carried = was.roles_of(&from).filter(|role| !role.rights.signs() && was.may_manage(&self.me, &role.id));
                let carried: Vec<_> = carried.map(|role| role.id.clone()).collect();
                need(!carried.is_empty() && !was.given.contains_key(&to))?;
                next.given.remove(&from);
                next.given.insert(to, carried);
                next.put_given();
            }
            Change::KeyEpoch(number) => next.rest.set("ke", number),
            Change::Pay(terms) => {
                allow(self.owner)?;
                next.put("pay", None);
                self.terms = terms;
            }
            Change::Comped { id, on } => {
                let mut all = was.comped();
                if on {
                    all.insert(&id)
                } else {
                    all.remove(id.as_str())
                };
                next.rest.set("pc", in_order(all));
            }
        }
        Ok(())
    }

    fn set_writers(&mut self, seed: &str, who: SpaceWriters) -> Result<(), Not> {
        let system = self.was.system_space() == Some(seed);
        let space = self.next.space_mut(seed)?;
        let texts = space.rest.get("sms").and_then(|sms| sms.get("by")).is_some_and(|by| by.text().is_some());
        allow(!space.is_blend() && space.kind != SpaceKind::Files && (who != SpaceWriters::Agents || !system && !texts))?;
        space.rest.remove("agm");
        match who {
            SpaceWriters::Both => {}
            SpaceWriters::People => space.rest.set("agm", "h"),
            SpaceWriters::Agents => {
                space.rest.set("agm", "a");
                space.rest.remove("rdo");
                // A read-only space may have been open to the web once.
                if space.web() > Some(0) {
                    space.rest.set("web", 0);
                }
            }
        }
        Ok(())
    }

    fn save_role(&mut self, mut role: Role) -> Result<(), Not> {
        role.name = units::trim(&role.name).into();
        let at = self.was.roles.iter().position(|one| one.id == role.id);
        let had = at.map_or(Rights::default(), |at| self.was.roles[at].rights);
        // One whose name is longer would be gone once the record is read again.
        allow((1..=40).contains(&units::length(&role.name)) && self.was.may_manage(&self.me, &role.id))?;
        allow(self.owner || !role.rights.signs() && !had.signs() && role.rights.but(had).within(self.mine))?;
        self.holders = self.was.holding(&role.id);
        match at {
            Some(at) => self.next.roles[at] = role,
            None => self.next.roles.push(role),
        }
        self.next.put_roles();
        allow(self.next.roles.len() <= MOST_ROLES)
    }

    fn set_roles(&mut self, id: String, roles: &[String]) -> Result<(), Not> {
        let was = self.was;
        allow(was.may_edit(&self.me, &id) && roles.iter().all(|id| was.roles.iter().any(|role| role.id == *id)))?;
        allow(self.owner || !was.is_admin(&id))?;
        let had: Vec<_> = was.roles_of(&id).map(|role| &role.id).collect();
        for role in &was.roles {
            let (has, had) = (roles.contains(&role.id), had.contains(&&role.id));
            allow(has == had || was.may_manage(&self.me, &role.id) && (self.owner || !has || role.rights.within(self.mine)))?;
            allow(self.owner || !(has || had) || !role.rights.signs())?;
        }
        let given = was.roles.iter().filter(|role| roles.contains(&role.id)).map(|role| role.id.clone()).collect();
        self.next.given.insert(id.clone(), given);
        self.next.put_given();
        self.holders.push(id);
        Ok(())
    }

    /// A role that signs comes with the owner's trust, and that goes with it. Only the owner gives such a role.
    fn trust(&mut self) -> Result<(), Not> {
        self.next.read_people();
        for id in self.holders.drain(..).filter(|_| self.owner) {
            let needs = self.next.roles_of(&id).any(|role| role.rights.signs());
            if needs != self.was.is_admin(&id) {
                allow(!needs || !self.was.banned.contains(&id))?;
                self.admins.push((id, needs));
            }
        }
        Ok(())
    }
}

impl Space {
    fn flag(&mut self, key: &str, on: bool) {
        self.rest.remove(key);
        if on {
            self.rest.set(key, true);
        }
    }
}

/// What a change is made of.
impl Record {
    fn space_mut(&mut self, seed: &str) -> Result<&mut Space, Not> {
        self.spaces.iter_mut().find(|space| space.seed == seed).ok_or(Not::Allowed)
    }
    /// The place after every space's.
    fn last_place(&self) -> i64 {
        self.spaces.iter().map(|space| space.order).fold(-1, i64::max).saturating_add(1)
    }

    /// Puts a field last, or takes it out.
    fn put(&mut self, key: &str, one: Option<Json>) {
        self.rest.remove(key);
        if let Some(one) = one {
            self.rest.set(key, one);
        }
    }
    fn put_roles(&mut self) {
        self.rest.set("ro", self.roles.iter().map(Role::write).collect::<Vec<_>>());
    }
    fn put_given(&mut self) {
        let all = self.given.iter().filter(|(_, roles)| !roles.is_empty());
        self.rest.set("ra", by_key(Map(all.map(|(id, roles)| (id.clone(), roles.clone().into())).collect())));
    }
    fn put_banned(&mut self) {
        self.rest.set("rm", in_order(self.banned.iter().map(String::as_str)));
    }
    fn put_groupings(&mut self, mut all: Vec<String>) {
        all.truncate(MOST_GROUPINGS);
        self.rest.set("gp", all);
    }
    /// Those of spaces and roles there still are.
    fn put_exceptions(&mut self, all: &Exceptions) {
        let known = |id: &str| id == EVERYONE || self.roles.iter().any(|role| role.id == id);
        let of = |(seed, per): (&String, &BTreeMap<String, Exception>)| {
            let kept = per.iter().filter(|(id, one)| known(id) && **one != Exception::default());
            let kept: Vec<_> = kept.map(|(id, one)| (id.clone(), one.write().into())).collect();
            (self.space(seed).is_some() && !kept.is_empty()).then(|| (seed.clone(), by_key(Map(kept))))
        };
        let kept: Vec<_> = all.iter().filter_map(of).collect();
        if kept.is_empty() {
            self.rest.remove("po");
        } else {
            self.rest.set("po", by_key(Map(kept)));
        }
    }
    fn put_direct(&mut self, id: &str, seed: &str, right: CircleRight, on: bool) {
        let own = |one: Option<Json>| one.map(Json::into_map).unwrap_or_default();
        let mut all = own(self.rest.remove("mg1"));
        let mut per = own(all.remove(seed));
        let had = per.remove(id);
        let one = Rights::of(&[right]).letters();
        let had = had.as_ref().and_then(Json::str).unwrap_or_default().replace(&one, "");
        let letters = if on { had + &one } else { had };
        if !letters.is_empty() {
            per.set(id, letters);
        }
        if !per.0.is_empty() {
            all.set(seed, per);
        }
        self.put("mg1", (!all.0.is_empty()).then(|| all.into()));
    }
    /// Takes back what was given by name, where `gone` says so of a space and a person.
    fn drop_direct(&mut self, gone: impl Fn(&str, &str) -> bool) {
        let Some(Json::Map(mut all)) = self.rest.get("mg1").cloned() else { return };
        for (seed, per) in &mut all.0 {
            match per {
                Json::Map(per) => per.0.retain(|(id, _)| !gone(seed, id)),
                _ => *per = Map::default().into(),
            }
        }
        all.0.retain(|(_, per)| per.map().is_some_and(|per| !per.0.is_empty()));
        self.put("mg1", (!all.0.is_empty()).then(|| all.into()));
    }

    fn holding(&self, role: &str) -> Vec<String> {
        self.given.iter().filter(|(_, roles)| roles.iter().any(|one| one == role)).map(|(id, _)| id.clone()).collect()
    }
    fn regroup(&mut self, from: &str, to: Option<&str>) {
        self.spaces.iter_mut().filter(|space| space.grouping.as_deref() == Some(from)).for_each(|space| space.grouping = to.map(Into::into));
    }
    /// Takes a space out of the list as it is shown, has it put back elsewhere, and numbers them all anew.
    fn arrange(&mut self, seed: &str, put: impl FnOnce(Space, &mut Vec<Space>)) -> Result<(), Not> {
        let mut all: Vec<_> = self.ordered().into_iter().cloned().collect();
        let at = all.iter().position(|space| space.seed == seed).ok_or(Not::Allowed)?;
        let space = all.remove(at);
        put(space, &mut all);
        all.iter_mut().zip(0..).for_each(|(space, place)| space.order = place);
        self.spaces = all;
        Ok(())
    }

    /// The roles someone has after a step of the short menu; none where `actor` may not take it with them.
    pub fn after_step(&self, actor: &str, id: &str, step: RoleStep, role: &str) -> Option<Vec<String>> {
        self.may_edit_quickly(actor, id).then_some(())?;
        let held: Vec<_> = self.roles_of(id).map(|role| role.id.as_str()).collect();
        if role == EVERYONE {
            return (step == RoleStep::Demote && held.len() == 1).then(Vec::new);
        }
        let place = |role: &str| self.roles.iter().position(|one| one.id == role);
        let at = place(role)?;
        let (has, top) = (held.contains(&role), held.first().and_then(|top| place(top)).unwrap_or(self.roles.len()));
        let given = self.roles[at].rights;
        (!given.signs() && self.may_manage(actor, role) && (step == RoleStep::Remove || given.within(self.rights_of(actor)))).then_some(())?;
        let may = match step {
            RoleStep::Add => !has,
            RoleStep::Remove => has,
            RoleStep::Promote => at < top,
            // Below their highest, and below none of the others they have.
            RoleStep::Demote => at > top && held.iter().skip(1).all(|one| place(one) >= Some(at)),
        };
        let stays = |one: &str| match step {
            RoleStep::Add => held.contains(&one) || one == role,
            RoleStep::Remove => held.contains(&one) && one != role,
            _ => held.iter().skip(1).any(|had| *had == one) || one == role,
        };
        may.then(|| self.roles.iter().filter(|one| stays(&one.id)).map(|one| one.id.clone()).collect())
    }

    /// Whether `actor` may give someone a right in one space by name, or take back what was given so.
    pub fn may_give(&self, actor: &str, id: &str, seed: &str, right: CircleRight, on: bool) -> bool {
        let Some(space) = self.space(seed) else { return false };
        if space.is_blend() || !Rights::in_space(space.kind).has(right) || !self.may_edit_quickly(actor, id) {
            return false;
        }
        if self.direct(id, space).has(right) {
            return !on;
        }
        let theirs = self.rights_in(id, seed);
        // Nothing comes of a right to talk where only admins do, or to write where nobody writes.
        let of_no_use = match right {
            CircleRight::Voice => space.admins_only(),
            CircleRight::Write => space.read_only(),
            CircleRight::Files if space.kind != SpaceKind::Text => false,
            CircleRight::Files | CircleRight::Claude | CircleRight::Codex | CircleRight::Delegate => {
                space.read_only() || !theirs.has(CircleRight::Write)
            }
            _ => false,
        };
        on && self.rights_in(actor, seed).has(right) && !theirs.has(right) && !of_no_use
    }
}

/// Puts `to` wherever `from` stands, as a word or as a name.
fn rename(j: &mut Json, from: &str, to: &str) {
    match j {
        Json::Text(word) if word == from => word.replace_range(.., to),
        Json::List(all) => all.iter_mut().for_each(|one| rename(one, from, to)),
        Json::Map(all) => {
            for (key, one) in &mut all.0 {
                if key == from {
                    key.replace_range(.., to);
                }
                rename(one, from, to);
            }
        }
        _ => {}
    }
}

fn in_order<'a>(ids: impl IntoIterator<Item = &'a str>) -> Json {
    let mut all: Vec<_> = ids.into_iter().collect();
    all.sort_by(|a, b| units::order(a, b));
    all.into()
}

/// A changed record on its way to being signed: [`Self::words`] says what is next, [`Self::signed`] takes the signature,
/// and [`Self::record`] gives the record once there is nothing left to sign.
#[derive(Clone, Debug)]
pub struct Draft {
    record: Record,
    asks: VecDeque<Ask>,
}

#[derive(Clone, Debug, PartialEq)]
enum Ask {
    Admin(String),
    List,
    Terms(Terms),
    Record,
}

impl Draft {
    fn new(mut record: Record, key: &[u8], relisted: bool, admins: Vec<(String, bool)>, terms: Option<Terms>) -> Self {
        let mut asks = VecDeque::new();
        for (id, on) in admins {
            if on {
                asks.push_back(Ask::Admin(id));
            } else {
                record.admins.remove(&id);
            }
        }
        // Another list begins the record's own numbers again.
        if relisted {
            (record.list, record.version) = (record.list + 1, 1);
            asks.push_back(Ask::List);
        }
        asks.extend(terms.map(Ask::Terms));
        asks.push_back(Ask::Record);
        (record.by, record.key) = (name_of(key), Some(hex(key)));
        let mut it = Self { record, asks };
        it.write_if_whole();
        it
    }

    /// The first record of a circle, made of a blank one that was given its look and its spaces.
    pub fn first(mut blank: Record, key: &[u8]) -> Self {
        blank.version = 1;
        blank.name = heading(&blank.name).unwrap_or_else(|| "Circle".into());
        blank.picture = blank.picture.filter(|it| units::length(it) <= LONGEST_PICTURE);
        Self::new(blank, key, false, vec![], None)
    }

    /// What is to be signed next, with the key of whoever makes the change.
    pub fn words(&self) -> Option<Vec<u8>> {
        let words = match self.asks.front()? {
            Ask::Admin(id) => admin_words(&self.record.owner, id),
            Ask::List => self.record.list_words(),
            Ask::Terms(terms) => terms.words(),
            Ask::Record => self.record.words(),
        };
        Some(words.into_bytes())
    }

    pub fn signed(&mut self, signature: &[u8]) {
        let signature = hex(signature);
        match self.asks.pop_front() {
            Some(Ask::Admin(id)) => drop(self.record.admins.insert(id, signature)),
            Some(Ask::List) => self.record.list_signature = Some(signature),
            Some(Ask::Terms(terms)) => self.record.put("pay", Some(Terms { signature: Some(signature), ..terms }.write())),
            Some(Ask::Record) => self.record.signature = Some(signature),
            None => {}
        }
        self.write_if_whole();
    }
    fn write_if_whole(&mut self) {
        if self.asks.front() == Some(&Ask::Record) {
            self.record.write_text();
        }
    }

    /// None while something is still to be signed, and for a record too long to be sent to anyone.
    pub fn record(self) -> Option<Record> {
        Some(self.record).filter(|record| self.asks.is_empty() && record.fits())
    }
}

impl Circle {
    /// The circle's record under the new key of an owner who started over. `made` is the move that both keys signed, and
    /// `word` what the old one signed of [`owner_move_words`]; those they made admins are made so again by the new one.
    pub fn hand_over(&self, made: &Json, word: &[u8], key: &[u8]) -> Option<Draft> {
        let hop = json!({"mv": made.clone(), "s": hex(word)});
        let known = self.record.owner_moves(&self.seed, i64::MAX).is_some();
        let hops = [if known { self.record.hops() } else { &[] }, std::slice::from_ref(&hop)].concat();
        let mut next = self.record.clone();
        next.rest.set("om", if known { hops.into() } else { hop });
        next.owner = hex(key);
        next.owner_moves_from(&self.owner, &self.seed, i64::MAX)?;
        let gone = [name_of(key)?, self.record.owner_id.clone()];
        let admins = self.record.admins.keys().filter(|id| self.record.is_admin(id) && !gone.contains(id));
        let admins = admins.map(|id| (id.clone(), true)).collect();
        next.admins.clear();
        Some(Draft::new(next, key, true, admins, None))
    }
}
