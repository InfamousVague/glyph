//! Blends: one space that several circles share.
//!
//! The circle whose space it is, the host, keeps the blend's key in its record, and for each circle it invites a secret
//! made for that one alone. A guest circle keeps its own secret, and whose word to believe: the host's owner's. Neither
//! ever sees the other's record.
//!
//! The host's people say the key in the blend's room in a signed list ([`Roster`]), sealed once for each circle under its
//! secret. When a circle goes, there is a new key with the next number, and no box in the list for the one that went.
//! What a guest says of itself to the host, that it came in and later that it leaves, is sealed under its secret too
//! ([`Said`]).
use super::links::{INVITE_LASTS, Invite};
use super::record::{Record, Space, admin_words, known_hue, signed, signed_by, words};
use crate::crypto::{hkdf, is_key, name_of, seal_at, sha256, unseal};
use crate::files::{hex, is_hex, unhex};
use crate::json;
use crate::json::{Json, Map};
use crate::text::units;
use crate::time::DAY;
use std::collections::BTreeMap;

/// The most circles in one blend, the host with them.
pub const MOST_CIRCLES: usize = 8;
pub(crate) mod display;
/// What the host is called in a blend, where a guest has an id.
pub const HOST: &str = "h";
const MOST_MODERATORS: usize = 40;

/// A guest circle's id in its blend: the start of its secret's hash.
pub fn blend_id(secret: &str) -> String {
    hex(&sha256(format!("ghost-blend id|{secret}").as_bytes())[..6])
}

fn hue(j: Option<&Json>) -> String {
    known_hue(j).unwrap_or("indigo").into()
}
fn moderators(j: Option<&Json>) -> Vec<String> {
    let ids = j.and_then(Json::list).unwrap_or_default().iter().filter_map(Json::str).filter(|id| units::length(id) <= 64);
    ids.take(MOST_MODERATORS).map(Into::into).collect()
}

/// A circle the host invited: with what it said of itself, once it came in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Invited {
    pub secret: String,
    pub name: String,
    pub hue: String,
    /// Its owner's key.
    pub owner: String,
    /// When it came in; 0 while nobody took the invite up.
    pub joined: i64,
    /// Who may moderate its own people here: its owner and its admins.
    pub moderators: Vec<String>,
    /// When the invite was made, and whom the host's admins sent it to.
    pub made: i64,
    pub to: String,
}

pub(super) fn expired(made: i64, now: i64) -> bool {
    made > 0 && now.saturating_sub(made) > INVITE_LASTS
}

pub(super) fn days_left(made: i64, now: i64) -> i64 {
    let left = if made > 0 { made.saturating_add(INVITE_LASTS).saturating_sub(now) } else { INVITE_LASTS };
    (left.saturating_add(DAY / 2).div_euclid(DAY)).clamp(0, INVITE_LASTS / DAY)
}

impl Invited {
    pub fn id(&self) -> String {
        blend_id(&self.secret)
    }
    pub fn is_waiting(&self) -> bool {
        self.joined == 0
    }
    pub fn lapsed(&self, now: i64) -> bool {
        self.is_waiting() && expired(self.made, now)
    }
    /// The days left to take it up, to the nearest.
    pub fn days_left(&self, now: i64) -> i64 {
        days_left(self.made, now)
    }

