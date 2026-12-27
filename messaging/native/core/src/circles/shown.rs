//! What there is of the circles to show: all of it once, and after that what each turn changed. It has the answer to
//! everything that is asked of a circle as it is drawn, so a face works out nothing of its own.
use super::change::Change;
use super::engine::{Circles, Invited, Signer};
use super::record::{Circle, Record, Space, SpaceKind, SpaceWriters};
use super::relays::{CircleRelayState, Relay, Word};
use super::rights::{EVERYONE, Exception, Role};
use super::welcome::{CircleNews, Guarded, Note, admins_only_room, read_only_room};
use crate::json::{Json, Map};
use crate::{names, wire};
use std::collections::{BTreeMap, BTreeSet};

names! {
    /// How something came out that a person asked for.
    pub enum CircleDid {
        Done,
        /// It is so already.
        Same,
        /// It is not theirs to do, or could not be done now.
        Refused,
    }
}

wire! {
    /// The circles, or what changed of them.
    pub struct CirclesShown {
        pub notify: bool,
        pub channels_changed: bool,
        pub relays_changed: bool,
        pub opened: bool,
        /// Every circle's seed, in order; none where they are the same as before.
        pub order: Option<Vec<String>>,
        pub circles: Vec<CircleShown>,
        pub invites: Option<Vec<CircleInvite>>,
        /// For the owner: admins who went on under another key.
        pub asks: Option<Vec<CircleAdminAsk>>,
        /// People who go by another id now, by the old one.
        pub same: Option<Vec<CircleSame>>,
        /// The circles that were left.
        pub left: Option<Vec<CircleLeft>>,
    }
    /// One circle, each part of it only where it changed.
    pub struct CircleShown {
        pub seed: String,
        pub line: Option<CircleLine>,
        pub record: Option<CircleRecord>,
        pub pictures: Option<CirclePictures>,
        /// Those who were ever heard of there: the new ones, those with another name, and those to be forgotten.
        pub people: Vec<CirclePerson>,
        /// Everyone who is in its room now but this device, and who came and went since.
        pub here: Option<Vec<String>>,
        /// Includes this device while in the room. Zero means nobody is to be shown.
        pub online: i64,
        pub moved: Vec<CircleMoved>,
        /// What happened in it, the oldest first. Who came in after `since` is to be greeted.
        pub notes: Option<Vec<CircleNote>>,
        pub greetings: Option<Vec<u32>>,
        pub offered: Option<CircleRelayState>,
        pub waiting: Option<Vec<String>>,
        pub serving: Option<Vec<String>>,
        pub relays: Option<Vec<CircleRelay>>,
    }
    /// What is so of a circle on this device.
    pub struct CircleLine {
        /// The key of its owner in hex; empty where a link from long ago named none.
        pub owner: String,
        /// It was made by this identity.
        pub mine: bool,
        /// Its own room on the relay.
        pub room: String,
        /// Its link, without the relay it is on.
        pub link: String,
        /// More of its first records is to come, so that nothing in it is to be shown as missing.
        pub loading: bool,
        /// All its people were gathered once.
        pub gathered: bool,
        /// When the person last came into it, and when this device did.
        pub joined: i64,
        pub since: i64,
        /// Whether this device is in its room.
        pub open: bool,
        /// The number of its newest key, and whether this device still lacks that one.
        pub key: u32,
        pub lacking: bool,
        /// What `circle_seal` and `circle_open` take of its keys.
        pub keys: Vec<u8>,
        pub may_renew: bool,
        pub renewing: bool,
        /// The keys of all who say they are its owner, where more than one does.
        pub claims: Vec<String>,
        /// Those who are out of it, by one of their ids.
        pub out: Vec<String>,
    }
    /// What a circle's record says, as it is for the person who is signed in to.
    pub struct CircleRecord {
        /// The record itself, as it is said to others.
        pub said: String,
        /// Whether it has come: of a circle joined by a link only the name is known before.
        pub signed: bool,
        pub awaiting: bool,
        pub space_count: Option<u32>,
        pub version: i64,
        /// Its owner's key in hex.
        pub key: String,
        /// The ids of its owner and of who signed it last.
        pub owner: String,
        pub by: String,
        pub name: String,
        pub hue: String,
        pub icon: String,
        /// As they are listed.
        pub spaces: Vec<CircleSpace>,
        pub groupings: Vec<String>,
        /// The highest first.
        pub roles: Vec<CircleRole>,
        /// What everyone may do.
        pub everyone: u32,
        /// People with a part in it, those who stand alike together, and then anyone else.
        pub stands: Vec<CircleStand>,
        pub rest: CircleStand,
        pub anonymous: CircleStand,
        pub may_create_role: bool,
        /// Admins other than its owner.
        pub admins: Vec<String>,
        pub banned: Vec<String>,
        pub kicked: Vec<CirclePutOut>,
        /// Those let in for nothing.
        pub comped: Vec<String>,
        /// The word it is found by.
        pub word: Option<String>,
        pub welcome: String,
        /// Where who comes in lands, where they are greeted, and where the circle's news is told.
        pub welcome_space: Option<String>,
        pub greet_space: Option<String>,
        pub system_space: Option<String>,
        pub plugins: Vec<CirclePlugin>,
        /// The automod's rules, and what is asked for being in it, as JSON.
        pub automod: Option<String>,
        pub pay: Option<String>,
        /// It asks for something that this version can't make out.
        pub pay_broken: bool,
    }
    /// A circle's small pictures, and as JSON where each whole one is.
    pub struct CirclePictures {
        pub picture: Option<String>,
        pub picture_file: Option<String>,
        pub banner: Option<String>,
        pub banner_file: Option<String>,
    }
    pub struct CircleSpace {
        pub seed: String,
        pub name: String,
        pub kind: SpaceKind,
        /// Its kind is one that a newer version of the app made.
        pub odd: bool,
        pub grouping: Option<String>,
        pub writers: SpaceWriters,
        pub texter: Option<String>,
        pub admins_by: Option<String>,
        pub previous: Vec<String>,
        pub read_only: bool,
        pub admins_only: bool,
        /// How many seconds lie between two messages of one person.
        pub slow: i64,
        /// Whose word counts there, by their key.
        pub owner: String,
        /// Several circles share it, or may; and whether one more is in it.
        pub blend: bool,
        pub shared: bool,
        /// Since when it is open to the web, 0 once it was closed; and whether it can be.
        pub web: Option<i64>,
        pub web_open: bool,
        pub may_be_on_web: bool,
        /// The rooms the relay guards for it.
        pub chat: Option<CircleGuard>,
        pub call: Option<CircleGuard>,
        pub exceptions: Vec<CircleException>,
        /// All else that is said of it, as JSON: other parts of the app write it.
        pub rest: String,
    }
    /// A room that the relay lets no one into, or write in, but by the circle's list of admins.
    pub struct CircleGuard {
        pub room: String,
        /// What it is joined with, as JSON.
        pub join: String,
    }
    /// What a space allows and refuses one role, or `@` for everyone. Rights are bits, each by its place in `CircleRight`.
    pub struct CircleException {
        pub role: String,
        pub allow: u32,
        pub deny: u32,
    }
    pub struct CircleRole {
        pub id: String,
        pub name: String,
        pub hue: String,
        pub rights: u32,
        pub holders: u32,
        /// Whether the person may change it and give it.
        pub mine: bool,
    }
    /// How some people stand in a circle.
    pub struct CircleStand {
        pub ids: Vec<String>,
        /// Their roles, the highest first, and the colour of their names.
        pub roles: Vec<String>,
        pub hue: Option<String>,
        /// The less the higher.
        pub rank: i32,
        pub admin: bool,
        pub granted: bool,
        pub moderates: bool,
        /// What they may do in the circle, and in each of its spaces in order.
        pub rights: u32,
        pub in_spaces: Vec<u32>,
        /// What they were allowed in each by name.
        pub direct: Vec<u32>,
        /// Whether the person may put them out, change what they may do, and do that from the short menu.
        pub removable: bool,
        pub editable: bool,
        pub quickly: bool,
    }
    pub struct CirclePutOut {
        pub id: String,
        pub at: i64,
    }
    pub struct CirclePlugin {
        pub id: String,
        pub on: bool,
        /// All that is set of it, as JSON.
        pub choices: String,
    }
    pub struct CirclePerson {
        pub id: String,
        /// None where they are to be forgotten.
        pub name: Option<String>,
    }
    pub struct CircleMoved {
        pub id: String,
        pub here: bool,
    }
    pub struct CircleNote {
        pub news: CircleNews,
        /// Whom or what it is of, and the name it went by.
        pub id: String,
        pub name: String,
        /// The host of a blend.
        pub more: String,
        pub at: i64,
    }
    /// A relay that someone runs for a circle.
    pub struct CircleRelay {
        pub relay: String,
        pub state: CircleRelayState,
        /// It is over, and it was the circle that ended it.
        pub ended_by_circle: bool,
        pub offer: Option<CircleRelayWord>,
        pub grant: Option<CircleRelayWord>,
    }
    pub struct CircleRelayWord {
        pub by: String,
        pub address: String,
        pub direct: Option<String>,
        pub disk: i64,
        pub up: i64,
        pub down: i64,
        pub at: i64,
        /// Of a grant, when it is over.
        pub until: i64,
        /// The word as it was signed, as JSON.
        pub said: String,
    }
    pub struct CircleInvite {
        pub circle: CircleShown,
        /// Who sent it; empty for a link alone.
        pub from: String,
        pub at: i64,
        pub later: bool,
        pub by_link: bool,
        /// It came in this run of the app, and the person has not seen it yet.
        pub fresh: bool,
    }
    /// An admin went on under another key: whether they are one again is the owner's to say.
    pub struct CircleAdminAsk {
        pub seed: String,
        pub old: String,
        pub now: String,
        pub name: String,
    }
    pub struct CircleSame {
        pub old: String,
        pub now: String,
    }
    pub struct CircleLeft {
        pub seed: String,
        /// Not to be taken in again by what another device has.
        pub gone: bool,
        /// When the person left it, for the account's other devices; 0 where they did not themself.
        pub at: i64,
    }
}

