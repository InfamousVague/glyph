//! Direct connections. The host owns the node and streams. Only packets on a proved stream reach the board.
mod cards;

use super::board::{self, Next, NotSent, Route, RouteBy, RouteIs, RouteKind, RouteTo, Took, Way};
use super::{ledger, outside};
use crate::crypto::{self, derive, hmac, random, same};
use crate::files::{hex, is_hex};
use crate::json::{Json, Map};
use crate::packets::{
    digits,
    envelope::Envelope,
    packet::{Form, MOST, Packet},
};
use crate::relays::link::{Link, LinkPhase};
use crate::running::{self, Core};
use crate::time::{DAY, HOUR, MINUTE, SECOND};
use crate::{calls, json, names, wire};
use cards::{Cards, Hint, device, devices};
use std::collections::{BTreeMap, BTreeSet};
use zeroize::Zeroizing;

pub const ID: &str = "p2p";
pub const KEPT: [&str; 6] = cards::KEPT;
const ACK: i64 = 4 * SECOND;
const SECRETS: [&str; 2] = ["p2p_node", "p2p_where"];
const DIAL: i64 = 5 * SECOND;
const QUIET: i64 = 90 * SECOND;
const WAKE: &str = "direct: wake";
const IDLE: &str = "direct: idle";
const RELAY_GONE: &str = "direct: relay";
const RETRY: &str = "direct: retry";
const FIRST_HINT: &str = "direct: first address";

