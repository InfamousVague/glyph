//! The helper speaks for each remote Discord participant. A generation belongs to a
//! single WebRTC connection. A delayed answer must not drain a replacement's ICE.
//! Before traces: test/inbox/discord_voice_test.dart, including early ICE, replacement
//! offers, simultaneous camera and screen changes, membership and permission changes.
use crate::{crypto, files, wire};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;

wire! {
    pub struct DiscordPerson {
        pub id: String, pub member: String, pub name: String, pub avatar: Option<String>,
        pub muted: bool, pub deafened: bool, pub video: bool, pub streaming: bool, pub speaking: bool,
    }
    pub struct DiscordChannel {
        pub id: String, pub name: String, pub category: String, pub category_id: String,
        pub category_position: i64, pub position: i64, pub stage: bool, pub can_connect: bool,
        pub can_speak: bool, pub limit: i64, pub bitrate: i64, pub people: Vec<DiscordPerson>,
    }
    pub struct DiscordCall {
        pub seed: String, pub group: String,
    }
    pub struct DiscordSignal<'a> {
        pub memory: &'a [u8], pub op: &'a str, pub payload: &'a str, pub peer: &'a str, pub serial: u32,
        pub room: &'a str, pub destination: &'a str, pub channel: &'a str, pub me: &'a str, pub key: &'a [u8],
        pub packet: &'a [u8], pub active: bool, pub locked: bool, pub muted: bool, pub deafened: bool,
        pub video: bool, pub screen: bool, pub failure: Option<&'a str>,
    }
    pub struct DiscordAction {
        pub op: String, pub peer: String, pub serial: u32, pub args: String, pub packet: Vec<u8>,
    }
    pub struct DiscordResult {
        pub memory: Vec<u8>, pub actions: Vec<DiscordAction>,
        pub people: Option<Vec<DiscordPerson>>, pub speaking: Option<Vec<String>>,
    }
}

pub fn member(user: &str) -> String {
    format!("discord:{user}")
}
pub fn user(member: &str) -> Option<&str> {
    member.strip_prefix("discord:")
}
pub fn call(guild: &str, channel: &str) -> DiscordCall {
    let seed = crypto::derive(format!("discord voice {guild} {channel}").as_bytes(), "discord call seed");
    DiscordCall { seed: files::hex(&seed), group: format!("discord:{guild}:{channel}") }
}

fn value(raw: &str) -> Value {
    serde_json::from_str(raw).unwrap_or_default()
}
fn word(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        _ => v.to_string(),
    }
}
fn integer(v: &Value, fallback: i64) -> i64 {
    v.as_i64().or_else(|| v.as_f64().map(|n| n as i64)).unwrap_or(fallback)
}
fn rows(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten().filter(|v| v.is_object())
}
pub fn from_json(raw: &str) -> DiscordPerson {
    person(&value(raw))
}

fn person(p: &Value) -> DiscordPerson {
    let id = word(&p["id"]);
    DiscordPerson {
        member: member(&id),
        id,
        name: word(&p["name"]),
        avatar: p["avatar"].as_str().filter(|s| !s.is_empty()).map(Into::into),
        muted: p["muted"] == true,
        deafened: p["deafened"] == true,
        video: p["video"] == true,
        streaming: p["streaming"] == true,
        speaking: p["speaking"] == true,
    }
}
pub fn channels(raw: &str) -> Vec<DiscordChannel> {
    rows(&value(raw))
        .map(|c| DiscordChannel {
            id: word(&c["id"]),
            name: word(&c["name"]),
            category: word(&c["category"]),
            category_id: word(&c["category_id"]),
            category_position: integer(&c["category_position"], -1),
            position: integer(&c["position"], 0),
            stage: c["stage"] == true,
            can_connect: c["can_connect"] != false,
            can_speak: c["can_speak"] != false,
            limit: integer(&c["limit"], 0),
            bitrate: integer(&c["bitrate"], 64000),
            people: rows(&c["people"]).map(person).collect(),
        })
        .collect()
}

