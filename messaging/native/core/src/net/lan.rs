//! Nearby devices. The host has a UDP socket and a TCP listener. A mark on the air is for one account on
//! one network. Only after the two ends prove whose devices they are does a line carry packets.
use super::board::{self, Next, NotSent, RouteBy, RouteKind, Took, Way};
use crate::crypto::{self, derive, hmac, random, same};
use crate::files::hex;
use crate::packets::{Name, packet::MOST};
use crate::relays::link::LinkPhase;
use crate::running::{self, Core};
use crate::time::{HOUR, MINUTE, SECOND};
use crate::{calls, names, wire};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::net::Ipv4Addr;
use zeroize::Zeroizing;

const ROUTE: &str = "lan";
const FRAME_LIMIT: usize = 64 * 1024;
const BEAT: &str = "lan: beat";
const WAKE: &str = "lan: lines";
const CHANGE: &str = "lan: change";
const SEEN: i64 = 30 * SECOND;
const AGAIN: i64 = 15 * SECOND;
const DIAL: i64 = 3 * SECOND;
const PROVE: i64 = 5 * SECOND;
const BOUND: &[u8] = b"ghost-net-v1";
const MAGIC: &[u8] = b"GL\x01";
const MARKS: usize = 160;
type Run = [u8; 8];
type Device = (Name, Run);
type Key = Zeroizing<Vec<u8>>;

names! {
    pub enum LanState {
        Off,
        Connecting,
        Up,
        Unavailable,
        NoNetwork,
        NoBroadcast,
    }
}
wire! {
    pub struct LanBeacon {
        pub address: String,
        pub bytes: Vec<u8>,
    }
    pub struct LanLink {
        pub peer: String,
        pub address: String,
    }
    pub struct LanNow {
        pub state: LanState,
        pub phase: LinkPhase,
        pub linked: Vec<String>,
        pub seen: u32,
        pub links: Vec<LanLink>,
        pub reachable: Vec<String>,
        /// A new account was reached. Changes at most every twenty seconds.
        pub changed: u32,
        pub others: bool,
    }
}

calls! {
    now {
        pub fn lan_reached(last: u32, now: u32) -> bool {
            now != 0 && now != last
        }
    }
    turn {
        /// Applies the person's choice, how they are shown, and whether the app is away.
        pub fn lan_start(core: &mut Core, wanted: bool, computer: bool, invisible: bool, away: bool) {
            if !wanted || (!computer && away) {
                end(core);
                if wanted {
                    core.net.lan.state = LanState::Connecting;
                }
            } else if core.net.lan.session == 0 || core.net.lan.invisible != invisible {
                core.net.lan.invisible = invisible;
                open(core);
            }
        }
        /// The device changed networks.
        pub fn lan_changed(core: &mut Core) {
            if core.net.lan.port != 0 {
                interfaces(core, true);
            }
        }
        /// The listener was closed by the system.
        pub fn lan_lost(core: &mut Core, session: u32) {
            if current(core, session) {
                open(core);
            }
        }
        /// The list of friends or the keys they use changed.
        pub fn lan_refresh(core: &mut Core) {
            if core.net.lan.session == 0 {
                return;
            }
            let me = core.net.board.me();
            let all = core.net.board.keys.iter().filter(|(id, _)| **id == me || friend(core, &hex(&id[..])));
            let keys: BTreeMap<_, _> = all.map(|(id, key)| (*id, derive(key, "lan"))).collect();
            let lan = &mut core.net.lan;
            if keys == lan.keys {
                return;
            }
            let gone = |who: &Name| keys.get(who) != lan.keys.get(who);
            let closed: Vec<_> = lan.lines.iter().filter(|l| l.device.is_some_and(|(id, _)| gone(&id))).map(|l| l.id).collect();
            lan.seen.retain(|(id, _), _| !gone(id));
            lan.accounts.retain(|id, _| !gone(id));
            lan.keys = keys;
            lan.strange.clear();
            for id in closed {
                close(core, id);
            }
            if core.net.lan.port != 0 {
                // Announce now without postponing the listener's periodic beat.
                interfaces(core, false);
            }
        }
        /// A datagram and the source address the socket gave it.
        pub fn lan_heard(core: &mut Core, session: u32, address: &str, bytes: &[u8]) {
            if !current(core, session) {
                return;
            }
            let Some(addr) = core.net.lan.allowed(address) else { return };
            if let Some(device) = core.net.lan.hear(core.now, addr, bytes) {
                meet(core, device);
                schedule(core);
            }
        }
        /// An incoming TCP connection. Zero means to close it without reading.
        pub fn lan_accept(core: &mut Core, session: u32, address: &str) -> u32 {
            if !current(core, session) {
                return 0;
            }
            let Some(addr) = core.net.lan.allowed(address) else { return 0 };
            let id = core.net.lan.accept(core.now, addr);
            if id != 0 {
                schedule(core);
            }
            id
        }
        /// A chunk of a connection's byte stream.
        pub fn lan_bytes(core: &mut Core, session: u32, line: u32, bytes: &[u8]) {
            if !current(core, session) {
                return;
            }
            let mut rest = bytes;
            while !rest.is_empty() {
                let Some(l) = core.net.lan.lines.iter_mut().find(|it| it.id == line) else { break };
                let Some(frame) = l.frame(&mut rest) else { break };
                if frame.is_empty() || !receive(core, line, &frame) {
                    close(core, line);
                    break;
                }
            }
            schedule(core);
            super::run(core);
        }
        /// The device has a framed socket already. The byte-oriented reader
        /// and this entry share the same frame bounds and processing.
        pub fn lan_frame(core: &mut Core, session: u32, line: u32, frame: &[u8]) {
            if !current(core, session) || !core.net.lan.lines.iter().any(|it| it.id == line) {
                return;
            }
            if frame.is_empty() || frame.len() > FRAME_LIMIT || !receive(core, line, frame) {
                close(core, line);
            }
            schedule(core);
            super::run(core);
        }
        pub fn lan_closed(core: &mut Core, session: u32, line: u32) {
            if current(core, session) {
                close(core, line);
            }
        }
    }
    watch {
        pub fn lan_now(core: &Core) -> LanNow {
            let lan = &core.net.lan;
            let mut linked = BTreeMap::new();
            for line in lan.links() {
                if let Some(who) = line.device {
                    linked.insert(who, line.address);
                }
            }
            let seen = lan.seen.len() + linked.keys().filter(|id| !lan.seen.contains_key(id)).count();
            let peers: BTreeSet<_> = linked.keys().chain(lan.seen.keys()).map(|(id, _)| *id).collect();
            let reachable = peers.iter().map(|id| hex(id)).collect();
            let others = linked.keys().any(|(id, _)| *id != lan.me);
            let links = linked.into_iter().map(|((id, _), addr)| LanLink { peer: hex(&id), address: addr.to_string() }).collect();
            let phase = match lan.state {
                LanState::Off => LinkPhase::Off,
                LanState::Connecting => LinkPhase::Connecting,
                LanState::Up => LinkPhase::Up,
                _ => LinkPhase::Down,
            };
            let linked = lan.links().filter_map(|it| it.device.as_ref()).map(|(id, _)| hex(id)).collect();
            LanNow { state: lan.state, phase, seen: seen as u32, linked, links, reachable, changed: lan.changed, others }
        }
    }
}