names! {
    pub enum DirectLoad { Stop, Ready, Read }
    pub enum DirectStatus { Off, Connecting, Down, Up }
    pub enum DirectIncoming { Ignore, Close, Accept }
    pub enum DirectStep { Read, Off, Need, Waiting, Ready, Failed }
}
wire! {
    pub struct DirectMode {
        pub wanted: bool,
        pub away: bool,
        pub invisible: bool,
    }
    pub struct DirectRules {
        pub read: Vec<String>,
        pub card_ms: i64, pub renew_ms: i64, pub ahead_ms: i64, pub fields: u32,
        pub wait_ms: i64, pub ack_ms: i64, pub kept: Vec<String>, pub secret: Vec<String>,
    }
    pub struct DirectCard {
        pub account: String, pub key: Vec<u8>, pub device: String, pub node: String,
        pub made: i64, pub until: i64, pub signature: Vec<u8>,
    }

    /// The account's own device and the system's answers about what it kept. None where the key store could not be read.
    pub struct DirectStart<'a> {
        pub device: &'a str,
        pub public_key: &'a [u8],
        pub secret: Option<&'a str>,
        pub places: Option<&'a str>,
        pub computer: bool,
        pub wanted: bool,
        pub invisible: bool,
        pub away: bool,
    }
    pub struct DirectLink {
        pub account: String,
        pub node: String,
        pub line: u32,
    }
    pub struct DirectNow {
        pub visible_node: Option<String>,
        pub loaded: bool,
        pub on: bool,
        pub up: bool,
        pub failed: bool,
        pub node: String,
        pub helpers: Vec<String>,
        pub helpers_only: bool,
        pub own_devices: u32,
        pub friend_devices: u32,
        pub links: Vec<DirectLink>,
        pub allowed: Vec<String>,
        pub reachable: Vec<String>,
        pub dropped: u32,
    }
}
calls! {
    now {
        pub fn direct_rules() -> DirectRules {
            DirectRules {
                read: KEPT.into_iter().chain(["p2p_helpers_only"]).map(String::from).collect(),
                card_ms: cards::VALID, renew_ms: cards::RENEW, ahead_ms: DAY, fields: cards::FIELDS as u32,
                wait_ms: DIAL, ack_ms: ACK, kept: KEPT.map(String::from).into(), secret: SECRETS.map(String::from).into(),
            }
        }
        /// Settings may arrive even before the host finishes reading the key store.
        pub fn direct_mode(previous: Option<DirectMode>, wanted: Option<bool>, away: Option<bool>, mode: Option<&str>) -> DirectMode {
            let old = previous.unwrap_or(DirectMode { wanted: false, away: false, invisible: false });
            DirectMode {
                wanted: wanted.unwrap_or(old.wanted),
                away: away.unwrap_or(old.away),
                invisible: mode.map_or(old.invisible, |m| m == "invisible"),
            }
        }
        /// A read error is not proof that the key is absent. Never send key material to decide an erase.
        pub fn direct_erase(empty: Option<bool>) -> bool {
            empty != Some(true)
        }
        pub fn direct_load(attached: bool, loaded: bool) -> DirectLoad {
            if !attached { DirectLoad::Stop } else if loaded { DirectLoad::Ready } else { DirectLoad::Read }
        }
        pub fn direct_down_event(attached: bool, state: &str) -> bool {
            attached && state == "down"
        }
        pub fn direct_incoming(channel: i64, attached: bool) -> DirectIncoming {
            if channel != 0 { DirectIncoming::Ignore } else if attached { DirectIncoming::Accept } else { DirectIncoming::Close }
        }
        /// With no peer requested, only another person's link counts.
        pub fn direct_linked(accounts: Vec<&str>, me: &str, peer: Option<&str>) -> bool {
            accounts.into_iter().any(|id| peer.map_or(id != me, |wanted| id == wanted))
        }
        pub fn direct_handle(previous: u32) -> u32 {
            previous.checked_add(1).unwrap_or(1)
        }
        /// A demand always reaches the engine, including for a link already up, so it can renew the idle time.
        pub fn direct_step(state: Option<DirectNow>, previous: Option<DirectStep>) -> DirectStep {
            use DirectStep::*;
            match previous {
                None if !state.as_ref().is_some_and(|s| s.loaded) => Read,
                None | Some(Read) => if state.is_some_and(|s| s.on) { Need } else { Off },
                Some(Need) => if state.is_some_and(|s| s.up) { Ready } else { Waiting },
                Some(Waiting) => if state.is_some_and(|s| s.up) { Ready } else { Failed },
                Some(done) => done,
            }
        }
        /// Reachability, admission and drop counters are used by the carrier and do not by themselves redraw the route.
        pub fn direct_redraw(previous: Option<DirectNow>, now: DirectNow) -> bool {
            let Some(was) = previous else { return true };
            was.loaded != now.loaded || was.on != now.on || was.up != now.up || was.failed != now.failed || was.node != now.node
                || was.helpers_only != now.helpers_only || was.friend_devices != now.friend_devices || was.own_devices != now.own_devices
                || was.helpers != now.helpers || was.links != now.links
        }
        pub fn direct_status(wanted: bool, loaded: bool, failed: bool) -> DirectStatus {
            if !wanted { DirectStatus::Off } else if !loaded { DirectStatus::Connecting }
            else if failed { DirectStatus::Down } else { DirectStatus::Up }
        }
        pub fn direct_settled(up: bool, failed: bool, on: bool) -> bool {
            up || failed || !on
        }
        pub fn direct_device(id: &str) -> bool {
            is_hex(id, 32)
        }
        pub fn direct_card_text(card: DirectCard) -> String {
            card.write().to_string()
        }
        pub fn direct_card(raw: &str, now: i64, known: bool) -> Option<DirectCard> {
            DirectCard::read(&Json::read(raw)?, now, known)
        }
        pub fn direct_card_due(card: DirectCard, now: i64, node: &str, device: Option<&str>, account: Option<&str>) -> bool {
            card.node != node || device.is_some_and(|id| id != card.device) || account.is_some_and(|id| id != card.account)
                || card.until.saturating_sub(now) <= cards::RENEW
        }
        pub fn direct_card_expired(until: i64, now: i64) -> bool {
            until <= now
        }
        pub fn direct_card_tag(signature: &[u8]) -> String {
            hex(&crypto::sha256(signature)[..8])
        }

        /// Node identity used by each transport, including an in-memory one.
        pub fn direct_node_id(secret: &[u8]) -> Option<String> {
            Some(hex(&crypto::curve25519::signer_public(secret.try_into().ok()?)))
        }
        pub fn device_card_words(account: &str, device: &str, node: &str, made: i64, until: i64) -> Option<Vec<u8>> {
            cards::words(account, device, node, made, until)
        }
        pub fn device_card_read(raw: &str, now: i64, known: bool) -> Option<String> {
            cards::validated(raw, now, known)
        }
    }
    turn {
        /// Begins Direct for this account, after the board and its keys.
        pub fn direct_begin(core: &mut Core, it: DirectStart) {
            let me = hex(&core.net.board.me());
            if !is_hex(it.device, 32) || crypto::name_of(it.public_key) != Some(me.clone()) {
                return;
            }
            reset(core);
            let generation = core.net.direct.generation;
            let helpers = Json::read(core.kept("p2p_helpers"))
                .and_then(|j| Some(cards::helpers(j.list()?.iter().filter_map(Json::str).map(String::from))))
                .unwrap_or_default();
            let only = core.kept("p2p_helpers_only") == "on";
            core.net.direct = Direct {
                generation,
                device: it.device.into(),
                public: it.public_key.into(),
                computer: it.computer,
                wanted: it.wanted,
                invisible: it.invisible,
                away: it.away,
                helpers,
                only,
                ..Direct::default()
            };
            let (Some(secret), Some(places)) = (it.secret, it.places) else { return };
            let other = Json::read(core.kept("p2p_id")).is_some_and(|j| j.get_str("a").is_some_and(|a| a != me));
            if other {
                forget(core);
                core.net.direct.helpers.clear();
            }
            // A sign-in can precede Direct or finish while its local choices are being read.
            // Use that welcome before the first node configuration, just as on a later sign-in.
            if hub(core).is_some_and(|h| h.signed_in_at > 0) {
                relay_helpers(core);
            }
            if !other && let Some(key) = cards::key_of(secret, &me) {
                cards::load(core, Zeroizing::new(key), places);
            } else {
                let key = Zeroizing::new(random::<32>());
                let text = json!({"a":me,"k":hex(key.as_ref())}).secret();
                running::keep_secret(core, "p2p_node", &text, move |core, saved| {
                    if generation != core.net.direct.generation {
                        return;
                    }
                    if saved == Some(true) {
                        cards::load(core, key, "");
                    } else {
                        core.net.direct.failed = true;
                    }
                });
            }
        }
        /// The app is leaving this account or has switched Direct off.
        pub fn direct_end(core: &mut Core) {
            reset(core);
        }
        /// A change of routes, visibility, or use of the app.
        pub fn direct_set(core: &mut Core, wanted: bool, invisible: bool, away: bool) {
            let d = &mut core.net.direct;
            d.wanted = wanted;
            d.invisible = invisible;
            d.away = away;
            if !wanted {
                stop(core);
            }
            cards::refresh(core);
        }
        /// A new network can try addresses that failed on the old one.
        pub fn direct_changed(core: &mut Core) {
            let d = &mut core.net.direct;
            d.dials.clear();
            d.failed = false;
            if d.up {
                running::direct_network(core);
            }
            update(core);
            drive(core);
        }
        pub fn direct_helpers_only(core: &mut Core, only: bool) {
            core.keep("p2p_helpers_only", if only { "on" } else { "off" }.into());
            if core.net.direct.only == only {
                return;
            }
            core.net.direct.only = only;
            reconfigure(core);
            if core.net.direct.key.is_some() {
                cards::retell(core);
            }
        }
        /// This node has a new address.
        pub fn direct_here(core: &mut Core, generation: u32, hint: &str) {
            if core.net.direct.generation == generation {
                let d = &mut core.net.direct;
                let had_address = cards::here(d).is_some();
                d.hint = Json::read(hint).and_then(|j| Hint::read(&j, core.now));
                if d.computer && !had_address && cards::here(d).is_some() {
                    core.not_later(FIRST_HINT);
                    cards::tell(core);
                }
            }
        }
        /// A packet stream opened from another device.
        pub fn direct_opened(core: &mut Core, generation: u32, line: u32, node: &str) {
            adopt(core, generation, line, node, None);
        }
        pub fn direct_closed(core: &mut Core, line: u32) {
            gone(core, line);
            drive(core);
        }
        /// One whole frame, in the order in which it came.
        pub fn direct_frame(core: &mut Core, line: u32, frame: &[u8]) {
            frame_in(core, line, frame);
        }
        /// The node went down after it started.
        pub fn direct_down(core: &mut Core, generation: u32) {
            if core.net.direct.generation == generation && core.net.direct.wanted {
                failed(core);
            }
        }
        /// The node is needed for a connection outside the packet route.
        /// A host with a packet already prepared can submit it to the same route as the board.
        pub fn direct_packet(core: &mut Core, number: u32, to: &str, packet: &[u8], by: RouteBy, line: u32) {
            send(
                core,
                to,
                packet.to_vec(),
                by,
                line,
                Box::new(move |core, took| {
                    running::direct_sent(core, number, matches!(took, Took::Passed));
                }),
            );
        }
        pub fn direct_needed(core: &mut Core) {
            reason(core);
        }
        pub fn direct_busy(core: &mut Core, busy: bool) {
            let held = &mut core.net.direct.busy;
            *held = if busy { held.saturating_add(1) } else { held.saturating_sub(1) };
            if busy {
                reason(core);
            }
        }
        pub fn direct_refresh(core: &mut Core) {
            keys(core);
        }
        pub fn direct_helpers(core: &mut Core, said: Vec<String>) {
            let helpers = cards::helpers(said);
            if helpers != core.net.direct.helpers {
                core.keep("p2p_helpers", Json::from(helpers.clone()).to_string());
                core.net.direct.helpers = helpers;
                reconfigure(core);
            }
        }
    }
    watch {
        pub fn direct_now(core: &Core) -> DirectNow {
            let d = &core.net.direct;
            let me = hex(&core.net.board.me());
            let own_devices = d.cards.all.get(&me).map_or(0, Vec::len) as u32;
            let friend_devices = d.cards.all.iter().filter(|(id, _)| **id != me).map(|(_, v)| v.len() as u32).sum();
            let links = proved(core).into_iter().map(|((account, node), line)| DirectLink { account, node, line }).collect();
            let allowed: Vec<_> = core.net.board.keys.keys().map(|k| hex(k)).filter(|id| may_link(core, id)).collect();
            let reachable = allowed.iter().filter(|id| devices(core, id).next().is_some()).cloned().collect();
            DirectNow {
                visible_node: d.key.is_some().then(|| d.node.clone()),
                allowed,
                reachable,
                loaded: d.key.is_some(),
                on: d.on(),
                up: d.up,
                failed: d.failed,
                node: d.node.clone(),
                helpers: d.helpers.clone(),
                helpers_only: d.only,
                own_devices,
                friend_devices,
                links,
                dropped: d.dropped,
            }
        }
    }
}