/// What this turn changed that is shown.
#[derive(Default)]
pub(super) struct Fresh {
    pub order: bool,
    pub invites: bool,
    pub asks: bool,
    pub same: bool,
    pub left: bool,
    /// Another person looks at it: what they may do is another.
    pub rights: bool,
    pub(super) now: BTreeMap<String, FreshIn>,
    /// What came of the past, and is shown at once with the rest of it.
    late: BTreeMap<String, FreshIn>,
}

#[derive(Default)]
pub(super) struct FreshIn {
    pub line: bool,
    pub record: bool,
    pub pictures: bool,
    pub people: BTreeSet<String>,
    pub here: bool,
    pub moved: BTreeMap<String, bool>,
    pub notes: bool,
    pub relays: bool,
    pub(super) whole: bool,
}

impl Fresh {
    /// Everything of these circles, and of what is around them.
    pub fn all(circles: &[Circle]) -> Self {
        let mut it = Self { order: true, invites: true, asks: true, same: true, left: true, ..Self::default() };
        circles.iter().for_each(|circle| it.whole(&circle.seed));
        it
    }
    pub fn of(&mut self, seed: &str, late: bool) -> &mut FreshIn {
        if late { &mut self.late } else { &mut self.now }.entry(seed.into()).or_default()
    }
    pub fn whole(&mut self, seed: &str) {
        self.of(seed, false).whole = true;
    }
    pub fn forget(&mut self, seed: &str) {
        self.now.remove(seed);
        self.late.remove(seed);
    }
    pub fn record(&mut self, seed: &str, was: &Record, now: &Record, late: bool) {
        let it = self.of(seed, late);
        (it.line, it.record) = (true, true);
        it.pictures |= pictures(was) != pictures(now);
        // Whether a relay is in use depends on whether whoever granted it may.
        it.relays |= was.signers() != now.signers();
    }
    /// A live join shows the whole list of notes. Include the people already in that list
    /// in the same update. A replayed record can still wait for the rest of its versions.
    pub fn show_joins(&mut self, seed: &str) {
        let Some(past) = self.late.get_mut(seed) else { return };
        let now = self.now.entry(seed.into()).or_default();
        now.notes |= std::mem::take(&mut past.notes);
        now.people.append(&mut past.people);
        if !past.record {
            now.line |= past.line;
            self.late.remove(seed);
        }
    }
    /// What came of the past is shown now.
    pub fn show(&mut self) {
        for (seed, late) in std::mem::take(&mut self.late) {
            let it = self.now.entry(seed).or_default();
            it.line |= late.line;
            it.record |= late.record;
            it.pictures |= late.pictures;
            it.notes |= late.notes;
            it.people.extend(late.people);
        }
    }
    pub fn clear(&mut self) {
        *self = Self { late: std::mem::take(&mut self.late), ..Self::default() };
    }
}

