//! ABI 2 of the direct node. Its handle, native port, frame buffers and waiting
//! futures live on the device. This is the protocol on that port and the policy
//! for opening, stopping, admitting streams and returning credit.
use crate::files::{hex, is_hex};
use crate::json::Json;
use crate::packets::digits;
use crate::text::units::length;
use crate::{calls, names, wire};
use std::collections::HashMap;

const MOST_LISTED: usize = 4096;
const ADDRESSES: usize = 8;
const FRAME: i64 = 1 << 20;

names! {
    pub enum NodeStreamMode { Open, Deaf, Closing, Over }
    pub enum NodeStreamEvent { Begin, Cancel, Close, End }
    pub enum NodeInstall { Ready, Install, Failed, Another }
    pub enum NodeShow { None, Up, Down, Lost }
    pub enum NodeChange { Allow, Disallow, Public }
    pub enum NodeStartAction { Gone, Ready, Waiting, Resume, Begin }
    pub enum NodeStopAction { Gone, Send, Awaiting, Nothing }
    pub enum NodeEventKind { Up, Down, Off, Whereabouts, Path, Opened, OpenFailed, Incoming, Frame, Sent, Closed }
    pub enum NodePathKind { None, Helper, Direct }
    pub enum NodeSend { Accepted, Overflow, TooLong, Closed }
}

wire! {
    pub struct NodeStartInput<'a> {
        pub secret: &'a [u8],
        pub helpers: Vec<String>,
        pub only: bool,
        pub problem: Option<String>,
        pub gone: bool,
        pub wanted: bool,
        pub up: bool,
        pub starting: bool,
        pub waiting: bool,
        pub configured: bool,
        pub same: bool,
        pub last: bool,
    }
    pub struct NodeHint {
        pub helper: Option<String>,
        pub addresses: Vec<String>,
        pub at: i64,
    }
    pub struct NodeStartPlan {
        pub node: Option<String>,
        pub action: NodeStartAction,
        pub stop: bool,
        pub show_off: bool,
        pub wrong: Option<String>,
        pub command: Vec<u8>,
        pub wait_ms: i64,
    }
    pub struct NodeStreamPlan {
        pub mode: NodeStreamMode,
        pub close: bool,
        pub finish: bool,
        pub take_reason: bool,
        pub discard: bool,
        pub send: bool,
        pub over: bool,
    }
    pub struct NodeStopPlan {
        pub action: NodeStopAction,
        pub command: Vec<u8>,
        pub wait_ms: i64,
    }
    pub struct NodeGrant {
        pub node: String,
        pub channels: Vec<u8>,
    }
    pub struct NodeAccess {
        pub grants: Vec<NodeGrant>,
        pub public_channels: Vec<u8>,
    }
    pub struct NodeLine {
        pub id: i64,
        pub node: String,
        pub channel: i64,
        pub incoming: bool,
    }
    pub struct NodeChanged {
        pub access: NodeAccess,
        pub command: Vec<u8>,
        pub close: Vec<i64>,
        pub cancel: Option<String>,
    }
    pub struct NodeDial {
        pub wrong: Option<String>,
        pub command: Vec<u8>,
        pub next: u32,
        pub wait_ms: i64,
    }
    pub struct NodeFlow {
        pub deliver: bool,
        pub held: Option<NodeCredit>,
        pub taken: Option<NodeCredit>,
    }
    pub struct NodeCredit {
        pub id: i64,
        pub frames: i64,
        pub bytes: i64,
    }
    pub struct NodeEvent {
        pub kind: NodeEventKind,
        pub id: i64,
        pub request: u32,
        pub node: String,
        pub channel: i64,
        pub path: NodePathKind,
        pub keep_path: bool,
        pub rtt: Option<i64>,
        pub written: i64,
        pub reason: i64,
        pub why: Option<String>,
        pub helper: Option<String>,
        pub addresses: Vec<String>,
    }
    pub struct NodePacket {
        pub consume: bool,
        pub event: Option<NodeEvent>,
    }
    pub struct NodeOpening {
        pub request: u32,
        pub node: String,
    }
    pub struct NodeAnswer {
        pub show: NodeShow,
        pub pop: bool,
        pub clear: bool,
        pub publish: bool,
        pub lost: bool,
    }
}

// The start command owns the only intermediate copy of a device secret.
// Allocate it once, then wipe it when the wire has taken its answer.
impl Drop for NodeStartPlan {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.command);
    }
}

