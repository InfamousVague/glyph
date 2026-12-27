//! What the circles sharing a space say to one another in its room.
use super::blend::{HOST, Place, Roster, Tag, blend_id, greeting, guest_words, seal_said};
use super::blends;
use super::engine::{Circles, finish};
use super::keys::BlendKeys;
use super::links::{Invite, Offer};
use super::outside::{circle_done, signed};
use super::pages::room_name;
use super::record::{Circle, SpaceKind};
use super::rights::CircleRight;
use super::shown::CircleDid;
use super::turns::{CirclePurpose, InviteAnswer};
use super::welcome::{CircleNews, Note};
use crate::crypto::random;
use crate::files::unhex;
use crate::json::{Json, Map};
use crate::running::Core;
use crate::spaces::room::room_tell;
use crate::text::units;
use crate::time::{MINUTE, SECOND};
use crate::{calls, json, names, wire};
use std::collections::{BTreeMap, BTreeSet};

const KEPT: &str = "circles_blends";
const OFFERS: usize = 12;
const NOTES: usize = 60;
const ASK: i64 = 20 * SECOND;
const SWEEP: i64 = 12 * SECOND;

#[derive(Default)]
pub(super) struct Sharing {
    rosters: BTreeMap<String, Roster>,
    said: BTreeMap<String, String>,
    pub(crate) keys: BlendKeys,
    notes: BTreeMap<String, Vec<Note>>,
    speak: BTreeMap<String, String>,
    offers: Vec<Offer>,
    fresh: BTreeSet<String>,
    signing: BTreeMap<String, String>,
    asked: BTreeMap<String, i64>,
    sweep: BTreeMap<String, i64>,
    came: Vec<BlendArrival>,
    pub(super) changed: bool,
    dirty: bool,
}

fn map<'a, T>(items: impl Iterator<Item = (&'a String, T)>) -> Map
where
    T: Into<Json>,
{
    Map(items.map(|(k, v)| (k.clone(), v.into())).collect())
}

impl Sharing {
    fn read(text: &str) -> Self {
        let Some(j) = Json::read(text) else { return Self::default() };
        let pairs = |k| j.get(k).map_or(&[][..], Json::members).iter();
        let strings = |k| pairs(k).filter_map(|(k, v)| Some((k.clone(), v.str()?.into()))).collect();
        let rosters = pairs("r").filter_map(|(seed, j)| Some((seed.clone(), Roster::read(j).filter(|r| &r.seed == seed)?))).collect();
        let notes = pairs("n").filter_map(|(k, v)| Some((k.clone(), v.list()?.iter().filter_map(Note::read).take(NOTES).collect()))).collect();
        let offers = j.get("o").and_then(Json::list).unwrap_or_default().iter().filter_map(Offer::read).take(OFFERS).collect();
        let keys = j.get("k").map(BlendKeys::read).unwrap_or_default();
        Self { rosters, said: strings("s"), keys, notes, speak: strings("a"), offers, ..Default::default() }
    }
    fn write(&self) -> String {
        let strings = |m: &BTreeMap<String, String>| map(m.iter().map(|(k, v)| (k, v.clone())));
        let rosters = map(self.rosters.iter().map(|(k, v)| (k, v.write())));
        let notes = map(self.notes.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| (k, v.iter().map(Note::write).collect::<Vec<_>>())));
        let offers = self.offers.iter().map(Offer::write).collect::<Vec<_>>();
        json!({"r":rosters,"s":strings(&self.said),"k":self.keys.json(),"n":notes,"a":strings(&self.speak),"o":offers}).to_string()
    }
    pub(super) fn settle(&mut self) {
        self.came.clear();
        self.changed = false;
    }
    fn forget(&mut self, seed: &str) {
        self.rosters.remove(seed);
        self.keys.forget(seed);
        self.notes.remove(seed);
        self.speak.remove(seed);
        self.asked.remove(seed);
        self.sweep.remove(seed);
        let keep = |k: &String, _: &mut String| k != seed && k != &format!("r:{seed}") && !k.starts_with(&format!("h:{seed}:"));
        self.said.retain(keep);
        self.signing.retain(keep);
        self.dirty = true;
    }
    fn offer(&mut self, offer: Offer) -> String {
        let id = offer.invite.guest().id();
        self.offers.retain(|it| it.invite.guest().id() != id);
        self.offers.insert(0, offer);
        self.offers.truncate(OFFERS);
        self.fresh.retain(|id| self.offers.iter().any(|it| it.invite.guest().id() == *id));
        self.fresh.insert(id.clone());
        self.dirty = true;
        id
    }
    fn hold(&mut self, list: Roster, notify: Option<String>, now: i64) {
        let seed = list.seed.clone();
        let was = self.rosters.insert(seed.clone(), list);
        let list = &self.rosters[&seed];
        let notes = self.notes.entry(seed.clone()).or_default();
        let last = |id: &str| notes.iter().rev().find(|n| n.id == id).map(|n| n.news);
        let mut new = vec![];
        for place in list.places.iter().skip(1) {
            let tag = &place.tag;
            if last(&tag.id) == Some(CircleNews::BlendIn) {
                continue;
            }
            let at = if place.joined > 0 {
                place.joined
            } else if was.as_ref().is_some_and(|w| w.places.iter().all(|p| p.tag.id != tag.id)) {
                list.at
            } else {
                continue;
            };
            new.push(Note { news: CircleNews::BlendIn, id: tag.id.clone(), name: tag.name.clone(), at, more: String::new() });
            if let Some(space) = notify.as_ref().filter(|_| now.saturating_sub(at) < 2 * MINUTE) {
                self.came.push(BlendArrival { seed: seed.clone(), circle: tag.name.clone(), space: space.clone() });
            }
        }
        if let Some(was) = was.filter(|w| w.epoch < list.epoch) {
            for p in was.places.into_iter().skip(1) {
                if last(&p.tag.id) != Some(CircleNews::BlendOut) && list.places.iter().all(|it| it.tag.id != p.tag.id) {
                    new.push(Note { news: CircleNews::BlendOut, id: p.tag.id, name: p.tag.name, at: list.at, more: String::new() });
                }
            }
        }
        notes.extend(new);
        notes.sort_by_key(|n| n.at);
        notes.drain(..notes.len().saturating_sub(NOTES));
        self.dirty = true;
    }
}

