//! What a device tells a friend about itself and what it keeps of the friend's devices.
use super::*;
use crate::crypto::{self, curve25519::signer_public, derive, hmac, sha256};
use crate::text::base64;
use std::net::{IpAddr, SocketAddr};
use zeroize::Zeroizing;

pub(super) const FIELDS: usize = 16;
pub(super) const VALID: i64 = 30 * DAY;
pub(super) const RENEW: i64 = 7 * DAY;
const DEVICES: usize = 8;
const DUE: &str = "direct: renew";

pub const KEPT: [&str; 6] = ["p2p_id", "p2p_card", "p2p_cards", "p2p_checked", "p2p_told", "p2p_helpers"];

type Card = DirectCard;

pub(super) fn words(account: &str, device: &str, node: &str, made: i64, until: i64) -> Option<Vec<u8>> {
    Some(
        [
            b"ghost-p2p card v1\n".as_slice(),
            &digits::<16>(account)?,
            &digits::<16>(device)?,
            &digits::<32>(node)?,
            &made.to_be_bytes(),
            &until.to_be_bytes(),
        ]
        .concat(),
    )
}

pub(super) fn validated(raw: &str, now: i64, known: bool) -> Option<String> {
    Some(Card::read(&Json::read(raw)?, now, known)?.write().to_string())
}
impl Card {
    pub(super) fn read(j: &Json, now: i64, known: bool) -> Option<Self> {
        if j.map()?.0.len() > FIELDS || j.get("v")?.int()? != 1 {
            return None;
        }
        let account = j.get_str("a")?;
        let device = j.get_str("d")?;
        let node = j.get_str("n")?;
        let made = j.get("t")?.int()?;
        let until = j.get("x")?.int()?;
        if made <= 0 || until <= made || until - made > VALID || made > now + DAY || until <= now {
            return None;
        }
        let raw = j.get_str("k")?;
        let sig = j.get_str("s")?;
        if raw.len() != 44 || sig.len() != 88 || account.len() != 32 || device.len() != 32 || node.len() != 64 {
            return None;
        }
        let key = base64::decode(raw)?;
        let signature = base64::decode(sig)?;
        let bytes = words(account, device, node, made, until)?;
        if !matches!(key.first(), Some(2 | 3)) || signature.len() != 64 || crypto::name_of(&key).as_deref() != Some(account) {
            return None;
        }
        if !known && !crypto::verify(&key, &bytes, &signature) {
            return None;
        }
        Some(Self { account: account.into(), key, device: device.into(), node: node.into(), made, until, signature })
    }
    pub(super) fn write(&self) -> Json {
        json!({"v":1,"a":self.account.as_str(),"k":base64::encode(&self.key),"d":self.device.as_str(),"n":self.node.as_str(),"t":self.made,"x":self.until,"s":base64::encode(&self.signature)})
    }
    fn tag(&self) -> String {
        direct_card_tag(&self.signature)
    }
}

fn can_dial(s: &str) -> bool {
    let Some((_, port)) = s.rsplit_once(':') else { return false };
    if port.len() > 5 {
        return false;
    }
    let Ok(addr) = s.parse::<SocketAddr>() else { return false };
    let v4 = |b: [u8; 4]| b[0] != 0 && b[0] != 127 && b[..2] != [169, 254] && b[0] < 224;
    addr.port() != 0
        && match addr.ip() {
            IpAddr::V4(a) => v4(a.octets()),
            IpAddr::V6(a) => a.to_ipv4().map_or(!a.is_multicast() && !a.is_unicast_link_local() && !s.contains('%'), |a| v4(a.octets())),
        }
}

pub fn helpers(said: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut names = Vec::new();
    for h in said {
        if h.len() <= 200 && h.starts_with("https://") && !crate::relays::address::bare_host(&h).is_empty() && !names.contains(&h) {
            names.push(h);
        }
        if names.len() == 4 {
            break;
        }
    }
    names
}

