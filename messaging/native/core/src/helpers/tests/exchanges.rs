//! Replay normal exchanges between local endpoints. Vary message length, text,
//! read boundaries and reply order independently of the production random source.
use super::super::line::{Form, Line, Said};
use crate::account::invites::Invite;
use crate::circles::record::{Circle, Record, Space, SpaceKind};
use crate::files::{hex, unhex};
use crate::json::{Json, Map};
use crate::packets::{envelope::Envelope, packet};
use crate::pair::outside::{self, Channel};
use crate::signed::{self, HomeRecord};
use serde_json::json;
use std::time::{Duration, Instant};

struct Samples(u64);

impl Samples {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 16
    }
    fn pick(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn text(&mut self) -> String {
        let words = ["Hi", "東京", "💬", "Café", "e\u{301}", "السلام", "🇳🇿", "№2", "a/b", "a+b"];
        format!("{} {}", words[self.pick(words.len())], self.next() % 10000)
    }
}

fn paired() -> (Channel, Channel) {
    let example = Json::read(include_str!("../../../vectors/desk_vectors.json")).unwrap();
    let field = |k| unhex(example.get_str(k).unwrap()).unwrap();
    let input = |k| unhex(example.get("input").unwrap().get_str(k).unwrap()).unwrap();
    let device =
        |phone, own, peer| Channel::open(phone, &field("pairKey"), &input(own), &field(peer), &input("deskNonce"), &input("phoneNonce")).unwrap().0;
    (device(false, "deskEphemeral", "phoneEphemeralPublic"), device(true, "phoneEphemeral", "deskEphemeralPublic"))
}

fn helper_replies(samples: &mut Samples, text: &str) {
    let form = if samples.pick(2) == 0 { Form::Numbered } else { Form::Tagged };
    let mut line = Line::new(form);
    let count = 1 + samples.pick(5);
    let mut replies = Vec::new();
    for id in 1..=count {
        let request = line.ask("status", Map::default(), 1000, id).unwrap();
        let fields = Json::read(&request).unwrap();
        let reply = match form {
            Form::Numbered => json!({"id":fields.get("id").unwrap().int().unwrap(), "ok":true, "result":{"name":text}}),
            Form::Tagged => json!({"@extra":fields.get_str("@extra").unwrap(), "@type":"user", "name":text}),
        };
        replies.push((id, reply));
    }
    let mut bytes = String::new();
    let mut order = vec![];
    while !replies.is_empty() {
        let (id, reply) = replies.swap_remove(samples.pick(replies.len()));
        bytes.push_str(&reply.to_string());
        bytes.push_str(if samples.pick(2) == 0 { "\r\n" } else { "\n" });
        order.push(id);
    }
    let mut got = vec![];
    for part in bytes.as_bytes().chunks(1 + samples.pick(80)) {
        for said in line.came(part) {
            let Said::Answer(id, Ok(result)) = said else { panic!("expected a matching reply") };
            assert_eq!(result.get_str("name"), Some(text));
            got.push(id);
        }
    }
    assert_eq!(got, order);
    assert!(line.wake().is_none());
}

fn circle(samples: &mut Samples, title: &str, sender: &str) {
    let seed = format!("{:064x}", samples.next());
    let mut spaces = vec![];
    for i in 0..samples.pick(7) {
        let kinds = [SpaceKind::Text, SpaceKind::Voice, SpaceKind::Files, SpaceKind::Open];
        spaces.push(Space::new(&format!("{:064x}", samples.next()), &samples.text(), kinds[samples.pick(4)], i as i64));
    }
    let manifest = json!({"o":"", "v":1, "n":title, "sp":spaces.iter().map(|s| serde_json::from_str::<serde_json::Value>(&s.write().to_string()).unwrap()).collect::<Vec<_>>()});
    let record = Record::read(&Json::read(&json!({"b":manifest.to_string()}).to_string()).unwrap()).unwrap();
    assert_eq!(record.write().get_str("b").unwrap(), manifest.to_string());
    assert_eq!(record.spaces.len(), spaces.len());
    for (got, sent) in record.spaces.iter().zip(&spaces) {
        assert_eq!(got.write(), sent.write());
    }
    let room = Circle { seed, record, owner: String::new(), mine: false };
    let offered = Invite { is_circle: true, link: room.link(None), name: title.into(), by: sender.into() };
    let received = Invite::read(&Json::read(&offered.to_json().to_string()).unwrap()).unwrap();
    assert_eq!(received, offered);
    let opened = Circle::from_link(&received.link).unwrap();
    assert_eq!(opened.seed, room.seed);
    assert_eq!(opened.record.name, title);
}

fn exchanges(seed: u64, count: usize) {
    let mut samples = Samples(seed);
    let (mut computer, mut phone) = paired();
    let homes = Json::read(include_str!("../../../vectors/home_record_v1.json")).unwrap();
    let now = homes.get("now").unwrap().int().unwrap();
    let good = homes.get("good").unwrap().list().unwrap();
    for i in 0..count {
        let who = samples.text();
        let title = samples.text();
        let text = format!("{who}\n\"{title}\" {}", title.repeat(samples.pick(40)));
        let id = samples.next();
        let from = [samples.next().to_be_bytes(), id.to_be_bytes()].concat().try_into().unwrap();
        let envelope = Envelope {
            id: format!("{id:016x}"),
            kind: "text".into(),
            body: Json::read(&json!({"text":text}).to_string()).unwrap().into_map(),
            at: now + i as i64,
            ack: samples.pick(2) == 0,
            fs: None,
        };
        let bytes = packet::wrap(&from, packet::Form::Clear, &envelope.write());
        let packet = packet::Packet::read(&bytes).unwrap();
        assert_eq!(packet.from, from);
        assert_eq!(packet.form, packet::Form::Clear);
        assert_eq!(Envelope::read(&packet.body).unwrap(), envelope);
        let call = outside::request(i as i64 + 1, "status", Some(Json::Map(envelope.body)));
        let outbound = computer.seal(&call).unwrap();
        let framed = outside::pair_tcp(&outbound).unwrap();
        assert_eq!(outside::pair_length(&framed[..4]) as usize, outbound.len());
        assert_eq!(phone.read(&framed[4..]).unwrap(), call);
        let response = outside::reply(i as i64 + 1, Ok(Json::from(title.as_str())));
        assert_eq!(computer.read(&phone.seal(&response).unwrap()).unwrap(), response);
        let home = good[samples.pick(good.len())].get("rec").unwrap();
        assert_eq!(HomeRecord::check(home, now, None, None).unwrap().to_json().sorted(), home.sorted());
        let address = hex(&from);
        let username = format!("maya{}", id % 10000);
        let link = signed::add_link(&username, Some(&address), None, None);
        let person = signed::add_link_read(&link).unwrap();
        assert_eq!(person.username, username);
        assert_eq!(person.key.as_deref(), Some(address.as_str()));
        circle(&mut samples, &title, &who);
        helper_replies(&mut samples, &text);
    }
}

#[test]
fn recorded_peers_exchange_messages() {
    for seed in [166, 1977, 9010] {
        exchanges(seed, 8);
    }
}

#[test]
#[ignore = "one minute of local message round trips"]
fn a_minute_of_local_exchanges() {
    let start = Instant::now();
    let mut seeds = Samples(166);
    let mut batches = 0;
    while start.elapsed() < Duration::from_secs(60) {
        let seed = seeds.next();
        eprintln!("batch {batches}, seed {seed}");
        exchanges(seed, 128);
        batches += 1;
    }
    eprintln!("{} local exchanges", batches * 128);
}