/// Everything, or only what is fresh; none where nothing is.
pub(super) fn shown(circles: &Circles, all: bool, now: i64) -> Option<CirclesShown> {
    let fresh = &circles.fresh;
    let marks = [fresh.order, fresh.invites, fresh.asks, fresh.same, fresh.left, fresh.rights, !fresh.now.is_empty()];
    if !all && !marks.contains(&true) {
        return None;
    }
    let none = FreshIn::default();
    let of = |circle: &Circle| {
        let fresh = fresh.now.get(&circle.seed).unwrap_or(&none);
        (all || circles.fresh.rights || circles.fresh.now.contains_key(&circle.seed)).then(|| circles.shown(circle, fresh, all || fresh.whole, now))
    };
    let circles_now: Vec<_> = circles.all.iter().filter_map(of).collect();
    let channels_changed = all || fresh.order || circles_now.iter().any(|c| c.record.is_some() || c.pictures.is_some());
    let relays_changed = circles_now.iter().any(|c| c.relays.is_some());
    let mut notify = channels_changed || relays_changed || fresh.invites || fresh.asks || fresh.same || fresh.left;
    let mut opened = false;
    for c in &circles_now {
        notify |= c.notes.is_some() || c.people.iter().any(|p| p.name.is_none());
        if let Some(line) = &c.line {
            let was = circles.visible.get(&c.seed);
            opened |= line.open && (all || was.is_none_or(|it| !it.open));
            notify |= was.is_none_or(|it| !it.matches(line));
        }
    }
    Some(CirclesShown {
        notify,
        channels_changed,
        relays_changed,
        opened,
        order: (all || fresh.order).then(|| circles.seeds()),
        circles: circles_now,
        invites: (all || fresh.invites || fresh.rights).then(|| circles.invites.iter().map(|invite| circles.invite_shown(invite, now)).collect()),
        asks: (all || fresh.asks || fresh.rights).then(|| circles.asks_shown()),
        same: (all || fresh.same).then(|| circles.was.keys().map(|old| CircleSame { old: old.clone(), now: circles.same(old).into() }).collect()),
        left: (all || fresh.left).then(|| circles.left_shown()),
    })
}