calls! {
    now {
        pub fn node_install(ready: i32, attempted: bool, installed: Option<bool>) -> NodeInstall {
            if ready == 1 { NodeInstall::Ready }
            else if !attempted { NodeInstall::Install }
            else if installed == Some(true) { NodeInstall::Another }
            else { NodeInstall::Failed }
        }
        /// A disallow also withdraws all unfinished opens to that same device, on every channel.
        pub fn node_withdraw(cancel: &str, opening: Vec<NodeOpening>) -> Vec<u32> {
            opening.into_iter().filter_map(|it| (it.node == cancel).then_some(it.request)).collect()
        }
        /// A stream that has no consumer must be closed without ever delivering a frame.
        pub fn node_accept(access: NodeAccess, node: &str, channel: i64, up: bool, listening: bool) -> bool {
            listening && node_permits(access, node, channel, up)
        }
        /// Only the headers cross the bindings. The next port slot after a frame is its payload,
        /// even for a malformed header. Never interpret bytes from a payload as the next command.
        pub fn node_packet(header: &[u8], up: bool, payload: bool) -> NodePacket {
            let event = read_event(header, up);
            let consume = event.as_ref().is_some_and(|e| e.kind == NodeEventKind::Frame);
            NodePacket { consume, event: event.filter(|e| !consume || payload && e.why.is_none()) }
        }
        /// Cancel discards future input without closing the write side. A local close
        /// is sent at most once, with an end notification completing its waiter.
        pub fn node_stream(before: NodeStreamMode, event: NodeStreamEvent) -> NodeStreamPlan {
            use NodeStreamMode::*;
            let close = event == NodeStreamEvent::Close && matches!(before, Open | Deaf);
            let finish = event == NodeStreamEvent::End && before != Over;
            let mode = if close { Closing } else if finish { Over }
                else if event == NodeStreamEvent::Cancel && before == Open { Deaf } else { before };
            NodeStreamPlan {
                mode, close, finish, take_reason: finish && before != Closing,
                discard: mode != Open, send: matches!(mode, Open | Deaf), over: mode == Over,
            }
        }
        pub fn node_dial_ready(gone: bool, state: &str, handle: bool) -> bool {
            !gone && state == "up" && handle
        }
        pub fn node_install_wait() -> i64 {
            10_000
        }
        pub fn node_offered(os: &str) -> bool {
            matches!(os, "android" | "macos" | "windows" | "linux")
        }


        pub fn node_libraries(release: bool, os: &str, program: &str, current: &str, named: Option<String>) -> Vec<String> {
            fn up(path: &str) -> &str {
                &path[..path.rfind(['/', '\\']).unwrap_or(0)]
            }
            let beside = up(program);
            let mut paths = Vec::new();
            if let Some(name) = named.filter(|s| !release && !s.is_empty()) {
                paths.push(name);
            }
            match os {
                "android" => paths.push("libghost_p2p.so".into()),
                "macos" => {
                    paths.push(format!("{}/Frameworks/libghost_p2p.dylib", up(beside)));
                    if !release {
                        paths.push(format!("{current}/build/p2p/mac/libghost_p2p.dylib"));
                    }
                }
                "windows" => paths.push(format!("{beside}\\ghost_p2p.dll")),
                "linux" => paths.push(format!("{beside}/lib/libghost_p2p.so")),
                _ => {}
            }
            paths
        }
        pub fn node_valid(id: &str) -> bool {
            is_hex(id, 64)
        }
        pub fn node_hint_text(hint: NodeHint) -> String {
            let mut object = crate::json::Map::default();
            if let Some(helper) = hint.helper {
                object.set("r", helper);
            }
            if !hint.addresses.is_empty() {
                object.set("a",hint.addresses);
            }
            object.set("t",hint.at);
            Json::Map(object).to_string()
        }
        pub fn node_hint(raw: &str) -> Option<NodeHint> {
            let j = Json::read(raw)?;
            j.map()?;
            let helper = j.maybe_str("r")?;
            if helper.as_ref().is_some_and(|r| length(r) > 200 || !r.starts_with("https://")) {
                return None;
            }
            let addresses = j
                .get("a")
                .and_then(Json::list)
                .unwrap_or_default()
                .iter()
                .filter_map(Json::str)
                .filter(|s| length(s) <= 64)
                .take(ADDRESSES)
                .map(String::from)
                .collect();
            Some(NodeHint { helper, addresses, at: j.get("t").and_then(Json::whole).unwrap_or(0) })
        }
        pub fn node_start(input: NodeStartInput) -> NodeStartPlan {
            let NodeStartInput { secret, helpers, only, problem, gone, wanted, up, starting, waiting, configured, same, last } = input;
            use NodeStartAction::*;
            let action = if gone {
                Gone
            } else if wanted && up {
                Ready
            } else if wanted && starting && waiting {
                Waiting
            } else {
                Begin
            };
            let mut plan = NodeStartPlan { node: None, action, stop: false, show_off: up || starting, wrong: None, command: vec![], wait_ms: 30_000 };
            if action != Begin {
                return plan;
            }
            plan.wrong = config_error(secret, &helpers, only).or(problem);
            if plan.wrong.is_none() {
                plan.node = super::direct::direct_node_id(secret);
            }
            if plan.wrong.is_none() && same && last {
                plan.action = Resume;
            } else {
                plan.stop = configured;
                if plan.wrong.is_none() {
                    let size = 35 + helpers.iter().map(|h| h.len() + 2).sum::<usize>();
                    plan.command = Vec::with_capacity(size);
                    plan.command.extend([1, only as u8]);
                    plan.command.extend(secret);
                    plan.command.push(helpers.len() as u8);
                    for h in helpers {
                        plan.command.extend((h.len() as u16).to_be_bytes());
                        plan.command.extend(h.as_bytes());
                    }
                }
            }
            plan
        }
        pub fn node_start_room(pending: i64) -> bool {
            pending < 8
        }
        pub fn node_stop(gone: bool, configured: bool, pending: bool) -> NodeStopPlan {
            use NodeStopAction::*;
            let action = if gone {
                Gone
            } else if configured {
                Send
            } else if pending {
                Awaiting
            } else {
                Nothing
            };
            NodeStopPlan { action, command: vec![2], wait_ms: 20_000 }
        }
        pub fn node_answer(kind: NodeEventKind, pending: i64, first_start: bool, wanted: bool, same: bool) -> NodeAnswer {
            use NodeEventKind::*;
            let pop = pending > 0
                && match kind {
                    Up | Down => first_start,
                    Off => !first_start,
                    _ => false,
                };
            let lost = kind == Down && pending == 0 && wanted;
            let clear = kind == Down && (pending == 0 || (pop && pending == 1));
            let publish = pop && pending == 1 && same && matches!(kind, Up | Down);
            let show = if lost { NodeShow::Lost } else if !publish { NodeShow::None } else if kind == Up { NodeShow::Up } else { NodeShow::Down };
            NodeAnswer { pop, clear, publish, lost, show }
        }
        pub fn node_start_late(done: bool, last: bool, wanted: bool, starting: bool) -> bool {
            !done && last && wanted && starting
        }
        pub fn node_network_changed() -> Vec<u8> {
            vec![11]
        }
        pub fn node_failed(command: &[u8], why: &str) -> Vec<u8> {
            if command.first() == Some(&1) { [b"\x02".as_slice(), why.as_bytes()].concat() } else { vec![3] }
        }
        pub fn node_change(access: NodeAccess, change: NodeChange, node: &str, channels: Vec<i64>, lines: Vec<NodeLine>) -> Option<NodeChanged> {
            change_access(access, change, node, channels, lines)
        }
        pub fn node_permits(access: NodeAccess, node: &str, channel: i64, up: bool) -> bool {
            up && access.permits(node, channel)
        }
        pub fn node_restore(access: NodeAccess) -> Vec<Vec<u8>> {
            let mut commands: Vec<_> = access.grants.iter().filter_map(|g| allow(&g.node, &g.channels)).collect();
            if !access.public_channels.is_empty() {
                commands.push(public(&access.public_channels));
            }
            commands
        }
        pub fn node_dial(node: &str, channel: i64, request: u32, timeout: i64, helper: Option<String>, addresses: Vec<String>, up: bool) -> NodeDial {
            let wrong = if !node_valid(node) {
                Some("That is not a node id.")
            } else if !(0..=255).contains(&channel) {
                Some("A channel is 0 to 255.")
            } else if !up {
                Some("The direct network is not up.")
            } else {
                None
            };
            if let Some(why) = wrong {
                return NodeDial { wrong: Some(why.into()), command: vec![], next: request, wait_ms: 0 };
            }
            let wait_ms = timeout.clamp(0, u32::MAX as i64);
            // Let the library answer with its reason just before the caller's own deadline.
            let library_wait = (wait_ms - 25).max(1) as u32;
            let helper = helper.filter(|h| h.len() <= 200).unwrap_or_default();
            let addresses: Vec<_> = addresses.into_iter().filter(|a| !a.is_empty() && a.len() <= 64).take(ADDRESSES).collect();
            let mut command = vec![6];
            command.extend(request.to_be_bytes());
            command.extend(digits::<32>(node).unwrap());
            command.push(channel as u8);
            command.extend(library_wait.to_be_bytes());
            command.extend((helper.len() as u16).to_be_bytes());
            command.extend(helper.as_bytes());
            command.push(addresses.len() as u8);
            for a in addresses {
                command.push(a.len() as u8);
                command.extend(a.as_bytes());
            }
            NodeDial { wrong: None, command, next: request.checked_add(1).unwrap_or(1), wait_ms }
        }
        pub fn node_send_header(stream: i64, size: i64) -> Option<Vec<u8>> {
            (0..=FRAME).contains(&size).then(|| stream_command(7, stream))
        }
        pub fn node_send_result(code: i64) -> NodeSend {
            match code {
                0 => NodeSend::Accepted,
                -4 => NodeSend::Overflow,
                -5 => NodeSend::TooLong,
                _ => NodeSend::Closed,
            }
        }
        pub fn node_acknowledge(previous: i64, written: i64, waiting: i64) -> i64 {
            written.saturating_sub(previous).clamp(0, waiting.max(0))
        }
        pub fn node_flow(id: i64, size: i64, held: Option<NodeCredit>, closed: bool, listening: bool, paused: bool) -> NodeFlow {
            let mut credit = NodeCredit {id, frames: 1, bytes: size};
            if closed || (listening && !paused) {
                NodeFlow { deliver: !closed, held, taken: Some(credit) }
            } else {
                if let Some(had) = held {
                    credit.frames = credit.frames.saturating_add(had.frames);
                    credit.bytes = credit.bytes.saturating_add(had.bytes);
                }
                NodeFlow { deliver: true, held: Some(credit), taken: None }
            }
        }
        pub fn node_close(stream: i64) -> Vec<u8> {
            stream_command(8, stream)
        }
        pub fn node_taken(credits: Vec<NodeCredit>) -> Vec<Vec<u8>> {
            let mut indices = HashMap::new();
            let mut totals: Vec<NodeCredit> = Vec::new();
            for credit in credits {
                let i = *indices.entry(credit.id).or_insert(totals.len());
                if i == totals.len() {
                    totals.push(credit);
                } else {
                    totals[i].frames = totals[i].frames.saturating_add(credit.frames);
                    totals[i].bytes = totals[i].bytes.saturating_add(credit.bytes);
                }
            }
            listed(9, &totals, |out, c| {
                out.extend(c.id.to_be_bytes());
                out.extend((c.frames.clamp(0, u32::MAX as i64) as u32).to_be_bytes());
                out.extend((c.bytes.clamp(0, u32::MAX as i64) as u32).to_be_bytes());
            })
        }
        pub fn node_done(streams: Vec<i64>) -> Vec<Vec<u8>> {
            listed(10, &streams, |out, id| out.extend(id.to_be_bytes()))
        }
        pub fn node_event(header: &[u8], up: bool) -> Option<NodeEvent> {
            read_event(header, up)
        }
    }
}

