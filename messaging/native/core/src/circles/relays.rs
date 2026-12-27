//! Relays that a circle's own people run for it. Whoever has one offers it to the circle in its room; the owner or an
//! admin grants it for ninety days, renewed before they are over; and either of the two sides can end it. Each of these
//! is a signed word, kept as it came and said again to whoever comes in later, so everyone comes to the same from
//! whichever they heard, in any order.
use super::record::{Circle, Record, admin_words, by_key, list_words, signed};
use super::welcome::{CircleNews, Note};
use crate::crypto::{is_key, name_of, sha256, signed_by};
use crate::files::{hex, is_hex, unhex};
use crate::json::{Json, Map};
use crate::relays::address::{HOSTED_MOST, Hosted, bare_host};
use crate::text::{base64, is_gap, units};
use crate::time::DAY;
use crate::{json, names};
use std::cell::OnceCell;
use std::collections::BTreeMap;

const GRANTED_FOR: i64 = 90 * DAY;
/// A grant is made again once less of it than this is left, and a keeper's card once it is this old.
const RENEWED_AT: i64 = 30 * DAY;
/// The most relays kept of one circle, and the most words said again to one person.
const MOST_RELAYS: usize = 200;
pub const MOST_SAID: usize = 60;

names! {
    pub enum CircleRelayState { Offered, Accepted, Declined, Withdrawn }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Offer,
    Grant,
    End,
}

/// What a relay gives a circle: room on its disk, and how fast it is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Limits {
    pub disk: i64,
    pub up: i64,
    pub down: i64,
}

/// One word on a relay, as it was signed.
#[derive(Clone, Debug)]
pub struct Word {
    kind: Kind,
    pub relay: String,
    /// Where it is, and the node it is reached at when no other relay is there to pass anything on.
    pub address: String,
    pub direct: Option<String>,
    pub limits: Limits,
    /// Who signed it.
    pub by: String,
    /// When it was said: of a grant, ninety days before its end.
    pub at: i64,
    pub until: i64,
    /// Of a grant: the id of the circle's owner, and the list of admins that names who signed it.
    owner: String,
    roster: String,
    named: OnceCell<bool>,
    pub said: Json,
}

impl Word {
    /// A word said in the room of this name, where it is one and its signature holds.
    fn read(said: &Json, room: &str) -> Option<Self> {
        let number = |key| said.get(key).and_then(Json::int);
        let kind = match said.get_str("t")? {
            "relay-offer" => Kind::Offer,
            "relay-grant" => Kind::Grant,
            "relay-withdraw" => Kind::End,
            _ => return None,
        };
        let relay = said.get_str("relay").filter(|relay| is_hex(relay, 32))?;
        let address = said.get_str("addr").filter(|address| is_address(address, relay));
        let direct = match said.get("direct") {
            None | Some(Json::Null) => None,
            Some(node) => Some(node.str().filter(|node| is_hex(node, 64))?.to_owned()),
        };
        (number("v") == Some(1) && said.get_str("room") == Some(room) && (kind == Kind::End || address.is_some()) && holds(said)).then_some(())?;
        let limit = |key| number(key).unwrap_or(0).max(0);
        let until = if kind == Kind::Grant { number("until")? } else { 0 };
        Some(Self {
            kind,
            relay: relay.into(),
            address: address.unwrap_or_default().into(),
            direct,
            limits: Limits { disk: limit("disk"), up: limit("up"), down: limit("down") },
            by: said.get_str("by")?.into(),
            at: if kind == Kind::Grant { until.saturating_sub(GRANTED_FOR) } else { number("at")? },
            until,
            owner: if kind == Kind::Grant { said.get_str("owner")?.into() } else { String::new() },
            roster: said.get_str("roster").unwrap_or_default().into(),
            named: OnceCell::new(),
            said: said.clone(),
        })
    }

    /// Whether the circle's owner granted it, or an admin who still is one.
    fn is_believed(&self, record: &Record, now: i64) -> bool {
        let named = || roster_names(&self.roster, &self.owner, &self.by);
        let ours = !self.owner.is_empty() && self.owner == record.owner_id && self.until <= now.saturating_add(GRANTED_FOR + DAY);
        ours && (self.by == self.owner || record.is_admin(&self.by) && *self.named.get_or_init(named))
    }
}

/// What was said of one relay: the newest of each kind.
#[derive(Clone, Debug, Default)]
pub struct Relay {
    pub offer: Option<Word>,
    pub grant: Option<Word>,
    end: Option<Word>,
}

