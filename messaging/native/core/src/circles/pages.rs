//! A circle's people, across every room, and the changes since the last turn.
use super::blend::HOST;
use super::engine::{Circles, finish};
use super::record::{Circle, SpaceKind, derived};
use super::rights::{CircleRight, Rights};
use super::welcome::read_only_room;
use crate::files::hex;
use crate::json::Json;
use crate::running::{Core, Engine};
use crate::spaces::message::Message;
use crate::spaces::room::shown::RoomPerson;
use crate::text::units;
use crate::{calls, names, wire};
use std::collections::{BTreeMap, BTreeSet};

names! {
    pub enum CircleReason { Protected, TooHigh, ManageRoles, OwnRight, Everyone, Owner }
    pub enum CircleSection { Overview, Paid, Members, Roles, Spaces, Invite, Welcome, Automod, Plugins }
    pub enum CircleDestination { Blend, Circle, Word }
    pub enum CircleBanner { Hidden, Invite, Offer, Alpha, Joined }
    pub enum SpaceInvitation { None, Blend, Share }
}
wire! {
    pub struct CirclePressInput {
        pub wide: bool,
        pub shell: bool,
        pub kind: SpaceKind,
        pub calls: bool,
        pub sms: bool,
        pub joined: bool,
        pub joining: bool,
        pub allowed: bool,
        pub removed: bool,
        pub outside: bool,
    }
    pub struct CircleTarget {
        pub kind: CircleDestination,
        pub value: String,
        pub seed: Option<String>,
    }
    pub struct CircleGroup {
        pub name: Option<String>,
        pub rows: Vec<u32>,
    }
    pub struct CircleActivity {
        pub live: Vec<u32>,
        pub mentions: i64,
        pub voices: Vec<String>,
    }
    pub struct CircleRoom {
        pub live: bool,
        pub voice: bool,
        pub mentions: i64,
        pub people: Vec<String>,
    }
    pub struct CircleRow<'a> {
        pub seed: &'a str,
        pub grouping: Option<&'a str>,
        pub unread: i64,
        pub live: bool,
    }
    pub struct CircleLayout {
        pub groups: Vec<CircleGroup>,
        pub unread: i64,
        pub live: Vec<u32>,
        pub open: Option<u32>,
    }
    pub struct CircleControls {
        pub reason: Option<CircleReason>,
        pub blocked: Vec<Option<CircleReason>>,
        pub review: u32,
        pub cleared: u32,
    }
    pub struct CircleGrant {
        pub rights: u32,
        pub give: bool,
        pub signing: bool,
    }
    /// What the device knows beside the rooms. A joined call takes the place of the relay's list.
    pub struct CircleCompany {
        pub space: String,
        pub joined: bool,
        pub voices: Vec<String>,
    }
    pub struct CircleAuthor {
        pub id: String,
        pub name: String,
    }
    pub struct CircleMember {
        pub id: String,
        pub name: String,
        pub owner: bool,
        pub admin: bool,
        pub guest: bool,
        pub here: bool,
        pub present: bool,
        pub me: bool,
        pub hue: Option<String>,
        pub role: Option<String>,
        pub title: Option<String>,
        pub status: String,
        pub plate: String,
        pub room: Option<String>,
        pub call: Option<String>,
        pub participant: Option<String>,
        pub edit: bool,
        pub quick: bool,
        pub remove: bool,
    }
    /// Each changed person once. An order also drops the people no longer listed.
    pub struct CircleMembers {
        pub seed: String,
        pub order: Option<Vec<String>>,
        pub changed: Vec<CircleMember>,
    }
    pub struct DrawerPerson<'a> {
        pub id: &'a str,
        pub name: &'a str,
        pub here: bool,
        pub admin: bool,
        pub role: Option<&'a str>,
    }
    pub struct DrawerGroup {
        pub id: String,
        pub rows: Vec<u32>,
    }
}