pub(super) fn begin(core: &mut Core) {
    core.not_later("blend sweep");
    core.circle_pages.sharing = Sharing::read(core.kept(KEPT));
    core.circle_pages.dirty = true;
    core.circle_pages.sharing.changed = true;
}
pub(super) fn keep(core: &mut Core) {
    let sharing = &mut core.circle_pages.sharing;
    if std::mem::take(&mut sharing.dirty) {
        sharing.changed = true;
        let kept = sharing.write();
        core.keep(KEPT, kept);
    }
}

impl Circles {
    fn host(&self, seed: &str) -> Option<&Circle> {
        self.all.iter().find(|c| c.record.space(seed).and_then(|s| s.host()).is_some())
    }
    fn announce_in(&self, seed: &str) -> Option<String> {
        let host = self.host(seed)?;
        host.record.may(self.my_id(), None, CircleRight::Spaces).then_some(host.record.space(seed)?.name.clone())
    }
}

fn read_list(core: &mut Core, seed: &str, list: &Json) {
    if let Some(list) = Roster::read(list).filter(|r| r.seed == seed) {
        take(core, list);
    }
}

fn take(core: &mut Core, roster: Roster) {
    let circles = &*core.circles;
    let seed = &roster.seed;
    let host = circles.host(seed);
    let guests = || circles.all.iter().filter_map(|c| c.record.space(seed)?.guest());
    let owner = host.map(|h| h.owner.clone()).or_else(|| Some(guests().next()?.owner));
    let sharing = &mut core.circle_pages.sharing;
    if sharing.rosters.get(seed).is_some_and(|r| !r.is_older_than(&roster)) || !owner.is_some_and(|o| roster.trusted_for(&o)) {
        return;
    }
    for guest in guests() {
        if let Some(key) = roster.key_for(&guest.secret) {
            sharing.keys.take(seed, roster.epoch, &key, host.is_none(), core.now);
        }
    }
    let announce = circles.announce_in(seed);
    sharing.hold(roster, announce, core.now);
}