/// A circle as `me` would see it, and nothing of what is known beside its record.
pub(super) fn read(circle: Circle, me: &str) -> CircleShown {
    let me = Some(Signer { id: me.into(), key: vec![] });
    Circles { me, ..Circles::default() }.shown(&circle, &FreshIn::default(), true, 0)
}

/// A record as a change by `me` would leave it.
pub(super) fn after(was: &Record, me: &str, change: Change) -> Option<CircleRecord> {
    let of = |next: Record| read(Circle { seed: String::new(), owner: next.owner.clone(), record: next, mine: false }, me).record;
    was.after(me, change).and_then(of)
}

pub(super) fn online(open: bool, others: usize) -> i64 {
    if open { others as i64 + 1 } else { 0 }
}

impl Circles {
    fn shown(&self, circle: &Circle, fresh: &FreshIn, all: bool, now: i64) -> CircleShown {
        let seed = &circle.seed;
        let rights = self.fresh.rights;
        let people = self.people.get(seed);
        let person = |id: &String| CirclePerson { id: id.clone(), name: people.and_then(|people| people.seen.get(id)).cloned() };
        let everyone = || people.map(|people| people.seen.keys().map(person).collect()).unwrap_or_default();
        let room = self.rooms.get(seed);
        let record = (all || rights || fresh.record).then(|| {
            let mut it = record(&circle.record, circle, self.my_id());
            if !self.reseeded.is_empty() {
                for space in &mut it.spaces {
                    space.previous = self.reseeded.iter().filter(|(_, dest)| **dest == space.seed).map(|(source, _)| source.clone()).collect();
                }
            }
            it
        });
        let relays = (all || fresh.relays || rights).then(|| {
            let relays = self.relays.get(seed).into_iter().flatten();
            let mut rows: Vec<_> = relays.map(|(id, relay)| shown_relay(id, relay, &circle.record, now)).collect();
            rows.sort_by_key(|r| match r.state {
                CircleRelayState::Offered => r.offer.as_ref().map(|o| o.at),
                _ => None,
            });
            rows
        });
        let notes: Option<Vec<_>> = (all || fresh.notes).then(|| people.map(|people| people.notes.iter().map(note).collect()).unwrap_or_default());
        let since = people.and_then(|p| p.since).unwrap_or(0);
        let greetings = notes
            .as_ref()
            .map(|items| items.iter().enumerate().filter(|(_, n)| n.news == CircleNews::Joined && n.at > since).map(|(i, _)| i as u32).collect());
        CircleShown {
            seed: seed.clone(),
            line: (all || rights || fresh.line).then(|| self.line(circle)),
            record,
            pictures: (all || fresh.pictures).then(|| pictures(&circle.record)),
            people: if all { everyone() } else { fresh.people.iter().map(person).collect() },
            here: (all || fresh.here).then(|| room.map(|room| room.present.iter().cloned().collect()).unwrap_or_default()),
            online: online(room.and_then(|room| room.in_at).is_some(), room.map_or(0, |r| r.present.len())),
            moved: if all || fresh.here {
                vec![]
            } else {
                fresh.moved.iter().map(|(id, here)| CircleMoved { id: id.clone(), here: *here }).collect()
            },
            notes,
            greetings,
            offered: relays
                .as_ref()
                .and_then(|rows| rows.iter().rev().find(|r| r.offer.as_ref().is_some_and(|o| o.by == self.my_id())).map(|r| r.state)),
            waiting: relays
                .as_ref()
                .map(|rows| rows.iter().filter(|r| r.state == CircleRelayState::Offered && r.offer.is_some()).map(|r| r.relay.clone()).collect()),
            serving: relays
                .as_ref()
                .map(|rows| rows.iter().filter(|r| r.state == CircleRelayState::Accepted && r.grant.is_some()).map(|r| r.relay.clone()).collect()),
            relays,
        }
    }