#[derive(Default)]
pub struct Direct {
    generation: u32,
    device: String,
    public: Vec<u8>,
    key: Option<Zeroizing<[u8; 32]>>,
    node: String,
    pub computer: bool,
    pub invisible: bool,
    pub away: bool,
    wanted: bool,
    helpers: Vec<String>,
    only: bool,
    hint: Option<Hint>,
    saved: String,
    starting: bool,
    up: bool,
    failed: bool,
    was_up: bool,
    reaching: bool,
    busy: u32,
    cards: Cards,
    allowed: BTreeSet<String>,
    opens: BTreeMap<String, Vec<i64>>,
    lines: BTreeMap<u32, Line>,
    buckets: BTreeMap<String, Bucket>,
    dropped: u32,
    dials: BTreeMap<(String, String), Dial>,
    pending: Vec<Job>,
    jobs: u64,
    seeks: BTreeSet<(String, String)>,
}
impl Direct {
    pub fn on(&self) -> bool {
        self.key.is_some() && self.wanted
    }
}

struct Line {
    account: Option<String>,
    node: String,
    ours: [u8; 16],
    theirs: Option<[u8; 16]>,
    dialled: Option<String>,
    claimed: Vec<String>,
    until: i64,
    bucket: Bucket,
    opened: i64,
}
#[derive(Default)]
struct Dial {
    hint: i64,
    failed: i64,
    opening: bool,
}
struct Job {
    id: u64,
    to: String,
    packet: Vec<u8>,
    until: i64,
    by: RouteBy,
    waiting: BTreeSet<String>,
    putting: BTreeSet<String>,
    line: u32,
    then: Option<Next>,
}
struct Bucket {
    left: i64,
    at: i64,
}
impl Bucket {
    fn new(max: i64) -> Self {
        Self { left: max * SECOND, at: 0 }
    }
    fn take(&mut self, now: i64, max: i64, rate: i64) -> bool {
        if self.at > 0 && now > self.at {
            self.left = (self.left + (now - self.at).min(MINUTE) * rate).min(max * SECOND);
        }
        self.at = now;
        if self.left < SECOND {
            return false;
        }
        self.left -= SECOND;
        true
    }
}
pub fn take(times: &mut Vec<i64>, now: i64, most: usize) -> bool {
    times.retain(|at| *at > now - HOUR);
    if times.len() >= most {
        return false;
    }
    times.push(now);
    true
}