#[derive(Clone, Default)]
pub struct Hint {
    helper: Option<String>,
    addresses: Vec<String>,
    pub at: i64,
}
impl Hint {
    pub fn read(j: &Json, now: i64) -> Option<Self> {
        j.map()?;
        let helper = j.maybe_str("r")?;
        if helper.as_ref().is_some_and(|r| r.len() > 200 || !r.starts_with("https://")) {
            return None;
        }
        let addresses = j
            .get("a")
            .and_then(Json::list)
            .unwrap_or_default()
            .iter()
            .filter_map(Json::str)
            .filter(|a| a.len() <= 64)
            .take(8)
            .filter(|a| can_dial(a))
            .map(String::from)
            .collect::<Vec<_>>();
        let at = j.get("t").and_then(Json::whole).filter(|t| *t > 0 && *t <= now).unwrap_or(now);
        (!addresses.is_empty() || helper.is_some()).then_some(Self { helper, addresses, at })
    }
    fn write(&self) -> Option<Json> {
        if self.helper.is_none() && self.addresses.is_empty() {
            return None;
        }
        let mut map = Map::default();
        if let Some(h) = &self.helper {
            map.set("r", h.as_str());
        }
        if !self.addresses.is_empty() {
            map.set("a", self.addresses.clone());
        }
        map.set("t", self.at);
        Some(Json::Map(map))
    }
    fn allowed(&self, d: &Direct, mine: bool) -> Self {
        let mut helper = self.helper.clone().filter(|h| d.helpers.contains(h));
        if !mine && helper.is_none() {
            helper = d.helpers.first().cloned();
        }
        Self { helper, addresses: if d.only { vec![] } else { self.addresses.clone() }, at: self.at }
    }
}

pub struct Device {
    card: Card,
    pub heard: i64,
    hint: Option<Hint>,
}
impl Device {
    pub fn node(&self) -> &str {
        &self.card.node
    }
    pub fn hint(&self, d: &Direct) -> (i64, Option<String>) {
        let hint = self.hint.as_ref().cloned().unwrap_or_default().allowed(d, false);
        (hint.at, hint.write().map(|j| j.to_string()))
    }
}

#[derive(Default)]
struct Told {
    card: String,
    needs_address: bool,
    at: i64,
    asked: i64,
    asks: i64,
}
impl Told {
    fn due(&self, tag: &str, has_address: bool) -> bool {
        self.card != tag || self.needs_address && has_address
    }

    fn read(j: &Json) -> Option<Self> {
        Some(Self {
            card: j.get_str("c").filter(|s| s.len() <= 32)?.into(),
            needs_address: false,
            at: j.get("t")?.int()?,
            asked: j.get("q").and_then(Json::int).unwrap_or(0),
            asks: j.get("n").and_then(Json::int).unwrap_or(0),
        })
    }
    fn write(&self) -> Json {
        // An incomplete announcement is due again if the app restarts.
        let tag = if self.needs_address { "" } else { self.card.as_str() };
        json!({"c":tag,"t":self.at}).and("q", (self.asked > 0).then_some(self.asked)).and("n", (self.asks > 0).then_some(self.asks))
    }
}

#[derive(Default)]
pub struct Cards {
    own: Option<Card>,
    signing: bool,
    retry: i64,
    pub all: BTreeMap<String, Vec<Device>>,
    told: BTreeMap<String, Told>,
    saying: BTreeSet<String>,
    looked: BTreeMap<String, Vec<i64>>,
    said: BTreeMap<String, Vec<i64>>,
    asked: BTreeMap<String, Vec<i64>>,
    answered: BTreeMap<String, Vec<i64>>,
    met: Vec<i64>,
}
fn seal(key: &[u8], cards: &str) -> String {
    hex(&hmac(&derive(key, "p2p kept cards"), cards.as_bytes()))
}
fn read(s: &str) -> Json {
    Json::read(s).unwrap_or(Json::Null)
}
pub fn key_of(s: &str, me: &str) -> Option<[u8; 32]> {
    let j = read(s);
    (j.get_str("a") == Some(me)).then_some(())?;
    digits(j.get_str("k")?)
}