/// Consumes blend packets only once the host has begun this part, and only in the room they name.
pub(crate) fn heard(core: &mut Core, room: u32, from: &str, packet: &str) -> bool {
    if !core.circle_pages.begun {
        return false;
    }
    let Some(name) = core.rooms.blend_room(room) else { return false };
    let Some(body) = Json::read(packet) else { return false };
    let Some(kind @ ("blend" | "blend?" | "blend-hi" | "blend-bye")) = body.get_str("t") else { return false };
    let seed = core.circles.all.iter().flat_map(|c| &c.record.spaces).find(|s| s.is_blend() && room_name(&s.seed) == name);
    let Some(seed) = seed.map(|s| s.seed.clone()) else { return true };
    match kind {
        "blend" => {
            if let Some(list) = body.get("r") {
                read_list(core, &seed, list);
            }
        }
        "blend?" => {
            if core.circles.host(&seed).is_some()
                && let Some(r) = core.circle_pages.sharing.rosters.get(&seed)
            {
                let tell = json!({"t":"blend","to":from,"r":r.write()});
                room_tell(core, room, &tell.to_string(), false);
            }
        }
        _ => {
            if let (Some(id), Some(sealed)) = (body.get_str("i"), body.get_str("b")) {
                blends::heard(core, &seed, id, &kind[6..], sealed);
                finish(core);
            }
        }
    }
    true
}