pub fn friend(core: &Core, id: &str) -> bool {
    super::start::friend(core, id)
}
pub fn may_link(core: &Core, id: &str) -> bool {
    let Some(name) = digits(id) else { return false };
    let d = &core.net.direct;
    d.on() && core.net.board.keys.contains_key(&name) && (name == core.net.board.me() || !d.invisible && friend(core, id))
}
pub fn reaches(core: &Core, id: &str) -> bool {
    may_link(core, id) && devices(core, id).next().is_some()
}
pub fn to(core: &Core, who: &str) -> Option<RouteTo> {
    reaches(core, who).then(|| RouteTo { id: ID.into(), linked: core.net.direct.lines.values().any(|l| l.account.as_deref() == Some(who)) })
}
pub fn hub(core: &Core) -> Option<&Link> {
    core.net.links.link(core.net.board.route(board::RELAY)?.link?)
}
pub fn relay_up(core: &Core) -> bool {
    hub(core).is_some_and(|h| h.state == LinkPhase::Up)
}
pub fn proved(core: &Core) -> BTreeMap<(String, String), u32> {
    core.net.direct.lines.iter().filter_map(|(number, l)| Some(((l.account.clone()?, l.node.clone()), *number))).collect()
}
pub fn proved_node(core: &Core, who: &str, line: u32) -> Option<String> {
    let l = core.net.direct.lines.get(&line)?;
    (l.account.as_deref() == Some(who)).then(|| l.node.clone())
}
pub(super) fn begun(core: &Core) -> bool {
    !core.net.direct.device.is_empty()
}
pub fn ready(core: &Core, who: &crate::packets::Name) -> bool {
    core.net.direct.key.is_some() && (*who == core.net.board.me() || super::start::contacts_known(core))
}
pub fn hear(core: &mut Core, who: &str, way: &Way, e: &Envelope) {
    if core.net.board.route(&way.route).is_some_and(|r| r.max_packet > 512) {
        cards::hear(core, who, e);
    }
}
pub fn keys(core: &mut Core) {
    if core.net.direct.key.is_some() {
        cards::refresh(core);
    }
}
fn relay_helpers(core: &mut Core) {
    if let Some(h) = hub(core)
        && (!crate::relays::address::is_ghost_relay(&h.url) || !h.welcome.helpers.is_empty())
    {
        let said = h.welcome.helpers.clone();
        direct_helpers(core, said);
    }
}
pub fn presence(core: &mut Core, link: u32, hello: bool) {
    if !core.net.direct.on() || core.net.board.route(board::RELAY).and_then(|r| r.link) != Some(link) {
        return;
    }
    if hello {
        relay_helpers(core);
    }
    update(core);
    cards::tell(core);
}