pub fn load(core: &mut Core, key: Zeroizing<[u8; 32]>, places: &str) {
    let now = core.now;
    let me = hex(&core.net.board.me());
    let node = hex(&signer_public(&key));
    let tag = hex(&sha256(&[b"ghost-p2p node key ".as_slice(), key.as_ref()].concat())[..8]);
    core.keep("p2p_id", json!({"a":me.as_str(),"g":tag,"n":node.as_str()}).to_string());
    let raw = core.kept("p2p_cards");
    let verified = crypto::same(seal(key.as_ref(), raw).as_bytes(), core.kept("p2p_checked").as_bytes());
    let places = read(places);
    let mut cards = Cards::default();
    for (id, devices) in read(raw).members() {
        let mut all = Vec::<Device>::new();
        for j in devices.list().unwrap_or_default().iter().take(DEVICES) {
            let Some(card) = j.get("c").and_then(|c| Card::read(c, now, verified)) else { continue };
            if card.account != *id || card.node == node || all.iter().any(|d| d.node() == card.node || d.card.device == card.device) {
                continue;
            }
            let hint = places.get(id).and_then(|p| p.get(&card.node)).and_then(|j| Hint::read(j, now));
            all.push(Device { card, heard: j.get("h").and_then(Json::int).unwrap_or(0), hint });
        }
        if !all.is_empty() {
            cards.all.insert(id.clone(), all);
        }
    }
    for (id, j) in read(core.kept("p2p_told")).members() {
        if is_hex(id, 32)
            && let Some(t) = Told::read(j)
        {
            cards.told.insert(id.clone(), t);
        }
    }
    cards.own =
        Card::read(&read(core.kept("p2p_card")), now, false).filter(|c| c.account == me && c.node == node && c.device == core.net.direct.device);
    let d = &mut core.net.direct;
    d.key = Some(key);
    d.node = node;
    d.cards = cards;
    if !verified && !d.cards.all.is_empty() {
        save(core);
    }
    refresh(core);
}

fn save(core: &mut Core) {
    let d = &core.net.direct;
    let Some(key) = &d.key else { return };
    let mut cards = Vec::new();
    let mut places = Vec::new();
    for (id, all) in &d.cards.all {
        cards.push((id.clone(), Json::List(all.iter().map(|d| json!({"c":d.card.write(),"h":d.heard})).collect())));
        let hints: Vec<_> = all.iter().filter_map(|d| Some((d.node().to_string(), d.hint.as_ref()?.write()?))).collect();
        if !hints.is_empty() {
            places.push((id.clone(), Json::Map(Map(hints))));
        }
    }
    let text = Json::Map(Map(cards)).to_string();
    let check = seal(key.as_ref(), &text);
    core.keep("p2p_cards", text);
    core.keep("p2p_checked", check);
    let places = Json::Map(Map(places)).to_string();
    if core.net.direct.saved != places {
        let generation = core.net.direct.generation;
        core.net.direct.saved = places.clone();
        running::keep_secret(core, "p2p_where", &places, move |core, kept| {
            if generation == core.net.direct.generation && kept != Some(true) {
                core.net.direct.saved.clear();
            }
        });
    }
}
fn remember(core: &mut Core) {
    let told = Map(core.net.direct.cards.told.iter().map(|(id, t)| (id.clone(), t.write())).collect());
    core.keep("p2p_told", Json::Map(told).to_string());
}

pub fn refresh(core: &mut Core) {
    if core.net.direct.key.is_none() {
        return;
    }
    let now = core.now;
    let ready = crate::net::start::contacts_known(core);
    let me = hex(&core.net.board.me());
    let known = core.net.board.keys.keys().map(|k| hex(k)).filter(|id| *id == me || friend(core, id)).collect::<BTreeSet<_>>();
    let d = &mut core.net.direct;
    let cards = &mut d.cards;
    let mut changed = false;
    cards.all.retain(|id, list| {
        let n = list.len();
        list.retain(|d| d.card.until > now && (!ready || known.contains(id)));
        changed |= list.len() != n;
        !list.is_empty()
    });
    let before = cards.told.len();
    if ready {
        cards.told.retain(|id, _| known.contains(id));
        for counted in [&mut cards.said, &mut cards.asked, &mut cards.looked, &mut cards.answered] {
            counted.retain(|id, _| known.contains(id));
        }
        d.buckets.retain(|id, _| known.contains(id));
    }
    let told = before != cards.told.len();
    if changed {
        save(core);
    }
    if told {
        remember(core);
    }
    allow(core);
    renew(core);
    due(core);
    tell(core);
    update(core);
}
fn due(core: &mut Core) {
    let c = &core.net.direct.cards;
    let own = (!c.signing).then(|| c.own.as_ref().map_or(0, |card| card.until - RENEW).max(c.retry));
    let first = c.all.values().flatten().map(|d| d.card.until).chain(own).min();
    if let Some(at) = first {
        core.later(DUE, (at - core.now).max(0) + SECOND, refresh);
    } else {
        core.not_later(DUE);
    }
}
fn renew(core: &mut Core) {
    let d = &core.net.direct;
    let now = core.now;
    if d.cards.signing || d.cards.retry > now || d.cards.own.as_ref().is_some_and(|c| c.until > now + RENEW) {
        return;
    }
    let mut card = Card {
        account: hex(&core.net.board.me()),
        key: d.public.clone(),
        node: d.node.clone(),
        device: d.device.clone(),
        made: now,
        until: now + VALID,
        signature: vec![],
    };
    let Some(message) = words(&card.account, &card.device, &card.node, now, card.until) else { return };
    let generation = d.generation;
    core.net.direct.cards.signing = true;
    running::sign(core, &card.account.clone(), &message.clone(), move |core, sig| {
        if core.net.direct.generation != generation {
            return;
        }
        let c = &mut core.net.direct.cards;
        c.signing = false;
        if let Some(sig) = sig.filter(|s| crypto::signed_by(&card.account, &card.key, &message, s)) {
            card.signature = sig;
            let raw = card.write().to_string();
            c.own = Some(card);
            c.retry = 0;
            core.keep("p2p_card", raw);
            tell(core);
        } else {
            c.retry = core.now + 10 * MINUTE;
            if c.own.as_ref().is_some_and(|c| c.until <= core.now) {
                c.own = None;
            }
        }
        due(core);
    });
}