pub(crate) fn friend(core: &Core, id: &str) -> bool {
    super::start::friend(core, id)
}

#[allow(clippy::derivable_impls, reason = "names! defines the wire enum and has no default variant annotation")]
impl Default for LanState {
    fn default() -> Self {
        Self::Off
    }
}

#[derive(Default)]
pub struct Lan {
    me: Name,
    session: u32,
    run: Run,
    noise: [u8; 32],
    port: u16,
    invisible: bool,
    addresses: BTreeSet<Ipv4Addr>,
    state: LanState,
    keys: BTreeMap<Name, Key>,
    opened: i64,
    sweep: i64,
    beat: u32,
    changed: u32,
    last: Option<i64>,
    seen: BTreeMap<Device, Seen>,
    lines: Vec<Line>,
    made: u32,
    waiting: Vec<Waiting>,
    strange: VecDeque<(Run, u32, u16, Ipv4Addr)>,
    known: Budget,
    beacons: Budget,
    runs: Budget,
    dials: Budget,
    from: BTreeMap<Ipv4Addr, Budget>,
    dialled: BTreeMap<Ipv4Addr, Vec<i64>>,
    knocks: BTreeMap<Ipv4Addr, Vec<i64>>,
    accounts: BTreeMap<Name, Budget>,
}

struct Seen {
    address: Ipv4Addr,
    port: u16,
    at: i64,
    yield_until: Option<i64>,
    failed: Option<i64>,
}

struct Waiting {
    peer: Name,
    packet: Vec<u8>,
    then: Next,
}

#[derive(Default)]
struct Budget {
    left: f64,
    at: Option<i64>,
}

impl Budget {
    fn fill(&mut self, now: i64, most: f64, rate: f64) {
        let Some(at) = self.at else {
            self.left = most;
            self.at = Some(now);
            return;
        };
        if now > at {
            self.left = (self.left + now.saturating_sub(at) as f64 * rate / 1000.).min(most);
            self.at = Some(now);
        }
    }

    fn take(&mut self, now: i64, most: f64, rate: f64) -> bool {
        self.fill(now, most, rate);
        if self.left < 1. {
            return false;
        }
        self.left -= 1.;
        true
    }
}

fn allowed_time(times: &mut BTreeMap<Ipv4Addr, Vec<i64>>, addr: Ipv4Addr, now: i64, limit: usize) -> bool {
    if times.len() >= 4096 && !times.contains_key(&addr) {
        return false;
    }
    let at = times.entry(addr).or_default();
    at.retain(|t| now - *t <= MINUTE);
    if at.len() >= limit {
        return false;
    }
    at.push(now);
    true
}

fn current(core: &Core, session: u32) -> bool {
    session != 0 && core.net.lan.session == session
}

pub(super) fn end(core: &mut Core) {
    let old = std::mem::take(&mut core.net.lan);
    if old.session != 0 {
        running::lan_close(core, old.session, 0);
    }
    core.net.board.route_gone(ROUTE);
    core.none_later("lan:");
    for request in old.waiting {
        (request.then)(core, Took::NotLinked);
    }
}