pub fn forget(core: &mut Core) {
    for name in KEPT {
        core.keep(name, String::new());
    }
    for name in SECRETS {
        running::keep_secret(core, name, "", |_, _| {});
    }
}
pub fn reset(core: &mut Core) {
    stop(core);
    if core.net.board.route(ID).is_some_and(|r| r.kind == RouteKind::Direct) {
        core.net.board.route_gone(ID);
    }
    for node in std::mem::take(&mut core.net.direct.allowed) {
        running::direct_allow(core, &node, false);
    }
    core.none_later("direct:");
    let generation = core.net.direct.generation.wrapping_add(1);
    core.net.direct = Direct { generation, ..Direct::default() };
}
fn update(core: &mut Core) {
    let d = &core.net.direct;
    if d.key.is_none() {
        return;
    }
    let mut route = Route::of(&RouteIs {
        id: ID,
        link: None,
        up: d.on() && !d.failed,
        max_packet: MOST as u32,
        max_parts: 1,
        metered: false,
        live: true,
        answer_within: ACK,
        links: true,
        wakes: false,
        named: false,
    });
    route.kind = RouteKind::Direct;
    core.net.board.route_is(route);
    let up = relay_up(core);
    let d = &mut core.net.direct;
    if up != d.was_up {
        d.was_up = up;
        d.dials.clear();
        if d.up {
            running::direct_network(core);
        }
    }
    let d = &core.net.direct;
    if up || !d.on() || d.away {
        core.net.direct.reaching = false;
        core.not_later(RELAY_GONE);
    } else if !core.is_later(RELAY_GONE) && !d.reaching {
        core.later(RELAY_GONE, 15 * SECOND, reach_out);
    }
    if core.net.direct.computer && core.net.direct.on() {
        reason(core);
    }
}
fn reason(core: &mut Core) {
    let d = &core.net.direct;
    if !d.on() || d.failed {
        return;
    }
    if !d.computer {
        core.later(IDLE, 2 * MINUTE, idle);
    }
    let d = &mut core.net.direct;
    if d.up || d.starting {
        return;
    }
    d.starting = true;
    let generation = d.generation;
    let key = d.key.as_ref().expect("a node key").clone();
    let (helpers, only) = (d.helpers.clone(), d.only);
    core.later("direct: starting", DIAL, failed);
    running::direct_start(core, generation, key.as_ref(), helpers, only, move |core, ok| {
        if generation != core.net.direct.generation || !core.net.direct.starting {
            return;
        }
        core.not_later("direct: starting");
        if ok != Some(true) {
            return failed(core);
        }
        let d = &mut core.net.direct;
        d.starting = false;
        d.up = true;
        let seeks = std::mem::take(&mut d.seeks);
        // Give a computer a second after startup to learn where it can be reached.
        if d.computer && cards::here(d).is_none() {
            core.later(FIRST_HINT, SECOND, cards::tell);
        }
        for (who, node) in seeks {
            dial(core, &who, &node);
        }
        drive(core);
        cards::tell(core);
    });
}
fn idle(core: &mut Core) {
    let d = &core.net.direct;
    if d.busy > 0 || !d.pending.is_empty() || d.reaching && d.on() && !d.away && !relay_up(core) {
        core.later(IDLE, 2 * MINUTE, idle);
    } else {
        stop(core);
    }
}
fn failed(core: &mut Core) {
    stop(core);
    core.net.direct.failed = true;
    // A failed node can still exchange cards over the relay. Restart a cancelled signature if needed.
    cards::refresh(core);
    core.later(RETRY, 30 * SECOND, |core| {
        core.net.direct.failed = false;
        update(core);
    });
}
fn stop(core: &mut Core) {
    for timer in [IDLE, RETRY, WAKE, "direct: starting", FIRST_HINT, RELAY_GONE] {
        core.not_later(timer);
    }
    for line in std::mem::take(&mut core.net.direct.lines).into_keys() {
        running::direct_close(core, line);
    }
    ledger::links(core);
    let d = &mut core.net.direct;
    let active = d.up || d.starting;
    d.up = false;
    d.starting = false;
    d.failed = false;
    d.reaching = false;
    d.hint = None;
    d.dials.clear();
    d.seeks.clear();
    if active {
        d.generation = d.generation.wrapping_add(1);
        d.cards.stopped();
    }
    for mut job in std::mem::take(&mut d.pending) {
        if let Some(then) = job.then.take() {
            core.soon(move |c| then(c, Took::Failed(NotSent::DirectOff, String::new())));
        }
    }
    if active {
        running::direct_stop(core);
    }
}
fn reconfigure(core: &mut Core) {
    if core.net.direct.up || core.net.direct.starting {
        stop(core);
        reason(core);
        cards::refresh(core);
    }
}