impl Relay {
    fn believed(&self, record: &Record, now: i64) -> Option<&Word> {
        self.grant.as_ref().filter(|grant| grant.is_believed(record, now))
    }

    /// How it stands: by the last thing said that counts.
    pub fn state(&self, record: &Record, now: i64) -> CircleRelayState {
        let grant = self.believed(record, now);
        let at = |word: Option<&Word>| word.map_or(-1, |word| word.at);
        let last = at(self.offer.as_ref()).max(at(grant)).max(at(self.end.as_ref())).max(-1);
        if let Some(end) = self.end.as_ref().filter(|end| end.at == last) {
            let own = self.offer.as_ref().is_some_and(|offer| offer.by == end.by);
            return if own || grant.is_some() { CircleRelayState::Withdrawn } else { CircleRelayState::Declined };
        }
        if grant.is_some_and(|grant| grant.at == last && grant.until > now) { CircleRelayState::Accepted } else { CircleRelayState::Offered }
    }

    /// The circle ended it, not its host.
    pub fn ended_by_circle(&self, record: &Record, now: i64) -> bool {
        let host = self.offer.as_ref().map(|offer| &offer.by);
        self.end.as_ref().is_some_and(|end| Some(&end.by) != host) && self.state(record, now) == CircleRelayState::Withdrawn
    }

    fn words(&self) -> impl Iterator<Item = &Word> {
        [&self.offer, &self.grant, &self.end].into_iter().flatten()
    }
}

/// The relays of one circle, by their names.
pub type Relays = BTreeMap<String, Relay>;

/// Takes a word heard in the circle's room, or kept from before. None for one that is not believed, or is no newer than
/// what was held; else whether how the relay stands is another now, and what is told of that. `name_of` gives the name of
/// who offered it.
pub fn hear(all: &mut Relays, circle: &Circle, said: &Json, now: i64, name_of: impl Fn(&str) -> String) -> Option<Option<Note>> {
    let record = &circle.record;
    let word = Word::read(said, &circle.room_hash())?;
    let empty = Relay::default();
    let held = all.get(&word.relay).unwrap_or(&empty);
    let host = held.offer.as_ref().map(|offer| &offer.by);
    let (had, good) = match word.kind {
        // Whoever offered a relay first keeps its name.
        Kind::Offer => (&held.offer, host.is_none_or(|host| *host == word.by)),
        Kind::Grant => (&held.grant, word.is_believed(record, now)),
        Kind::End => (&held.end, host == Some(&word.by) || record.can_sign(&word.by)),
    };
    (good && had.as_ref().is_none_or(|had| had.at < word.at)).then_some(())?;

    let was = held.offer.as_ref().map(|_| held.state(record, now));
    let id = word.relay.clone();
    if !all.contains_key(&id) && all.len() >= MOST_RELAYS {
        make_room(all, record, now);
    }
    let relay = all.entry(id.clone()).or_default();
    match word.kind {
        Kind::Offer => relay.offer = Some(word),
        Kind::Grant => relay.grant = Some(word),
        Kind::End => relay.end = Some(word),
    }
    let state = relay.state(record, now);
    let Some(offer) = relay.offer.as_ref().filter(|_| was != Some(state)) else { return Some(None) };
    let (news, by) = match state {
        CircleRelayState::Offered => (CircleNews::RelayOffered, None),
        CircleRelayState::Accepted => (CircleNews::RelayAccepted, relay.grant.as_ref()),
        CircleRelayState::Withdrawn => (CircleNews::RelayWithdrawn, relay.end.as_ref()),
        CircleRelayState::Declined => (CircleNews::RelayDeclined, relay.end.as_ref()),
    };
    Some(Some(Note { news, id, name: name_of(&offer.by), more: String::new(), at: by.unwrap_or(offer).at }))
}

/// Lets go of the relay last spoken of the longest ago, one in use only when all are.
fn make_room(all: &mut Relays, record: &Record, now: i64) {
    let last = |relay: &Relay| (relay.state(record, now) == CircleRelayState::Accepted, relay.words().map(|word| word.at).max());
    let oldest = all.iter().min_by_key(|(_, relay)| last(relay)).map(|(id, _)| id.clone());
    all.remove(&oldest.unwrap_or_default());
}

/// Those in use: the grant of each, and who runs it where that is known.
pub fn in_use<'a>(all: &'a Relays, record: &Record, now: i64) -> Vec<(&'a Word, Option<&'a str>)> {
    let used = all.values().filter(|relay| relay.state(record, now) == CircleRelayState::Accepted);
    used.filter_map(|relay| Some((relay.grant.as_ref()?, relay.offer.as_ref().map(|offer| offer.by.as_str())))).collect()
}