#[derive(Default, Serialize, Deserialize)]
struct Connection {
    serial: u32,
    candidates: Vec<Value>,
}
#[derive(Default, Serialize, Deserialize)]
struct Route {
    joined: bool,
    video: bool,
    people: Vec<Value>,
    speaking: Vec<String>,
    sent: (bool, bool),
    sending: Option<(bool, bool)>,
    told: (bool, bool),
    count: u32,
    connections: HashMap<String, Connection>,
}

fn action(op: &str, peer: &str, serial: u32, args: Value) -> DiscordAction {
    DiscordAction { op: op.into(), peer: peer.into(), serial, args: args.to_string(), packet: vec![] }
}
pub fn join(guild: &str, channel: &str) -> DiscordAction {
    action("voice_join", "", 0, json!({"team": guild, "channel": channel}))
}
fn packet(key: &[u8], from: &str, body: Value) -> DiscordAction {
    DiscordAction {
        op: "packet".into(),
        peer: from.into(),
        serial: 0,
        args: String::new(),
        packet: crypto::seal(key, crypto::BOUND, body.to_string().as_bytes()),
    }
}
fn candidate(peer: &str, c: &Value) -> DiscordAction {
    action("voice_ice", peer, 0, json!({"who":user(peer),"candidate":c}))
}
impl Route {
    fn begin(&mut self, peer: &str) -> u32 {
        self.count = self.count.wrapping_add(1).max(1);
        self.connections.insert(peer.into(), Connection { serial: self.count, candidates: vec![] });
        self.count
    }
    fn clear(&mut self) {
        let count = self.count;
        *self = Self { count, ..Self::default() };
    }
    fn know(&mut self, p: &Value) -> bool {
        let id = word(&p["id"]);
        if let Some(old) = self.people.iter_mut().find(|x| word(&x["id"]) == id) {
            *old = p.clone();
            false
        } else {
            self.people.push(p.clone());
            true
        }
    }
    fn says(&self, key: &[u8], p: &Value) -> DiscordAction {
        let p = person(p);
        packet(key, &p.member, json!({"t":"me","n":p.name,"m":p.muted||p.deafened,"v":self.video&&p.video}))
    }
    fn speak(&mut self, peer: &str, on: bool) {
        self.speaking.retain(|id| id != peer);
        if on {
            self.speaking.push(peer.into());
        }
    }
    fn media(&mut self, q: &DiscordSignal, out: &mut Vec<DiscordAction>) {
        if !self.joined || !q.active {
            return;
        }
        let next = (q.video, q.screen);
        if !q.locked && self.sending.is_none() && next != self.sent {
            self.sending = Some(next);
            out.push(action("voice_video", "", 0, json!({"channel":q.channel,"video":q.video,"screen":q.screen})));
        }
        if self.told != (q.muted, q.deafened) {
            self.told = (q.muted, q.deafened);
            out.push(action("voice_mute", "", 0, json!({"mute":q.muted,"deaf":q.deafened})));
        }
    }
    fn signal(&mut self, q: &DiscordSignal, out: &mut Vec<DiscordAction>) {
        if !self.joined || q.destination != q.room {
            return;
        }
        let Some(clear) = crypto::unseal(q.key, crypto::BOUND, q.packet) else { return };
        let Ok(m) = serde_json::from_slice::<Value>(&clear) else { return };
        let Some(peer) = m["to"].as_str() else { return };
        let Some(who) = user(peer) else { return };
        if !self.people.iter().any(|v| word(&v["id"]) == who) {
            return;
        }
        match m["t"].as_str() {
            Some(kind @ ("offer" | "answer")) => {
                let serial = self.connections.get(peer).map(|old| old.serial).unwrap_or_else(|| self.begin(peer));
                out.push(action(&format!("voice_{kind}"), peer, serial, json!({"who":who,"sdp":m["sdp"]})));
            }
            Some("ice") if m["c"].is_object() => {
                if let Some(link) = self.connections.get_mut(peer) {
                    if link.candidates.len() < 64 {
                        link.candidates.push(m["c"].clone());
                    }
                } else {
                    out.push(candidate(peer, &m["c"]));
                }
            }
            _ => {}
        }
    }
    fn reply(&mut self, q: &DiscordSignal, reply: &Value, out: &mut Vec<DiscordAction>) {
        if self.connections.get(q.peer).is_none_or(|p| p.serial != q.serial) || q.failure.is_some() {
            return;
        }
        if q.op != "voice_answer" {
            let Some(sdp) = reply["sdp"].as_str() else { return };
            let offer = q.op == "voice_connect";
            out.push(packet(q.key, q.peer, json!({"t":if offer{"offer"}else{"answer"},"to":q.me,"sdp":sdp})));
            if offer {
                return;
            }
        }
        if let Some(link) = self.connections.remove(q.peer) {
            out.extend(link.candidates.iter().map(|c| candidate(q.peer, c)));
        }
    }
    fn event(&mut self, q: &DiscordSignal, m: &Value, out: &mut Vec<DiscordAction>) {
        if !self.joined {
            return;
        }
        match m["ev"].as_str() {
            Some("voice_member") if m["person"].is_object() => {
                let p = &m["person"];
                let who = word(&p["id"]);
                let peer = member(&who);
                if peer == q.me {
                    return;
                }
                if m["gone"] == true {
                    self.people.retain(|v| word(&v["id"]) != who);
                    self.connections.remove(&peer);
                    self.speak(&peer, false);
                    out.push(action("went", &peer, 0, Value::Null));
                    return;
                }
                if self.know(p) {
                    let serial = self.begin(&peer);
                    out.push(action("came", &peer, 0, Value::Null));
                    out.push(action("voice_connect", &peer, serial, json!({"who":who})));
                }
                out.push(self.says(q.key, p));
            }
            Some("voice_speaking") => self.speak(&member(&word(&m["who"])), m["speaking"] == true),
            Some("voice_video_state") if m["channel"] == q.channel => {
                self.video = m["video"] == true;
                if !self.video || m["can_video"] != true {
                    self.sent = (false, false);
                    if !q.locked {
                        out.push(action("stop", "", 0, Value::Null));
                    }
                } else {
                    out.push(action("unlock", "", 0, Value::Null));
                }
                out.extend(self.people.iter().map(|p| self.says(q.key, p)));
            }
            Some("voice_ended") => {
                self.clear();
                out.push(action("ended", &word(&m["error"]), 0, Value::Null));
            }
            _ => {}
        }
    }
}