    fn read(j: &Json) -> Option<Self> {
        let number = |key| j.get(key).and_then(Json::int).unwrap_or(0);
        Some(Self {
            secret: j.get("x")?.str().filter(|it| is_hex(it, 64))?.into(),
            name: words(j.get("n").cloned(), 100).unwrap_or_default(),
            hue: hue(j.get("h")),
            owner: j.get("o").and_then(Json::str).filter(|it| is_key(it)).unwrap_or_default().into(),
            joined: number("j"),
            moderators: moderators(j.get("m")),
            made: number("t"),
            to: words(j.get("to").cloned(), 60).unwrap_or_default(),
        })
    }
    fn write(&self) -> Json {
        let mut all = Map::default();
        let mut put = |key: &str, one: Json, said: bool| {
            if said {
                all.set(key, one)
            }
        };
        put("x", self.secret.as_str().into(), true);
        put("n", self.name.as_str().into(), !self.name.is_empty());
        put("h", self.hue.as_str().into(), true);
        put("o", self.owner.as_str().into(), !self.owner.is_empty());
        put("j", self.joined.into(), self.joined > 0);
        put("m", self.moderators.clone().into(), !self.moderators.is_empty());
        put("t", self.made.into(), self.made > 0);
        put("to", self.to.as_str().into(), !self.to.is_empty());
        all.into()
    }
}

/// What the host's record says of a blend (`bl`).
#[derive(Clone, Debug, PartialEq)]
pub struct Host {
    /// The number of the key, and the key in hex.
    pub epoch: i64,
    pub key: String,
    pub circles: Vec<Invited>,
}

impl Host {
    /// A blend with nobody in it yet.
    pub fn new(key: &[u8; 32]) -> Self {
        Self { epoch: 1, key: hex(key), circles: vec![] }
    }

    pub fn read(j: &Json) -> Option<Self> {
        let epoch = j.get("e")?.int().filter(|epoch| *epoch > 0)?;
        let key = j.get("k")?.str().filter(|key| is_hex(key, 64))?.into();
        let mut circles: Vec<Invited> = vec![];
        for one in j.get("c").and_then(Json::list).unwrap_or_default().iter().take(MOST_CIRCLES - 1).filter_map(Invited::read) {
            if circles.iter().all(|had| had.secret != one.secret) {
                circles.push(one);
            }
        }
        Some(Self { epoch, key, circles })
    }
    pub fn write(&self) -> Json {
        json!({"e": self.epoch, "k": self.key.as_str(), "c": self.circles.iter().map(Invited::write).collect::<Vec<_>>()})
    }

    pub fn joined(&self) -> impl Iterator<Item = &Invited> {
        self.circles.iter().filter(|one| !one.is_waiting())
    }
    pub fn circle(&self, id: &str) -> Option<&Invited> {
        self.circles.iter().find(|one| one.id() == id)
    }

    /// With an invite for one circle more, where there is room.
    pub fn inviting(&self, secret: &[u8; 32], to: &str, now: i64) -> Option<Self> {
        let one = Invited { secret: hex(secret), hue: "indigo".into(), made: now, to: units::cut(units::trim(to), 60).into(), ..Invited::default() };
        let mut next = self.clone();
        next.circles.push(one);
        (next.circles.len() < MOST_CIRCLES).then_some(next)
    }
    /// Without an invite that never went out: nobody else ever had its secret, so the key stays.
    pub fn not_sent(&self, id: &str) -> Option<Self> {
        self.circle(id).filter(|one| one.is_waiting())?;
        let mut next = self.clone();
        next.circles.retain(|one| one.id() != id);
        Some(next)
    }
    /// Under the next key and without the circles `gone` names, who read nothing said from now on. None where it names
    /// none of them.
    pub fn without(&self, key: &[u8; 32], gone: impl Fn(&Invited) -> bool) -> Option<Self> {
        let circles: Vec<_> = self.circles.iter().filter(|one| !gone(one)).cloned().collect();
        (circles.len() < self.circles.len()).then(|| Self { epoch: self.epoch.saturating_add(1), key: hex(key), circles })
    }
    /// With what a guest circle said of itself. None where that is nothing new.
    pub fn heard(&self, id: &str, said: &Said, now: i64) -> Option<Self> {
        let mut next = self.clone();
        let one = next.circles.iter_mut().find(|one| one.id() == id)?;
        one.name = words(said.body.get("n").cloned(), 100).unwrap_or_else(|| one.name.clone());
        one.hue = known_hue(said.body.get("h")).unwrap_or(&one.hue).into();
        one.owner.clone_from(&said.owner);
        one.moderators = moderators(said.body.get("m"));
        if one.is_waiting() {
            one.joined = now;
        }
        (next != *self).then_some(next)
    }