fn config_error(secret: &[u8], helpers: &[String], only: bool) -> Option<String> {
    if secret.len() != 32 {
        return Some(format!("A node key is 32 bytes; this one is {}.", secret.len()));
    }
    if helpers.len() > 8 {
        return Some(format!("A node takes eight link helpers at most; it was given {}.", helpers.len()));
    }
    for helper in helpers {
        if !helper.starts_with("https://") || helper.len() > 200 {
            return Some(format!("This is not a link helper's address: {helper}"));
        }
    }
    (only && helpers.is_empty()).then(|| "Only through link helpers was chosen, and there is no link helper.".into())
}

fn listed<T>(kind: u8, entries: &[T], write: impl Fn(&mut Vec<u8>, &T)) -> Vec<Vec<u8>> {
    entries
        .chunks(MOST_LISTED)
        .map(|part| {
            let mut out = vec![kind];
            out.extend((part.len() as u16).to_be_bytes());
            for item in part {
                write(&mut out, item);
            }
            out
        })
        .collect()
}

fn stream_command(kind: u8, id: i64) -> Vec<u8> {
    let mut out = vec![kind];
    out.extend(id.to_be_bytes());
    out
}

fn allow(node: &str, channels: &[u8]) -> Option<Vec<u8>> {
    let mut out = vec![3];
    out.extend(digits::<32>(node)?);
    out.push(channels.len() as u8);
    out.extend(channels);
    Some(out)
}