pub fn advance(q: DiscordSignal) -> DiscordResult {
    let mut route: Route = serde_json::from_slice(q.memory).unwrap_or_default();
    let mut actions = vec![];
    let body = value(q.payload);
    let mut people = false;
    let mut speaking = false;
    match q.op {
        "joined" => {
            route.video = body["video"] == true;
            route.people.clear();
            for p in rows(&body["people"]) {
                let id = word(&p["id"]);
                if !id.is_empty() && member(&id) != q.me {
                    route.know(p);
                }
            }
            route.joined = true;
            people = true;
            actions.push(action(if route.video && body["can_video"] == true { "unlock" } else { "lock" }, "", 0, Value::Null));
            actions.push(action("defer", "", 0, Value::Null));
        }
        "announce" if route.joined => actions.extend(route.people.iter().map(|p| route.says(q.key, p))),
        "leave" if route.joined => {
            route.clear();
            people = true;
            speaking = true;
            actions.push(action("voice_leave", "", 0, json!({})));
        }
        "peer" => {
            route.begin(q.peer);
        }
        "send" => route.signal(&q, &mut actions),
        "media" => route.media(&q, &mut actions),
        "mute" if route.joined => actions.push(action("voice_mute", "", 0, json!({"mute":q.muted,"deaf":q.deafened}))),
        "voice_video" if route.joined => {
            if q.failure.is_some() {
                route.sending = None;
                if !q.locked {
                    actions.push(action("failed", q.failure.unwrap_or_default(), 0, Value::Null));
                }
            } else {
                if let Some(sent) = route.sending.take() {
                    route.sent = sent;
                }
                route.media(&q, &mut actions);
            }
        }
        "voice_connect" | "voice_offer" | "voice_answer" => route.reply(&q, &body, &mut actions),
        "event" if route.joined => {
            people = matches!(body["ev"].as_str(), Some("voice_ended" | "voice_member"));
            speaking = people || body["ev"] == "voice_speaking";
            route.event(&q, &body, &mut actions);
        }
        _ => {}
    }
    DiscordResult {
        memory: serde_json::to_vec(&route).unwrap_or_default(),
        actions,
        people: people.then(|| route.people.iter().map(person).collect()),
        speaking: speaking.then_some(route.speaking),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// The exact helper fields recorded from DiscordVoiceRoute.join.
    #[test]
    fn a_voice_join_keeps_both_ids_as_text() {
        let req = super::join("67", "123");
        assert_eq!(req.op, "voice_join");
        assert_eq!(value(&req.args), json!({"team":"67","channel":"123"}));
    }

    fn tick<'a>(memory: &'a [u8], op: &'a str) -> DiscordSignal<'a> {
        DiscordSignal {
            memory,
            op,
            payload: "",
            peer: "discord:11",
            serial: 0,
            room: "room",
            destination: "room",
            channel: "300",
            me: "discord:9",
            key: &[1; 32],
            packet: &[],
            active: true,
            locked: false,
            muted: false,
            deafened: false,
            video: false,
            screen: false,
            failure: None,
        }
    }
    fn join() -> DiscordResult {
        advance(DiscordSignal {
            payload: r#"{"people":[{"id":"9"},{"id":"11","name":"Ann Lee","muted":true}],"video":true,"can_video":true}"#,
            ..tick(&[], "joined")
        })
    }
    #[test]
    fn old_ice_waits_for_the_matching_peer() {
        let joined = join();
        assert_eq!(joined.people.as_ref().unwrap().len(), 1);
        assert_eq!(joined.actions[0].op, "unlock");
        let first = advance(tick(&joined.memory, "peer"));
        let send = |memory: &[u8], raw: &str| {
            let packet = crypto::seal(&[1; 32], crypto::BOUND, raw.as_bytes());
            advance(DiscordSignal { packet: &packet, ..tick(memory, "send") })
        };
        let offer = send(&first.memory, r#"{"t":"offer","to":"discord:11","sdp":"offer"}"#);
        let next = advance(tick(&offer.memory, "peer"));
        let pending = send(&next.memory, r#"{"t":"ice","to":"discord:11","c":{"sdpMid":"0"}}"#);
        assert!(pending.actions.is_empty());
        let reply = |memory: &[u8], serial| advance(DiscordSignal { serial, payload: r#"{"sdp":"answer"}"#, ..tick(memory, "voice_offer") });
        assert!(reply(&pending.memory, offer.actions[0].serial).actions.is_empty());
        let current = send(&pending.memory, r#"{"t":"offer","to":"discord:11","sdp":"offer"}"#);
        let answer = reply(&current.memory, current.actions[0].serial);
        assert_eq!(answer.actions[0].op, "packet");
        assert_eq!(answer.actions[1].op, "voice_ice");
        assert_eq!(value(&answer.actions[1].args)["candidate"]["sdpMid"], "0");
    }
    #[test]
    fn update_and_drain_video_once() {
        let joined = join();
        let start = advance(DiscordSignal { video: true, ..tick(&joined.memory, "media") });
        assert_eq!(start.actions[0].op, "voice_video");
        let stop = advance(tick(&start.memory, "media"));
        assert!(stop.actions.is_empty());
        let sent = advance(tick(&stop.memory, "voice_video"));
        assert_eq!(value(&sent.actions[0].args)["video"], false);
        let ended = advance(DiscordSignal { payload: r#"{"ev":"voice_ended","error":"disconnected"}"#, ..tick(&sent.memory, "event") });
        assert!(ended.people.unwrap().is_empty());
        assert!(advance(tick(&ended.memory, "leave")).actions.is_empty());
    }
}