fn reach_out(core: &mut Core) {
    if !core.net.direct.on() || core.net.direct.away || relay_up(core) {
        return;
    }
    let linked = proved(core);
    let me = hex(&core.net.board.me());
    let mut due = vec![];
    for who in core.net.direct.cards.all.keys().filter(|id| may_link(core, id)) {
        for d in devices(core, who) {
            if d.hint(&core.net.direct).1.is_some() && !linked.contains_key(&(who.clone(), d.node().into())) {
                due.push((who != &me, std::cmp::Reverse(d.heard), who.clone(), d.node().to_string()));
            }
        }
    }
    if due.is_empty() {
        return;
    }
    due.sort();
    core.net.direct.reaching = true;
    reason(core);
    for (_, _, id, node) in due.into_iter().take(12) {
        dial(core, &id, &node);
    }
}

pub fn reach(core: &mut Core, who: &str) {
    reason(core);
    cards::meet(core, who);
    let nodes = devices(core, who).map(|d| d.node().to_owned()).collect::<Vec<_>>();
    for node in nodes {
        dial(core, who, &node);
    }
}
fn dial(core: &mut Core, who: &str, node: &str) {
    if !may_link(core, who) || !device(core, who, node) {
        return;
    }
    let key = (who.to_string(), node.to_string());
    let d = &core.net.direct;
    if !d.up {
        if d.starting && d.seeks.len() < 128 {
            core.net.direct.seeks.insert(key);
        }
        return;
    }
    if d.lines.values().any(|l| l.node == node && (l.account.as_deref() == Some(who) || l.account.is_none() && l.claimed.iter().any(|a| a == who))) {
        return;
    }
    let (at, hint) = devices(core, who).find(|it| it.node() == node).expect("known device").hint(d);
    if d.dials.get(&key).is_some_and(|it| it.opening || it.hint >= at && it.failed > core.now - 30 * SECOND) {
        return;
    }
    let generation = d.generation;
    core.net.direct.dials.insert(key.clone(), Dial { hint: at, failed: 0, opening: true });
    running::direct_dial(core, generation, node, hint.as_deref(), DIAL, move |core, line| {
        let line = line.unwrap_or(0);
        if generation != core.net.direct.generation || !core.net.direct.dials.contains_key(&key) {
            if line != 0 {
                running::direct_close(core, line);
            }
            return;
        }
        if let Some(dial) = core.net.direct.dials.get_mut(&key) {
            dial.opening = false;
            if line == 0 {
                dial.failed = core.now;
                return;
            }
        }
        adopt(core, generation, line, &key.1, Some(&key.0));
    });
}