calls! {
    now {
        /// Which banner takes precedence when more than one invite waits.
        pub fn circle_banner(
            ringing: bool,
            tab: bool,
            invite: bool,
            offer: bool,
            alpha: bool,
            joined: bool,
            named: bool,
        ) -> CircleBanner {
            use CircleBanner::*;
            if alpha && joined {
                Joined
            } else if ringing || tab {
                Hidden
            } else if invite {
                Invite
            } else if offer {
                Offer
            } else if alpha && named {
                Alpha
            } else {
                Hidden
            }
        }
        /// What the circle page opens when it is handed an invite.
        pub fn circle_target(text: &str) -> Option<CircleTarget> {
            if let Some(invite) = super::links::Invite::from_link(text) {
                let value = super::links::Invite::link_in(text).unwrap_or_else(|| units::trim(text));
                return Some(CircleTarget { kind: CircleDestination::Blend, value: value.into(), seed: Some(invite.seed) });
            }
            if let Some(link) = Circle::link_in(text) {
                return Some(CircleTarget {
                    kind: CircleDestination::Circle,
                    value: link.into(),
                    seed: Some(Circle::from_link(link)?.seed),
                });
            }
            Some(CircleTarget { kind: CircleDestination::Word, value: super::invites::word_in(text)?, seed: None })
        }
        /// The headings of a circle, including the empty ones. Ungrouped spaces come first.
        pub fn circle_layout(headings: Vec<&str>, spaces: Vec<CircleRow>, selected: Option<&str>) -> CircleLayout {
            let mut groups = vec![CircleGroup { name: None, rows: vec![] }];
            let mut by = BTreeMap::new();
            for name in headings.into_iter().chain(spaces.iter().filter_map(|s| s.grouping)) {
                by.entry(name).or_insert_with(|| {
                    groups.push(CircleGroup { name: Some(name.into()), rows: vec![] });
                    groups.len() - 1
                });
            }
            let (mut unread, mut live, mut open) = (0i64, vec![], None);
            for (i, s) in spaces.iter().enumerate() {
                let at = s.grouping.and_then(|g| by.get(g)).copied().unwrap_or_default();
                groups[at].rows.push(i as u32);
                unread = unread.saturating_add(s.unread);
                if s.live {
                    live.push(i as u32);
                }
                if Some(s.seed) == selected && open.is_none() {
                    open = Some(i as u32);
                }
            }
            if groups[0].rows.is_empty() {
                groups.remove(0);
            }
            CircleLayout { groups, unread, live, open }
        }
        /// A badge only needs counts. Do not pull every voice roster just to show it.
        pub fn circle_unread(counts: Vec<i64>) -> i64 {
            counts.into_iter().fold(0, i64::saturating_add)
        }
        /// Counts a person in two calls only once, at their first place.
        pub fn circle_activity(rooms: Vec<CircleRoom>) -> CircleActivity {
            let mut known = BTreeSet::new();
            let mut it = CircleActivity { live: vec![], mentions: 0, voices: vec![] };
            for (i, room) in rooms.into_iter().enumerate() {
                it.mentions = it.mentions.saturating_add(room.mentions);
                if room.voice {
                    if room.live {
                        it.live.push(i as u32);
                    }
                    it.voices.extend(room.people.into_iter().filter(|id| known.insert(id.clone())));
                }
            }
            it
        }
        /// The newest threads to show under a space.
        pub fn circle_threads(times: Vec<i64>) -> Vec<u32> {
            let mut rows: Vec<_> = (0..times.len() as u32).collect();
            rows.sort_by_key(|&i| std::cmp::Reverse(times[i as usize]));
            rows.truncate(3);
            rows
        }
        /// Pressing on a wide screen also joins a voice space if the person can enter it.
        pub fn circle_press(input: CirclePressInput) -> bool {
            let CirclePressInput { wide, shell, kind, calls, sms, joined, joining, allowed, removed, outside } = input;
            wide && shell && kind == SpaceKind::Voice && calls && !sms && !joined && !joining && allowed && !removed && !outside
        }
        pub fn space_invitation(group: bool, blend: bool) -> SpaceInvitation {
            if group {
                SpaceInvitation::None
            } else if blend {
                SpaceInvitation::Blend
            } else {
                SpaceInvitation::Share
            }
        }
        pub fn space_invite_inside(joined: Option<Vec<String>>, there: Vec<String>) -> Vec<String> {
            joined.unwrap_or(there)
        }
        /// Sections in sidebar order. A person who can only renew keys still sees the overview.
        pub fn circle_sections(rights: u32, owner: bool, renew: bool, ios: bool, store: bool) -> Vec<CircleSection> {
            use CircleSection::*;
            let rights = Rights::of_bits(rights);
            [Overview, Paid, Members, Roles, Spaces, Invite, Welcome, Automod, Plugins]
                .into_iter()
                .filter(|&it| {
                    if it == Paid && (ios || store) {
                        return false;
                    }
                    let needed = match it {
                        Roles | Members => CircleRight::Roles,
                        Invite => CircleRight::Invite,
                        Spaces => CircleRight::Spaces,
                        _ => CircleRight::Circle,
                    };
                    owner || rights.has(needed) || it == Overview && renew
                })
                .collect()
        }
        /// Why a role or a particular grant cannot be changed. The table offers only grants the actor holds.
        pub fn circle_controls(rights: u32, mine: u32, owner: bool, everyone: bool, below: bool) -> CircleControls {
            use CircleReason::*;
            let role = Rights::of_bits(rights);
            let mine = Rights::of_bits(mine);
            let reason = if !owner && !everyone && role.signs() && below {
                Some(Protected)
            } else if !mine.has(CircleRight::Roles) {
                Some(ManageRoles)
            } else if !everyone && !below {
                Some(TooHigh)
            } else {
                None
            };
            let mut review = 0;
            let blocked = CircleRight::ALL
                .iter()
                .map(|&right| {
                    let signing = Rights::SIGNING.has(right);
                    if reason.is_none() && (!signing || owner && !everyone) && (owner || mine.has(right)) {
                        review |= 1 << right as u32;
                    }
                    reason.or_else(|| {
                        if signing && everyone {
                            Some(Everyone)
                        } else if owner || role.has(right) {
                            None
                        } else if signing {
                            Some(Owner)
                        } else if !mine.has(right) {
                            Some(OwnRight)
                        } else {
                            None
                        }
                    })
                })
                .collect();
            CircleControls { reason, blocked, review, cleared: if owner { 0 } else { role.bits() & Rights::SIGNING.bits() } }
        }
        /// What will change when one grant in the roles table is toggled.
        pub fn circle_toggle(rights: u32, right: CircleRight, everyone: bool) -> CircleGrant {
            let was = Rights::of_bits(rights);
            let next = Rights::of_bits(rights ^ (1u32 << right as u32));
            CircleGrant { rights: next.bits(), give: next.has(right), signing: !everyone && was.signs() != next.signs() }
        }
        /// The sections of the drawer, with the people in each by name.
        pub fn circle_member_groups(people: Vec<DrawerPerson>) -> Vec<DrawerGroup> {
            let mut groups = vec![];
            let mut roles = BTreeMap::new();
            let mut admins = vec![];
            let mut others = vec![];
            let mut away = vec![];
            for (i, p) in people.iter().enumerate() {
                let rows = if !p.here {
                    &mut away
                } else if p.admin {
                    &mut admins
                } else if let Some(role) = p.role {
                    let at = *roles.entry(role).or_insert_with(|| {
                        groups.push(DrawerGroup { id: format!("role-{role}"), rows: vec![] });
                        groups.len() - 1
                    });
                    &mut groups[at].rows
                } else {
                    &mut others
                };
                rows.push(i as u32);
            }
            groups.insert(0, DrawerGroup { id: "admins".into(), rows: admins });
            groups.push(DrawerGroup { id: "members".into(), rows: others });
            groups.push(DrawerGroup { id: "offline".into(), rows: away });
            groups.retain(|g| !g.rows.is_empty());
            let names: Vec<_> = people.iter().map(|it| it.name.to_lowercase()).collect();
            for g in &mut groups {
                g.rows.sort_by(|&a, &b| {
                    let (a, b) = (a as usize, b as usize);
                    units::order(&names[a], &names[b]).then_with(|| units::order(people[a].id, people[b].id))
                });
            }
            groups
        }
    }
    turn {
        /// Starts again with this account's circles.
        pub fn circle_pages_begin(core: &mut Core) {
            *core.circle_pages = Pages { begun: true, ..Default::default() };
            super::sharing::begin(core);
        }
        /// Places known to the host that are outside the chat rooms.
        pub fn circle_company(
            core: &mut Core,
            spaces: Vec<CircleCompany>,
            names: Vec<CircleAuthor>,
            status: &str,
            plate: &str,
            me: &str,
        ) {
            let pages = &mut *core.circle_pages;
            let company = spaces.into_iter().map(|it| (it.space.clone(), it)).collect();
            let names = names.into_iter().map(|it| (it.id, it.name)).collect();
            if pages.company == company && pages.names == names && pages.status == status && pages.plate == plate && pages.me == me {
                return;
            }
            pages.company = company;
            pages.names = names;
            pages.status = status.into();
            pages.plate = plate.into();
            pages.me = me.into();
            pages.dirty = true;
        }
    }
    feed {
        /// People by rank and then name, for every circle. A second reader starts with all rows too.
        pub fn circle_members(core: &Core, first: bool) -> Option<Vec<CircleMembers>> {
            let pages = &*core.circle_pages;
            if first {
                Some(pages.shown.iter().map(|(seed, rows)| rows.whole(seed)).collect())
            } else {
                (!pages.changes.is_empty()).then(|| pages.changes.clone())
            }
        }
    }

}