fn open(core: &mut Core) {
    let Lan { invisible, changed, last, .. } = core.net.lan;
    end(core);
    let session = u32::from_be_bytes(random()).max(1);
    core.net.lan = Lan { me: core.net.board.me(), session, run: random(), noise: random(), invisible, changed, last, ..Lan::default() };
    set(core, LanState::Connecting);
    lan_refresh(core);
    running::lan_listen(core, session, 16963, move |core, port| {
        if !current(core, session) {
            return;
        }
        let Some(port) = port.and_then(|p| u16::try_from(p).ok()).filter(|p| *p > 0) else {
            set(core, LanState::Unavailable);
            core.later(BEAT, 2 * AGAIN, open);
            return;
        };
        let lan = &mut core.net.lan;
        lan.port = port;
        lan.opened = core.now;
        lan.sweep = core.now + 10 * SECOND;
        schedule(core);
        beat(core);
    });
}

fn set(core: &mut Core, state: LanState) {
    if core.net.lan.state != state {
        core.net.lan.state = state;
        core.net.board.nearby(ROUTE, RouteKind::Lan, state == LanState::Up);
    }
}

fn beat(core: &mut Core) {
    core.later(BEAT, 5 * SECOND, beat);
    interfaces(core, false);
}

fn interfaces(core: &mut Core, changed: bool) {
    let session = core.net.lan.session;
    core.net.lan.beat = core.net.lan.beat.wrapping_add(1);
    let number = core.net.lan.beat;
    running::lan_interfaces(core, session, move |core, list| {
        if !current(core, session) || core.net.lan.beat != number {
            return;
        }
        let addresses = list.unwrap_or_default().iter().filter_map(|s| s.parse::<Ipv4Addr>().ok()).filter(Ipv4Addr::is_private).collect();
        if changed && core.net.lan.addresses != addresses {
            return open(core);
        }
        let lan = &mut core.net.lan;
        lan.addresses = addresses;
        if lan.addresses.is_empty() {
            return set(core, LanState::NoNetwork);
        }
        let all = lan.addresses.iter().map(|&addr| LanBeacon { address: addr.to_string(), bytes: lan.beacon(core.now, addr) }).collect();
        running::lan_announce(core, session, all, move |core, said| {
            if !current(core, session) || core.net.lan.beat != number {
                return;
            }
            let up = said == Some(true) || core.net.lan.links().next().is_some();
            set(core, if up { LanState::Up } else { LanState::NoBroadcast });
        });
    });
}

fn bucket(now: i64) -> u32 {
    (now / (10 * MINUTE)) as u32
}

fn mark(key: &[u8], from: &Name, to: &Name, at: u32, run: &Run, port: u16, addr: Ipv4Addr) -> Run {
    let words = [b"ghost-lan beacon v2\n".as_slice(), from, to, &at.to_be_bytes(), run, &port.to_be_bytes(), &addr.octets()].concat();
    hmac(key, &words)[..8].try_into().unwrap()
}

impl Lan {
    fn allowed(&self, address: &str) -> Option<Ipv4Addr> {
        let addr: Ipv4Addr = address.parse().ok()?;
        (addr.is_private() && self.addresses.iter().any(|mine| mine.octets()[..2] == addr.octets()[..2])).then_some(addr)
    }

    fn people(&self) -> impl Iterator<Item = (&Name, &Key)> {
        self.keys.iter().filter(|(who, _)| !self.invisible || **who == self.me)
    }

    fn beacon(&self, now: i64, addr: Ipv4Addr) -> Vec<u8> {
        let at = bucket(now);
        let count = self.keys.len();
        let size = [8, 16, 32, 64, 128, MARKS].into_iter().find(|&n| n >= count).unwrap_or(MARKS);
        let start = if count > MARKS && !self.invisible { (u64::from(at) * MARKS as u64 % count as u64) as usize } else { 0 };
        let mut marks: Vec<Run> = self
            .people()
            .chain(self.people().take(start))
            .skip(start)
            .take(MARKS)
            .map(|(id, key)| mark(key, &self.me, id, at, &self.run, self.port, addr))
            .collect();
        for slot in 0..(size - marks.len()) as u32 {
            let input = [b"ghost-lan noise v1\n".as_slice(), &at.to_be_bytes(), addr.to_string().as_bytes(), &[0], &slot.to_be_bytes()].concat();
            marks.push(hmac(&self.noise, &input)[..8].try_into().unwrap());
        }
        marks.sort_unstable();
        [MAGIC, &self.run, &self.port.to_be_bytes(), &at.to_be_bytes(), &[size as u8], &marks.concat()].concat()
    }

