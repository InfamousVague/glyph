//! Meshtastic: the board's stream, and which device each account was heard on.
use super::board::{self, Next, NotSent, RouteKind, Took, Way};
use crate::crypto::random;
use crate::files::hex;
use crate::packets::{Name, packet::Packet};
use crate::relays::link::LinkPhase;
use crate::running::{self, Core};
use crate::time::{MINUTE, SECOND};
use crate::{calls, names, wire};
use std::collections::VecDeque;

const ROUTE: &str = "lora";
pub(super) const PACKET: usize = 200;
pub(super) const PARTS: usize = 6;
const STATE: &str = "lora: board";
const LOOK: &str = "lora: friends";
const EVERYONE: u32 = u32::MAX;

names! {
    pub enum RadioPlug {
        Ignore,
        Attach,
        Start,
        Ready,
    }
    pub enum RadioState {
        Off,
        Connecting,
        Up,
        Unreachable,
        Silent,
        Restarted,
        Lost,
        WriteFailed,
    }
}

wire! {
    pub struct RadioNode {
        pub peer: String,
        pub node: u32,
    }
    pub struct RadioLimits {
        pub packet: u32,
        pub parts: u32,
        pub live: bool,
    }
    pub struct RadioNow {
        pub phase: LinkPhase,
        pub state: RadioState,
        pub mine: Option<u32>,
        pub heard: Vec<RadioNode>,
    }
}

calls! {
    now {
        pub fn radio_limits() -> RadioLimits {
            RadioLimits { packet: PACKET as u32, parts: PARTS as u32, live: false }
        }
        pub fn radio_reaches(up: bool, keyed: bool) -> bool {
            up && keyed
        }
        /// A USB board never replaces a chosen board elsewhere.
        pub fn radio_plug(kept: &str, has_route: bool, up: bool) -> RadioPlug {
            if !matches!(kept, "" | "usb") {
                RadioPlug::Ignore
            } else if !has_route {
                RadioPlug::Attach
            } else if !up {
                RadioPlug::Start
            } else {
                RadioPlug::Ready
            }
        }
        pub fn radio_name(node: u32) -> String {
            format!("!{node:08x}")
        }
    }
    turn {
        /// Begins or ends a link to the selected board.
        pub fn lora_start(core: &mut Core, wanted: bool) {
            if !wanted {
                end(core);
            } else if !matches!(core.net.lora.state, RadioState::Up | RadioState::Connecting) {
                begin(core);
            }
        }
        pub fn lora_lost(core: &mut Core, session: u32) {
            lost(core, session, RadioState::Lost);
        }
        /// A chunk of serial or TCP bytes. Board log lines can come between frames.
        pub fn lora_heard(core: &mut Core, session: u32, bytes: &[u8]) {
            if session == 0 || session != core.net.lora.session {
                return;
            }
            for &byte in bytes {
                if let Some(frame) = core.net.lora.frames.push(byte)
                    && let Some(message) = read(&frame)
                {
                    heard(core, message);
                    if session != core.net.lora.session {
                        break;
                    }
                }
            }
            super::run(core);
        }
    }
    watch {
        pub fn lora_now(core: &Core) -> RadioNow {
            let radio = &core.net.lora;
            let heard = radio.heard.iter().map(|(id, node)| RadioNode { peer: hex(id), node: *node }).collect();
            let phase = match radio.state {
                RadioState::Off => LinkPhase::Off,
                RadioState::Connecting => LinkPhase::Connecting,
                RadioState::Up => LinkPhase::Up,
                _ => LinkPhase::Down,
            };
            RadioNow { state: radio.state, phase, mine: radio.mine, heard }
        }
    }
}

#[allow(clippy::derivable_impls, reason = "names! defines the wire enum and has no default variant annotation")]
impl Default for RadioState {
    fn default() -> Self {
        Self::Off
    }
}

#[derive(Default)]
pub struct Lora {
    session: u32,
    state: RadioState,
    nonce: u32,
    mine: Option<u32>,
    frames: Frames,
    heard: VecDeque<(Name, u32)>,
    waiting: VecDeque<Direct>,
    look: VecDeque<Name>,
}