/// The grants `me` made that are soon over, each to be made again as it is.
pub fn due<'a>(all: &'a Relays, record: &Record, me: &str, now: i64) -> Vec<&'a Word> {
    let used = in_use(all, record, now).into_iter().map(|(grant, _)| grant);
    used.filter(|grant| grant.by == me && grant.until.saturating_sub(now) < RENEWED_AT).collect()
}

/// Every word held, for whoever comes in and asks, and to be kept.
pub fn said(all: &Relays) -> impl Iterator<Item = &Json> {
    all.values().flat_map(Relay::words).map(|word| &word.said)
}

/// What someone who runs a relay has for a circle.
#[derive(Clone, Debug, PartialEq)]
pub struct Offered {
    pub relay: String,
    pub address: String,
    pub direct: Option<String>,
    pub limits: Limits,
}

impl Offered {
    pub fn of(word: &Word) -> Self {
        Self { relay: word.relay.clone(), address: word.address.clone(), direct: word.direct.clone(), limits: word.limits }
    }
}

/// What the host of a relay says next in a circle.
#[derive(Clone, Debug, PartialEq)]
pub enum Next {
    Offer(Offered),
    /// They may grant one here, so nobody else has to say yes to theirs.
    Grant(Offered),
    End,
}

/// The next word of `me`, the host of the relay `own`, in a circle it is chosen for or not; asked again once it was
/// said, until there is none. A relay the circle declined or ended is not offered to it again.
pub fn next(all: &Relays, record: &Record, own: &Offered, chosen: bool, me: &str, now: i64) -> Option<Next> {
    let relay = all.get(&own.relay);
    let offer = relay.and_then(|relay| relay.offer.as_ref());
    if relay.is_some() && offer.is_none_or(|offer| offer.by != me) {
        return None;
    }
    let state = relay.map(|relay| relay.state(record, now));
    if !chosen {
        return matches!(state, Some(CircleRelayState::Offered | CircleRelayState::Accepted)).then_some(Next::End);
    }
    if relay.is_some_and(|relay| relay.ended_by_circle(record, now)) {
        return None;
    }
    match (state, offer.map(Offered::of), relay.and_then(|relay| relay.grant.as_ref()).map(Offered::of)) {
        (Some(CircleRelayState::Declined), ..) => None,
        (Some(CircleRelayState::Accepted), Some(offer), Some(grant)) if offer.address == own.address => {
            let asked = Offered { address: grant.address.clone(), ..own.clone() };
            (record.can_sign(me) && grant != asked).then_some(Next::Grant(asked))
        }
        (Some(CircleRelayState::Offered), Some(offer), _) if offer == *own => record.can_sign(me).then_some(Next::Grant(offer)),
        _ => Some(Next::Offer(own.clone())),
    }
}

/// A word still to be signed, with the private one of the key it was made for.
#[derive(Clone, Debug)]
pub struct Unsigned(Map);

impl Unsigned {
    fn new(kind: &str, relay: &str, rest: Vec<(&str, Json)>, key: &[u8]) -> Self {
        let mut all = vec![("t", kind.into()), ("v", 1.into()), ("relay", relay.into())];
        all.extend(rest);
        all.extend([("by", name_of(key).unwrap_or_default().into()), ("key", hex(key).into())]);
        Self(Map(all.into_iter().filter(|(_, one)| !one.is_null()).map(|(name, one)| (name.into(), one)).collect()))
    }
    pub fn words(&self) -> String {
        words(&self.0)
    }
    pub fn signed(mut self, signature: &[u8]) -> Json {
        self.0.set("sig", base64::encode(signature));
        self.0.into()
    }
}

fn given(own: &Offered) -> [Json; 5] {
    [own.address.as_str().into(), own.direct.as_deref().into(), own.limits.disk.into(), own.limits.up.into(), own.limits.down.into()]
}

pub fn offer(circle: &Circle, own: &Offered, key: &[u8], now: i64) -> Unsigned {
    let [address, direct, disk, up, down] = given(own);
    let room = circle.room_hash().into();
    let rest = vec![("addr", address), ("direct", direct), ("room", room), ("disk", disk), ("up", up), ("down", down), ("at", now.into())];
    Unsigned::new("relay-offer", &own.relay, rest, key)
}