pub fn allow(core: &mut Core) {
    let d = &core.net.direct;
    let wanted: BTreeSet<_> = d
        .cards
        .all
        .iter()
        .filter(|(id, _)| may_link(core, id))
        .flat_map(|(_, all)| all.iter().filter(|d| d.card.until > core.now).map(|d| d.card.node.clone()))
        .collect();
    if wanted != d.allowed {
        let old = std::mem::replace(&mut core.net.direct.allowed, wanted.clone());
        for node in old.difference(&wanted) {
            running::direct_allow(core, node, false);
            core.net.direct.opens.remove(node);
            core.net.direct.dials.retain(|(_, n), _| n != node);
        }
        for node in wanted.difference(&old) {
            running::direct_allow(core, node, true);
        }
    }
    let gone: Vec<_> = core
        .net
        .direct
        .lines
        .iter()
        .filter(|(_, line)| {
            !wanted.contains(&line.node) || line.account.as_ref().is_some_and(|who| !may_link(core, who) || !device(core, who, &line.node))
        })
        .map(|(id, _)| *id)
        .collect();
    for line in gone {
        close(core, line);
    }
}

pub fn device(core: &Core, id: &str, node: &str) -> bool {
    devices(core, id).any(|d| d.node() == node)
}
pub fn devices<'a>(core: &'a Core, id: &str) -> impl Iterator<Item = &'a Device> {
    core.net.direct.cards.all.get(id).into_iter().flatten().filter(move |d| d.card.until > core.now)
}
pub fn heard(core: &mut Core, who: &str, node: &str) {
    if let Some(d) = core.net.direct.cards.all.get_mut(who).into_iter().flatten().find(|d| d.node() == node) {
        let old = std::mem::replace(&mut d.heard, core.now);
        if old <= core.now - HOUR {
            save(core);
        }
    }
}
pub fn retell(core: &mut Core) {
    for t in core.net.direct.cards.told.values_mut() {
        t.card.clear();
    }
    remember(core);
    tell(core);
}

fn routes(core: &Core) -> Vec<String> {
    board::free(core).into_iter().filter(|id| id != ID).collect()
}
pub(super) fn here(d: &Direct) -> Option<Hint> {
    if !d.up || !d.computer && d.away {
        return None;
    }
    let hint = d.hint.as_ref()?.allowed(d, true);
    (hint.helper.is_some() || !hint.addresses.is_empty()).then_some(hint)
}

fn waiting(core: &Core) -> bool {
    let d = &core.net.direct;
    d.computer && !d.failed && (!d.up || core.is_later(FIRST_HINT))
}