#[derive(Default)]
pub struct Pages {
    pub(super) begun: bool,
    pub(super) dirty: bool,
    company: BTreeMap<String, CircleCompany>,
    names: BTreeMap<String, String>,
    status: String,
    plate: String,
    me: String,
    rooms: BTreeMap<String, (String, Roll)>,
    shown: BTreeMap<String, Rows>,
    changes: Vec<CircleMembers>,
    pub(super) sharing: super::sharing::Sharing,
}

impl Pages {
    pub(crate) fn blend_keys(&self) -> Option<&super::keys::BlendKeys> {
        self.begun.then_some(&self.sharing.keys)
    }
}
impl Engine for Pages {
    fn settle(&mut self) {
        self.changes.clear();
        self.sharing.settle();
        self.dirty = false;
    }
}

#[derive(Default)]
struct Rows {
    order: Vec<String>,
    members: BTreeMap<String, CircleMember>,
}
impl Rows {
    fn whole(&self, seed: &str) -> CircleMembers {
        CircleMembers { seed: seed.into(), order: Some(self.order.clone()), changed: self.members.values().cloned().collect() }
    }
    fn since(&self, seed: &str, was: &Self) -> Option<CircleMembers> {
        let order = (self.order != was.order).then(|| self.order.clone());
        let changed: Vec<_> = self.members.iter().filter(|(id, p)| was.members.get(*id) != Some(p)).map(|(_, p)| p.clone()).collect();
        (order.is_some() || !changed.is_empty()).then(|| CircleMembers { seed: seed.into(), order, changed })
    }
}

/// Only the byline of each message stays beside the room.
pub(crate) struct Writer {
    from: String,
    name: String,
    tag: Option<String>,
    at: i64,
    own: bool,
}
impl From<Message> for Writer {
    fn from(it: Message) -> Self {
        Self {
            from: it.from,
            name: it.name,
            tag: it.circle.map(|t| t.id),
            at: it.at,
            own: !matches!(it.note.as_ref().map(|n| n.plugin.as_str()), Some("claude" | "codex")),
        }
    }
}

type WriterOrder = BTreeMap<(String, Option<String>), BTreeSet<(i64, Vec<u16>)>>;

#[derive(Default)]
pub(crate) struct Roll {
    pub number: Option<u32>,
    pub receiving: bool,
    pub people: BTreeMap<String, RoomPerson>,
    lines: BTreeMap<String, Writer>,
    files: Option<BTreeMap<String, String>>,
    // The first remaining byline orders namesakes. Keep the order per writer
    // so an edit or a deletion never has to re-read the rest of a room.
    writers: WriterOrder,
    pub present: Vec<String>,
    names: BTreeMap<String, BTreeSet<Name>>,
}

/// A person's latest name of their own, else their first assistant's.
#[derive(Eq, Ord, PartialEq, PartialOrd)]
struct Name {
    own: bool,
    at: i64,
    id: Vec<u16>,
    name: String,
}

impl Writer {
    fn byline(&self, id: &str) -> Name {
        let mut id: Vec<_> = id.encode_utf16().collect();
        if !self.own {
            id.iter_mut().for_each(|u| *u = !*u);
            id.push(u16::MAX);
        }
        Name { own: self.own, at: if self.own { self.at } else { !self.at }, id, name: self.name.clone() }
    }
}
impl Roll {
    fn by_first_message(&self) -> impl Iterator<Item = &(String, Option<String>)> {
        let mut writers: Vec<_> = self.writers.iter().collect();
        writers.sort_unstable_by(|a, b| a.1.first().cmp(&b.1.first()));
        writers.into_iter().map(|(key, _)| key)
    }