    fn hear(&mut self, now: i64, address: Ipv4Addr, data: &[u8]) -> Option<Device> {
        if data.len() < 18 || !data.starts_with(MAGIC) {
            return None;
        }
        let run: Run = data[3..11].try_into().ok()?;
        if run == self.run {
            return None;
        }
        let known = self.seen.iter().find(|((_, r), s)| *r == run && s.address == address).map(|(device, _)| *device);
        if known.is_some() && !self.known.take(now, 300., 300.) {
            return None;
        }
        if known.is_none() && !self.beacons.take(now, 200., 100.) {
            return None;
        }
        let port = u16::from_be_bytes(data[11..13].try_into().ok()?);
        let at = u32::from_be_bytes(data[13..17].try_into().ok()?);
        let count = usize::from(data[17]);
        if port == 0 || at.abs_diff(bucket(now)) > 1 || count > MARKS || data.len() != 18 + count * 8 {
            return None;
        }
        let marked = |id: &Name, key: &Key| {
            let want = mark(key, id, &self.me, at, &run, port, address);
            data[18..].chunks_exact(8).any(|it| same(it, &want))
        };
        if let Some(device) = known {
            if self.keys.get(&device.0).is_some_and(|key| marked(&device.0, key)) {
                let s = self.seen.get_mut(&device)?;
                s.at = now;
                s.port = port;
                return Some(device);
            }
            if !self.beacons.take(now, 200., 100.) {
                return None;
            }
        }
        let tag = (run, at, port, address);
        if self.strange.contains(&tag)
            || self.from.len() >= 4096 && !self.from.contains_key(&address)
            || !self.from.entry(address).or_default().take(now, 6., 0.1)
            || !self.runs.take(now, 120., 10.)
        {
            return None;
        }
        let found = self.people().find(|(id, k)| marked(id, k)).map(|(id, _)| *id);
        let Some(who) = found else {
            self.strange.push_back(tag);
            if self.strange.len() > 512 {
                self.strange.pop_front();
            }
            return None;
        };
        let device = (who, run);
        if let Some(had) = self.seen.get(&device) {
            if had.address != address && (now - had.at <= SEEN || self.linked(device)) {
                return None;
            }
        } else if self.seen.keys().filter(|(id, _)| *id == who).count() >= 16 {
            let oldest = self.seen.iter().filter(|(dev, _)| dev.0 == who && !self.linked(**dev)).min_by_key(|(_, s)| s.at).map(|(dev, _)| *dev)?;
            self.seen.remove(&oldest);
        }
        self.seen.insert(device, Seen { address, port, at: now, yield_until: None, failed: None });
        Some(device)
    }
}

struct Line {
    id: u32,
    address: Ipv4Addr,
    device: Option<Device>,
    stage: Stage,
    until: i64,
    held: Vec<u8>,
}

enum Stage {
    Dial,
    Knock,
    Answer([u8; 16]),
    Proof(Vec<u8>),
    Linked(Link),
}

struct Link {
    seal: Key,
    open: Key,
    sent: u64,
    heard: u64,
    said: i64,
    packets: Budget,
    frames: Budget,
}

impl Line {
    fn dialing(&self) -> bool {
        matches!(self.stage, Stage::Dial | Stage::Answer(_))
    }

    /// An empty frame, including a refused length, ends the line.
    fn frame(&mut self, data: &mut &[u8]) -> Option<Vec<u8>> {
        let mut fill = |n: usize, held: &mut Vec<u8>| {
            let take = n.saturating_sub(held.len()).min(data.len());
            held.extend(&data[..take]);
            *data = &data[take..];
            (held.len() == n).then_some(())
        };
        if self.held.len() < 4 {
            fill(4, &mut self.held)?;
        }
        let n = u32::from_be_bytes(self.held[..4].try_into().ok()?) as usize;
        if n > FRAME_LIMIT {
            return Some(Vec::new());
        }
        fill(4 + n, &mut self.held)?;
        let body = self.held[4..].to_vec();
        self.held.clear();
        Some(body)
    }
}

impl Lan {
    fn links(&self) -> impl Iterator<Item = &Line> {
        self.lines.iter().filter(|line| matches!(line.stage, Stage::Linked(_)))
    }
    fn linked(&self, device: Device) -> bool {
        self.links().any(|line| line.device == Some(device))
    }
    pub(super) fn reaches(&self, peer: &Name, now: i64) -> Option<bool> {
        if self.links().any(|line| line.device.is_some_and(|dev| dev.0 == *peer)) {
            return Some(true);
        }
        self.seen.iter().any(|((who, _), s)| who == peer && now - s.at <= SEEN).then_some(false)
    }
    fn line(&mut self, address: Ipv4Addr, device: Option<Device>, stage: Stage, until: i64) -> u32 {
        self.made = self.made.wrapping_add(1).max(1);
        self.lines.push(Line { id: self.made, address, device, stage, until, held: Vec::new() });
        self.made
    }
    fn accept(&mut self, now: i64, addr: Ipv4Addr) -> u32 {
        let pending = self.lines.iter().filter(|l| !matches!(l.stage, Stage::Linked(_)));
        let recognised = self.seen.values().any(|s| s.address == addr && now - s.at <= SEEN);
        if self.lines.len() >= 144
            || pending.clone().filter(|l| l.address == addr).count() >= 4
            || !recognised && pending.filter(|l| !self.seen.values().any(|s| s.address == l.address)).count() >= 16
            || !allowed_time(&mut self.knocks, addr, now, 12)
        {
            return 0;
        }
        self.line(addr, None, Stage::Knock, now + SECOND)
    }
    fn line_for(&self, device: Device) -> bool {
        self.lines.iter().any(|l| l.device == Some(device) && (l.dialing() || matches!(l.stage, Stage::Linked(_))))
    }
}

fn meet(core: &mut Core, device: Device) {
    let lan = &mut core.net.lan;
    if lan.line_for(device) {
        return;
    }
    if lan.run < device.1 {
        dial(core, device);
    } else if let Some(s) = lan.seen.get_mut(&device) {
        s.yield_until.get_or_insert(core.now + 2 * SECOND);
    }
}