fn ask(core: &mut Core, seed: &str) {
    let Some((room, true)) = core.rooms.place(&room_name(seed)) else { return };
    if core.rooms.blend_room(room).is_none() {
        return;
    }
    let now = core.now;
    let sharing = &mut core.circle_pages.sharing;
    if sharing.asked.get(seed).is_some_and(|then| now.saturating_sub(*then) < ASK) {
        return;
    }
    sharing.asked.insert(seed.into(), now);
    room_tell(core, room, r#"{"t":"blend?"}"#, false);
}

fn sweep(core: &mut Core) {
    let now = core.now;
    let due = &mut core.circle_pages.sharing.sweep;
    let seeds: Vec<_> = due.extract_if(.., |_, at| *at <= now).map(|(k, _)| k).collect();
    if let Some(next) = due.values().min().copied() {
        core.later("blend sweep", next - now, sweep);
    }
    for seed in seeds {
        if let Some(host) = core.circles.host(&seed).map(|h| h.seed.clone()) {
            blends::leave_out(core, &host, &seed, move |g| g.lapsed(now), |_, _| ());
        }
    }
    finish(core);
}

pub(super) fn sync(core: &mut Core) {
    let mut here = BTreeSet::new();
    let mut send = vec![];
    let sharing = &mut core.circle_pages.sharing;
    for c in &core.circles.all {
        for space in &c.record.spaces {
            if !space.is_blend() {
                continue;
            }
            here.insert(space.seed.clone());
            if let Some(host) = space.host()
                && let Some(key) = unhex(&host.key)
            {
                sharing.dirty |= sharing.keys.take(&space.seed, host.epoch, &key, true, core.now);
            }
            send.push((c.seed.clone(), space.seed.clone()));
        }
    }
    let old: BTreeSet<_> = sharing
        .rosters
        .keys()
        .chain(sharing.notes.keys())
        .chain(sharing.speak.keys())
        .chain(sharing.keys.seeds())
        .filter(|s| !here.contains(*s))
        .cloned()
        .collect();
    for seed in old {
        sharing.forget(&seed);
    }
    for (circle, seed) in send {
        say(core, &circle, &seed);
    }
}

fn say(core: &mut Core, circle: &str, seed: &str) {
    let Some(by) = core.circles.me.clone() else { return };
    let Some(c) = core.circles.held(circle).filter(|c| c.record.signature.is_some() && c.record.can_sign(&by.id)) else { return };
    let Some(space) = c.record.space(seed) else { return };
    let Some((room, true)) = core.rooms.place(&room_name(seed)) else { return };
    if core.rooms.blend_room(room).is_none() {
        return;
    }
    let sharing = &mut core.circle_pages.sharing;
    let (name, mark, guest) = if let Some(host) = space.host() {
        if sharing.rosters.get(seed).is_some_and(|r| r.epoch == host.epoch && r.version > c.record.version) {
            return;
        }
        let mark = json!([host.write(), c.record.name.as_str(), c.record.hue.as_str(), c.record.signers()]);
        (format!("r:{seed}"), mark, None)
    } else if let Some(g) = space.guest() {
        (format!("h:{seed}:{circle}"), greeting(&c.record), Some(g.id()))
    } else {
        return;
    };
    let text = mark.to_string();
    if sharing.said.get(&name) == Some(&text) || sharing.signing.get(&name) == Some(&text) {
        return;
    }
    let roster = if guest.is_none() { Roster::new(&c.record, space, &by.key, core.now, random) } else { None };
    let words = match (&guest, &roster) {
        (Some(id), _) => guest_words("hi", seed, id, &mark),
        (_, Some(r)) => r.words(),
        _ => return,
    };
    let (seed, circle, version) = (seed.to_owned(), circle.to_owned(), c.record.signature.clone());
    sharing.signing.insert(name.clone(), text.clone());
    signed(
        core,
        &by.id.clone(),
        words.as_bytes(),
        Box::new(move |core, signature| {
            let sharing = &mut core.circle_pages.sharing;
            if sharing.signing.get(&name) != Some(&text) {
                return;
            }
            sharing.signing.remove(&name);
            let Some(signature) = signature else { return };
            let Some(c) = core.circles.held(&circle) else { return };
            if c.record.signature != version || core.circles.my_id() != by.id {
                return say(core, &circle, &seed);
            }
            let Some(space) = c.record.space(&seed) else { return };
            if core.rooms.place(&room_name(&seed)) != Some((room, true)) || core.rooms.blend_room(room).is_none() {
                return;
            }
            let packet = if let Some(list) = roster {
                let list = list.signed(&signature);
                if !list.trusted_for(&c.owner) || sharing.rosters.get(&seed).is_some_and(|r| !r.is_older_than(&list)) {
                    return;
                }
                let body = json!({"t":"blend","r":list.write()});
                sharing.hold(list, core.circles.announce_in(&seed), core.now);
                body
            } else {
                let Some(body) = seal_said(&c.record, space, "hi", mark, &by.key, &signature, &random()) else { return };
                body
            };
            sharing.said.insert(name, text);
            sharing.dirty = true;
            room_tell(core, room, &packet.to_string(), true);
        }),
    );
}

wire! {
    pub struct InviteAge {
        pub days: Option<i64>,
        pub left: i64,
        pub lapsed: bool,
    }
    pub struct BlendArrival {
        pub seed: String,
        pub circle: String,
        pub space: String,
    }
    pub struct BlendHistory {
        pub seed: String,
        pub notes: Vec<super::shown::CircleNote>,
    }
    pub struct BlendInvitation {
        pub offer: super::blend::display::BlendWaiting,
        pub fresh: bool,
    }
    pub struct BlendView {
        pub keys: String,
        pub rosters: Vec<super::blend::display::BlendListRow>,
        pub histories: Vec<BlendHistory>,
        pub offers: Vec<BlendInvitation>,
        pub came: Vec<BlendArrival>,
        pub outside: Vec<String>,
        pub speaking: Vec<BlendSpeaker>,
        pub offered: Option<String>,
    }
    pub struct BlendSpeaker {
        pub seed: String,
        pub circle: String,
        pub here: Vec<String>,
        pub blended: bool,
        pub newest_at: i64,
        pub members: Vec<super::blend::display::BlendPlace>,
        pub host: Option<String>,
        pub owner: String,
        pub guests: Vec<String>,
    }
    pub struct BlendLink {
        pub seed: String,
        pub secret: String,
        pub owner: String,
        pub host_name: String,
        pub host_hue: String,
        pub name: String,
        pub kind: SpaceKind,
        pub made: i64,
    }
    pub struct BlendOpened {
        pub clear: Option<Vec<u8>>,
        pub unknown: bool,
        pub stale: bool,
        pub plain: bool,
    }
}
names! {
    pub enum BlendRefusal { Lapsed, Host, Joined, Rights }
}

fn view(core: &Core, first: bool) -> BlendView {
    let s = &core.circle_pages.sharing;
    let mut outside = vec![];
    let mut speaking = vec![];
    let mut all = BTreeSet::new();
    for c in &core.circles.all {
        for space in &c.record.spaces {
            let seed = &space.seed;
            if !space.is_blend() || !all.insert(seed) {
                continue;
            }
            let host = core.circles.host(seed);
            let chosen = s.speak.get(seed).and_then(|id| core.circles.held(id)).filter(|c| c.record.space(seed).is_some_and(|it| it.is_blend()));
            let mut here: Vec<_> = host.iter().map(|c| c.seed.clone()).collect();
            here.extend(core.circles.all.iter().filter(|c| c.record.space(seed).and_then(|s| s.guest()).is_some()).map(|c| c.seed.clone()));
            let members = if let Some(list) = s.rosters.get(seed) {
                list.places.clone()
            } else if let Some((record, h)) = host.and_then(|h| Some((&h.record, h.record.space(seed)?.host()?))) {
                h.places(record)
            } else {
                space
                    .guest()
                    .into_iter()
                    .map(|g| Place { tag: Tag { id: HOST.into(), name: g.name, hue: g.hue }, moderators: vec![], joined: 0 })
                    .collect()
            };
            let blended =
                host.is_none() || here.len() > 1 || host.and_then(|h| h.record.space(seed)?.host()).is_some_and(|h| h.joined().next().is_some());
            speaking.push(BlendSpeaker {
                newest_at: s.keys.newest_at(seed),
                seed: seed.clone(),
                circle: chosen.or(host).unwrap_or(c).seed.clone(),
                here,
                blended,
                members: members.into_iter().map(Into::into).collect(),
                host: host.map(|h| h.seed.clone()),
                owner: host.map(|h| h.record.owner.clone()).or_else(|| space.guest().map(|g| g.owner)).unwrap_or_default(),
                guests: core.circles.all.iter().filter(|c| c.record.space(seed).and_then(|s| s.guest()).is_some()).map(|c| c.seed.clone()).collect(),
            });
            if host.is_none()
                && let Some(list) = s.rosters.get(seed)
                && list.epoch >= i64::from(s.keys.newest(seed))
                && !core.circles.all.iter().filter_map(|c| c.record.space(seed)?.guest()).any(|g| list.has_box(&g.id()))
            {
                outside.push(seed.clone());
            }
        }
    }
    let offered = s.offers.iter().find(|o| !o.later && s.fresh.contains(&o.invite.guest().id())).map(|o| o.invite.guest().id());
    BlendView {
        offered,
        keys: s.keys.json().to_string(),
        rosters: s.rosters.values().cloned().map(Into::into).collect(),
        histories: s
            .notes
            .iter()
            .map(|(seed, notes)| BlendHistory { seed: seed.clone(), notes: notes.iter().map(super::shown::note).collect() })
            .collect(),
        offers: s.offers.iter().map(|o| BlendInvitation { offer: o.clone().into(), fresh: s.fresh.contains(&o.invite.guest().id()) }).collect(),
        came: if first { vec![] } else { s.came.clone() },
        outside,
        speaking,
    }
}

fn leave(core: &mut Core, work: u32, circle: &str, seed: &str) {
    let Some(c) = core.circles.held(circle).filter(|c| c.record.may(core.circles.my_id(), None, CircleRight::Spaces)) else {
        return circle_done(core, work, CircleDid::Refused, "");
    };
    let Some(guest) = c.record.space(seed).and_then(|s| s.guest()) else { return circle_done(core, work, CircleDid::Refused, "") };
    let Some(by) = core.circles.me.clone() else { return circle_done(core, work, CircleDid::Refused, "") };
    let body = json!({"bye":1,"at":core.now});
    let words = guest_words("bye", seed, &guest.id(), &body);
    let (circle, seed) = (circle.to_owned(), seed.to_owned());
    signed(
        core,
        &by.id.clone(),
        words.as_bytes(),
        Box::new(move |core, sig| {
            let Some(c) = core.circles.held(&circle).filter(|c| core.circles.my_id() == by.id && c.record.may(&by.id, None, CircleRight::Spaces))
            else {
                return circle_done(core, work, CircleDid::Refused, "");
            };
            let Some(space) = c.record.space(&seed).filter(|s| s.guest().as_ref() == Some(&guest)) else {
                return circle_done(core, work, CircleDid::Refused, "");
            };
            if let Some(signature) = sig
                && let Some((room, _)) = core.rooms.place(&room_name(&seed))
                && core.rooms.blend_room(room).is_some()
                && let Some(packet) = seal_said(&c.record, space, "bye", body, &by.key, &signature, &random())
            {
                room_tell(core, room, &packet.to_string(), true);
            }
            super::turns::circle_remove_space(core, work, &circle, &seed);
        }),
    );
}

calls! {
    now {
        /// When the invite was made and how long it may still be taken up.
        pub fn blend_invite_age(made: i64, joined: i64, now: i64) -> InviteAge {
            use crate::time::DAY;
            let days = (made > 0).then(|| now.saturating_sub(made).max(0) / DAY);
            InviteAge { days, left: super::blend::days_left(made, now), lapsed: joined == 0 && super::blend::expired(made, now) }
        }
        /// The first link as it came, including its relay.
        pub fn blend_link_in(text: &str) -> Option<String> {
            Invite::link_in(text).map(Into::into)
        }
        pub fn blend_link_read(text: &str) -> Option<BlendLink> {
            let Invite { seed, secret, owner, host_name, host_hue, name, kind, made } = Invite::from_link(text)?;
            Some(BlendLink { seed, secret, owner, host_name, host_hue, name, kind, made })
        }
        pub fn blend_link_make(invite: BlendLink, relay: Option<&str>) -> String {
            let BlendLink { seed, secret, owner, host_name, host_hue, name, kind, made } = invite;
            Invite { seed, secret, owner, host_name, host_hue, name, kind, made }.link(relay)
        }
        pub fn blend_identity(secret: &str) -> String {
            blend_id(secret)
        }
        pub fn blend_why(record: &str, me: &str, link: &str, now: i64) -> Option<BlendRefusal> {
            let Some(invite) = Invite::from_link(link) else { return Some(BlendRefusal::Lapsed) };
            if invite.lapsed(now) {
                return Some(BlendRefusal::Lapsed);
            }
            let Some(record) = Json::read(record).as_ref().and_then(super::Record::read) else { return Some(BlendRefusal::Rights) };
            if let Some(space) = record.space(&invite.seed) {
                return Some(if record.owner == invite.owner && space.host().is_some() {
                    BlendRefusal::Host
                } else {
                    BlendRefusal::Joined
                });
            }
            (!record.may(me, None, CircleRight::Spaces)).then_some(BlendRefusal::Rights)
        }
        /// The device's copy of one blend's keys is used by sockets and players between turns.
        pub fn blend_seal(keys: &str, seed: &str, base: &[u8], purpose: CirclePurpose, clear: &[u8]) -> Option<Vec<u8>> {
            BlendKeys::read(&Json::read(keys)?).seal(seed, base, purpose.into(), clear)
        }
        pub fn blend_open(
            keys: &str,
            seed: &str,
            base: &[u8],
            purpose: CirclePurpose,
            sealed: &[u8],
            now: i64,
            newest_at: i64,
        ) -> BlendOpened {
            let mut keys = BlendKeys::read(&Json::read(keys).unwrap_or(Json::Null));
            keys.learned(seed, newest_at);
            let it = keys.open(seed, base, purpose.into(), sealed, now);
            BlendOpened { clear: it.clear, plain: it.plain, unknown: it.unknown, stale: it.stale }
        }
    }
    turn {
        /// A room owned by a different running core reports its packet here.
        pub fn blend_packet(core: &mut Core, seed: &str, packet: &str) {
            let Some(body) = Json::read(packet) else {return};
            match body.get_str("t") {
                Some("blend") => if let Some(list) = body.get("r") {read_list(core, seed, list);},
                Some(kind @ ("blend-hi" | "blend-bye")) => {
                    if let (Some(id), Some(sealed)) = (body.get_str("i"), body.get_str("b")) {
                        blends::heard(core, seed, id, &kind[6..], sealed);
                        finish(core);
                    }
                }
                _ => {}
            }
        }
        /// A list handed over by a room running on a separate core.
        pub fn blend_list(core: &mut Core, seed: &str, list: &str) {
            if let Some(value) = Json::read(list) {
                read_list(core, seed, &value);
            }
        }
        /// A friend's offer on the direct connection.
        pub fn blend_incoming(core: &mut Core, state: Option<&str>, by: &str, envelope: &str) {
            let Some(body) = Json::read(envelope).filter(|j| state==Some("yes") && j.get_str("t") == Some("blend-invite")) else { return };
            if let Some(link) = body.get_str("l").filter(|l| units::length(l) <= 2000) {
                blend_offer(core, link, by);
            }
        }
        /// A link opened here or received from a friend.
        pub fn blend_offer(core: &mut Core, link: &str, from: &str) -> Option<String> {
            let invite = Invite::from_link(link)?;
            let id = invite.guest().id();
            if core.circles.all.iter().any(|c| c.record.space(&invite.seed).and_then(|s| s.guest()).is_some_and(|g| g.id() == id)) {
                return None;
            }
            let sharing = &mut core.circle_pages.sharing;
            let from = if from.is_empty() {
                sharing.offers.iter().find(|o| o.invite.guest().id() == id).map_or("", |it| &it.from)
            } else {
                from
            }
            .to_owned();
            let link = Invite::link_in(link).unwrap_or_else(|| units::trim(link)).into();
            Some(sharing.offer(Offer { link, invite, from, at: core.now, later: false }))
        }
        pub fn blend_answer(core: &mut Core, id: &str, answer: InviteAnswer) {
            let s = &mut core.circle_pages.sharing;
            let Some(i) = s.offers.iter().position(|o| o.invite.guest().id() == id) else { return };
            match answer {
                InviteAnswer::Later => s.offers[i].later = true,
                InviteAnswer::Dismiss | InviteAnswer::Accept => {
                    s.offers.remove(i);
                }
                InviteAnswer::Seen => {}
            }
            s.fresh.remove(id);
            s.dirty = true;
        }
        pub fn blend_speak(core: &mut Core, seed: &str, circle: &str) {
            if !core.circles.held(circle).and_then(|c| c.record.space(seed)).is_some_and(|s| s.is_blend()) {
                return;
            }
            let s = &mut core.circle_pages.sharing;
            if s.speak.get(seed).is_none_or(|had| had != circle) {
                s.speak.insert(seed.into(), circle.into());
                s.dirty = true;
            }
        }
        pub fn blend_opened(core: &mut Core, seed: &str) {
            if core.circle_pages.sharing.keys.newest(seed) == 0 {
                ask(core, seed)
            }
            let now = core.now;
            if core.circles.announce_in(seed).is_some()
                && core
                    .circles
                    .host(seed)
                    .and_then(|c| c.record.space(seed)?.host())
                    .is_some_and(|h| h.circles.iter().any(|g| g.lapsed(now)))
            {
                core.circle_pages.sharing.sweep.entry(seed.into()).or_insert(now + SWEEP);
                if !core.is_later("blend sweep") {
                    core.later("blend sweep", SWEEP, sweep);
                }
            }
            sync(core);
        }
        pub fn blend_ask(core: &mut Core, seed: &str) {
            ask(core, seed)
        }
        pub fn blend_settled(core: &mut Core, seed: &str) {
            let s = &mut core.circle_pages.sharing;
            s.dirty |= s.keys.settled(seed);
        }
        pub fn blend_bring(core: &mut Core, work: u32, circle: &str, seed: &str, guest: &str) {
            blends::bring(core, work, circle, seed, guest);
            finish(core);
        }
        pub fn blend_leave(core: &mut Core, work: u32, circle: &str, seed: &str) {
            leave(core, work, circle, seed);
            finish(core);
        }
    }
    feed {
        pub fn blends_shown(core: &Core, first: bool) -> Option<BlendView> {
            (first || core.circle_pages.sharing.changed).then(|| view(core, first))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kept_and_new_offers() {
        let text = r#"{"r":{},"s":{"r:a":"old"},"k":{},"n":{"a":[{"k":"bi","i":"i","n":"First","at":40}]},"a":{"a":"first"},"o":[]}"#;
        assert_eq!(Sharing::read(text).write(), text);
        let mut core = Core::default();
        let invite = Invite {
            seed: "ab".repeat(32),
            secret: "cd".repeat(32),
            owner: format!("02{}", "01".repeat(32)),
            host_name: "Circle".into(),
            host_hue: "indigo".into(),
            name: "A".into(),
            kind: SpaceKind::Text,
            made: 0,
        };
        let link = invite.link(Some("example.org"));
        let id = blend_offer(&mut core, &link, "Ava").unwrap();
        assert_eq!(blend_offer(&mut core, &link, ""), Some(id.clone()));
        let page = view(&core, false);
        assert_eq!(page.offers.len(), 1);
        assert!(page.offers[0].fresh);
        assert_eq!(page.offered.as_ref(), Some(&id));
        assert_eq!(page.offers[0].offer.from, "Ava");
        assert_eq!(core.circle_pages.sharing.offers.len(), 1);
        assert!(core.circle_pages.sharing.fresh.contains(&id));
        blend_answer(&mut core, &id, InviteAnswer::Later);
        let kept = core.circle_pages.sharing.write();
        let again = Sharing::read(&kept);
        assert_eq!(again.write(), kept);
        assert_eq!(again.offers[0].from, "Ava");
        assert!(again.offers[0].later);
        assert!(again.fresh.is_empty());
    }
}