    fn line(&self, circle: &Circle) -> CircleLine {
        let seed = &circle.seed;
        let visible = self.visible_line(circle);
        CircleLine {
            owner: visible.owner,
            mine: circle.mine,
            room: circle.room(),
            link: circle.link(None),
            loading: visible.loading,
            gathered: self.gathered.contains(seed),
            joined: visible.joined,
            since: self.people.get(seed).and_then(|people| people.since).unwrap_or(0),
            open: visible.open,
            key: self.keys.as_ref().map_or(0, |keys| keys.known(seed)),
            lacking: self.keys.as_ref().is_none_or(|keys| keys.lacking(seed)),
            keys: self.keys.as_ref().map(|keys| keys.ring(seed).write()).unwrap_or_default(),
            may_renew: visible.may_renew,
            renewing: visible.renewing,
            claims: visible.claims,
            out: visible.out,
        }
    }

    fn invite_shown(&self, invite: &Invited, now: i64) -> CircleInvite {
        let Invited { circle, from, at, later, by_link, fresh } = invite;
        let (from, circle) = (from.clone(), self.shown(circle, &FreshIn::default(), true, now));
        CircleInvite { circle, from, at: *at, later: *later, by_link: *by_link, fresh: *fresh }
    }

    fn asks_shown(&self) -> Vec<CircleAdminAsk> {
        let mine = |seed: &str| self.held(seed).is_some_and(|circle| circle.record.owner_id == self.my_id());
        let name = |seed: &str, id: &str| self.name_of(seed, id);
        let asks = self.asks.iter().filter(|ask| mine(&ask.seed));
        asks.map(|ask| {
            let name = Some(name(&ask.seed, &ask.now)).filter(|it| !it.is_empty()).unwrap_or_else(|| name(&ask.seed, &ask.old));
            CircleAdminAsk { seed: ask.seed.clone(), old: ask.old.clone(), now: ask.now.clone(), name }
        })
        .collect()
    }