struct Direct {
    id: u32,
    peer: Name,
    node: u32,
    payload: Vec<u8>,
}

fn number() -> u32 {
    1 + u32::from_le_bytes(random()) % 0x7fff_fffe
}

fn begin(core: &mut Core) {
    let session = number();
    core.net.lora = Lora { session, state: RadioState::Connecting, ..Lora::default() };
    core.net.board.nearby(ROUTE, RouteKind::Lora, false);
    core.not_later(STATE);
    running::radio_open(core, session, move |core, ok| {
        if session != core.net.lora.session {
            return;
        }
        if ok != Some(true) {
            return lost(core, session, RadioState::Unreachable);
        }
        let nonce = number();
        core.net.lora.nonce = nonce;
        let mut ask = vec![0xc3; 32];
        ask.extend(config(nonce));
        write(core, session, &ask);
        core.later(STATE, 20 * SECOND, |core| lost(core, core.net.lora.session, RadioState::Silent));
    });
}

pub(super) fn end(core: &mut Core) {
    let session = core.net.lora.session;
    if session != 0 {
        running::radio_close(core, session);
    }
    core.net.lora = Lora::default();
    core.net.board.route_gone(ROUTE);
    core.not_later(STATE);
    core.not_later(LOOK);
}

fn lost(core: &mut Core, session: u32, why: RadioState) {
    if session == 0 || session != core.net.lora.session {
        return;
    }
    end(core);
    core.net.lora.state = why;
    core.later(STATE, 15 * SECOND, begin);
}

fn write(core: &mut Core, session: u32, bytes: &[u8]) {
    running::radio_write(core, session, bytes, move |core, ok| {
        if ok != Some(true) {
            lost(core, session, RadioState::WriteFailed);
        }
    });
}

fn beat(core: &mut Core) {
    write(core, core.net.lora.session, &frame(&[0x3a, 0]));
    core.later(STATE, 5 * MINUTE, beat);
}

fn heard(core: &mut Core, message: Message<'_>) {
    let session = core.net.lora.session;
    if message.rebooted {
        return lost(core, session, RadioState::Restarted);
    }
    if let Some(node) = message.mine {
        core.net.lora.mine = Some(node);
    }
    if core.net.lora.nonce != 0 && message.configured == core.net.lora.nonce && core.net.lora.state == RadioState::Connecting {
        core.net.lora.state = RadioState::Up;
        core.net.board.nearby(ROUTE, RouteKind::Lora, true);
        core.later(STATE, 5 * MINUTE, beat);
        let board = &core.net.board;
        let mut friends: Vec<_> = board.keys.keys().copied().filter(|who| *who != board.me()).collect();
        friends.sort_by_key(|id| (std::cmp::Reverse(board.recent(id)), *id));
        core.net.lora.look = friends.into_iter().take(12).collect();
        look(core);
    }
    let Some(p) = message.packet.filter(|it| !it.encrypted) else { return };
    let radio = &mut core.net.lora;
    if p.port == 5 {
        if let Some(at) = radio.waiting.iter().position(|it| Some(it.id) == p.request)
            && let Some(direct) = radio.waiting.remove(at)
            && routing_error(p.payload) != Some(0)
        {
            radio.heard.retain(|it| *it != (direct.peer, direct.node));
            write(core, session, &send_packet(EVERYONE, number(), &direct.payload));
        }
        return;
    }
    if p.port != 256 || p.channel != 0 || Some(p.from) == radio.mine {
        return;
    }
    let Some(packet) = Packet::read(p.payload) else { return };
    radio.heard.retain(|(who, _)| *who != packet.from);
    radio.heard.push_back((packet.from, p.from));
    if radio.heard.len() > 256 {
        radio.heard.pop_front();
    }
    let way = Way { route: ROUTE.into(), address: Some(radio_name(p.from)), ..Way::default() };
    board::came(core, None, way, p.payload);
}