fn dial(core: &mut Core, device: Device) {
    let now = core.now;
    let lan = &mut core.net.lan;
    if lan.line_for(device) || lan.lines.iter().filter(|l| l.dialing()).count() >= 4 {
        return;
    }
    let Some(s) = lan.seen.get(&device) else { return };
    let (address, port) = (s.address, s.port);
    if s.failed.is_some_and(|at| now - at < AGAIN)
        || lan.allowed(&address.to_string()).is_none()
        || !allowed_time(&mut lan.dialled, address, now, 3)
        || !lan.dials.take(now, 16., 0.25)
    {
        return;
    }
    let session = lan.session;
    let line = lan.line(address, Some(device), Stage::Dial, now + DIAL);
    running::lan_connect(core, session, line, &address.to_string(), port.into(), DIAL, move |core, ok| {
        if !current(core, session) {
            return;
        }
        let lan = &mut core.net.lan;
        let Some(l) = lan.lines.iter_mut().find(|l| l.id == line && matches!(l.stage, Stage::Dial)) else { return };
        let Some(key) = lan.keys.get(&device.0).filter(|_| ok == Some(true)) else {
            return close(core, line);
        };
        let nonce = random::<16>();
        let at = bucket(core.now);
        let proof = knock(key, &lan.me, &device.0, &lan.run, &device.1, &nonce, at);
        l.stage = Stage::Answer(nonce);
        l.until = core.now + PROVE;
        let frame = [&[1][..], &lan.run, &nonce, &at.to_be_bytes(), &proof].concat();
        write(core, line, &frame);
        schedule(core);
    });
}

fn write(core: &mut Core, line: u32, frame: &[u8]) {
    let bytes = [&(frame.len() as u32).to_be_bytes()[..], frame].concat();
    running::lan_write(core, core.net.lan.session, line, &bytes);
}

fn knock(key: &[u8], from: &Name, to: &Name, dialer: &Run, listener: &Run, nonce: &[u8], at: u32) -> Vec<u8> {
    let words = [b"ghost-lan knock v1\n".as_slice(), from, to, dialer, listener, nonce, &at.to_be_bytes()].concat();
    hmac(key, &words)[..16].to_vec()
}

fn proof(key: &[u8], words: &[u8], dialer: bool) -> Vec<u8> {
    let label = if dialer { b"ghost-lan link v1 d\n" } else { b"ghost-lan link v1 l\n" };
    hmac(key, &[&label[..], words].concat())
}

fn seal_key(key: &[u8], words: &[u8], dialer: bool) -> Key {
    let label = if dialer { b"ghost-lan key v1 d\n" } else { b"ghost-lan key v1 l\n" };
    Zeroizing::new(hmac(key, &[&label[..], words].concat()))
}

fn receive(core: &mut Core, line: u32, frame: &[u8]) -> bool {
    let now = core.now;
    let lan = &mut core.net.lan;
    let Some(i) = lan.lines.iter().position(|l| l.id == line) else { return false };
    if matches!(lan.lines[i].stage, Stage::Knock) {
        if frame.len() != 45 || frame[0] != 1 {
            return false;
        }
        let run: Run = frame[1..9].try_into().unwrap();
        let at = u32::from_be_bytes(frame[25..29].try_into().unwrap());
        if run == lan.run || at.abs_diff(bucket(now)) > 1 {
            return false;
        }
        let nonce = &frame[9..25];
        let Some((&peer, key)) = lan.people().find(|(id, key)| same(&frame[29..], &knock(key, id, &lan.me, &run, &lan.run, nonce, at))) else {
            return false;
        };
        let mine = random::<16>();
        let words = [&peer[..], &lan.me, &run, &lan.run, nonce, &mine].concat();
        let reply = [&[2][..], &mine, &proof(key, &words, false)].concat();
        let l = &mut lan.lines[i];
        l.stage = Stage::Proof(words);
        l.device = Some((peer, run));
        l.until = now + PROVE;
        write(core, line, &reply);
        return true;
    }
    let l = &mut lan.lines[i];
    let Some((peer, run)) = l.device else {
        return false;
    };
    let Some(key) = lan.keys.get(&peer) else {
        return false;
    };
    let (words, dialer) = match &mut l.stage {
        Stage::Answer(nonce) => {
            if frame.len() != 49 || frame[0] != 2 {
                return false;
            }
            let words = [&lan.me[..], &peer, &lan.run, &run, nonce, &frame[1..17]].concat();
            if !same(&frame[17..], &proof(key, &words, false)) {
                return false;
            }
            (words, true)
        }
        Stage::Proof(words) => {
            if frame.len() != 33 || frame[0] != 3 || !same(&frame[1..], &proof(key, words, true)) {
                return false;
            }
            (std::mem::take(words), false)
        }
        Stage::Linked(link) => {
            if !link.frames.take(now, 400., 200.) || frame[0] != 4 {
                return false;
            }
            let Some(clear) = crypto::unseal(&link.open, BOUND, &frame[1..]) else { return false };
            if clear.len() < 9 || clear[..8] != link.heard.to_be_bytes() {
                return false;
            }
            link.heard += 1;
            l.until = now + MINUTE;
            if clear[8] == 1 && link.packets.take(now, 100., 10.) && lan.accounts.entry(peer).or_default().take(now, 150., 15.) {
                let way = Way { route: ROUTE.into(), line, ..Way::default() };
                board::came(core, Some(peer), way, &clear[9..]);
            }
            return true;
        }
        _ => return false,
    };
    let reply = dialer.then(|| [&[3][..], &proof(key, &words, true)].concat());
    let link = Link {
        seal: seal_key(key, &words, dialer),
        open: seal_key(key, &words, !dialer),
        sent: 0,
        heard: 0,
        said: now,
        packets: Budget::default(),
        frames: Budget::default(),
    };
    if let Some(reply) = reply {
        write(core, line, &reply);
    }
    adopt(core, line, (peer, run), link)
}