    fn left_shown(&self) -> Vec<CircleLeft> {
        let gone: BTreeSet<&String> = self.gone.iter().collect();
        let all: BTreeSet<&String> = self.left.keys().chain(&self.gone).collect();
        let at = |seed: &String| self.left.get(seed).copied().unwrap_or(0).max(0);
        all.into_iter().map(|seed| CircleLeft { seed: seed.clone(), gone: gone.contains(seed), at: at(seed) }).collect()
    }
}

fn json(map: Option<&Map>) -> Option<String> {
    map.map(|map| Json::Map(map.clone()).to_string())
}

fn pictures(record: &Record) -> CirclePictures {
    CirclePictures {
        picture: record.picture.clone(),
        picture_file: json(record.picture_file()),
        banner: record.banner().map(Into::into),
        banner_file: json(record.banner_file()),
    }
}

pub(super) fn note(note: &Note) -> CircleNote {
    let Note { news, id, name, more, at } = note.clone();
    CircleNote { news, id, name, more, at }
}

fn shown_relay(id: &str, relay: &Relay, record: &Record, now: i64) -> CircleRelay {
    let word = |word: &Word| CircleRelayWord {
        by: word.by.clone(),
        address: word.address.clone(),
        direct: word.direct.clone(),
        disk: word.limits.disk,
        up: word.limits.up,
        down: word.limits.down,
        at: word.at,
        until: word.until,
        said: word.said.to_string(),
    };
    CircleRelay {
        relay: id.into(),
        state: relay.state(record, now),
        ended_by_circle: relay.ended_by_circle(record, now),
        offer: relay.offer.as_ref().map(word),
        grant: relay.grant.as_ref().map(word),
    }
}