    /// The invite of a circle that is not in yet, to hand on once more.
    pub fn invite(&self, record: &Record, space: &Space, id: &str) -> Option<Invite> {
        let one = self.circle(id)?;
        Some(Invite {
            seed: space.seed.clone(),
            secret: one.secret.clone(),
            owner: record.owner.clone(),
            host_name: record.name.clone(),
            host_hue: record.hue.clone(),
            name: space.name.clone(),
            kind: space.kind,
            made: one.made,
        })
    }

    /// The circles in the blend, the host first, as its record has them.
    pub fn places(&self, record: &Record) -> Vec<Place> {
        let host =
            Place { tag: Tag { id: HOST.into(), name: record.name.clone(), hue: record.hue.clone() }, moderators: record.signers(), joined: 0 };
        let guests = self.joined().map(|one| {
            let name = if one.name.is_empty() { "Circle" } else { &one.name };
            Place { tag: Tag { id: one.id(), name: name.into(), hue: one.hue.clone() }, moderators: one.moderators.clone(), joined: one.joined }
        });
        std::iter::once(host).chain(guests).collect()
    }
}

/// What a guest's record says of a blend it is in (`bg`).
#[derive(Clone, Debug, PartialEq)]
pub struct Guest {
    pub secret: String,
    /// The key of the host's owner, and the host's name and colour.
    pub owner: String,
    pub name: String,
    pub hue: String,
}

impl Guest {
    pub fn id(&self) -> String {
        blend_id(&self.secret)
    }
    pub fn read(j: &Json) -> Option<Self> {
        Some(Self {
            secret: j.get("x")?.str().filter(|it| is_hex(it, 64))?.into(),
            owner: j.get("ho")?.str().filter(|it| is_key(it))?.into(),
            name: words(j.get("hn").cloned(), 100).unwrap_or_else(|| "Circle".into()),
            hue: hue(j.get("hh")),
        })
    }
    pub fn write(&self) -> Json {
        json!({"x": self.secret.as_str(), "ho": self.owner.as_str(), "hn": self.name.as_str(), "hh": self.hue.as_str()})
    }
}

impl Space {
    /// The blend's record, where this circle hosts one here.
    pub fn host(&self) -> Option<Host> {
        Host::read(self.rest.get("bl")?)
    }
    /// The guest's, where this space is another circle's.
    pub fn guest(&self) -> Option<Guest> {
        let guest = Guest::read(self.rest.get("bg")?)?;
        self.host().is_none().then_some(guest)
    }
    pub fn is_blend(&self) -> bool {
        self.host().is_some() || self.guest().is_some()
    }
    /// Another circle is in it: a host's space that was only opened to blend is shown as any other.
    pub fn is_shared(&self) -> bool {
        self.host().map_or(self.guest().is_some(), |host| host.joined().next().is_some())
    }
    /// What a circle's people carry on what they say here.
    pub fn tag(&self, record: &Record) -> Option<Tag> {
        let id = if self.host().is_some() { HOST.into() } else { self.guest()?.id() };
        Some(Tag { id, name: record.name.clone(), hue: record.hue.clone() })
    }
}

impl Record {
    /// Its owner, then its admins: who moderates its people in a blend.
    pub fn signers(&self) -> Vec<String> {
        let mut admins: Vec<_> = self.admins.keys().filter(|id| self.is_admin(id)).cloned().collect();
        admins.sort_by(|a, b| units::order(a, b));
        let owner = (!self.owner_id.is_empty()).then(|| self.owner_id.clone());
        owner.into_iter().chain(admins).collect()
    }
}

/// The circle someone speaks from in a blend, as they said it.
#[derive(Clone, Debug, PartialEq)]
pub struct Tag {
    pub id: String,
    pub name: String,
    pub hue: String,
}