    pub fn clear(&mut self) {
        self.lines.clear();
        self.writers.clear();
        self.names.clear();
    }
    pub fn remove(&mut self, id: &str) {
        let Some(old) = self.lines.remove(id) else { return };
        let key = (old.from.clone(), old.tag.clone());
        if let Some(lines) = self.writers.get_mut(&key) {
            lines.remove(&(old.at, id.encode_utf16().collect()));
            if lines.is_empty() {
                self.writers.remove(&key);
            }
        }
        if let Some(names) = self.names.get_mut(&old.from) {
            names.remove(&old.byline(id));
            if names.is_empty() {
                self.names.remove(&old.from);
            }
        }
    }
    pub fn insert(&mut self, id: String, it: Writer) {
        self.remove(&id);
        self.writers.entry((it.from.clone(), it.tag.clone())).or_default().insert((it.at, id.encode_utf16().collect()));
        if !it.name.is_empty() {
            self.names.entry(it.from.clone()).or_default().insert(it.byline(&id));
        }
        self.lines.insert(id, it);
    }
}

#[derive(Default)]
struct Facts {
    name: String,
    wrote: Option<(bool, i64)>,
    status: String,
    plate: String,
    room: Option<String>,
}

impl Facts {
    fn fill(&mut self, other: Self) {
        if self.name.is_empty() {
            self.name = other.name
        }
        if self.status.is_empty() {
            self.status = other.status
        }
        if self.plate.is_empty() {
            self.plate = other.plate
        }
        if self.room.is_none() {
            self.room = other.room
        }
    }
}

fn status(p: &RoomPerson) -> String {
    if !p.status.is_empty() {
        return p.status.clone();
    }
    let Some(game) = p.game.as_deref().and_then(Json::read) else { return String::new() };
    let Some(name) = game.get("n").and_then(Json::str) else { return String::new() };
    let name: String = name.chars().filter(|c| !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}')).take(60).collect();
    let verb = if game.get("k").and_then(Json::str) == Some("m") { "Listening to" } else { "Playing" };
    if name.trim().is_empty() { String::new() } else { format!("{verb} {}", name.trim()) }
}

struct Gathered {
    rows: Rows,
    seen: BTreeMap<String, String>,
    forget: Vec<String>,
    complete: bool,
    observed: bool,
    replaying: bool,
}