fn record(record: &Record, circle: &Circle, me: &str) -> CircleRecord {
    let ordered = record.ordered();
    let text = |it: Option<&str>| it.map(str::to_owned);
    let pay = record.rest.get("pay").filter(|pay| !pay.is_null());
    let plugins = record.rest.get("pl").and_then(Json::map).into_iter().flat_map(|all| &all.0);
    CircleRecord {
        said: record.write().to_string(),
        signed: record.signature.is_some(),
        awaiting: circle.is_waiting(),
        space_count: (record.signature.is_some() || !ordered.is_empty()).then_some(ordered.len() as u32),
        version: record.version,
        key: record.owner.clone(),
        owner: record.owner_id.clone(),
        by: record.by.clone().unwrap_or_default(),
        name: record.name.clone(),
        hue: record.hue.clone(),
        icon: record.icon.clone(),
        spaces: ordered.iter().map(|space| shown_space(record, circle, space)).collect(),
        groupings: record.groupings(),
        roles: record.roles.iter().map(|role| shown_role(record, me, role)).collect(),
        everyone: record.everyone().bits(),
        stands: stands(record, me, &ordered),
        rest: stand(record, me, EVERYONE, &ordered, vec![]),
        anonymous: stand(record, me, "", &ordered, vec![]),
        may_create_role: !me.is_empty() && record.rights_of(me).has(super::CircleRight::Roles),
        admins: record.signers().into_iter().filter(|id| *id != record.owner_id).collect(),
        banned: record.banned.iter().cloned().collect(),
        kicked: record.kicked.iter().map(|(id, at)| CirclePutOut { id: id.clone(), at: *at }).collect(),
        comped: record.comped().into_iter().map(Into::into).collect(),
        word: text(record.word()),
        welcome: record.welcome_text(),
        welcome_space: text(record.welcome_space()),
        greet_space: text(record.greet_space()),
        system_space: text(record.system_space()),
        plugins: plugins.filter_map(|(id, one)| Some(CirclePlugin { id: id.clone(), on: record.plugin_on(id)?, choices: one.to_string() })).collect(),
        automod: record.rest.get("am").filter(|it| it.map().is_some()).map(Json::to_string),
        pay: pay.map(Json::to_string),
        pay_broken: record.terms_broken(),
    }
}

fn shown_role(record: &Record, me: &str, role: &Role) -> CircleRole {
    CircleRole {
        id: role.id.clone(),
        name: role.name.clone(),
        hue: role.hue.clone(),
        rights: role.rights.bits(),
        holders: record.holders(&role.id) as u32,
        mine: record.may_manage(me, &role.id),
    }
}

fn shown_space(record: &Record, circle: &Circle, space: &Space) -> CircleSpace {
    let channel = circle.channel(space);
    let guard = |guarded: Option<Guarded>| guarded.map(|it| CircleGuard { room: it.room, join: it.join.to_string() });
    let exception = |(role, one): (&String, &Exception)| CircleException { role: role.clone(), allow: one.allow.bits(), deny: one.deny.bits() };
    CircleSpace {
        seed: space.seed.clone(),
        name: space.name.clone(),
        kind: space.kind,
        odd: space.odd_kind.is_some(),
        grouping: space.grouping.clone(),
        writers: space.writers(),
        texter: space.rest.get("sms").and_then(|sms| sms.get_text("by")),
        admins_by: channel.only_admins_of,
        previous: vec![],
        read_only: space.read_only(),
        admins_only: space.admins_only(),
        slow: space.slow(),
        owner: channel.owner,
        blend: channel.blend,
        shared: space.is_shared(),
        web: channel.web,
        web_open: channel.web.is_some_and(|at| at > 0),
        may_be_on_web: space.may_be_on_web() && record.rest.get("pay").is_none_or(Json::is_null),
        chat: guard(read_only_room(record, space).filter(|_| !channel.blend)),
        call: guard(admins_only_room(record, space)),
        exceptions: record.exceptions.get(&space.seed).into_iter().flatten().map(exception).collect(),
        rest: Json::Map(space.rest.clone()).to_string(),
    }
}