fn look(core: &mut Core) {
    while let Some(who) = core.net.lora.look.pop_front() {
        if core.net.lora.heard.iter().any(|(id, _)| *id == who) {
            continue;
        }
        let Some(&key) = core.net.board.keys.get(&who) else { continue };
        let session = core.net.lora.session;
        super::outside::radio_hello(
            core,
            who,
            key,
            Box::new(move |core, _| {
                if session == core.net.lora.session {
                    core.later(LOOK, 2 * SECOND, look);
                }
            }),
        );
        super::run(core);
        break;
    }
}

pub(super) fn send(core: &mut Core, peer: Name, payload: Vec<u8>, then: Next) {
    let radio = &mut core.net.lora;
    if radio.state != RadioState::Up || payload.len() > 233 {
        return then(core, Took::Failed(NotSent::NotConnected, String::new()));
    }
    let session = radio.session;
    let node = radio.heard.iter().find(|(who, _)| *who == peer).map_or(EVERYONE, |(_, node)| *node);
    let id = number();
    let bytes = send_packet(node, id, &payload);
    if node != EVERYONE {
        radio.waiting.push_back(Direct { id, peer, node, payload });
        if radio.waiting.len() > 64 {
            radio.waiting.pop_front();
        }
    }
    running::radio_write(core, session, &bytes, move |core, ok| {
        let took = if session == core.net.lora.session && ok == Some(true) {
            Took::Passed
        } else {
            lost(core, session, RadioState::WriteFailed);
            Took::Failed(NotSent::NotTaken, String::new())
        };
        then(core, took);
        super::run(core);
    });
}

// A Meshtastic frame has two marks, a big-endian length and one protobuf message.
#[derive(Default)]
struct Frames(Vec<u8>);

impl Frames {
    fn push(&mut self, b: u8) -> Option<Vec<u8>> {
        let buf = &mut self.0;
        if buf.len() == 1 && b != 0xc3 {
            buf.clear();
        }
        if buf.is_empty() && b != 0x94 {
            return None;
        }
        buf.push(b);
        if buf.len() < 4 {
            return None;
        }
        let n = usize::from(u16::from_be_bytes([buf[2], buf[3]]));
        if n > 512 {
            let tail = [buf[2], buf[3]];
            buf.clear();
            if tail == [0x94, 0xc3] {
                buf.extend(tail);
            } else if b == 0x94 {
                buf.push(b);
            }
        } else if buf.len() == n + 4 {
            let frame = buf[4..].to_vec();
            buf.clear();
            return Some(frame);
        }
        None
    }
}

fn frame(body: &[u8]) -> Vec<u8> {
    [&[0x94, 0xc3][..], &(body.len() as u16).to_be_bytes(), body].concat()
}

fn varint(out: &mut Vec<u8>, mut n: u32) {
    while n >= 128 {
        out.push(n as u8 | 128);
        n >>= 7;
    }
    out.push(n as u8);
}

fn field(out: &mut Vec<u8>, tag: u8, bytes: &[u8]) {
    out.push(tag);
    varint(out, bytes.len() as u32);
    out.extend(bytes);
}

fn config(nonce: u32) -> Vec<u8> {
    let mut body = vec![0x18];
    varint(&mut body, nonce);
    frame(&body)
}

fn send_packet(to: u32, id: u32, payload: &[u8]) -> Vec<u8> {
    let mut data = vec![8, 0x80, 2];
    field(&mut data, 0x12, payload);
    let mut packet = vec![0x15];
    packet.extend(to.to_le_bytes());
    packet.extend([0x18, 0]);
    field(&mut packet, 0x22, &data);
    packet.push(0x35);
    packet.extend(id.to_le_bytes());
    if to != EVERYONE {
        packet.extend([0x50, 1]);
    }
    let mut out = Vec::new();
    field(&mut out, 0x0a, &packet);
    frame(&out)
}

fn integer(data: &mut &[u8]) -> Option<u64> {
    let mut n = 0;
    for shift in (0..64).step_by(7) {
        let (&b, rest) = data.split_first()?;
        *data = rest;
        if shift == 63 && b > 1 {
            return None;
        }
        n |= u64::from(b & 127) << shift;
        if b < 128 {
            return Some(n);
        }
    }
    None
}