impl Tag {
    pub fn read(j: &Json) -> Option<Self> {
        let id = j.get_text("i").filter(|id| units::length(id) <= 16)?;
        let name = units::start(units::trim(&j.get_text("n")?), 40);
        (!name.is_empty()).then(|| Self { id, name, hue: hue(j.get("h")) })
    }
    pub fn write(&self) -> Json {
        json!({"i": self.id.as_str(), "n": self.name.as_str(), "h": self.hue.as_str()})
    }
}

/// A circle in a blend's list.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub tag: Tag,
    pub moderators: Vec<String>,
    /// When it came in; 0 for the host.
    pub joined: i64,
}

impl Place {
    pub fn read(j: &Json) -> Option<Self> {
        let joined = j.get("j").and_then(Json::int).unwrap_or(0).max(0);
        Some(Self { tag: Tag::read(j)?, moderators: moderators(j.get("m")), joined })
    }
    pub fn write(&self) -> Json {
        let Json::Map(mut all) = self.tag.write() else { return Json::Null };
        if !self.moderators.is_empty() {
            all.set("m", self.moderators.clone());
        }
        if self.joined > 0 {
            all.set("j", self.joined);
        }
        all.into()
    }
}

/// Whether one person may moderate another in a blend: the host's moderators everyone, a guest's those who came by
/// their own circle, and nobody the host's owner but they themself. Of both people every id they go by is given.
pub fn may_moderate(places: &[Place], owner: &str, by: &[&str], target: &[&str], tag: Option<&Tag>) -> bool {
    let is_one = |ids: &[String]| ids.iter().any(|id| by.contains(&id.as_str()));
    let Some((host, guests)) = places.split_first() else { return false };
    if target.contains(&owner) && !by.iter().any(|id| target.contains(id)) {
        return false;
    }
    is_one(&host.moderators) || tag.is_some_and(|tag| guests.iter().any(|one| one.tag.id == tag.id && is_one(&one.moderators)))
}

/// The list of a blend: its circles, and its key sealed for each under that one's secret. It is believed by the word of
/// the host's owner, or of an admin with the owner's word for them.
#[derive(Clone, Debug, PartialEq)]
pub struct Roster {
    pub seed: String,
    pub epoch: i64,
    pub at: i64,
    /// The version of the host's record it was made of; 0 where it does not say.
    pub version: i64,
    /// The host first.
    pub places: Vec<Place>,
    /// Sealed keys by the ids of all who were invited.
    boxes: BTreeMap<String, String>,
    text: String,
    by: Option<String>,
    key: Option<String>,
    grant: Option<String>,
    signature: Option<String>,
}

fn roster_envelope(raw: &str, by: Option<&str>, key: Option<&str>, grant: Option<&str>, sig: Option<&str>) -> Json {
    let mut all = vec![("b".into(), raw.into()), ("by".into(), by.into()), ("k".into(), key.into())];
    all.extend(grant.map(|grant| ("g".into(), grant.into())));
    all.push(("s".into(), sig.into()));
    Json::Map(Map(all))
}

impl Roster {
    /// The list for a space `record` hosts a blend in, to be signed with the private one of `key`. `nonce`: 12 fresh random
    /// bytes for each box.
    pub fn new(record: &Record, space: &Space, key: &[u8], at: i64, mut nonce: impl FnMut() -> [u8; 12]) -> Option<Self> {
        let (host, by) = (space.host()?, name_of(key).filter(|by| record.can_sign(by))?);
        let (seed, places, blend_key) = (&space.seed, host.places(record), unhex(&host.key)?);
        let boxes: BTreeMap<_, _> = (host.circles.iter())
            .map(|one| {
                let (key, bound) = box_key(seed, host.epoch, &one.secret);
                (one.id(), sealed(&key, &nonce(), &bound, &blend_key))
            })
            .collect();
        let mut text = json!({"s": seed.as_str(), "e": host.epoch, "at": at});
        if let Json::Map(all) = &mut text {
            if record.version > 0 {
                all.set("v", record.version);
            }
            all.set("c", places.iter().map(Place::write).collect::<Vec<_>>());
            all.set("x", Map(boxes.iter().map(|(id, one)| (id.clone(), one.as_str().into())).collect()));
        }
        let grant = record.admins.get(&by).filter(|_| by != record.owner_id).cloned();
        let (seed, version, text) = (seed.clone(), record.version, text.to_string());
        Some(Self { seed, epoch: host.epoch, at, version, places, boxes, text, by: Some(by), key: Some(hex(key)), grant, signature: None })
    }