/// These groups also determine the first appearance of people known only by role.
pub(super) fn stand_groups<'a>(record: &'a Record, me: &str) -> impl Iterator<Item = Vec<String>> + 'a {
    let direct: BTreeSet<&String> = {
        let all = record.rest.get("mg1").and_then(Json::map).into_iter().flat_map(|all| &all.0);
        all.filter_map(|(_, people)| people.map()).flat_map(|people| people.0.iter().map(|(id, _)| id)).collect()
    };
    let me = Some(me.to_owned()).filter(|me| !me.is_empty());
    let named = record.signers().into_iter().chain(record.given.keys().cloned()).chain(record.banned.iter().cloned());
    let everyone: BTreeSet<String> = named.chain(direct.iter().map(|id| (*id).clone())).chain(me.clone()).collect();
    let mut alike: BTreeMap<_, Vec<String>> = BTreeMap::new();
    for id in everyone {
        let alone = (id == record.owner_id || Some(&id) == me.as_ref() || direct.contains(&id)).then(|| id.clone());
        let roles: Vec<&str> = record.roles_of(&id).map(|role| role.id.as_str()).collect();
        alike.entry((alone, record.banned.contains(&id), record.is_admin(&id), roles)).or_default().push(id);
    }
    alike.into_values()
}

/// Everyone a record says something of, those who stand alike together.
fn stands(record: &Record, me: &str, spaces: &[&Space]) -> Vec<CircleStand> {
    stand_groups(record, me).map(|ids| stand(record, me, &ids[0].clone(), spaces, ids)).collect()
}

fn stand(record: &Record, me: &str, id: &str, spaces: &[&Space], ids: Vec<String>) -> CircleStand {
    CircleStand {
        ids,
        roles: record.roles_of(id).map(|role| role.id.clone()).collect(),
        hue: record.hue_of(id).map(Into::into),
        rank: record.rank(id),
        admin: !id.is_empty() && record.can_sign(id),
        granted: !id.is_empty() && id != record.owner_id && record.can_sign(id),
        moderates: !id.is_empty() && (id == record.owner_id || record.rights_of(id).has(super::CircleRight::Circle)),
        rights: if id.is_empty() { 0 } else { record.rights_of(id).bits() },
        in_spaces: spaces.iter().map(|space| if id.is_empty() { 0 } else { record.rights_in(id, &space.seed).bits() }).collect(),
        direct: spaces.iter().map(|space| record.direct(id, space).bits()).collect(),
        removable: !me.is_empty() && record.may_remove(me, id),
        editable: !me.is_empty() && record.may_edit(me, id),
        quickly: !me.is_empty() && record.may_edit_quickly(me, id),
    }
}

/// Only data affecting a visible row. A key refresh alone should not repaint a drawer.
pub(super) struct Visible {
    owner: String,
    loading: bool,
    joined: i64,
    may_renew: bool,
    renewing: bool,
    claims: Vec<String>,
    out: Vec<String>,
    open: bool,
}

impl Visible {
    fn matches(&self, line: &CircleLine) -> bool {
        self.owner == line.owner
            && self.loading == line.loading
            && self.joined == line.joined
            && self.may_renew == line.may_renew
            && self.renewing == line.renewing
            && self.claims == line.claims
            && self.out == line.out
    }
}

impl Circles {
    pub(super) fn remember_lines(&mut self) {
        if self.fresh.order {
            self.visible.retain(|seed, _| self.all.iter().any(|c| c.seed == *seed));
        }
        if !self.fresh.rights && self.fresh.now.is_empty() {
            return;
        }
        for circle in &self.all {
            if self.fresh.rights || self.fresh.now.get(&circle.seed).is_some_and(|f| f.line || f.whole) {
                self.visible.insert(circle.seed.clone(), self.visible_line(circle));
            }
        }
    }
    fn visible_line(&self, circle: &Circle) -> Visible {
        let (seed, record) = (&circle.seed, &circle.record);
        let out: BTreeSet<_> = record.banned.iter().chain(record.kicked.keys()).collect();
        Visible {
            owner: circle.owner.clone(),
            loading: self.is_loading(circle),
            joined: self.joined_at(seed),
            may_renew: self.keys.is_some() && self.i_sign(seed),
            renewing: self.renewing.contains(seed),
            claims: self.owner_claims(seed),
            out: out.into_iter().filter(|id| self.is_out(seed, record, id)).cloned().collect(),
            open: self.rooms.get(seed).is_some_and(|room| room.in_at.is_some()),
        }
    }
}