fn adopt(core: &mut Core, generation: u32, id: u32, node: &str, dialled: Option<&str>) {
    let d = &core.net.direct;
    if id == 0 || d.lines.contains_key(&id) {
        return;
    }
    if generation != d.generation || !d.on() || (!d.up && !d.starting) || !d.allowed.contains(node) {
        return running::direct_close(core, id);
    }
    let claimed = d
        .cards
        .all
        .keys()
        .filter(|who| dialled.is_none_or(|id| *who == id) && may_link(core, who) && device(core, who, node))
        .cloned()
        .collect::<Vec<_>>();
    if claimed.is_empty() {
        return running::direct_close(core, id);
    }
    if dialled.is_none() {
        let opens = core.net.direct.opens.entry(node.into()).or_default();
        opens.retain(|at| *at > core.now - MINUTE);
        if opens.len() >= 10 {
            return running::direct_close(core, id);
        }
        opens.push(core.now);
    }
    limit(core, node, false);
    let ours = random::<16>();
    core.net.direct.lines.insert(
        id,
        Line {
            account: None,
            node: node.into(),
            ours,
            theirs: None,
            dialled: dialled.map(String::from),
            claimed,
            until: core.now + DIAL,
            bucket: Bucket::new(100),
            opened: core.now,
        },
    );
    running::direct_listen(core, id);
    put_proof(core, id, &[&[0, 2][..], &ours].concat());
    schedule(core);
}
fn limit(core: &mut Core, node: &str, proved: bool) {
    let mut lines = core
        .net
        .direct
        .lines
        .iter()
        .filter(|(_, l)| l.node == node && l.account.is_some() == proved)
        .map(|(id, l)| (l.opened, *id))
        .collect::<Vec<_>>();
    lines.sort();
    if lines.len() >= 2 {
        close(core, lines[0].1);
    }
}
fn proof(core: &Core, l: &Line, who: &str, mine: bool) -> Option<Vec<u8>> {
    let to = digits(who)?;
    let me = core.net.board.me();
    let key = derive(core.net.board.keys.get(&to)?, "p2p link");
    let node = digits::<32>(&core.net.direct.node)?;
    let peer = digits::<32>(&l.node)?;
    let theirs = l.theirs?;
    let (a, b) = ((&me, &node, &l.ours), (&to, &peer, &theirs));
    let (from, to) = if mine { (a, b) } else { (b, a) };
    let msg = [b"ghost-p2p link v2\n".as_slice(), from.0, from.1, to.0, to.1, to.2, from.2].concat();
    Some([&[0, 3][..], &hmac(&key, &msg)].concat())
}
fn put_proof(core: &mut Core, line: u32, bytes: &[u8]) {
    running::direct_put(core, line, bytes, move |core, sent| {
        if sent != Some(true) {
            close(core, line);
        }
    });
}
fn frame_in(core: &mut Core, id: u32, frame: &[u8]) {
    if frame.len() > MOST {
        return close(core, id);
    }
    let now = core.now;
    let d = &mut core.net.direct;
    let Some(l) = d.lines.get_mut(&id) else { return };
    if let Some(who) = l.account.clone() {
        if !l.bucket.take(now, 100, 10) || !d.buckets.entry(who.clone()).or_insert_with(|| Bucket::new(150)).take(now, 150, 15) {
            d.dropped = d.dropped.saturating_add(1);
            return;
        }
        if frame.first().is_none_or(|b| *b == 0) {
            return;
        }
        if !may_link(core, &who) {
            return close(core, id);
        }
        let Some(p) = Packet::read(frame) else { return };
        let from = if p.form == Form::Passed { core.net.board.me() } else { p.from };
        if hex(&from) != who {
            return;
        }
        active(core, id);
        board::came(core, Some(from), Way { route: ID.into(), line: id, ..Way::default() }, frame);
        return;
    }
    if l.theirs.is_none() {
        let [0, 2, nonce @ ..] = frame else { return close(core, id) };
        let Ok(nonce) = nonce.try_into() else { return close(core, id) };
        l.theirs = Some(nonce);
        if let Some(who) = l.dialled.clone() {
            let Some(proof) = proof(core, &core.net.direct.lines[&id], &who, true) else { return close(core, id) };
            put_proof(core, id, &proof);
        }
        return;
    }
    if frame.len() != 34 || frame[..2] != [0, 3] {
        return close(core, id);
    }
    let l = &core.net.direct.lines[&id];
    let Some(who) = l.claimed.iter().find(|who| proof(core, l, who, false).is_some_and(|want| same(&want, frame))).cloned() else {
        return close(core, id);
    };
    if !may_link(core, &who) || !device(core, &who, &l.node) {
        return close(core, id);
    }
    let node = l.node.clone();
    if l.dialled.is_none() {
        let Some(reply) = proof(core, l, &who, true) else { return close(core, id) };
        put_proof(core, id, &reply);
    }
    limit(core, &node, true);
    if let Some(l) = core.net.direct.lines.get_mut(&id) {
        l.account = Some(who.clone());
    }
    cards::heard(core, &who, &node);
    active(core, id);
    drive(core);
    ledger::links(core);
}
fn active(core: &mut Core, line: u32) {
    if let Some(l) = core.net.direct.lines.get_mut(&line) {
        l.until = core.now + QUIET;
    }
    schedule(core);
}
fn gone(core: &mut Core, line: u32) {
    let Some(l) = core.net.direct.lines.remove(&line) else { return };
    if l.account.is_none()
        && let Some(id) = l.dialled
        && let Some(d) = core.net.direct.dials.get_mut(&(id, l.node))
    {
        d.failed = core.now;
    }
    ledger::links(core);
    schedule(core);
}
fn close(core: &mut Core, line: u32) {
    if core.net.direct.lines.contains_key(&line) {
        gone(core, line);
        running::direct_close(core, line);
    }
}

pub(super) fn send(core: &mut Core, to: &str, packet: Vec<u8>, by: RouteBy, line: u32, then: Next) {
    let refusal = if !core.net.direct.on() {
        Some(NotSent::DirectOff)
    } else if packet.len() > MOST {
        Some(NotSent::DirectLong)
    } else if !may_link(core, to) {
        Some(NotSent::DirectDenied)
    } else if core.net.direct.pending.len() >= 256 {
        Some(NotSent::Busy)
    } else {
        None
    };
    if let Some(why) = refusal {
        return then(core, Took::Failed(why, String::new()));
    }
    let linked = proved(core);
    let open = |node: &str| linked.contains_key(&(to.into(), node.into()));
    let latest = devices(core, to).map(|d| d.heard).max().unwrap_or(0);
    let waiting = devices(core, to)
        .filter(|d| match by {
            RouteBy::Line => proved_node(core, to, line).as_deref() == Some(d.node()),
            RouteBy::Linked => open(d.node()),
            _ => open(d.node()) || d.heard > latest.saturating_sub(16 * DAY),
        })
        .map(|d| d.node().to_owned())
        .collect::<BTreeSet<_>>();
    if waiting.is_empty() {
        return then(
            core,
            match by {
                RouteBy::Linked => Took::NotLinked,
                RouteBy::Line => Took::Failed(NotSent::DirectClosed, String::new()),
                _ => Took::Failed(NotSent::DirectUnknown, String::new()),
            },
        );
    }
    reason(core);
    if !waiting.iter().any(|node| open(node)) {
        cards::meet(core, to);
    }
    let d = &mut core.net.direct;
    d.jobs += 1;
    d.pending.push(Job { id: d.jobs, to: to.into(), packet, until: core.now + DIAL, by, waiting, putting: BTreeSet::new(), line, then: Some(then) });
    drive(core);
}