fn gather(circles: &Circles, pages: &Pages, circle: &Circle) -> Gathered {
    let (seed, m) = (&circle.seed, &circle.record);
    let me = circles.my_id();
    let me = if me.is_empty() { &pages.me } else { me };
    let same = |id: &str| if id == m.owner_id { id.to_owned() } else { circles.same(id).to_owned() };
    let mut first: Vec<_> = m.signers().iter().map(|id| same(id)).collect();
    let mut ids: BTreeSet<_> = first.iter().cloned().chain(m.given.keys().map(|id| same(id))).collect();
    let mut here = BTreeSet::new();
    if let Some(room) = circles.rooms.get(seed).filter(|r| r.in_at.is_some()) {
        here.extend(room.present.iter().map(|id| same(id)));
    }
    let mut arrived: Vec<_> = here.iter().cloned().collect();
    let mut visiting = vec![];
    let mut facts: BTreeMap<String, Facts> = BTreeMap::new();
    let mut calls = BTreeMap::new();
    let mut guests = BTreeSet::new();
    let mut strangers = BTreeSet::new();
    let mut visiting_here = BTreeSet::new();
    let mut replaying = circles.is_loading(circle);
    let mut complete = !replaying;
    let mut observed = false;
    for space in &m.spaces {
        let key = &space.seed;
        if let Some(company) = pages.company.get(key).filter(|_| space.kind.has_voice()) {
            if company.joined && !me.is_empty() {
                calls.insert(me.to_owned(), (key.clone(), "me".to_owned()));
            }
            for voice in &company.voices {
                let entry = (key.clone(), voice.clone());
                if company.joined {
                    calls.insert(same(voice), entry);
                } else {
                    calls.entry(same(voice)).or_insert(entry);
                }
            }
        }
        let Some((_, roll)) = pages.rooms.get(key) else {
            complete = false;
            continue;
        };
        complete &= roll.number.is_some() && !roll.receiving;
        observed |= roll.number.is_some() || roll.files.is_some();
        replaying |= roll.receiving;
        let tag = space.tag(m);
        let own = tag.as_ref().map_or(HOST, |t| &t.id);
        let other = |id: &str, said: Option<&str>| {
            let last = || roll.people.get(id)?.circle.as_ref().filter(|_| tag.is_some()).map(|it| it.id.as_str());
            said.or_else(last).is_some_and(|by| by != own)
        };
        for id in &roll.present {
            if other(id, None) {
                visiting.push(same(id));
            } else {
                arrived.push(same(id));
            }
        }
        for (id, p) in &roll.people {
            let f = facts.entry(id.clone()).or_default();
            if p.here {
                f.room.get_or_insert_with(|| key.clone());
                if other(id, None) {
                    guests.insert(id.clone());
                    visiting_here.insert(same(id));
                    if f.name.is_empty() {
                        f.name = p.name.clone()
                    }
                    continue;
                }
                here.insert(same(id));
                if !p.name.is_empty() {
                    f.name = p.name.clone();
                    f.wrote = None;
                }
                if f.status.is_empty() {
                    f.status = status(p)
                }
            }
            if f.plate.is_empty() {
                f.plate = p.worn.as_deref().and_then(Json::read).and_then(|j| j.get_text("np")).unwrap_or_default();
            }
        }
        for (id, said) in roll.by_first_message() {
            if other(id, said.as_deref()) {
                if tag.is_some() {
                    visiting.push(same(id));
                    guests.insert(id.clone());
                } else {
                    strangers.insert(id.clone());
                }
            } else {
                first.push(same(id));
                ids.insert(same(id));
            }
        }
        for (id, names) in &roll.names {
            let Some(Name { own, at, name, .. }) = names.last() else { continue };
            let f = facts.entry(id.clone()).or_default();
            if f.name.is_empty() || *own && f.wrote.is_some_and(|(own, before)| !own || *at > before) {
                f.name = name.clone();
                f.wrote = Some((*own, *at));
            }
        }
    }
    for space in m.spaces.iter().filter(|s| s.kind == SpaceKind::Files) {
        let Some((_, roll)) = pages.rooms.get(&space.seed) else { continue };
        let tag = space.tag(m);
        for (id, name) in roll.files.iter().flatten() {
            let by = roll.people.get(id).and_then(|p| p.circle.as_ref());
            if tag.as_ref().zip(by).is_some_and(|(a, b)| a.id != b.id) {
                visiting.push(same(id));
                guests.insert(id.clone());
            } else {
                first.push(same(id));
                ids.insert(same(id));
            }
            let row = facts.entry(id.clone()).or_default();
            if row.name.is_empty() {
                row.name.clone_from(name);
            }
        }
    }
    for id in facts.keys().cloned().collect::<Vec<_>>() {
        let into = same(&id);
        if id != into
            && let Some(f) = facts.remove(&id)
        {
            facts.entry(into).or_default().fill(f);
        }
    }
    first.extend(arrived);
    if !m.given.is_empty() {
        // The manifest lists people by stand. Sorting by id here instead
        // exchanges namesakes with the same top role but different lower roles.
        first.extend(super::shown::stand_groups(m, me).flatten().filter(|id| m.given.contains_key(id)).map(|id| same(&id)));
    }
    ids.extend(here.iter().cloned());
    ids.remove("");
    let visitors: BTreeSet<_> = guests.iter().map(|id| same(id)).filter(|id| !ids.contains(id)).collect();
    let forget: Vec<_> = guests.into_iter().chain(strangers).filter(|id| !ids.contains(&same(id))).collect();
    let seen = ids.iter().filter(|id| *id != me).map(|id| (id.clone(), facts.get(id).map(|f| f.name.clone()).unwrap_or_default())).collect();
    let forgotten: BTreeSet<_> = forget.iter().map(|id| same(id)).collect();
    if let Some(known) = circles.people.get(seed) {
        for (id, name) in &known.seen {
            let id = same(id);
            if forgotten.contains(&id) && !known.joins.contains_key(&id) && !known.last_join.contains_key(&id) {
                continue;
            }
            first.push(id.clone());
            ids.insert(id.clone());
            let f = facts.entry(id).or_default();
            if f.name.is_empty() {
                f.name = name.clone()
            }
        }
    }
    first.extend(visiting);
    ids.extend(visitors.iter().cloned());
    here.extend(visiting_here);
    if !me.is_empty() {
        ids.insert(me.into());
    }
    let mut rows = Rows::default();
    let mut order = vec![];
    // The stable sort below keeps people of equal rank and name in the
    // same order as the exhaustive roster: writers, arrivals, roles, guests.
    let mut listed = Vec::with_capacity(ids.len());
    listed.extend(first.into_iter().filter(|id| ids.remove(id)));
    listed.extend(ids);
    for id in listed.into_iter().filter(|id| !id.is_empty() && (id == me || !circles.is_out(seed, m, id))) {
        let mine = id == me;
        let f = facts.remove(&id).unwrap_or_default();
        let name = if mine {
            "You".into()
        } else if !f.name.is_empty() {
            f.name
        } else {
            pages
                .names
                .get(&id)
                .filter(|name| name.as_str() != "Someone")
                .cloned()
                .unwrap_or_else(|| format!("Someone ({})", id.chars().take(6).collect::<String>()))
        };
        let role = m.roles_of(&id).next();
        let (call, participant) = calls.remove(&id).unzip();
        let edit = m.may_edit(me, &id);
        let quick = edit && m.may_edit_quickly(me, &id) && !visitors.contains(&id) && circles.same(&id) == id;
        order.push((m.rank(&id), name.to_lowercase(), id.clone()));
        rows.members.insert(
            id.clone(),
            CircleMember {
                owner: id == m.owner_id,
                admin: id != m.owner_id && m.is_admin(&id),
                guest: visitors.contains(&id),
                here: mine || here.contains(&id) || call.is_some(),
                present: mine || here.contains(&id),
                me: mine,
                hue: m.hue_of(&id).map(Into::into),
                role: role.map(|r| r.id.clone()),
                title: role.map(|r| r.name.clone()),
                status: if mine { pages.status.clone() } else { f.status },
                plate: if mine { pages.plate.clone() } else { f.plate },
                room: f.room,
                call,
                participant,
                edit,
                quick,
                remove: !visitors.contains(&id) && m.may_remove(me, &id),
                id,
                name,
            },
        );
    }
    order.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| units::order(&a.1, &b.1)));
    rows.order = order.into_iter().map(|(_, _, id)| id).collect();
    Gathered { rows, seen, forget, complete, observed, replaying }
}

pub(super) fn room_name(seed: &str) -> String {
    hex(&derived(seed, "hangout room")[..16])
}