enum Value<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

fn fields<'a>(mut data: &'a [u8], mut take: impl FnMut(u64, Value<'a>) -> Option<()>) -> Option<()> {
    while !data.is_empty() {
        let key = integer(&mut data)?;
        let value = match key & 7 {
            0 => Value::Number(integer(&mut data)?),
            1 => {
                data = data.get(8..)?;
                continue;
            }
            2 => {
                let length = usize::try_from(integer(&mut data)?).ok()?;
                let (bytes, rest) = data.split_at_checked(length)?;
                data = rest;
                Value::Bytes(bytes)
            }
            5 => {
                let (bytes, rest) = data.split_first_chunk::<4>()?;
                data = rest;
                Value::Number(u32::from_le_bytes(*bytes).into())
            }
            _ => return None,
        };
        take(key >> 3, value)?;
    }
    Some(())
}

#[derive(Default)]
struct Message<'a> {
    packet: Option<Air<'a>>,
    mine: Option<u32>,
    configured: u32,
    rebooted: bool,
}

#[derive(Default)]
struct Air<'a> {
    from: u32,
    channel: u64,
    port: u64,
    payload: &'a [u8],
    request: Option<u32>,
    encrypted: bool,
}

fn read(data: &[u8]) -> Option<Message<'_>> {
    use Value::*;
    let mut message = Message::default();
    fields(data, |tag, value| {
        match (tag, value) {
            (2, Bytes(packet)) => {
                let mut p = Air::default();
                fields(packet, |tag, value| {
                    match (tag, value) {
                        (1, Number(n)) => p.from = n.try_into().ok()?,
                        (3, Number(n)) => p.channel = n,
                        (4, Bytes(data)) => fields(data, |tag, value| {
                            match (tag, value) {
                                (1, Number(n)) => p.port = n,
                                (2, Bytes(payload)) => p.payload = payload,
                                (6, Number(n)) => p.request = Some(n.try_into().ok()?),
                                _ => {}
                            }
                            Some(())
                        })?,
                        (5, _) => p.encrypted = true,
                        _ => {}
                    }
                    Some(())
                })?;
                message.packet = Some(p);
            }
            (3, Bytes(info)) => fields(info, |tag, value| {
                if let (1, Number(n)) = (tag, value) {
                    message.mine = Some(n.try_into().ok()?);
                }
                Some(())
            })?,
            (7, Number(n)) => message.configured = n.try_into().ok()?,
            (8, Number(n)) => message.rebooted = n != 0,
            _ => {}
        }
        Some(())
    })?;
    Some(message)
}