fn drive(core: &mut Core) {
    let now = core.now;
    let mut pending = std::mem::take(&mut core.net.direct.pending);
    let links = proved(core);
    let generation = core.net.direct.generation;
    for mut j in pending.drain(..) {
        if j.until <= now || !may_link(core, &j.to) {
            j.waiting.clear();
            j.putting.clear();
        }
        for node in std::mem::take(&mut j.waiting) {
            if !device(core, &j.to, &node) {
                continue;
            }
            let line = if j.by == RouteBy::Line {
                proved_node(core, &j.to, j.line).filter(|n| *n == node).map(|_| j.line)
            } else {
                links.get(&(j.to.clone(), node.clone())).copied()
            };
            if let Some(line) = line {
                let number = j.id;
                j.putting.insert(node.clone());
                j.until = j.until.max(now + SECOND);
                running::direct_put(core, line, &j.packet, move |core, result| {
                    if core.net.direct.generation != generation {
                        return;
                    }
                    if result == Some(true) {
                        active(core, line);
                    } else {
                        close(core, line);
                    }
                    let Some(j) = core.net.direct.pending.iter_mut().find(|j| j.id == number) else { return };
                    j.putting.remove(&node);
                    if result == Some(true) {
                        if let Some(then) = j.then.take() {
                            core.soon(move |core| then(core, Took::Passed));
                        }
                    } else if matches!(j.by, RouteBy::Any | RouteBy::Quiet) && j.until > core.now {
                        j.waiting.insert(node);
                    }
                    drive(core);
                });
            } else if matches!(j.by, RouteBy::Any | RouteBy::Quiet) {
                dial(core, &j.to, &node);
                j.waiting.insert(node);
            }
        }
        if !j.putting.is_empty() || !j.waiting.is_empty() {
            core.net.direct.pending.push(j);
        } else if let Some(then) = j.then.take() {
            let failure = match j.by {
                RouteBy::Linked => Took::NotLinked,
                RouteBy::Line => Took::Failed(NotSent::DirectClosed, String::new()),
                _ => Took::Failed(NotSent::DirectUnreached, String::new()),
            };
            core.soon(move |core| then(core, failure));
        }
    }
    schedule(core);
}

fn schedule(core: &mut Core) {
    let d = &core.net.direct;
    let at = d.lines.values().map(|l| l.until).chain(d.pending.iter().map(|j| j.until)).min();
    if let Some(at) = at {
        core.later(WAKE, at - core.now, woke);
    } else {
        core.not_later(WAKE);
    }
}
fn woke(core: &mut Core) {
    let due = core.net.direct.lines.iter().filter(|(_, l)| l.until <= core.now).map(|(n, _)| *n).collect::<Vec<_>>();
    for line in due {
        close(core, line);
    }
    drive(core);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::Packets;

    fn side(who: u8, peer: u8) -> (Core, Line) {
        let mut core = Core::default();
        let account = [who; 16];
        core.net.board = board::Board::new(account, Packets::read(account, [who; 16], 0, |_| ""));
        core.net.board.keys.insert([peer; 16], [7; 32]);
        core.net.direct.node = hex(&[who; 32]);
        let line = Line {
            account: None,
            node: hex(&[peer; 32]),
            ours: [who + 7; 16],
            theirs: Some([peer + 7; 16]),
            dialled: None,
            claimed: vec![],
            until: 0,
            bucket: Bucket::new(1),
            opened: 0,
        };
        (core, line)
    }

    #[test]
    fn both_ends_of_a_line() {
        let (a, here) = side(1, 2);
        let (b, mut there) = side(2, 1);
        let said = proof(&a, &here, &hex(&[2; 16]), true).unwrap();
        assert_eq!(Some(said.clone()), proof(&b, &there, &hex(&[1; 16]), false));
        assert_ne!(Some(said.clone()), proof(&b, &there, &hex(&[1; 16]), true));
        there.ours[0] += 1;
        assert_ne!(Some(said), proof(&b, &there, &hex(&[1; 16]), false));
    }
}