pub(crate) fn follow(core: &mut Core) {
    if !core.circle_pages.begun {
        return;
    }
    let circles = &*core.circles;
    let pages = &mut *core.circle_pages;
    let all = pages.dirty || circles.fresh.order || circles.fresh.same || circles.fresh.rights;
    let mut changed = BTreeSet::new();
    let mut live = BTreeSet::new();
    let mut dirty = vec![];
    let places = core.rooms.circle_places();
    let mut blends = circles.fresh.order || circles.fresh.rights || pages.sharing.changed;
    for circle in &circles.all {
        let fresh = circles.fresh.now.get(&circle.seed);
        blends |= fresh.is_some_and(|it| it.record || it.whole);
        let mut update = all || fresh.is_some_and(|it| it.here || it.whole || it.line || it.record || !it.people.is_empty() || !it.moved.is_empty());
        for s in &circle.record.spaces {
            if live.insert(s.seed.clone()) {
                let (name, roll) = pages.rooms.entry(s.seed.clone()).or_default();
                if name.is_empty() || fresh.is_some_and(|it| it.record || it.whole) {
                    *name = read_only_room(&circle.record, s).filter(|_| !s.is_blend()).map_or_else(|| room_name(&s.seed), |g| g.room);
                }
                if core.rooms.circle_roll(name, places.get(name.as_str()).copied(), roll) {
                    changed.insert(s.seed.clone());
                }
                if s.kind == SpaceKind::Files
                    && let Some(authors) = core.files.authors(&s.seed, roll.files.is_none())
                {
                    if roll.files.as_ref() != Some(&authors) {
                        changed.insert(s.seed.clone());
                    }
                    roll.files = Some(authors);
                }
            }
            update |= changed.contains(&s.seed);
        }
        if update {
            dirty.push(circle.seed.clone());
        }
    }
    pages.rooms.retain(|s, _| live.contains(s));
    pages.shown.retain(|seed, _| circles.held(seed).is_some());
    for seed in &dirty {
        let circles = &mut *core.circles;
        let Some(circle) = circles.held(seed) else { continue };
        let Gathered { rows, seen, forget, complete, observed, replaying } = gather(circles, pages, circle);
        if !forget.is_empty() {
            circles.forget(seed, forget.iter().map(String::as_str).collect());
        }
        // Listing a role or owner isn't a sighting. A file shelf can be open without its chat.
        // Only an actual replay defers sightings, not an unopened room.
        if observed {
            // A deliberate forget takes precedence over this turn's snapshot.
            // A later sighting can add the member back.
            let mut seen = seen;
            if let Some(delta) = circles.fresh.now.get(seed) {
                let kept = circles.people.get(seed);
                for id in &delta.people {
                    if !kept.is_some_and(|p| p.seen.contains_key(id)) {
                        seen.remove(id);
                    }
                }
            }
            circles.remember(seed, seen.iter().map(|(id, n)| (id.as_str(), n.as_str())), replaying, core.now);
        }
        if complete && circles.gathered.insert(seed.clone()) {
            circles.fresh.of(seed, false).line = true;
        }
        let was = pages.shown.entry(seed.clone()).or_default();
        if let Some(delta) = rows.since(seed, was) {
            pages.changes.push(delta);
        }
        *was = rows;
    }
    if !dirty.is_empty() {
        finish(core)
    }
    if blends {
        core.circle_pages.sharing.changed = true;
        super::sharing::sync(core);
    }
    super::sharing::keep(core);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circles::{Record, Space, engine::Signer};
    use crate::json;

    #[test]
    fn an_empty_circle_needs_its_owner_and_no_hosted_blends() {
        use super::super::change::Change;
        let mut m = Record::blank("", "Example", "blue");
        m.owner_id = "owner".into();
        m.spaces.push(Space::new(&"ab".repeat(32), "Chat", SpaceKind::Text, 0));
        m.spaces.push(Space::new(&"cd".repeat(32), "Call", SpaceKind::Voice, 1));
        assert!(m.after("other", Change::Empty).is_none());
        assert!(m.after("owner", Change::Empty).unwrap().spaces.is_empty());
        m.spaces[0].rest.set("bl", super::super::blend::Host::new(&[1; 32]).write());
        assert!(m.after("owner", Change::Empty).is_none());
    }

    #[test]
    fn starts_again_with_all_people_and_only_changes_follow() {
        let mut core = Core::default();
        let mut m = Record::blank("", "Example", "blue");
        m.owner_id = "owner".into();
        let seed = "ab".repeat(32);
        core.circles.all.push(Circle { seed: seed.clone(), record: m, owner: String::new(), mine: false });
        circle_pages_begin(&mut core);
        follow(&mut core);
        assert_eq!(circle_members(&core, true).unwrap()[0].order.as_ref().unwrap(), &["owner"]);
        core.circle_pages.settle();
        core.circles.settle();
        circle_company(&mut core, vec![], vec![CircleAuthor { id: "owner".into(), name: "Ada".into() }], "", "", "");
        follow(&mut core);
        let changes = circle_members(&core, false).unwrap();
        assert!(changes[0].order.is_none());
        assert_eq!(changes[0].changed[0].name, "Ada");
        assert_eq!(circle_members(&core, false).unwrap(), changes);
        assert_eq!(circle_members(&core, true).unwrap()[0].changed.len(), 1);
        core.circle_pages.settle();
        assert!(circle_members(&core, false).is_none());
    }

    #[test]
    fn invitations_and_joins() {
        assert_eq!(space_invitation(true, true), SpaceInvitation::None);
        assert_eq!(space_invitation(false, true), SpaceInvitation::Blend);
        assert_eq!(space_invite_inside(Some(vec![]), vec!["a".into()]), Vec::<String>::new());
        assert_eq!(circle_banner(false, false, true, true, false, false, false), CircleBanner::Invite);
        assert_eq!(circle_banner(true, false, true, true, false, false, false), CircleBanner::Hidden);
        let press = |wide, kind, may, out| {
            circle_press(CirclePressInput {
                wide,
                shell: true,
                kind,
                calls: true,
                sms: false,
                joined: false,
                joining: false,
                allowed: may,
                removed: false,
                outside: out,
            })
        };
        assert!(press(true, SpaceKind::Voice, true, false));
        assert!(!press(true, SpaceKind::Open, true, false));
        assert!(!press(false, SpaceKind::Voice, true, false));
        assert!(!press(true, SpaceKind::Voice, false, false));
        assert!(!press(true, SpaceKind::Voice, true, true));
    }

    #[test]
    fn links_keep_their_relay_and_a_word_does_not_open_a_room() {
        let seed = "ab".repeat(32);
        let link = format!("https://satellite.im/join/#c.{seed}.QXZh@relay.example.com");
        let target = circle_target(&format!("Join {link} now")).unwrap();
        assert_eq!(target.value, link);
        assert_eq!(target.seed, Some(seed));
        assert_eq!(target.kind, CircleDestination::Circle);
        assert!(circle_target("no invite").is_none());
    }

    #[test]
    fn drawer_holds_two_roles_of_the_same_name_apart() {
        let p = |id, here, role| DrawerPerson { id, name: "Ava", here, role, admin: false };
        let groups = circle_member_groups(vec![p("b", true, Some("a")), p("c", false, Some("a")), p("a", true, Some("a")), p("d", true, Some("b"))]);
        assert_eq!(groups[0].id, "role-a");
        assert_eq!(groups[0].rows, [2, 0]);
        assert_eq!(groups[1].id, "role-b");
        assert_eq!(groups[2].id, "offline");
    }

    #[test]
    fn sections_and_grants() {
        use CircleSection::*;
        assert_eq!(circle_sections(0, false, true, false, false), vec![Overview]);
        assert_eq!(circle_sections(0, false, false, false, false), vec![]);
        assert!(!circle_sections(0, true, true, false, true).contains(&Paid));
        let grant = circle_toggle(0, CircleRight::Roles, false);
        assert!(grant.give && grant.signing);
        assert_eq!(circle_sections(grant.rights, false, false, false, false), vec![Members, Roles]);
        assert_eq!(circle_toggle(grant.rights, CircleRight::Roles, false).rights, 0);
        let everyone = circle_controls(0, grant.rights, false, true, true);
        assert_eq!(everyone.blocked[CircleRight::Roles as usize], Some(CircleReason::Everyone));
        assert_eq!(everyone.blocked[CircleRight::Write as usize], Some(CircleReason::OwnRight));
        assert_eq!(circle_controls(grant.rights, grant.rights, false, false, true).reason, Some(CircleReason::Protected));
    }

    #[test]
    fn calls_are_listed_in_space_order() {
        let room = |name: &str, voice| CircleRoom { live: true, voice, mentions: 1, people: vec![name.into(), "common".into()] };
        let it = circle_activity(vec![room("first", true), room("chat", false), room("last", true)]);
        assert_eq!(circle_unread(vec![3, 3, 3]), 9);
        assert_eq!(circle_unread(vec![1, 3, 0]), 4);
        assert_eq!(circle_unread(Vec::new()), 0);
        assert_eq!(it.mentions, 3);
        assert_eq!(it.live, vec![0, 2]);
        assert_eq!(it.voices, ["first", "common", "last"]);
    }

    #[test]
    fn layout_keeps_empty_headings() {
        let rows = vec![
            CircleRow { seed: "b", grouping: Some("More"), unread: 3, live: false },
            CircleRow { seed: "a", grouping: None, unread: 4, live: true },
        ];
        let page = circle_layout(vec!["Before"], rows, Some("b"));
        assert_eq!(page.groups[0].rows, vec![1]);
        assert!(page.groups[1].rows.is_empty());
        assert_eq!(page.groups[2].rows, vec![0]);
        assert_eq!((page.unread, page.open, page.live), (7, Some(0), vec![1]));
        assert_eq!(circle_threads(vec![1, 8, 8, 7, 4]), vec![1, 2, 3]);
    }

    #[test]
    fn changing_and_removing_a_byline() {
        let mut roll = Roll::default();
        let wrote = |name: &str, at, own| Writer { from: "a".into(), tag: None, name: name.into(), at, own };
        roll.insert("1".into(), wrote("one", 1, false));
        roll.insert("2".into(), wrote("two", 2, false));
        assert_eq!(roll.names["a"].last().unwrap().name, "one");
        roll.insert("2".into(), wrote("another", 2, true));
        assert_eq!(roll.names["a"].last().unwrap().name, "another");
        roll.remove("2");
        assert_eq!(roll.names["a"].last().unwrap().name, "one");
        roll.remove("1");
        assert!(roll.writers.is_empty() && roll.names.is_empty());
    }

    #[test]
    fn second_pass_blends_namesakes_keep_first_appearance_order() {
        let mut m = Record::blank("", "Example", "blue");
        let mut space = Space::new("room", "Talk", SpaceKind::Text, 0);
        space.rest.set("bl", super::super::blend::Host::new(&[1; 32]).write());
        m.spaces.push(space);
        let c = Circle { seed: "seed".into(), record: m, owner: String::new(), mine: false };
        let circles = Circles::default();
        let mut pages = Pages::default();
        let (_, room) = pages.rooms.entry("room".into()).or_default();
        for (i, id) in ["v", "t", "z", "y", "x", "z"].iter().enumerate() {
            room.insert(
                i.to_string(),
                Writer {
                    from: (*id).into(),
                    name: if *id == "x" { "ANA".into() } else { "Ana".into() },
                    tag: (i < 2).then(|| "guest".into()),
                    at: i as i64,
                    own: true,
                },
            );
        }
        let mut cases = vec![gather(&circles, &pages, &c).rows.order];
        for line in ["3", "2"] {
            pages.rooms.get_mut("room").unwrap().1.remove(line);
            cases.push(gather(&circles, &pages, &c).rows.order);
        }
        let old = Json::read(include_str!("../../vectors/circle_namesakes_old_dart.json")).unwrap();
        assert_eq!(Json::from(cases), old);
    }

    #[test]
    fn roster_namesakes_follow_manifest_stands_after_writers() {
        // Round 5 of the exhaustive Dart roster. Both unknown people are
        // shown as "Someone (person)" and both have Leads as their top role.
        let mut m = Record::blank("", "Example", "blue");
        let role = |id: &str| super::super::rights::Role { id: id.into(), name: id.into(), hue: "blue".into(), rights: Rights::default() };
        m.roles = vec![role("r1"), role("r2")];
        m.given.insert("person-0".into(), vec!["r2".into(), "r1".into()]);
        m.given.insert("person-3".into(), vec!["r1".into()]);
        m.spaces.push(Space::new("room", "Talk", SpaceKind::Text, 0));
        let circle = Circle { seed: "seed".into(), record: m, owner: String::new(), mine: false };
        let mut pages = Pages::default();
        let roster = |pages: &Pages| gather(&Circles::default(), pages, &circle).rows.order;
        assert_eq!(roster(&pages), ["person-3", "person-0"]);
        pages
            .rooms
            .entry("room".into())
            .or_default()
            .1
            .insert("line".into(), Writer { from: "person-0".into(), name: String::new(), tag: None, at: 1, own: true });
        assert_eq!(roster(&pages), ["person-0", "person-3"]);
    }

    #[test]
    fn second_pass_blends_files_can_be_seen_before_chat_opens() {
        let mut core = Core::default();
        let mut m = Record::blank("", "Example", "blue");
        m.owner_id = "owner".into();
        let space = "be".repeat(32);
        let seed = "ab".repeat(32);
        m.spaces.push(Space::new(&space, "Drop", SpaceKind::Files, 0));
        core.circles.all.push(Circle { seed: seed.clone(), record: m, owner: String::new(), mine: false });
        circle_pages_begin(&mut core);
        core.circle_pages.dirty = true;
        follow(&mut core);
        assert!(core.circles.people.get(&seed).is_none_or(|p| p.seen.is_empty()));
        assert!(core.circle_pages.shown[&seed].members.contains_key("owner"));
        core.circles.settle();
        core.circle_pages.settle();
        core.circle_pages.rooms.get_mut(&space).unwrap().1.files = Some(BTreeMap::from([("kevin".into(), "Kevin".into())]));
        core.circle_pages.dirty = true;
        follow(&mut core);
        assert_eq!(core.circles.people[&seed].seen["kevin"], "Kevin");
        assert!(core.circles.fresh.now[&seed].people.contains("kevin"));
        assert!(!core.circles.gathered.contains(&seed));
        core.circles.settle();
        core.circle_pages.settle();
        core.circle_pages.rooms.get_mut(&space).unwrap().1.files = None;
        core.circle_pages.dirty = true;
        follow(&mut core);
        assert_eq!(core.circle_pages.shown[&seed].members["kevin"].name, "Kevin");
    }

    #[test]
    fn bylines_and_visitors() {
        let cases = Json::read(include_str!("../../vectors/circle_people_v1.json")).unwrap();
        for case in cases.list().unwrap() {
            let blend = case.get("blend") == Some(&Json::Bool(true));
            let mut m = Record::blank("", "Example", "blue");
            m.owner_id = "owner".into();
            m.banned.insert("out".into());
            let mut space = Space::new("room", "Talk", SpaceKind::Text, 0);
            if blend {
                space.rest.set("bl", super::super::blend::Host::new(&[1; 32]).write());
            }
            m.spaces.push(space);
            let c = Circle { seed: "seed".into(), record: m, owner: String::new(), mine: false };
            let mut circles = Circles { me: Some(Signer { id: "me".into(), key: vec![] }), ..Circles::default() };
            circles.was.insert("old".into(), "new".into());
            circles.was.insert("owner".into(), "new".into());
            let mut pages = Pages::default();
            let (_, room) = pages.rooms.entry("room".into()).or_default();
            for (i, it) in case.get("messages").unwrap().list().unwrap().iter().enumerate() {
                let p = it.list().unwrap();
                room.insert(
                    i.to_string(),
                    Writer {
                        from: p[0].str().unwrap().into(),
                        name: p[1].str().unwrap().into(),
                        tag: p[2].str().map(Into::into),
                        at: i as i64,
                        own: p[3] == Json::Bool(false),
                    },
                );
            }
            let Gathered { rows, seen, .. } = gather(&circles, &pages, &c);
            let shown: Vec<_> = rows
                .order
                .iter()
                .map(|id| {
                    let p = &rows.members[id];
                    json!([id.as_str(), p.name.as_str(), p.guest])
                })
                .collect();
            assert_eq!(case.get("shown"), Some(&Json::List(shown)));
            let expected: BTreeMap<_, _> =
                case.get("seen").unwrap().members().iter().map(|(id, n)| (id.clone(), n.str().unwrap().to_owned())).collect();
            assert_eq!(seen, expected);
            assert!(rows.since("seed", &rows).is_none());
        }
    }
}