    pub fn words(&self) -> String {
        let [by, key, grant] = [&self.by, &self.key, &self.grant].map(|it| it.as_deref().unwrap_or_default());
        format!("ghost-blend roster v1|{}|{by}|{key}|{grant}", self.text)
    }
    #[must_use]
    pub fn signed(self, signature: &[u8]) -> Self {
        Self { signature: Some(hex(signature)), ..self }
    }

    pub fn read(j: &Json) -> Option<Self> {
        let text = j.get("b")?.str().filter(|text| units::length(text) <= 30_000)?;
        let body = Json::read(text)?;
        let seed = body.get("s")?.str().filter(|seed| is_hex(seed, 64))?.into();
        let epoch = body.get("e")?.int().filter(|epoch| *epoch > 0)?;
        let places: Vec<_> = body.get("c")?.list()?.iter().take(MOST_CIRCLES).filter_map(Place::read).collect();
        places.first().filter(|host| host.tag.id == HOST)?;
        let boxes = body.get("x").into_iter().flat_map(Json::members);
        Some(Self {
            seed,
            epoch,
            at: body.get("at")?.int()?,
            version: body.get("v").and_then(Json::int).unwrap_or(0).max(0),
            places,
            boxes: boxes.filter_map(|(id, one)| Some((id.clone(), one.str()?.to_owned()))).collect(),
            text: text.into(),
            by: j.maybe_str("by")?,
            key: j.maybe_str("k")?,
            grant: j.maybe_str("g")?,
            signature: j.maybe_str("s")?,
        })
    }
    pub fn write(&self) -> Json {
        roster_envelope(&self.text, self.by.as_deref(), self.key.as_deref(), self.grant.as_deref(), self.signature.as_deref())
    }

    /// Whether it is the word of the host whose owner has this key.
    pub fn trusted_for(&self, owner: &str) -> bool {
        let (Some(by), Some(key), Some(signature)) = (&self.by, &self.key, &self.signature) else { return false };
        spoken(key, by, &self.words(), signature, owner, self.grant.as_deref())
    }

    /// The blend's key, for the circle with this secret; none where it has no box, or it does not open.
    pub fn key_for(&self, secret: &str) -> Option<Vec<u8>> {
        let sealed = self.boxes.get(&blend_id(secret)).filter(|it| it.len() >= 120 && is_hex(it, it.len()))?;
        let (key, bound) = box_key(&self.seed, self.epoch, secret);
        unseal(&key, &bound, &unhex(sealed)?).filter(|key| key.len() == 32)
    }
    /// It names no box for a circle that was in the blend: that one is out of it.
    pub fn has_box(&self, id: &str) -> bool {
        self.boxes.contains_key(id)
    }

    /// Whether `other` is newer: by the key, then by the record each was made of where both say, then by the time. By the
    /// record first, for a device of the host's that is behind says its list later than one that is not.
    pub fn is_older_than(&self, other: &Self) -> bool {
        if self.epoch != other.epoch {
            return self.epoch < other.epoch;
        }
        if self.version > 0 && other.version > 0 && self.version != other.version {
            return self.version < other.version;
        }
        self.at < other.at
    }
}