fn adopt(core: &mut Core, line: u32, device: Device, link: Link) -> bool {
    let mine = |l: &&Line| l.device.is_some_and(|dev| dev.0 == device.0);
    let mut others: Vec<_> = core.net.lan.links().filter(mine).map(|l| (l.id, l.device)).collect();
    let new = others.is_empty();
    if others.iter().filter(|(_, dev)| *dev == Some(device)).count() >= 2 {
        let at = others.iter().position(|(_, dev)| *dev == Some(device)).unwrap();
        close(core, others.remove(at).0);
    }
    if others.len() >= 8 {
        close(core, others[0].0);
    }
    let lan = &mut core.net.lan;
    if lan.links().count() >= 64 {
        return false;
    }
    let Some(i) = lan.lines.iter().position(|l| l.id == line) else { return false };
    let mut l = lan.lines.remove(i);
    l.stage = Stage::Linked(link);
    l.until = core.now + MINUTE;
    lan.lines.push(l);
    if let Some(s) = lan.seen.get_mut(&device) {
        s.failed = None;
        s.yield_until = None;
    }
    set(core, LanState::Up);
    if new && !core.is_later(CHANGE) {
        let wait = core.net.lan.last.map_or(0, |at| at + 20 * SECOND - core.now);
        if wait > 0 {
            core.later(CHANGE, wait, changed);
        } else {
            changed(core);
        }
    }
    deliver(core, device.0);
    true
}

fn changed(core: &mut Core) {
    core.net.lan.last = Some(core.now);
    core.net.lan.changed = core.net.lan.changed.wrapping_add(1);
}

fn close(core: &mut Core, line: u32) {
    let lan = &mut core.net.lan;
    let Some(at) = lan.lines.iter().position(|l| l.id == line) else { return };
    let l = lan.lines.remove(at);
    running::lan_close(core, core.net.lan.session, line);
    if l.dialing()
        && let Some(device) = l.device
    {
        if let Some(s) = core.net.lan.seen.get_mut(&device) {
            s.failed = Some(core.now);
        }
        deliver(core, device.0);
    }
}

fn say(core: &mut Core, line: u32, body: Option<&[u8]>) {
    let Some(l) = core.net.lan.lines.iter_mut().find(|l| l.id == line) else { return };
    let Stage::Linked(link) = &mut l.stage else { return };
    let clear = [&link.sent.to_be_bytes()[..], &[u8::from(body.is_some())], body.unwrap_or_default()].concat();
    let frame = [&[4][..], &crypto::seal(&link.seal, BOUND, &clear)].concat();
    link.sent += 1;
    link.said = core.now;
    write(core, line, &frame);
}

fn put(core: &mut Core, peer: Name, line: u32, packet: &[u8]) -> bool {
    let mut by_run = BTreeMap::new();
    for l in core.net.lan.links() {
        if let Some((who, run)) = l.device
            && who == peer
        {
            if line == l.id {
                by_run.clear();
                by_run.insert(run, line);
                break;
            }
            by_run.insert(run, l.id);
        }
    }
    for &id in by_run.values() {
        say(core, id, Some(packet));
    }
    !by_run.is_empty()
}

pub(super) fn send(core: &mut Core, peer: Name, by: RouteBy, line: u32, packet: Vec<u8>, then: Next) {
    if packet.len() > MOST || core.net.lan.port == 0 {
        return then(core, Took::Failed(NotSent::NotConnected, String::new()));
    }
    if put(core, peer, line, &packet) {
        return then(core, Took::Passed);
    }
    if matches!(by, RouteBy::Line | RouteBy::Linked) {
        return then(core, Took::NotLinked);
    }
    if core.net.lan.waiting.len() >= 128 {
        return then(core, Took::Failed(NotSent::Busy, String::new()));
    }
    let runs: Vec<_> = core.net.lan.seen.keys().filter(|(id, _)| *id == peer).copied().collect();
    for device in runs {
        dial(core, device);
    }
    core.net.lan.waiting.push(Waiting { peer, packet, then });
    schedule(core);
    deliver(core, peer);
}

fn deliver(core: &mut Core, peer: Name) {
    let lan = &mut core.net.lan;
    if lan.lines.iter().any(|l| l.dialing() && l.device.is_some_and(|dev| dev.0 == peer)) {
        return;
    }
    let pending: Vec<_> = lan.waiting.extract_if(.., |w| w.peer == peer).collect();
    for w in pending {
        let took = if put(core, peer, 0, &w.packet) { Took::Passed } else { Took::Failed(NotSent::NotThere, String::new()) };
        (w.then)(core, took);
    }
}

fn schedule(core: &mut Core) {
    let lan = &core.net.lan;
    if lan.port == 0 {
        return;
    }
    let lines = lan.lines.iter().filter(|l| !matches!(l.stage, Stage::Linked(_))).map(|l| l.until);
    let yields = lan.seen.values().filter_map(|s| s.yield_until);
    let at = lines.chain(yields).fold(lan.sweep, i64::min);
    core.later(WAKE, at - core.now, wake);
}