fn routing_error(payload: &[u8]) -> Option<u64> {
    let mut code = 0;
    fields(payload, |tag, value| {
        if let (3, Value::Number(n)) = (tag, value) {
            code = n;
        }
        Some(())
    })?;
    Some(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::unhex;
    use crate::net::tests::bytes;
    use crate::running::{QUESTIONS, tests::Device};

    #[test]
    fn a_usb_board_follows_the_choice() {
        assert_eq!(radio_plug("one.test", false, false), RadioPlug::Ignore);
        assert_eq!(radio_plug("", false, false), RadioPlug::Attach);
        assert_eq!(radio_plug("usb", true, false), RadioPlug::Start);
        assert_eq!(radio_plug("usb", true, true), RadioPlug::Ready);
        assert_eq!(radio_name(255), "!000000ff");
    }

    #[test]
    fn the_boards_wire() {
        let cases: serde_json::Value = serde_json::from_str(include_str!("../../vectors/nearby_v1.json")).unwrap();
        for it in cases.as_array().unwrap() {
            let data = |name: &str| unhex(it[name].as_str().unwrap()).unwrap();
            let node = it["node"].as_u64().unwrap() as u32;
            let id = it["id"].as_u64().unwrap() as u32;
            assert_eq!(config(id), data("want"));
            assert_eq!(send_packet(node, id, &data("payload")), data("out"));
            let bytes = [b"booting\x94\xc3\xff\xff\x94".as_slice(), &data("my"), &data("configured"), &data("back")].concat();
            let mut frames = Frames::default();
            let got: Vec<_> = bytes.into_iter().filter_map(|b| frames.push(b)).collect();
            assert_eq!(got.len(), 3);
            assert_eq!(read(&got[0]).unwrap().mine, Some(node));
            assert_eq!(read(&got[1]).unwrap().configured, id);
            let p = read(&got[2]).unwrap().packet.unwrap();
            assert_eq!((p.port, p.from, p.payload), (256, node, data("payload").as_slice()));
        }
        assert!(read(&[18, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 1]).is_none());
        assert!(read(&[18, 4, 0]).is_none());
        assert!(read(&[5, 1]).is_none());
    }

    fn start(d: &mut Device) -> u32 {
        d.turn(|c| lora_start(c, true));
        let open = d.asked.pop().unwrap();
        assert_eq!(QUESTIONS[open.question as usize].name, "radio_open");
        d.answer(open.ticket, Some(&bytes(true)));
        let wake = d.asked.pop().unwrap();
        assert_eq!(QUESTIONS[wake.question as usize].name, "radio_write");
        d.answer(wake.ticket, Some(&bytes(true)));
        d.core.net.lora.session
    }

    fn up(d: &mut Device) -> u32 {
        let session = start(d);
        let mut data = vec![0x38];
        varint(&mut data, d.core.net.lora.nonce);
        for part in frame(&data).chunks(2) {
            d.turn(|c| lora_heard(c, session, part));
        }
        assert_eq!(lora_now(&d.core).state, RadioState::Up);
        session
    }

    #[test]
    fn waits_for_its_own_board_and_stops_retrying_on_close() {
        let mut d = Device::new([]);
        let session = start(&mut d);
        d.turn(|c| lora_heard(c, session, &frame(&[0x38, 0])));
        d.wait(20 * SECOND, |_| {});
        assert_eq!(lora_now(&d.core).state, RadioState::Silent);
        d.wait(15 * SECOND, |_| {});
        assert_eq!(lora_now(&d.core).state, RadioState::Connecting);
        d.turn(|c| lora_lost(c, session));
        assert_eq!(lora_now(&d.core).state, RadioState::Connecting);
        d.turn(|c| lora_start(c, false));
        d.wait(2 * MINUTE, |_| {});
        assert_eq!(lora_now(&d.core).state, RadioState::Off);
    }

    #[test]
    fn speaks_to_one_node_then_broadcasts_once_on_a_routing_error() {
        let mut d = Device::new([]);
        let session = up(&mut d);
        let peer = [3; 16];
        let body = crate::packets::packet::wrap(&peer, crate::packets::packet::Form::Shared, &[0; 12]);
        let air = |channel| Air { from: 27, channel, port: 256, payload: &body, ..Air::default() };
        d.turn(|c| heard(c, Message { packet: Some(air(1)), ..Message::default() }));
        assert!(lora_now(&d.core).heard.is_empty());
        d.turn(|c| heard(c, Message { packet: Some(air(0)), ..Message::default() }));
        assert_eq!(lora_now(&d.core).heard[0].node, 27);
        d.turn(|c| send(c, peer, body.clone(), Box::new(|_, took| assert!(matches!(took, Took::Passed)))));
        let first = d.asked.pop().unwrap();
        d.answer(first.ticket, Some(&bytes(true)));
        let request = d.core.net.lora.waiting.front().unwrap().id;
        d.asked.clear();
        for _ in 0..2 {
            let reply = Air { port: 5, request: Some(request), payload: &[24, 1], ..Air::default() };
            d.turn(|c| heard(c, Message { packet: Some(reply), ..Message::default() }));
        }
        assert!(lora_now(&d.core).heard.is_empty());
        assert_eq!(d.asked.len(), 1);
        assert_eq!(QUESTIONS[d.asked[0].question as usize].name, "radio_write");
        d.turn(|c| lora_heard(c, session, &frame(&[64, 1])));
        assert_eq!(lora_now(&d.core).state, RadioState::Restarted);
    }
}