/// What seals the box of the circle with this secret, and what it is bound to.
fn box_key(seed: &str, epoch: i64, secret: &str) -> (Vec<u8>, Vec<u8>) {
    let info = format!("ghost-blend box v1|{seed}|{epoch}");
    let key = hkdf(b"ghost-blend box", &unhex(secret).unwrap_or_default(), info.as_bytes(), 32);
    (key, format!("{seed}|{epoch}|{}", blend_id(secret)).into_bytes())
}

fn sealed(key: &[u8], nonce: &[u8; 12], bound: &[u8], clear: &[u8]) -> String {
    hex(nonce) + &hex(&seal_at(key, nonce, bound, clear))
}

/// Whether `words` are of someone who may speak for a circle: its owner, or an admin with the owner's word for them.
fn spoken(key: &str, by: &str, words: &str, signature: &str, owner: &str, grant: Option<&str>) -> bool {
    let is_owner = unhex(owner).and_then(|key| name_of(&key)).as_deref() == Some(by);
    let granted = || grant.is_some_and(|grant| signed(owner, &admin_words(owner, by), grant));
    (is_owner || granted()) && signed_by(by, key, words, signature)
}

/// What a guest circle tells the host in the blend's room: `hi`, with its name, its colour and its moderators, or `bye`.
#[derive(Clone, Debug, PartialEq)]
pub struct Said {
    pub body: Json,
    /// The key of the owner in whose name it was said.
    pub owner: String,
}

/// What stands in a guest circle's `hi`.
pub fn greeting(record: &Record) -> Json {
    json!({"n": record.name.as_str(), "h": record.hue.as_str(), "m": record.signers()})
}

/// What is signed for `what`, `hi` or `bye`, by whoever speaks for the guest circle.
pub fn guest_words(what: &str, seed: &str, id: &str, body: &Json) -> String {
    format!("ghost-blend {what} v1|{seed}|{id}|{body}")
}

/// The same with its signature, sealed for the host as it is sent. `space`: the blend, as the guest's record has it.
pub fn seal_said(record: &Record, space: &Space, what: &str, body: Json, key: &[u8], signature: &[u8], nonce: &[u8; 12]) -> Option<Json> {
    let (guest, seed, by) = (space.guest()?, &space.seed, name_of(key)?);
    let mut all = Map::default();
    all.set("w", body);
    all.set("by", by.as_str());
    all.set("k", hex(key));
    all.set("o", record.owner.as_str());
    if let Some(grant) = record.admins.get(&by).filter(|_| by != record.owner_id) {
        all.set("g", grant.as_str());
    }
    all.set("s", hex(signature));
    let sealed = sealed(&said_key(&guest.secret, seed, what), nonce, seed.as_bytes(), Json::Map(all).to_string().as_bytes());
    Some(json!({"t": format!("blend-{what}"), "i": guest.id(), "b": sealed}))
}

/// What a guest circle said, where it is truly its own: its owner's word, or an admin's, and the same owner's as before.
pub fn open_said(guest: &Invited, what: &str, seed: &str, sealed: &str) -> Option<Said> {
    ((60..=20_000).contains(&sealed.len()) && is_hex(sealed, sealed.len())).then_some(())?;
    let clear = unseal(&said_key(&guest.secret, seed, what), seed.as_bytes(), &unhex(sealed)?)?;
    let all = Json::read(str::from_utf8(&clear).ok()?)?;
    let (body, owner) = (all.get("w").filter(|body| body.map().is_some())?, all.get_str("o").filter(|owner| is_key(owner))?);
    (guest.owner.is_empty() || guest.owner == owner).then_some(())?;
    let words = guest_words(what, seed, &guest.id(), body);
    spoken(all.get_str("k")?, all.get_str("by")?, &words, all.get_str("s")?, owner, all.get_str("g"))
        .then(|| Said { body: body.clone(), owner: owner.into() })
}

fn said_key(secret: &str, seed: &str, what: &str) -> Vec<u8> {
    hkdf(b"ghost-blend words", &unhex(secret).unwrap_or_default(), format!("ghost-blend {what} v1|{seed}").as_bytes(), 32)
}