fn public(channels: &[u8]) -> Vec<u8> {
    let mut out = vec![5, channels.len() as u8];
    out.extend(channels);
    out
}

impl NodeAccess {
    fn permits(&self, node: &str, channel: i64) -> bool {
        let Ok(ch) = u8::try_from(channel) else { return false };
        self.public_channels.contains(&ch) || self.grants.iter().any(|g| g.node == node && g.channels.contains(&ch))
    }
}
fn change_access(mut access: NodeAccess, change: NodeChange, node: &str, channels: Vec<i64>, lines: Vec<NodeLine>) -> Option<NodeChanged> {
    use NodeChange::*;
    if change != Public && !node_valid(node) {
        return None;
    }
    let mut list: Vec<_> = channels.into_iter().filter_map(|v| u8::try_from(v).ok()).collect();
    list.sort_unstable();
    list.dedup();
    let command = match change {
        Public => {
            access.public_channels = list;
            public(&access.public_channels)
        }
        Disallow => {
            access.grants.retain(|g| g.node != node);
            let mut out = vec![4];
            out.extend(digits::<32>(node)?);
            out
        }
        Allow => {
            let command = allow(node, &list)?;
            if list.is_empty() {
                access.grants.retain(|g| g.node != node);
            } else if let Some(grant) = access.grants.iter_mut().find(|g| g.node == node) {
                grant.channels = list;
            } else {
                access.grants.push(NodeGrant { node: node.into(), channels: list });
            }
            command
        }
    };
    let close = lines
        .into_iter()
        .filter(|line| match change {
            Disallow => line.node == node,
            _ => line.incoming && (change == Public || line.node == node) && !access.permits(&line.node, line.channel),
        })
        .map(|s| s.id)
        .collect();
    Some(NodeChanged { access, command, close, cancel: (change == Disallow).then(|| node.to_string()) })
}