fn wake(core: &mut Core) {
    let now = core.now;
    let sweep = core.net.lan.sweep <= now;
    let mut close_now = Vec::new();
    let mut ping = Vec::new();
    for l in &core.net.lan.lines {
        match &l.stage {
            Stage::Linked(link) => {
                if sweep && now > l.until {
                    close_now.push(l.id);
                } else if sweep && now - link.said > 20 * SECOND {
                    ping.push(l.id);
                }
            }
            _ if now >= l.until => close_now.push(l.id),
            _ => {}
        }
    }
    for id in close_now {
        close(core, id);
    }
    for id in ping {
        say(core, id, None);
    }
    let mut waiting = Vec::new();
    for (dev, s) in &mut core.net.lan.seen {
        if s.yield_until.is_some_and(|at| at <= now) {
            s.yield_until = None;
            waiting.push(*dev);
        }
    }
    for device in waiting {
        dial(core, device);
    }
    if sweep {
        let lan = &mut core.net.lan;
        lan.sweep = now + 10 * SECOND;
        let keep: BTreeSet<_> = lan.links().filter_map(|l| l.device).collect();
        lan.seen.retain(|dev, s| now - s.at <= SEEN || keep.contains(dev));
        lan.from.retain(|_, b| {
            b.fill(now, 6., 0.1);
            b.left < 6.
        });
        for times in [&mut lan.knocks, &mut lan.dialled] {
            times.retain(|_, t| {
                t.retain(|at| now - *at <= MINUTE);
                !t.is_empty()
            });
        }
        if keep.is_empty() && !lan.lines.iter().any(Line::dialing) && now - lan.opened > 6 * HOUR {
            return open(core);
        }
    }
    schedule(core);
    super::run(core);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::unhex;
    use crate::net::tests::bytes;
    use crate::running::{QUESTIONS, tests::Device as Phone};
    use crate::wire::{In, Take};

    #[test]
    fn the_marks_and_proofs() {
        let cases: serde_json::Value = serde_json::from_str(include_str!("../../vectors/nearby_v1.json")).unwrap();
        for it in cases.as_array().unwrap() {
            let data = |name: &str| unhex(it[name].as_str().unwrap()).unwrap();
            let key = derive(&data("pair"), "lan");
            let from: Name = data("from").try_into().unwrap();
            let to: Name = data("to").try_into().unwrap();
            let run: Run = data("a").try_into().unwrap();
            let other: Run = data("b").try_into().unwrap();
            let at = it["bucket"].as_u64().unwrap() as u32;
            let now = i64::from(at) * 10 * MINUTE;
            let addr = it["addr"].as_str().unwrap().parse().unwrap();
            let lan = Lan {
                me: from,
                run,
                noise: data("noise").try_into().unwrap(),
                port: it["port"].as_u64().unwrap() as u16,
                keys: BTreeMap::from([(to, key.clone())]),
                ..Lan::default()
            };
            assert_eq!(lan.beacon(now, addr), data("beacon"));
            assert_eq!(knock(&key, &from, &to, &run, &other, &data("n"), at), data("knock"));
            let words = [&from[..], &to, &run, &other, &data("n"), &data("m")].concat();
            assert_eq!(proof(&key, &words, true), data("dial"));
            assert_eq!(proof(&key, &words, false), data("listen"));
            assert_eq!(*seal_key(&key, &words, true), data("seals"));
            assert_eq!(*seal_key(&key, &words, false), data("opens"));
            let mut listener = Lan { me: to, run: other, keys: BTreeMap::from([(from, key)]), ..Lan::default() };
            let beacon = data("beacon");
            for length in 0..beacon.len() {
                assert!(listener.hear(now, addr, &beacon[..length]).is_none());
            }
            assert!(listener.hear(now, "192.168.2.1".parse().unwrap(), &beacon).is_none());
            assert!(listener.hear(now - 20 * MINUTE, addr, &beacon).is_none());
            assert_eq!(listener.hear(now, addr, &beacon), Some((from, run)));
        }
    }

    fn phone(run: u8, address: &str) -> Phone {
        let mut d = Phone::new([]);
        d.turn(|c| {
            c.net.board.keys.insert([0; 16], [15; 32]);
            lan_start(c, true, false, false, false);
            c.net.lan.run = [run; 8];
        });
        for (name, reply) in [("lan_listen", bytes(4023u32)), ("lan_interfaces", bytes(vec![address.to_string()])), ("lan_announce", bytes(true))] {
            let q = d.asked.pop().unwrap();
            assert_eq!(QUESTIONS[q.question as usize].name, name);
            d.answer(q.ticket, Some(&reply));
        }
        assert_eq!(lan_now(&d.core).state, LanState::Up);
        d
    }

    #[test]
    fn immediate_refresh_keeps_the_regular_five_second_beat() {
        // LanCarrier.refresh called beat() once alongside the existing periodic timer.
        let mut d = phone(1, "192.168.1.1");
        let scans = |d: &Phone| d.asked.iter().filter(|q| QUESTIONS[q.question as usize].name == "lan_interfaces").count();
        d.wait(2 * SECOND, |_| {});
        assert_eq!(scans(&d), 0);
        d.turn(|c| {
            c.net.board.keys.clear();
            lan_refresh(c);
        });
        assert_eq!(scans(&d), 1);
        d.wait(3 * SECOND - 1, |_| {});
        assert_eq!(scans(&d), 1);
        d.wait(1, |_| {});
        assert_eq!(scans(&d), 2);
    }

    fn wrote(d: &mut Phone) -> Vec<u8> {
        let i = d.asked.iter().position(|q| QUESTIONS[q.question as usize].name == "lan_write").unwrap();
        let q = d.asked.remove(i);
        let input = &mut In::new(&q.given);
        assert_eq!(u32::take(input), Some(d.core.net.lan.session));
        assert_eq!(u32::take(input), Some(1));
        Vec::<u8>::take(input).unwrap()
    }

    fn pass(d: &mut Phone, data: &[u8]) {
        for part in data.chunks(3) {
            d.turn(|c| lan_bytes(c, c.net.lan.session, 1, part));
        }
    }

    fn pair() -> (Phone, Phone) {
        let mut left = phone(1, "10.1.2.3");
        let mut right = phone(2, "10.1.3.4");
        let beacon = right.core.net.lan.beacon(0, "10.1.3.4".parse().unwrap());
        left.turn(|c| lan_heard(c, c.net.lan.session, "10.1.3.4", &beacon));
        let dial = left.asked.pop().unwrap();
        assert_eq!(QUESTIONS[dial.question as usize].name, "lan_connect");
        assert_eq!(right.turn(|c| lan_accept(c, c.net.lan.session, "10.1.2.3")), 1);
        left.turn(|c| send(c, [0; 16], RouteBy::Any, 0, vec![1; 23], Box::new(|_, took| assert!(matches!(took, Took::Passed)))));
        assert_eq!(left.core.net.lan.waiting.len(), 1);
        left.answer(dial.ticket, Some(&bytes(true)));
        pass(&mut right, &wrote(&mut left));
        pass(&mut left, &wrote(&mut right));
        pass(&mut right, &wrote(&mut left));
        assert!(left.core.net.lan.waiting.is_empty());
        pass(&mut right, &wrote(&mut left));
        for d in [&left, &right] {
            let now = lan_now(&d.core);
            assert_eq!((now.seen, now.links.len(), now.changed, now.others), (1, 1, 1, false));
        }
        (left, right)
    }

    #[test]
    fn two_devices_frame_a_stream_and_keep_their_places() {
        let (mut left, mut right) = pair();
        right.turn(|c| say(c, 1, Some(b"two")));
        let packet = wrote(&mut right);
        pass(&mut left, &packet);
        assert_eq!(lan_now(&left.core).links.len(), 1);
        pass(&mut left, &packet);
        assert!(lan_now(&left.core).links.is_empty());
        right.turn(|c| lan_bytes(c, c.net.lan.session, 1, &[0, 1, 0, 1]));
        assert!(lan_now(&right.core).links.is_empty());
    }

    #[test]
    fn stopping_or_changing_mode_ends_a_run() {
        let (mut a, mut b) = pair();
        let old = a.core.net.lan.session;
        a.turn(|c| lan_start(c, true, false, true, false));
        assert_ne!(a.core.net.lan.session, old);
        assert_eq!(lan_now(&a.core).seen, 0);
        a.turn(|c| lan_lost(c, old));
        assert_eq!(a.asked.iter().filter(|q| QUESTIONS[q.question as usize].name == "lan_listen").count(), 1);
        b.turn(|c| lan_start(c, true, false, false, true));
        assert_eq!(lan_now(&b.core).state, LanState::Connecting);
        assert!(b.core.net.lan.keys.is_empty());
        b.turn(|c| lan_start(c, false, false, false, false));
        assert_eq!(lan_now(&b.core).state, LanState::Off);
    }

    #[test]
    fn a_quiet_line_and_an_unanswered_knock_expire() {
        let mut d = phone(1, "192.168.1.1");
        for addr in ["127.0.0.1", "8.8.8.8", "192.169.1.2", "10.1.1.1", "::1"] {
            assert_eq!(d.turn(|c| lan_accept(c, c.net.lan.session, addr)), 0);
        }
        for i in 1..=5 {
            let line = d.turn(|c| lan_accept(c, c.net.lan.session, "192.168.3.5"));
            assert_eq!(line != 0, i <= 4);
        }
        d.wait(SECOND, |_| {});
        assert!(d.core.net.lan.lines.is_empty());
        let (mut a, _) = pair();
        a.wait(30 * SECOND, |_| {});
        assert!(!wrote(&mut a).is_empty());
        a.wait(40 * SECOND, |_| {});
        assert!(lan_now(&a.core).links.is_empty());
    }

    #[test]
    fn size_and_noise_stay_the_same_for_the_whole_interval() {
        let mut lan = Lan { port: 3333, ..Lan::default() };
        let address = "172.16.0.3".parse().unwrap();
        for n in 1..=180u8 {
            lan.keys.insert([n; 16], derive(&[n; 32], "lan"));
        }
        let visible = lan.beacon(0, address);
        assert_eq!(visible[17], 160);
        assert_eq!(visible, lan.beacon(10 * MINUTE - 1, address));
        assert_ne!(visible, lan.beacon(10 * MINUTE, address));
        lan.invisible = true;
        let hidden = lan.beacon(0, address);
        assert_eq!(hidden.len(), visible.len());
        assert_ne!(visible, hidden);
        assert_eq!(hidden, lan.beacon(5 * MINUTE, address));
    }
}