fn say(core: &mut Core, who: &str, what: &str, limited: bool) {
    let now = core.now;
    if !may_link(core, who) || (who != hex(&core.net.board.me()) && hub(core).is_some_and(|h| !h.person(who).is_some_and(|p| p.here))) {
        return;
    }
    // A friend's card or request can arrive before the node answers. Include the reply in tell().
    if what == "card" && waiting(core) {
        if let Some(t) = core.net.direct.cards.told.get_mut(who) {
            t.card.clear();
        }
        return;
    }
    let only = routes(core);
    if only.is_empty() {
        return;
    }
    let d = &core.net.direct;
    let Some(card) = d.cards.own.as_ref().filter(|c| c.until > now) else { return };
    let tag = card.tag();
    let mut body = json!({"t":what}).into_map();
    let address = here(d);
    let needs_address = what == "card" && d.computer && address.is_none();
    if what != "card?" {
        body.set("c", card.write());
        if let Some(mut hint) = address {
            hint.at = now;
            if let Some(h) = hint.write() {
                body.set("w", h);
            }
        }
    }
    body.set("h", devices(core, who).take(DEVICES).map(|d| d.card.tag()).collect::<Vec<_>>());
    let generation = d.generation;
    let c = &mut core.net.direct.cards;
    if !take(c.said.entry(who.into()).or_default(), now, if limited { 12 } else { 30 }) {
        return;
    }
    let id = who.to_string();
    let ask = what == "card?";
    let told = what != "meet";
    if told {
        c.saying.insert(id.clone());
    }
    outside::say_direct(core, who, body, only, move |core, sent| {
        if generation != core.net.direct.generation {
            return;
        }
        let c = &mut core.net.direct.cards;
        if !told {
            return;
        }
        c.saying.remove(&id);
        if !sent {
            return;
        }
        let t = c.told.entry(id.clone()).or_default();
        t.card = tag;
        if ask {
            t.asked = now;
            t.asks = t.asks.saturating_add(1);
        } else {
            t.at = core.now;
            t.needs_address = needs_address;
        }
        remember(core);
        ledger::met(core, &id);
        // The address may have arrived while the relay was accepting a fallback card.
        if needs_address && here(&core.net.direct).is_some() {
            tell(core);
        }
        if !ask && !core.is_later("direct: ask") {
            core.later("direct: ask", 31 * SECOND, tell);
        }
    });
}

pub fn tell(core: &mut Core) {
    let d = &core.net.direct;
    let Some(card) = d.cards.own.as_ref() else { return };
    if !d.on() || waiting(core) || routes(core).is_empty() {
        return;
    }
    let tag = card.tag();
    let has_address = here(d).is_some();
    let now = core.now;
    let ids = core.net.board.keys.keys().map(|id| hex(id)).collect::<Vec<_>>();
    for who in ids {
        if !may_link(core, &who) {
            continue;
        }
        let c = &core.net.direct.cards;
        if c.saying.contains(&who) {
            continue;
        }
        let told = c.told.get(&who);
        if told.is_none_or(|t| t.due(&tag, has_address)) {
            say(core, &who, "card", true);
        } else if told.is_some_and(|t| {
            t.asks < 3 && t.asked <= now - 7 * DAY && (t.asked > 0 || devices(core, &who).next().is_none() && t.at <= now - 30 * SECOND)
        }) {
            say(core, &who, "card?", true);
        }
    }
}

pub fn meet(core: &mut Core, who: &str) {
    let now = core.now;
    let c = &mut core.net.direct.cards;
    let asked = c.asked.entry(who.into()).or_default();
    if asked.last().is_some_and(|at| *at > now - DIAL) || !take(asked, now, 6) {
        return;
    }
    say(core, who, "meet", false);
}