/// A frame is in the next port slot, never copied through bindings. Even a
/// truncated frame header consumes that slot so payload bytes can't be events.
fn read_event(b: &[u8], up: bool) -> Option<NodeEvent> {
    use NodeEventKind::*;
    let kind = match *b.first()? {
        1 => Up,
        2 => Down,
        3 => Off,
        4 if up => Whereabouts,
        5 if up => Path,
        6 => Opened,
        7 => OpenFailed,
        8 => Incoming,
        9 => Frame,
        10 => Sent,
        11 => Closed,
        _ => return None,
    };
    let mut event = NodeEvent {
        kind,
        id: 0,
        request: 0,
        node: String::new(),
        channel: 0,
        path: NodePathKind::None,
        keep_path: false,
        rtt: None,
        written: 0,
        reason: 0,
        why: None,
        helper: None,
        addresses: vec![],
    };
    let u32_at = |i: usize| Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?));
    let id_at = |i: usize| Some(i64::from_be_bytes(b.get(i..i + 8)?.try_into().ok()?));
    let text = |raw: &[u8]| String::from_utf8_lossy(raw).into_owned();
    match kind {
        Up => event.node = hex(b.get(1..33)?),
        Down => event.why = Some(if b.len() > 1 { text(&b[1..]) } else { "The direct network could not start.".into() }),
        Off => {}
        Whereabouts => {
            let n = u16::from_be_bytes(b.get(1..3)?.try_into().ok()?) as usize;
            if n > 0 {
                event.helper = Some(text(b.get(3..3 + n)?));
            }
            let mut at = 3 + n;
            let count = *b.get(at)?;
            at += 1;
            for _ in 0..count {
                let size = *b.get(at)? as usize;
                at += 1;
                event.addresses.push(text(b.get(at..at + size)?));
                at += size;
            }
        }
        Path => {
            event.node = hex(b.get(1..33)?);
            event.path = match *b.get(33)? {
                1 => NodePathKind::Helper,
                2 => NodePathKind::Direct,
                _ => NodePathKind::None,
            };
            event.keep_path = event.path != NodePathKind::None;
            let rtt = u32_at(34)?;
            event.rtt = (rtt != u32::MAX).then_some(rtt as i64);
        }
        Opened => {
            event.request = u32_at(1)?;
            event.id = id_at(5)?;
        }
        OpenFailed => {
            event.request = u32_at(1)?;
            let why = b.get(6..)?;
            event.why = Some(if why.is_empty() { "It could not be reached.".into() } else { text(why) });
        }
        Incoming => {
            event.id = id_at(1)?;
            event.node = hex(b.get(9..41)?);
            event.channel = *b.get(41)? as i64;
        }
        Frame => {
            if let Some(id) = id_at(1) {
                event.id = id;
            } else {
                event.why = Some("Truncated frame header".into());
            }
        }
        Sent => {
            event.id = id_at(1)?;
            event.written = id_at(9)?;
        }
        Closed => {
            event.id = id_at(1)?;
            let reason = *b.get(9)?;
            event.reason = if reason < 7 { reason as i64 } else { 0 };
        }
    }
    Some(event)
}

#[cfg(test)]
mod tests;