pub fn grant(circle: &Circle, own: &Offered, key: &[u8], now: i64) -> Unsigned {
    let [address, direct, disk, up, down] = given(own);
    let (record, room) = (&circle.record, circle.room_hash().into());
    let roster = if name_of(key).as_ref() == Some(&record.owner_id) { String::new() } else { roster(record) };
    let rest = vec![
        ("addr", address),
        ("direct", direct),
        ("room", room),
        ("owner", record.owner_id.as_str().into()),
        ("disk", disk),
        ("up", up),
        ("down", down),
        ("until", now.saturating_add(GRANTED_FOR).into()),
        ("roster", roster.into()),
    ];
    Unsigned::new("relay-grant", &own.relay, rest, key)
}

pub fn end(circle: &Circle, relay: &str, key: &[u8], now: i64) -> Unsigned {
    Unsigned::new("relay-withdraw", relay, vec![("room", circle.room_hash().into()), ("at", now.into())], key)
}

/// Its host's word that a relay is theirs, to be paid for what it keeps. None while `had`, the last one, will do.
pub fn keeper_card(relay: &str, had: Option<&Json>, key: &[u8], now: i64) -> Option<Unsigned> {
    let mine = |had: &&Json| had.get("by").and_then(Json::str) == name_of(key).as_deref();
    let at = had.filter(mine).and_then(|had| had.get("at")?.int());
    at.is_none_or(|at| now.saturating_sub(at) >= RENEWED_AT).then(|| Unsigned::new("relay-keeper", relay, vec![("at", now.into())], key))
}

/// What is signed of a word: all of it but the signature, in the order of its keys. What lies deeper stays as it is.
fn words(said: &Map) -> String {
    by_key(Map(said.0.iter().filter(|(key, _)| key != "sig").cloned().collect())).to_string()
}

/// Whether whoever a word names signed it.
fn holds(said: &Json) -> bool {
    let holds = || {
        let (key, signature) = (unhex(said.get_str("key").filter(|key| is_key(key))?)?, base64::decode(said.get_str("sig")?)?);
        Some(signed_by(said.get_str("by")?, &key, words(said.map()?).as_bytes(), &signature))
    };
    holds().unwrap_or(false)
}

/// The circle's list of admins as its owner signed it, for a relay to see by that whoever granted it may.
fn roster(record: &Record) -> String {
    let signature = record.list_signature.as_deref().unwrap_or_default();
    base64::encode(json!({"g": record.admins_by_id(), "gs": signature, "gv": record.list, "o": record.owner.as_str()}).to_string().as_bytes())
}

/// Whether a list of admins names `by`, and the owner of this id signed that.
pub fn roster_names(roster: &str, owner: &str, by: &str) -> bool {
    let read = || {
        let list = Json::read(str::from_utf8(&base64::decode(roster)?).ok()?)?;
        let (key, number, admins) = (list.get("o")?.str()?, list.get("gv")?.int()?, list.get("g")?);
        let whole = || signed(key, &list_words(key, number, &by_key(admins.map()?.clone())), list.get("gs")?.str()?).then_some(());
        (name_of(&unhex(key)?)? == owner && (number <= 0 || whole().is_some())).then_some(())?;
        signed(key, &admin_words(key, by), admins.get(by)?.str()?).then_some(())
    };
    read().is_some()
}

impl Circle {
    /// What the circle's room is called where only its relays are meant to know which it is.
    pub fn room_hash(&self) -> String {
        room_hash(&self.room())
    }
}
pub(super) fn room_hash(room: &str) -> String {
    hex(&sha256(room.as_bytes()))
}

/// Whether an address is that of `relay` by way of another: `ghost-relay://<relay>?via=wss://<host>/hub`. One that names
/// a node is refused, for members are not to learn where in the world a relay is. Every version of the app has to judge
/// one the same: what stands after a `#` says nothing, and the last of several `via` counts.
pub fn is_address(address: &str, relay: &str) -> bool {
    let address = units::trim(address);
    let read = || {
        let (name, asked) = address.split('#').next()?.split_once('?')?;
        let (vias, mut asked): (Vec<_>, Vec<_>) = asked.split('&').partition(|one| one.starts_with("via="));
        asked.push(vias.last().filter(|via| via.starts_with("via=ws"))?);
        Hosted::read(&format!("{name}?{}", asked.join("&")))
    };
    let fits = |it: Hosted| it.relay == relay && it.node.is_none() && it.via.is_some_and(|hub| !bare_host(&hub).contains('_'));
    address.len() <= HOSTED_MOST && !address.contains("n=") && !address.contains(is_gap) && read().is_some_and(fits)
}

/// The address of a relay by way of another's hub.
pub fn address_of(relay: &str, hub: &str) -> Option<String> {
    let address = Hosted { relay: relay.into(), node: None, via: Some(hub.trim_end_matches('/').into()) }.to_string();
    is_address(&address, relay).then_some(address)
}