pub fn hear(core: &mut Core, who: &str, e: &Envelope) {
    let now = core.now;
    let me = hex(&core.net.board.me());
    if who != me && !friend(core, who) || !core.net.direct.on() {
        return;
    }
    ledger::met(core, who);
    let body = Json::Map(e.body.clone());
    let c = &core.net.direct.cards;
    let holds = c.own.as_ref().is_some_and(|card| {
        let tag = card.tag();
        body.get("h").and_then(Json::list).unwrap_or_default().iter().take(16).any(|it| it.str() == Some(&tag))
    });
    match e.says("t") {
        Some("card" | "meet") => {
            if !take(core.net.direct.cards.looked.entry(who.into()).or_default(), now, 30) {
                return;
            }
            let Some(card) = body.get("c").and_then(|c| Card::read(c, now, false)).filter(|c| c.account == who) else { return };
            let d = &mut core.net.direct;
            if card.node == d.node || who == me && card.device == d.device {
                return;
            }
            let c = &mut d.cards;
            if who == me {
                for (id, list) in &mut c.all {
                    if id != who {
                        list.retain(|d| d.node() != card.node);
                    }
                }
                c.all.retain(|_, list| !list.is_empty());
            } else if c.all.get(&me).is_some_and(|v| v.iter().any(|d| d.node() == card.node && d.card.until > now)) {
                return;
            }
            let list = c.all.entry(who.into()).or_default();
            let old = list.iter().find(|d| d.card.device == card.device);
            let older = old.is_some_and(|d| d.card.made > card.made);
            let same = old.is_some_and(|d| d.node() == card.node);
            if same && older {
                return;
            }
            let mut hint = body.get("w").and_then(|j| Hint::read(j, now));
            let said = hint.as_ref().map_or(now.min(e.at), |h| h.at);
            if same && let Some(held) = old.and_then(|d| d.hint.as_ref()).filter(|h| h.at > said) {
                hint = Some(held.clone());
            }
            list.retain(|d| d.card.device != card.device && d.node() != card.node);
            if list.len() >= DEVICES
                && let Some((i, _)) = list.iter().enumerate().min_by_key(|(_, d)| d.heard)
            {
                list.remove(i);
            }
            let node = card.node.clone();
            list.push(Device { card, heard: now, hint });
            if let Some(t) = c.told.get_mut(who) {
                t.asks = 0;
            }
            let meet = e.says("t") == Some("meet") && now.abs_diff(e.at) <= 300_000 && (d.computer || !d.away) && c.own.is_some();
            remember(core);
            save(core);
            allow(core);
            due(core);
            if older {
                say(core, who, "card?", true);
            }
            if meet && may_link(core, who) {
                let c = &mut core.net.direct.cards;
                c.met.retain(|t| *t > now - HOUR);
                if c.met.len() < 12 && take(c.answered.entry(who.into()).or_default(), now, 6) {
                    c.met.push(now);
                    reason(core);
                    say(core, who, "card", false);
                    dial(core, who, &node);
                    return;
                }
            }
            drive(core);
        }
        Some("card?") => {}
        _ => return,
    }
    if !holds {
        if may_link(core, who) {
            say(core, who, "card", true);
        } else if core.net.direct.cards.told.remove(who).is_some() {
            remember(core);
        }
    }
}

impl Cards {
    pub fn stopped(&mut self) {
        self.signing = false;
        self.saying.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_computer_waits_for_a_usable_address_then_sends_even_if_startup_fails() {
        let mut core = Core::default();
        assert!(!waiting(&core));
        core.net.direct.computer = true;
        assert!(waiting(&core));
        core.net.direct.failed = true;
        assert!(!waiting(&core));
        core.net.direct.failed = false;
        core.net.direct.up = true;
        core.net.direct.only = true;
        core.net.direct.helpers.push("https://link.example".into());
        core.later(FIRST_HINT, SECOND, tell);
        let generation = core.net.direct.generation;
        direct_here(&mut core, generation, r#"{"a":["192.168.1.1:4"]}"#);
        assert!(waiting(&core));
        let relay = r#"{"r":"https://link.example"}"#;
        direct_here(&mut core, generation.wrapping_add(1), relay);
        assert!(waiting(&core));
        direct_here(&mut core, generation, relay);
        assert!(!waiting(&core));
        assert!(here(&core.net.direct).is_some());
    }

    #[test]
    fn a_fallback_card_gets_one_update_when_a_route_becomes_available() {
        let mut t = Told { card: "tag".into(), needs_address: true, ..Told::default() };
        assert!(!t.due("tag", false));
        assert!(t.due("tag", true));
        assert!(Told::read(&t.write()).unwrap().due("tag", true));
        t.needs_address = false;
        assert!(!t.due("tag", true));
        assert!(!Told::read(&t.write()).unwrap().due("tag", true));
        assert!(t.due("new", true));
    }

    #[test]
    fn addresses_and_helpers() {
        for s in ["127.0.0.2:1", "169.254.1.1:5", "[::ffff:127.0.0.1]:4", "[fe80::1]:63", "[ff01::1]:65535", "192.168.1.1:0", "192.168.1.1:65536"] {
            assert!(!can_dial(s));
        }
        for s in ["192.168.1.1:4", "[2001:db8::1]:5000"] {
            assert!(can_dial(s));
        }
        let sites = helpers(["https://x.invalid", "http://x.invalid", "https://a@x.invalid", "https://x.invalid"].map(String::from));
        assert_eq!(sites, ["https://x.invalid"]);
    }
}
