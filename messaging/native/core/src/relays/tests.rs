//! What the app's Dart did before the core had its relays (vectors/relays_v1.json), done again: whole conversations with a
//! scripted relay, step by step. Then each rule that a recording does not show, in its own words.
use super::address::{Hosted, bare_host, canonical, host_of, hub, tidy};
use super::choice::{self, Measured, OFFICIAL, Reach, Relays, Shown, faster, for_links, is_behind, is_home, links, official, required, shared_hub};
use super::link::{Do, Join, Link, LinkMode, LinkPhase, News, Person, Sent, Trouble};
use super::visit::{Answer, Next, Visit, Why};
use super::wire::{self, Hello, How, Mark, Pass, RelayAt, RelayIs, RelayNo, RoomNo, Said};
use crate::crypto::{name_of, public_key, sign};
use crate::files::{hex, unhex};
use crate::json;
use crate::json::{Json, Map};
use crate::net::board::NotSent;
use crate::net::links::*;
use crate::net::tests::{Told, bytes as written, feed, shown, told};
use crate::running::tests::Device;
use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

static FILE: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../vectors/relays_v1.json")).unwrap());

fn list<'a>(from: &'a Json, key: &str) -> &'a [Json] {
    from.get(key).and_then(Json::list).unwrap_or_default()
}
fn text(from: &Json) -> &str {
    from.str().unwrap_or_else(|| panic!("a text, not {from}"))
}
fn bytes(from: &Json) -> Vec<u8> {
    unhex(text(from)).unwrap()
}
fn or_null(it: Option<impl Into<Json>>) -> Json {
    it.map_or(Json::Null, Into::into)
}

/// Half of anything, so that nothing is spread.
fn half(bytes: &mut [u8]) {
    bytes.fill(0);
    bytes[0] = 0x80;
}

const NOW: i64 = 1_790_000_000_000;

const ASKS_PASS: &str = "This relay asks for a pass phrase.";

fn trouble(why: &Trouble) -> String {
    match why {
        Trouble::Unreached => "The relay server could not be reached".into(),
        Trouble::Lost => "The connection to the relay server was lost".into(),
        Trouble::WrongRelay => "Another relay answered there, not the one this address names.".into(),
        Trouble::Refused(said) => format!("The relay server refused this app: {}", said.as_deref().unwrap_or("no reason given")),
        Trouble::Pass(_, said) => said.clone().unwrap_or(ASKS_PASS.into()),
        Trouble::StartedOver => "This account started over with new keys on another device.".into(),
    }
}

fn why_not(why: RelayNo) -> &'static str {
    match why {
        RelayNo::Full => "their relay, or yours, is holding too much for them already",
        RelayNo::Far => "their relay can't be reached from yours",
        RelayNo::Refused => "their relay would not take it",
        RelayNo::Home => "your relay didn't know where you live yet; it has been told, and it goes again",
        RelayNo::Busy => "you have sent a lot to other relays just now; it goes again in a while",
        RelayNo::Moved => "they started over with new keys",
        RelayNo::Other => "the relay server would not take it",
    }
}

const SILENT: &str = "the relay server did not answer";
/// What the Dart said to all that waited as a connection went.
const GONE: [&str; 6] =
    ["the connection was lost", "the way out changed", "made again after the app was away", "made again with a pass phrase", "stopped", "refused"];

/// One device in a conversation that was recorded.
struct Talk {
    link: Link,
    /// Or a core that has the link, and what it showed of it and of everyone there.
    core: Option<Device>,
    now_is: Option<LinkNow>,
    people: HashMap<String, LinkPerson>,
    key: Vec<u8>,
    now: i64,
    dialled: u32,
    /// The number of each connection that was opened, as the recording counts them.
    lines: Vec<u32>,
    /// What was asked, in order: a packet's number, a receipt's, or the name of an asking.
    asks: Vec<String>,
    /// Joins the app itself waits for, by room.
    joining: HashMap<String, usize>,
    caught: HashMap<String, u32>,
    probe: String,
    names: Vec<String>,
    rooms: Vec<String>,
    watched: Vec<String>,
    looks: Vec<String>,
    out: Vec<Json>,
}

impl Talk {
    fn new(talk: &Json) -> Self {
        let key = bytes(FILE.get("key").unwrap());
        let public = public_key(&key).unwrap();
        let mut link = Link::new(text(talk.get("url").unwrap()), &name_of(&public).unwrap(), &public, text(talk.get("device").unwrap()));
        link.dice = Some(half);
        link.first = list(talk, "first").iter().map(|it| text(it).into()).collect();
        link.pass = talk.get("pass").map(|it| text(it).into());
        link.places =
            talk.get("places").map(|it| it.map().unwrap().0.iter().map(|(name, at)| (name.clone(), at.int().unwrap())).collect()).unwrap_or_default();
        Self {
            link,
            core: None,
            now_is: None,
            people: HashMap::new(),
            key,
            now: NOW,
            dialled: 0,
            lines: Vec::new(),
            asks: Vec::new(),
            joining: HashMap::new(),
            caught: HashMap::new(),
            probe: String::new(),
            names: Vec::new(),
            rooms: Vec::new(),
            watched: Vec::new(),
            looks: Vec::new(),
            out: Vec::new(),
        }
    }

    /// The same in a core.
    fn in_core(talk: &Json) -> Self {
        let mut it = Self::new(talk);
        let places: Vec<_> = it.link.places.iter().map(|(name, at)| (name.clone(), at.to_string())).collect();
        let mut device = Device::new(places.iter().map(|(name, at)| (&**name, &**at)));
        device.now = NOW;
        let public = public_key(&it.key).unwrap();
        let (url, id, device_id) = (it.link.url.clone(), name_of(&public).unwrap(), text(talk.get("device").unwrap()));
        device.turn(|core| {
            link_make(core, LinkAbout { link: 1, url: &url, id: &id, key: &public, device: device_id, keeps: true, pace: None });
            core.net.links.one_mut(1).dice = Some(half);
            core.net.links.one_mut(1).first.clone_from(&it.link.first);
            if let Some(pass) = &it.link.pass {
                link_pass(core, 1, pass);
            }
        });
        device.feed(1, feed!(crate::net::links::links));
        device.feed(2, feed!(link_people));
        it.core = Some(device);
        it
    }

    fn line(&self, line: u32) -> Json {
        self.lines.iter().position(|it| *it == line).map_or(Json::Null, |at| Json::Int(at as i64))
    }

    fn ask(&self, name: &str) -> Json {
        Json::Int(self.asks.iter().rposition(|it| it == name).expect("something that was asked") as i64)
    }

    /// Does what the link wants done, and writes it down as the recording has it.
    fn take(&mut self) {
        loop {
            let todo = self.link.todo();
            if todo.is_empty() {
                return;
            }
            for one in todo {
                let said = match one {
                    Do::Dial(line) => {
                        self.dialled = line;
                        json!(["dial"])
                    }
                    Do::Say(line, Said::Words(words)) => self.said(line, words),
                    Do::Say(line, Said::Bytes(bytes)) => json!(["say", self.line(line), json!({"x": hex(&bytes)})]),
                    // The Dart let a dial it had no more use for succeed first.
                    Do::Close(line) if !self.lines.contains(&line) => continue,
                    Do::Close(line) => json!(["close", self.line(line)]),
                    Do::Sign(line, message) => {
                        self.link.signed(line, &sign(&self.key, &message).unwrap());
                        continue;
                    }
                    Do::Greeted => continue,
                    Do::State(state) => json!(["state", format!("{state:?}").to_lowercase()]),
                    Do::Presence => json!(["presence"]),
                    Do::Packet { from, device, bytes } => json!(["packet", from, or_null(device), hex(&bytes)]),
                    Do::Sent { number, to, how } => {
                        match how {
                            Sent::Taken { here: false, crossed: false, .. } => self.out.push(json!(["kept here", to])),
                            Sent::No(RelayNo::Home) => self.out.push(json!(["no home"])),
                            _ => {}
                        }
                        let how = match how {
                            Sent::Taken { here: true, .. } => "passed",
                            Sent::Taken { .. } => "held",
                            Sent::No(why) => why_not(why),
                            Sent::Unanswered => SILENT,
                            Sent::Lost => "lost",
                        };
                        json!(["sent", self.ask(&format!("packet {number}")), how])
                    }
                    Do::Room(room, news) => match self.news(room, news) {
                        Some(news) => news,
                        None => continue,
                    },
                    Do::Looked(room, members) => json!(["look", room, members]),
                    Do::Receipt(tag, kept) => json!(["receipt", self.ask(&format!("receipt {tag}")), kept]),
                    Do::There(name, there) => json!(["there", self.ask(&format!("there {name}")), there]),
                    Do::Directory(words) => json!(["directory", Json::read(&words).unwrap().to_string()]),
                    Do::Home(words) => json!(["home", Json::read(&words).unwrap().to_string()]),
                    Do::Moved { old, statement } => {
                        // Whether it holds is not the link's to say: a whole one does here.
                        if statement.get("so").is_some() {
                            self.link.moved(&old);
                        }
                        continue;
                    }
                    Do::Keep(name, at) => json!(["keep", name, at]),
                };
                self.out.push(said);
            }
        }
    }

    fn said(&self, line: u32, words: String) -> Json {
        let said = Json::read(&words).unwrap();
        if said.get("look").is_some() && !self.probe.is_empty() && text(said.get("look").unwrap()) == self.probe {
            return json!(["say", self.line(line), r#"{"look":"probe","token":"probe"}"#]);
        }
        let words = if self.probe.is_empty() { words } else { words.replace(&self.probe, "probe") };
        json!(["say", self.line(line), words])
    }

    /// Does what the core asks, and writes it down as the recording has it.
    fn take_from_core(&mut self) {
        while let Some(device) = self.core.as_mut().filter(|it| !it.asked.is_empty()) {
            for one in std::mem::take(&mut device.asked) {
                let said = match told(one.question, &one.given) {
                    Told::Dial(1, line, url) => {
                        assert_eq!(url, self.link.url);
                        self.dialled = line;
                        json!(["dial"])
                    }
                    Told::Say(1, line, words) => self.said(line, words),
                    Told::SayBytes(1, line, bytes) => json!(["say", self.line(line), json!({"x": hex(&bytes)})]),
                    Told::Close(1, line) if !self.lines.contains(&line) => continue,
                    Told::Close(1, line) => json!(["close", self.line(line)]),
                    Told::Sign(1, message) => {
                        let signature = sign(&self.key, &message).unwrap();
                        self.core.as_mut().unwrap().answer(one.ticket, Some(&written(signature)));
                        continue;
                    }
                    Told::Packet(1, from, device, bytes) => json!(["packet", from, or_null(device), hex(&bytes)]),
                    Told::LinkSent(number, how) => {
                        let why = |why| match why {
                            NotSent::Full => why_not(RelayNo::Full),
                            NotSent::Far => why_not(RelayNo::Far),
                            NotSent::Refused => why_not(RelayNo::Refused),
                            NotSent::NoHome => why_not(RelayNo::Home),
                            NotSent::Busy => why_not(RelayNo::Busy),
                            NotSent::StartedOver => why_not(RelayNo::Moved),
                            NotSent::NotTaken => why_not(RelayNo::Other),
                            NotSent::Silent => SILENT,
                            NotSent::Lost => "lost",
                            other => panic!("{other:?}"),
                        };
                        match how.why {
                            Some(NotSent::NotConnected) => json!(["cannot"]),
                            Some(no) => json!(["sent", i64::from(number), why(no)]),
                            None => json!(["sent", i64::from(number), if how.here { "passed" } else { "held" }]),
                        }
                    }
                    Told::Yes(number, yes) => json!([&*self.asks[number as usize], i64::from(number), yes]),
                    Told::Names(1, words) => json!(["directory", Json::read(&words).unwrap().to_string()]),
                    Told::News(1, room, news) => {
                        let one = news.who.first().cloned().unwrap_or_default();
                        let news = match news.what {
                            RoomWord::Joined => News::Joined(news.who),
                            RoomWord::Refused => News::Refused(news.why.unwrap()),
                            RoomWord::Unanswered => News::Unanswered,
                            RoomWord::Came => News::Came(one),
                            RoomWord::Went => News::Went(one),
                            RoomWord::CaughtUp => News::CaughtUp(news.tag),
                            RoomWord::Out => News::Out,
                            RoomWord::Gone => News::Gone { replaced: false },
                            RoomWord::Replaced => News::Gone { replaced: true },
                        };
                        let Some(news) = self.news(room, news) else { continue };
                        news
                    }
                    Told::Room(1, room, from, reaction, bytes) => json!([if reaction { "reaction" } else { "room" }, room, from, hex(&bytes)]),
                    Told::Looked(1, room, members) => json!(["look", room, members]),
                    other => panic!("{other:?}"),
                };
                self.out.push(said);
            }
        }
        for seen in std::mem::take(&mut self.core.as_mut().unwrap().seen) {
            if seen.watch == 1 {
                self.now_is = shown::<Vec<LinkNow>>(&seen).pop();
            } else {
                self.people.extend(shown::<Vec<LinkPerson>>(&seen).into_iter().map(|it| (it.id.clone(), it)));
            }
        }
    }

    /// Does a step by the calls of the core.
    fn step_in_core(&mut self, what: &[Json]) {
        let word = |at: usize| text(&what[at]);
        let number = |at: usize| what[at].int().unwrap();
        let flag = |at: usize| what[at].bool().unwrap();
        let ask = self.asks.len() as u32;
        let (line, dialled) = (what.get(1).and_then(Json::int).and_then(|at| self.lines.get(at as usize)).copied().unwrap_or_default(), self.dialled);
        let mut asks = None;
        let mut cannot = false;
        let device = self.core.as_mut().unwrap();
        device.now = self.now;
        match word(0) {
            "wait" => {
                let until = self.now + number(1);
                while let Some(at) = self.core.as_ref().unwrap().wake.filter(|at| *at <= until) {
                    let device = self.core.as_mut().unwrap();
                    device.now = at.max(device.now);
                    device.turn(|_| {});
                    self.take_from_core();
                }
                self.now = until;
            }
            "start" => device.turn(|core| link_start(core, 1)),
            "stop" => device.turn(|core| link_stop(core, 1)),
            "nudge" => device.turn(|core| link_nudge(core, 1, number(1))),
            "redial" => device.turn(|core| link_dial_again(core, 1)),
            "pass" => device.turn(|core| link_pass(core, 1, word(1))),
            "away" => device.turn(|core| link_away(core, 1, flag(1))),
            "mode" => device.turn(|core| link_mode(core, 1, LinkMode::named(word(1)).unwrap_or_default())),
            "push" => device.turn(|core| link_push(core, 1, (!what[1].is_null()).then(|| what[1].to_string()).as_deref())),
            "watch" => {
                let ids: Vec<String> = what[1].list().unwrap().iter().map(|it| text(it).into()).collect();
                self.watched.extend(ids.iter().cloned());
                device.turn(|core| link_watch(core, 1, ids));
            }
            "look" => {
                device.turn(|core| link_look(core, 1, word(1), word(2)));
                self.looks.extend((!self.looks.iter().any(|it| it == word(1))).then(|| word(1).into()));
                self.looks.sort();
            }
            "look many" => {
                (0..number(1)).for_each(|n| device.turn(|core| link_look(core, 1, &hex(&[n as u8; 16]), word(2))));
                device.asked.clear();
            }
            "unlook" => device.turn(|core| link_unlook(core, 1, word(1))),
            "directory" => drop(device.turn(|core| link_tell(core, 1, word(1)))),
            "join" => {
                let (is, says) = (|key| what[3].get(key).is_some(), |key| what[3].get(key).and_then(Json::str));
                let ro = what[3].get("ro").map(Json::to_string);
                let join =
                    LinkJoin { room: word(1), token: word(2), ro: ro.as_deref(), circle: says("claim"), recover: is("recover"), own: is("own") };
                device.turn(|core| link_join(core, 1, join));
                *self.joining.entry(word(1).into()).or_default() += 1;
                self.rooms.push(word(1).into());
            }
            "leave" => device.turn(|core| link_leave(core, 1, word(1))),
            "anchor" => device.turn(|core| link_anchor(core, 1, word(1), &what[2].to_string())),
            "forget" => device.turn(|core| link_room_afresh(core, 1, word(1))),
            "kept" => {
                let tag = self.caught.get(word(1)).copied().unwrap_or_default();
                device.turn(|core| link_room_kept(core, 1, word(1), tag));
            }
            "send" => {
                self.names.push(word(1).into());
                asks = Some("packet");
                device.turn(|core| link_send(core, 1, ask, word(1), &bytes(&what[2]), flag(3)));
            }
            "to room" => {
                let (how, to) = match number(1) {
                    2 => (RoomHow::Now, None),
                    3 => (RoomHow::Kept, None),
                    4 => (RoomHow::Reaction, None),
                    _ => (RoomHow::ToOne, Some(word(4))),
                };
                cannot = !device.turn(|core| link_room_send(core, 1, word(2), &bytes(&what[3]), how, to));
            }
            "keep in room" => {
                asks = Some("receipt");
                device.turn(|core| link_room_keep(core, 1, ask, word(1), &bytes(&what[2]), number(3)));
            }
            "alive" => {
                asks = Some("there");
                device.turn(|core| link_ask(core, 1, ask, number(1), flag(2)));
                let looks = |it: &crate::running::Asked| match told(it.question, &it.given) {
                    Told::Say(_, _, words) => Some(text(Json::read(&words)?.get("look")?).to_owned()),
                    _ => None,
                };
                self.probe = device.asked.iter().find_map(looks).unwrap_or(std::mem::take(&mut self.probe));
            }
            "open" => {
                self.lines.push(dialled);
                device.turn(|core| link_opened(core, 1, dialled, what.get(1).map(text)));
            }
            "refuse" => device.turn(|core| link_failed(core, 1, dialled, "nobody is there")),
            "words" => {
                let words = word(2).replace("probe", &self.probe);
                device.turn(|core| link_heard(core, 1, line, vec![LinkHeard { words: true, what: words.as_bytes() }]));
            }
            "bytes" => device.turn(|core| link_heard(core, 1, line, vec![LinkHeard { words: false, what: &bytes(&what[2]) }])),
            "end" => device.turn(|core| link_closed(core, 1, line, what[2].int().map(|code| code as u16))),
            other => panic!("{other} is no step"),
        }
        self.asks.extend(asks.map(str::to_owned));
        self.out.extend(cannot.then(|| json!(["cannot"])));
        self.take_from_core();
    }

    fn news(&mut self, room: String, news: News) -> Option<Json> {
        let waiting = |talk: &mut Self| talk.joining.remove(&room).is_some();
        Some(match news {
            News::Joined(members) => {
                waiting(self);
                json!(["news", room, json!(["in", members])])
            }
            News::Refused(why) => {
                // The Dart said so only to whoever waited for the join.
                let why = match why {
                    RoomNo::Full => "that room is full",
                    RoomNo::AdminsOnly => "only the circle's admins can join this call",
                    RoomNo::Other => "the room would not let this app in",
                };
                return waiting(self).then(|| json!(["not in", room, why]));
            }
            News::Unanswered => return waiting(self).then(|| json!(["not in", room, SILENT])),
            News::Came(id) => json!(["news", room, json!(["came", id])]),
            News::Went(id) => json!(["news", room, json!(["went", id])]),
            News::Packet { from, bytes } => json!(["room", room, from, hex(&bytes)]),
            News::Reaction { from, bytes } => json!(["reaction", room, from, hex(&bytes)]),
            News::CaughtUp(tag) => {
                self.caught.insert(room.clone(), tag);
                json!(["caught", room])
            }
            News::Out => json!(["news", room, json!(["out"])]),
            News::Gone { replaced } => {
                waiting(self);
                json!(["news", room, json!(["gone", replaced])])
            }
        })
    }

    fn step(&mut self, what: &[Json]) {
        if self.core.is_some() {
            return self.step_in_core(what);
        }
        let (now, link) = (self.now, &mut self.link);
        let word = |at: usize| text(&what[at]);
        let number = |at: usize| what[at].int().unwrap();
        let flag = |at: usize| what[at].bool().unwrap();
        let line = |lines: &[u32], at: usize| lines[what[at].int().unwrap() as usize];
        match word(0) {
            "start" => link.start(),
            "stop" => link.stop(),
            "wait" => {
                let until = now + number(1);
                while let Some(at) = self.link.wake().filter(|at| *at <= until) {
                    self.now = at.max(self.now);
                    self.link.woke(self.now);
                    self.take();
                }
                self.now = until;
            }
            "nudge" => link.nudge(now, number(1)),
            "redial" => link.dial_now(),
            "pass" => link.pass_is(word(1)),
            "away" => link.away_is(flag(1)),
            "mode" => link.mode_is(match word(1) {
                "away" => LinkMode::Away,
                "busy" => LinkMode::Busy,
                "invisible" => LinkMode::Invisible,
                _ => LinkMode::Online,
            }),
            "push" => link.push_is(Some(what[1].clone()).filter(|it| !it.is_null())),
            "watch" => {
                let ids: Vec<String> = what[1].list().unwrap().iter().map(|it| text(it).into()).collect();
                link.watch(&ids);
                self.watched.extend(ids);
            }
            "look" => {
                link.look(word(1), word(2));
                self.looks.extend((!self.looks.iter().any(|it| it == word(1))).then(|| word(1).into()));
                self.looks.sort();
            }
            "look many" => {
                (0..number(1)).for_each(|n| link.look(&hex(&[n as u8; 16]), word(2)));
                link.todo();
            }
            "unlook" => link.unlook(word(1)),
            "directory" => drop(link.tell(word(1))),
            "join" => {
                let is = |key| what[3].get(key).is_some();
                let circle = what[3].get("claim").map(|it| text(it).into());
                let ro = what[3].get("ro").map(|it| it.map().unwrap().clone());
                link.join(now, Join { room: word(1).into(), token: word(2).into(), ro, circle, recover: is("recover"), own: is("own") });
                *self.joining.entry(word(1).into()).or_default() += 1;
                self.rooms.push(word(1).into());
            }
            "leave" => link.leave(word(1)),
            "anchor" => link.anchor(word(1), what[2].map().unwrap()),
            "forget" => link.forget_place(word(1)),
            "kept" => link.room_kept(word(1), self.caught.get(word(1)).copied().unwrap_or_default()),
            "send" => {
                self.names.push(word(1).into());
                match link.send(now, word(1), &bytes(&what[2]), flag(3)) {
                    Some(number) => self.asks.push(format!("packet {number}")),
                    None => {
                        self.asks.push(String::new());
                        self.out.push(json!(["cannot"]));
                    }
                }
            }
            "to room" => {
                let how = match number(1) {
                    2 => How::Now,
                    3 => How::Kept,
                    4 => How::Reaction,
                    _ => How::To(word(4)),
                };
                if !link.send_room(word(2), &bytes(&what[3]), how) {
                    self.out.push(json!(["cannot"]));
                }
            }
            "keep in room" => {
                let tag = link.keep(now, word(1), &bytes(&what[2]), number(3));
                self.asks.push(tag.map(|tag| format!("receipt {tag}")).unwrap_or_default());
                if tag.is_none() {
                    self.out.push(json!(["receipt", self.asks.len() as i64 - 1, false]));
                }
            }
            "alive" => {
                let name = link.ask(now, number(1), flag(2));
                self.asks.push(name.as_ref().map(|name| format!("there {name}")).unwrap_or_default());
                match name {
                    Some(name) if name.len() == 32 => self.probe = name,
                    Some(_) => {}
                    None => self.out.push(json!(["there", self.asks.len() as i64 - 1, false])),
                }
            }
            "open" => {
                self.lines.push(self.dialled);
                link.opened(self.dialled, what.get(1).map(text));
            }
            "refuse" => link.closed(now, self.dialled, None),
            "words" => link.heard(now, line(&self.lines, 1), &Said::Words(word(2).replace("probe", &self.probe))),
            "bytes" => link.heard(now, line(&self.lines, 1), &Said::Bytes(bytes(&what[2]))),
            "end" => link.closed(now, line(&self.lines, 1), what[2].int().map(|code| code as u16)),
            other => panic!("{other} is no step"),
        }
        self.take();
    }

    /// Everything of the link that is asked by name, as the recording has it.
    fn facts(&self) -> BTreeMap<&'static str, Json> {
        let link = self.core.as_ref().map_or(&self.link, |it| it.core.net.links.link(1).unwrap());
        let sorted = |names: &[String]| {
            let mut names: Vec<_> = names.to_vec();
            names.sort();
            names.dedup();
            names
        };
        let names = sorted(&self.names.iter().chain(&self.watched).cloned().collect::<Vec<_>>());
        let who = |how: &dyn Fn(&Person) -> bool| Json::from(names.iter().filter(|id| link.person(id).is_some_and(how)).cloned().collect::<Vec<_>>());
        let map = |all: Vec<(String, Json)>| Json::Map(Map(all));
        let seen = names.iter().filter_map(|id| Some((id.clone(), Json::Int(link.person(id)?.seen)))).filter(|(_, at)| *at != Json::Int(0));
        let refused = names.iter().filter_map(|id| Some((id.clone(), why_not(link.person(id)?.refused?).into())));
        let rooms = sorted(&self.rooms);
        let (hello, welcome) = (&link.hello, &link.welcome);
        let takes = [hello.takes_reactions, hello.takes_admins_only, hello.takes_quiet, hello.takes_to_one, hello.hosted, hello.asks_pass];
        let pass = match link.trouble {
            Some(Trouble::Pass(Pass::Needed, _)) => Some("needed"),
            Some(Trouble::Pass(Pass::Wrong, _)) => Some("wrong"),
            Some(Trouble::Pass(Pass::Busy, _)) => Some("busy"),
            _ => None,
        };
        let at = welcome.rooms.as_deref().map(|at| if at.is_empty() { &*link.url } else { at });
        [
            ("problem", or_null(link.trouble.as_ref().map(trouble))),
            ("pass", or_null(pass)),
            ("in at", link.signed_in_at.into()),
            ("heard at", link.heard_at.into()),
            ("began", link.started_at.into()),
            ("held", welcome.held.into()),
            ("rooms at", or_null(at)),
            ("shared", (!welcome.rooms_away).into()),
            ("takes", takes.to_vec().into()),
            ("relay", or_null(hello.relay.as_ref().map(card))),
            ("helpers", welcome.helpers.clone().into()),
            ("ice", or_null(link.ice.clone())),
            ("here", who(&|it| it.here)),
            ("away", who(&|it| it.away)),
            ("busy", who(&|it| it.busy)),
            ("seen", map(seen.collect())),
            ("looking", map(self.looks.iter().filter_map(|room| Some((room.clone(), link.looked(room)?.to_vec().into()))).collect())),
            ("waiting", who(&|it| it.waiting)),
            ("crossed", who(&|it| it.crossed)),
            ("refused", map(refused.collect())),
            ("joined", rooms.iter().filter(|room| link.joins(room)).cloned().collect::<Vec<_>>().into()),
            ("confirms", rooms.iter().filter(|room| link.answers(room)).cloned().collect::<Vec<_>>().into()),
        ]
        .into()
    }
}

fn card(card: &RelayIs) -> Json {
    json!([&*card.id, or_null(card.url.clone()), or_null(card.via.clone()), card.talks])
}

/// What was done in a step, by its kind, each in order: things of different kinds came to the Dart by ways of their own.
fn by_kind(all: &[Json]) -> BTreeMap<&str, Vec<String>> {
    let mut kinds: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for one in all {
        let kind = text(&one.list().unwrap()[0]);
        kinds.entry(if matches!(kind, "say" | "dial" | "close") { "state" } else { kind }).or_default().push(one.to_string());
    }
    kinds
}

/// A step of the recording, with one word for all the Dart said to whoever waited as a connection went. It dialled twice
/// where one was let go while it was asked whether it was there.
fn recorded(step: &Json) -> Vec<Json> {
    let gone = |it: &Json| it.str().is_some_and(|it| GONE.contains(&it));
    let mut all = list(step, "out").to_vec();
    all.retain(|it| it.list().is_none_or(|it| text(&it[0]) != "not in" || !gone(&it[2])));
    all.dedup_by(|one, before| one == before && *one == json!(["dial"]));
    for one in &mut all {
        if let Json::List(it) = one
            && text(&it[0]) == "sent"
            && gone(&it[2])
        {
            it[2] = "lost".into();
        }
    }
    all
}

#[test]
fn whole_conversations_go_as_they_were_recorded() {
    conversations_go_as_they_were_recorded(false);
}

#[test]
fn and_so_they_do_in_a_core() {
    conversations_go_as_they_were_recorded(true);
}

fn conversations_go_as_they_were_recorded(in_core: bool) {
    let mut steps = 0;
    for talk in list(&FILE, "talks") {
        let title = text(talk.get("title").unwrap());
        let mut it = if in_core { Talk::in_core(talk) } else { Talk::new(talk) };
        let mut facts = it.facts();
        for (at, step) in list(talk, "steps").iter().enumerate() {
            let what = list(step, "do");
            it.out.clear();
            it.step(what);
            let place = || format!("{title}, step {at}: {}", step.get("do").unwrap());
            let mut expected = recorded(step);
            if let Some(device) = &it.core {
                // How it stands, who is there and what is kept it says by its feeds and as what a turn changed. Where people
                // live is for the core itself.
                let elsewhere = ["state", "presence", "keep", "home", "no home", "kept here"];
                for kept in expected.extract_if(.., |it| elsewhere.contains(&text(&it.list().unwrap()[0]))) {
                    if let [Json::Text(what), Json::Text(name), at] = kept.list().unwrap()
                        && what == "keep"
                    {
                        assert_eq!(device.kept(name), at.to_string(), "{}", place());
                    }
                }
                let link = device.core.net.links.link(1).unwrap();
                let now_is = it.now_is.as_ref().unwrap();
                assert_eq!((now_is.phase, now_is.signed_in_at), (link.state, link.signed_in_at), "{}", place());
                for id in link.people() {
                    let (had, is) = (it.people.get(id), link.person(id).unwrap());
                    let had = had.map(|it| (it.here, it.away, it.busy, it.seen, it.crossed, it.waiting, it.refused));
                    assert_eq!(
                        had.unwrap_or_default(),
                        (is.here, is.away, is.busy, is.seen, is.crossed, is.waiting, is.refused.map(crate::net::links::no)),
                        "{}",
                        place()
                    );
                }
            }
            assert_eq!(by_kind(&it.out), by_kind(&expected), "{}", place());
            for (name, fact) in &step.get("now").and_then(Json::map).cloned().unwrap_or_default().0 {
                *facts.get_mut(&**name).unwrap() = fact.clone();
            }
            let mut expected = facts.clone();
            // The Dart went on saying that a pass phrase was asked for once one was given, until it was taken.
            if expected["pass"].is_null() && expected["problem"] == Json::from(ASKS_PASS) {
                expected.insert("problem", Json::Null);
            }
            assert_eq!(it.facts(), expected, "{}", place());
            steps += 1;
        }
    }
    assert!(steps > 1700);
}

/// Each row of one of the recording's tables.
fn rows(name: &str) -> impl Iterator<Item = &'static [Json]> {
    let rows = list(&FILE, name);
    assert!(!rows.is_empty(), "{name}");
    rows.iter().map(|row| row.list().unwrap())
}

#[test]
fn addresses_are_read_as_they_were() {
    for row in rows("tidy") {
        assert_eq!(or_null(tidy(text(&row[0]))), row[1], "{}", row[0]);
    }
    for row in rows("hosts") {
        let address = text(&row[0]);
        let ours = official(address);
        let said = [
            host_of(address).into(),
            or_null(for_links(address)),
            or_null(ours.map(|it| it.code)),
            is_home(address).into(),
            shared_hub(address).into(),
        ];
        assert_eq!(said, row[1..], "{address}");
    }
}

#[test]
fn what_is_signed_and_shown_at_a_sign_in_is_as_it_was() {
    let hello = |bound| Hello { nonce: vec![1, 2], bound, ..Hello::default() };
    for row in rows("signed") {
        assert_eq!(hex(&hello(true).to_sign(text(&row[0]))), text(&row[1]));
    }
    assert_eq!(hello(false).to_sign("relay.test"), b"ghost-hub v1 \x01\x02");
    for row in rows("proofs") {
        let hello = Hello { nonce: bytes(&row[2]), asks_pass: true, salt: Some(text(&row[1]).into()), ..Hello::default() };
        assert_eq!(hello.pass(text(&row[0]), text(&row[3])).unwrap(), text(&row[4]));
    }
}

#[test]
fn what_a_relay_says_of_itself_is_read_as_it_was() {
    for row in rows("cards") {
        assert_eq!(or_null(RelayIs::read(&row[0]).as_ref().map(card)), row[1], "{}", row[0]);
    }
    for row in rows("places") {
        let place = RelayAt::read(&row[0]).map(|it| json!([it.city, it.lat, it.lon]));
        let number = |it: &Json| it.real().map_or(it.clone(), Json::Real);
        let expected = row[1].list().map(|it| Json::List(it.iter().map(number).collect()));
        assert_eq!(or_null(place), or_null(expected), "{}", row[0]);
    }
    for row in rows("marks") {
        let mark = Mark::of(text(&row[0]), text(&row[1]), row[2].str()).unwrap();
        assert_eq!([mark.room.into(), mark.token.into(), or_null(mark.base)], row[3..]);
    }
}

#[test]
fn uplinks_own_relays_are_as_they_were() {
    let official = OFFICIAL.iter().map(|it| json!([it.code, it.city, it.country, it.lat, it.lon, it.hub(), it.mesh()]).to_string());
    assert!(official.eq(rows("official").map(|row| Json::List(row.to_vec()).to_string())));
    for row in rows("meshes") {
        let mut found = Map::default();
        links(&row[0].to_string()).into_iter().for_each(|it| found.set(it.to, json!([it.up, or_null(it.ms)])));
        assert_eq!(Json::Map(found), row[1]);
    }
}

#[test]
fn a_nearer_relay_is_chosen_as_it_was() {
    for row in rows("faster") {
        let reach: HashMap<_, _> = row[1]
            .map()
            .unwrap()
            .0
            .iter()
            .map(|(code, it)| (&**code, it.list().unwrap()))
            .map(|(code, it)| {
                let links = vec![choice::Link { to: "sea", up: it[2].bool().unwrap(), ms: it[3].int() }];
                (code, Reach { up: it[0].bool().unwrap(), ms: it[1].int(), links, ..Reach::default() })
            })
            .collect();
        assert_eq!(or_null(faster(text(&row[0]), |it| reach.get(it.code)).map(|it| it.code)), row[2]);
    }
}

#[test]
fn the_relays_that_were_added_and_the_least_version_are_read_as_they_were() {
    for row in rows("lists") {
        assert_eq!(Json::from(choice::read_added(text(&row[0]))), row[1]);
    }
    for row in rows("versions") {
        let least = row[0].str().zip(row[1].str()).and_then(|(least, offered)| required(least, offered));
        assert_eq!([or_null(least), least.is_some_and(|least| is_behind(text(&row[2]), least)).into()], row[3..], "{row:?}");
    }
}

fn over(why: Why, whois: bool) -> String {
    match why {
        Why::Unreached if whois => "That relay couldn't be reached.".into(),
        Why::Unreached => "Couldn't connect: No.".into(),
        Why::NoRelay => "A server answered there, but not as an Uplink relay.".into(),
        Why::WrongRelay => trouble(&Trouble::WrongRelay),
        Why::Full => "This relay takes only a few connections from one device at a time, and this device has them. \
                      Close Uplink elsewhere on this device, or try again in a moment."
            .into(),
        Why::Refused => "That relay refused this app.".into(),
        Why::Closed => "That relay closed the connection.".into(),
        Why::Silent => "That relay didn't answer.".into(),
        Why::Unknown(said) => said.unwrap_or_else(|| "That relay couldn't say.".into()),
    }
}

#[test]
fn a_short_talk_with_a_relay_goes_as_it_was_recorded() {
    let key = bytes(FILE.get("stranger").unwrap());
    for row in list(&FILE, "visits") {
        let (address, who) = (text(row.get("url").unwrap()), row.get("who").map(text));
        let mut visit = who.map_or_else(|| Visit::check(address), |who| Visit::whois(address, who, &key));
        if list(row, "relay").first() != Some(&"refuse".into()) {
            visit.opened();
        }
        let (mut said, mut end) = (Vec::new(), None);
        for one in list(row, "relay") {
            let next = match one.str() {
                Some("end" | "refuse") => Some(Next::Done(Err(visit.over(false)))),
                Some(words) => visit.heard(&Said::Words(words.into())),
                None => visit.heard(&Said::Bytes(bytes(&one.list().unwrap()[0]))),
            };
            match next {
                Some(Next::Say(Said::Words(words))) => said.push(Json::from(words)),
                Some(Next::Say(other)) => panic!("{other:?} is no words"),
                Some(Next::Done(answer)) => {
                    end = Some(answer);
                    break;
                }
                None => {}
            }
        }
        let end = match end.unwrap_or_else(|| Err(visit.over(true))) {
            Ok(Answer::Relay(hello)) => {
                let place = hello.place.map(|it| json!([it.city, it.lat, it.lon]));
                json!({"relay": or_null(hello.relay.as_ref().map(card)), "hosted": hello.hosted, "pass": hello.asks_pass, "place": or_null(place)})
                    .to_string()
            }
            Ok(Answer::Found(None)) => "nobody".into(),
            Ok(Answer::Found(Some(it))) => json!({"id": it.id, "key": it.key, "home": it.home.unwrap(), "talks": it.talks}).to_string(),
            Err(why) => over(why, who.is_some()),
        };
        let expected = row.get("end").unwrap();
        assert_eq!((said, end), (list(row, "said").to_vec(), expected.str().map_or_else(|| expected.to_string(), str::to_owned)), "{row}");
    }
}

// The rules, in their own words.

const URL: &str = "wss://relay.test/hub";
const ANA: &str = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";
const ROOM: &str = "c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1";
const TOKEN: &str = "2222222222222222222222222222222222222222222222222222222222222222";

fn words(it: &str) -> Said {
    Said::Words(it.into())
}

fn hello() -> String {
    format!(r#"{{"hello":"{}"}}"#, "ab".repeat(32))
}

/// All that is queued, but for what the state is.
fn done(link: &mut Link) -> Vec<Do> {
    link.todo().into_iter().filter(|it| !matches!(it, Do::State(_) | Do::Presence)).collect()
}

/// What is said to the relay, as text.
fn said(link: &mut Link) -> Vec<String> {
    let said = |it| if let Do::Say(_, Said::Words(words)) = it { Some(words) } else { None };
    link.todo().into_iter().filter_map(said).collect()
}

fn link() -> Link {
    let mut link = Link::new(URL, "0123456789abcdef0123456789abcdef", b"key", "d1");
    link.dice = Some(half);
    link
}

/// Signs in on the connection with this number, after what `ok` says.
fn sign_in(link: &mut Link, line: u32, ok: &str) {
    link.opened(line, None);
    link.heard(NOW, line, &words(&hello()));
    link.signed(line, b"signed");
    link.heard(NOW, line, &words(ok));
}

/// A link that is up, on its first connection, with a relay that says when a room's packets end.
fn up() -> Link {
    let mut link = link();
    link.start();
    sign_in(&mut link, 1, r#"{"ok":true,"shared":true}"#);
    link.todo();
    link
}

fn in_room(own: bool) -> Link {
    let mut link = up();
    link.join(NOW, Join { room: ROOM.into(), token: TOKEN.into(), own, ..Join::default() });
    link.todo();
    link
}

/// A packet in the room, which may be one it kept or a new one that came between; and the end of what it kept for the join with this number.
fn room_packet(kind: u8) -> Said {
    Said::Bytes([&[kind][..], &unhex(ROOM).unwrap(), &unhex(ANA).unwrap(), b"hi"].concat())
}
fn room_end(tag: u8) -> Said {
    Said::Bytes([&[10][..], &unhex(ROOM).unwrap(), &[0, 0, 0, tag]].concat())
}

#[test]
fn where_people_live_is_said_before_the_route_counts_as_up() {
    let mut link = link();
    link.first = vec![r#"{"dir":"home","rec":1}"#.into()];
    link.watch(&[ANA.into()]);
    link.start();
    sign_in(&mut link, 1, r#"{"ok":true}"#);
    let all = link.todo();
    let at = |what: &Do| all.iter().position(|it| it == what).unwrap();
    let home = at(&Do::Say(1, words(r#"{"dir":"home","rec":1}"#)));
    let up = at(&Do::State(LinkPhase::Up));
    assert!(home < up && up < at(&Do::Say(1, words(&format!(r#"{{"watch":["{ANA}"]}}"#)))));
}

#[test]
fn nothing_goes_or_counts_before_the_sign_in() {
    let mut link = link();
    link.start();
    link.opened(1, None);
    link.heard(NOW, 1, &words(r#"{"ok":true}"#));
    link.heard(NOW, 1, &room_packet(1));
    assert!(link.state == LinkPhase::Connecting && link.send(NOW, ANA, b"hi", false).is_none() && !link.tell("{}"));
    link.heard(NOW, 1, &words(&hello()));
    link.heard(NOW, 1, &words(r#"{"ok":true}"#));
    assert_eq!(link.state, LinkPhase::Connecting);
    assert!(!link.todo().iter().any(|it| matches!(it, Do::Packet { .. })));
    // And a second hello on the same connection is not signed again.
    link.heard(NOW, 1, &words(&hello()));
    assert_eq!(link.todo(), []);
}

#[test]
fn a_dial_that_fails_is_made_again_later_and_later() {
    let mut link = link();
    let (mut now, mut waits) = (NOW, Vec::new());
    link.start();
    for line in 1..=7 {
        link.closed(now, line, None);
        let at = link.wake().unwrap();
        waits.push(at - now);
        now = at;
        link.woke(now);
        assert_eq!(link.todo().last(), Some(&Do::Dial(line + 1)));
    }
    assert_eq!(waits, [3_000, 6_000, 12_000, 24_000, 30_000, 30_000, 30_000]);
    assert_eq!(link.trouble, Some(Trouble::Unreached));
    // As the app comes back, or once it was signed in, it begins with the short wait again.
    link.nudge(now, 0);
    link.closed(now, 9, None);
    assert_eq!(link.wake(), Some(now + 3_000));
    link.dial_now();
    sign_in(&mut link, 10, r#"{"ok":true}"#);
    link.closed(now, 10, None);
    assert_eq!((link.wake(), link.trouble.clone()), (Some(now + 3_000), Some(Trouble::Lost)));
}

#[test]
fn waits_are_spread_by_a_tenth() {
    for (dice, wait) in [((|it| it.fill(0)) as fn(&mut [u8]), 2_700), (|it| it.fill(255), 3_300)] {
        let mut link = link();
        link.dice = Some(dice);
        link.start();
        link.closed(NOW, 1, None);
        assert_eq!(link.wake(), Some(NOW + wait));
    }
}

#[test]
fn rooms_that_moved_and_a_second_run_of_the_app_are_told_by_the_code() {
    for (dice, wait) in [((|it| it.fill(0)) as fn(&mut [u8]), 100), (|it| it.fill(255), 599)] {
        let mut link = in_room(false);
        link.dice = Some(dice);
        link.closed(NOW, 1, Some(4012));
        assert_eq!(link.wake(), Some(NOW + wait));
        assert!(link.todo().contains(&Do::Room(ROOM.into(), News::Gone { replaced: false })));
    }
    let mut link = in_room(false);
    link.closed(NOW, 1, Some(4409));
    assert_eq!(link.wake(), Some(NOW + 3_000));
    assert!(link.todo().contains(&Do::Room(ROOM.into(), News::Gone { replaced: true })));
}

#[test]
fn a_dial_that_is_given_up_leaves_no_second_connection() {
    let mut link = link();
    link.start();
    link.dial_now();
    assert_eq!(done(&mut link), [Do::Dial(1), Do::Close(1), Do::Dial(2)]);
    link.opened(1, None);
    link.closed(NOW, 1, None);
    assert_eq!(done(&mut link), [Do::Close(1)]);
    link.stop();
    link.opened(2, None);
    assert_eq!(done(&mut link), [Do::Close(2), Do::Close(2)]);
    assert_eq!(link.wake(), None);
    // A room that waits for the first connection goes on waiting, until the link is stopped.
    link.join(NOW, Join { room: ROOM.into(), token: TOKEN.into(), ..Join::default() });
    link.start();
    link.dial_now();
    assert_eq!(done(&mut link), [Do::Dial(3), Do::Close(3), Do::Dial(4)]);
    link.stop();
    assert_eq!(done(&mut link), [Do::Close(4), Do::Room(ROOM.into(), News::Gone { replaced: false })]);
}

#[test]
fn a_connection_that_died_while_the_app_was_away_is_made_again() {
    let mut link = up();
    link.nudge(NOW, 44_999);
    assert_eq!(link.todo(), []);
    link.nudge(NOW, 45_000);
    link.nudge(NOW, 45_000);
    assert_eq!(said(&mut link), [r#"{"ping":1}"#]);
    link.heard(NOW + 10, 1, &words(r#"{"pong":1}"#));
    assert_eq!((link.wake(), link.state), (None, LinkPhase::Up));
    link.nudge(NOW, 45_000);
    link.woke(NOW + 2_999);
    assert_eq!(link.state, LinkPhase::Up);
    link.woke(NOW + 3_000);
    assert_eq!(done(&mut link).last(), Some(&Do::Dial(2)));
    // One that is still signing in is let be.
    link.opened(2, None);
    link.nudge(NOW, 0);
    assert_eq!(link.todo(), []);
    // One that waits to dial again does so as the app comes back, however short it was away.
    link.closed(NOW, 2, None);
    link.nudge(NOW, 0);
    assert_eq!(link.todo().last(), Some(&Do::Dial(3)));
}

#[test]
fn packets_on_their_way_on_a_connection_that_was_let_go_are_still_taken() {
    let mut link = in_room(false);
    link.dial_now();
    link.todo();
    let packet = Said::Bytes([&[1][..], &unhex(ANA).unwrap(), b"hi"].concat());
    link.heard(NOW, 1, &packet);
    assert_eq!(link.todo(), [Do::Packet { from: ANA.into(), device: None, bytes: b"hi".into() }]);
    // Words are of a connection that is no more, and nothing comes once it ended.
    link.heard(NOW, 1, &words(&format!(r#"{{"room":"{ROOM}","out":"x"}}"#)));
    link.closed(NOW, 1, None);
    link.heard(NOW, 1, &packet);
    assert!(link.todo().is_empty() && link.joins(ROOM));
}

#[test]
fn a_pass_phrase_that_is_wrong_is_not_tried_again() {
    let refused = |pass: &str| {
        let mut link = link();
        link.pass = Some("wrong".into());
        link.start();
        sign_in(&mut link, 1, pass);
        link.todo();
        link
    };
    for pass in ["needed", "wrong"] {
        let mut link = refused(&format!(r#"{{"ok":false,"err":"pass","pass":"{pass}"}}"#));
        assert_eq!((link.wake(), link.state), (None, LinkPhase::Down));
        link.nudge(NOW, 60_000);
        link.dial_now();
        assert_eq!(link.todo(), []);
        link.pass_is("right");
        assert_eq!(link.todo().last(), Some(&Do::Dial(2)));
    }
    // After too many it waits as long as the relay says, within reason; and goes on trying when that dial fails.
    for (wait, seconds) in [("", 600), (r#","wait":0"#, 600), (r#","wait":5"#, 60), (r#","wait":90"#, 90), (r#","wait":99999999"#, 3600)] {
        let mut link = refused(&format!(r#"{{"ok":false,"pass":"busy"{wait}}}"#));
        assert_eq!(link.wake(), Some(NOW + seconds * 1000));
        link.woke(NOW + seconds * 1000);
        assert_eq!(link.todo().last(), Some(&Do::Dial(2)));
        link.closed(NOW, 2, None);
        assert!(link.wake().is_some());
    }
}

#[test]
fn a_relay_in_an_app_must_prove_that_it_is_the_one_its_address_names() {
    let (key, node) = ([9; 32], "5e".repeat(32));
    let public = public_key(&key).unwrap();
    let relay = name_of(&public).unwrap();
    let greeting = |host: &str| {
        let proof = sign(&key, &[b"ghost-hub relay v1 ", &[0xab; 32][..], host.as_bytes()].concat()).unwrap();
        let (public, proof) = (crate::text::base64::encode(&public), crate::text::base64::encode(&proof));
        json!({"hello": "ab".repeat(32), "relay": json!({"id": &*relay, "key": public}), "relaySig": proof})
    };
    for (host, found_on, is_it) in [(&*node, Some(&*node), true), (&relay, Some(&node), false), (&node, None, false), (&relay, None, true)] {
        let mut link = link();
        link.url = format!("ghost-relay://{relay}");
        link.start();
        link.opened(1, found_on);
        link.heard(NOW, 1, &greeting(host).into());
        assert_eq!(link.todo().iter().any(|it| matches!(it, Do::Sign(..))), is_it);
        assert_eq!(link.trouble == Some(Trouble::WrongRelay), !is_it);
    }
}

#[test]
fn a_place_moves_on_once_all_that_came_is_written_down() {
    let mut link = in_room(false);
    let answer = |count: i64| words(&format!(r#"{{"room":"{ROOM}","ok":true,"replay":1,"at":50000,"count":{count}}}"#));
    link.heard(NOW, 1, &answer(1));
    link.heard(NOW, 1, &room_end(1));
    assert!(!link.todo().contains(&Do::Room(ROOM.into(), News::CaughtUp(1))), "one is still to come");
    link.heard(NOW, 1, &room_packet(2));
    link.heard(NOW, 1, &room_packet(2));
    link.heard(NOW, 1, &room_end(2));
    assert!(!link.todo().contains(&Do::Room(ROOM.into(), News::CaughtUp(1))), "that is of another join");
    link.heard(NOW, 1, &room_end(1));
    assert_eq!(link.todo(), [Do::Room(ROOM.into(), News::CaughtUp(1))]);
    link.room_kept(ROOM, 2);
    assert!(link.todo().is_empty() && link.places.is_empty());
    link.room_kept(ROOM, 1);
    let name = format!("hub_room_at|{URL}|{ROOM}");
    assert_eq!(link.todo(), [Do::Keep(name.clone(), 50_000)]);
    // The next join asks for a little more than that, and one after the place is forgotten for all.
    link.join(NOW, Join { room: ROOM.into(), token: TOKEN.into(), ..Join::default() });
    assert_eq!(said(&mut link), [format!(r#"{{"join":"{ROOM}","token":"{TOKEN}","after":45000,"replay":2}}"#)]);
    link.forget_place(ROOM);
    assert_eq!(link.todo(), [Do::Keep(name, 0)]);
    link.join(NOW, Join { room: ROOM.into(), token: TOKEN.into(), recover: true, ..Join::default() });
    assert_eq!(said(&mut link), [format!(r#"{{"join":"{ROOM}","token":"{TOKEN}","after":0,"replay":3,"recover":true}}"#)]);
    // A time as early as can be is no trouble, and a count of less than nothing never comes to its end.
    link.heard(NOW, 1, &words(&format!(r#"{{"room":"{ROOM}","ok":true,"replay":3,"at":{},"count":0}}"#, i64::MIN)));
    link.heard(NOW, 1, &room_end(3));
    link.room_kept(ROOM, 3);
    link.join(NOW, Join { room: ROOM.into(), token: TOKEN.into(), ..Join::default() });
    assert_eq!(said(&mut link), [format!(r#"{{"join":"{ROOM}","token":"{TOKEN}","after":0,"replay":4}}"#)]);
    link.heard(NOW, 1, &words(&format!(r#"{{"room":"{ROOM}","ok":true,"replay":4,"at":60000,"count":-1}}"#)));
    link.heard(NOW, 1, &room_packet(2));
    link.heard(NOW, 1, &room_end(4));
    assert!(!link.todo().iter().any(|it| matches!(it, Do::Room(_, News::CaughtUp(_)))));
}

#[test]
fn a_room_stays_or_goes_by_what_the_relay_says() {
    let hear = |said: &str| {
        let mut link = in_room(false);
        link.heard(NOW, 1, &words(&said.replace("ROOM", ROOM)));
        (link.joins(ROOM), link.todo())
    };
    let news = |news| vec![Do::Room(ROOM.into(), news)];
    assert_eq!(hear(r#"{"room":"ROOM","ok":false,"err":"full"}"#), (false, news(News::Refused(RoomNo::Full))));
    assert_eq!(hear(r#"{"room":"ROOM","ok":false,"err":"full","retry":true}"#), (true, news(News::Refused(RoomNo::Full))));
    assert_eq!(hear(r#"{"room":"ROOM","ok":false,"replay":7}"#), (true, vec![]), "the answer to an older join");
    assert_eq!(hear(r#"{"room":"ROOM","out":"admins"}"#), (false, news(News::Out)));
    assert_eq!(hear(r#"{"room":"d1d1","came":"x"}"#), (true, vec![]), "no room of ours");
    // One without an answer is joined again on the next connection.
    let mut link = in_room(false);
    link.join(NOW + 5_000, Join { room: ROOM.into(), token: TOKEN.into(), ..Join::default() });
    link.todo();
    link.woke(NOW + 12_999);
    assert_eq!(link.todo(), [], "it waits for the last join alone");
    link.woke(NOW + 13_000);
    assert_eq!((link.todo(), link.joins(ROOM)), (news(News::Unanswered), true));
    // And one that was left has nothing more to say.
    link.join(NOW, Join { room: ROOM.into(), token: TOKEN.into(), ..Join::default() });
    link.leave(ROOM);
    assert_eq!((link.wake(), said(&mut link).last().unwrap().as_str()), (None, &*format!(r#"{{"leave":"{ROOM}"}}"#)));
}

#[test]
fn what_is_waited_for_is_answered_once() {
    let mut link = up();
    let here = Sent::Taken { here: true, crossed: false, waiting: false };
    let sent = |number, how| Do::Sent { number, to: ANA.into(), how };
    let packet = |link: &mut Link| {
        let number = link.send(NOW, ANA, b"hi", true).unwrap();
        link.todo();
        number
    };
    let one = packet(&mut link);
    link.heard(NOW, 1, &words(r#"{"ack":1,"here":true}"#));
    link.heard(NOW, 1, &words(r#"{"nak":1,"err":"full"}"#));
    assert_eq!(link.todo(), [sent(one, here)]);
    let two = packet(&mut link);
    link.woke(NOW + 7_999);
    assert_eq!(link.todo(), []);
    link.woke(NOW + 8_000);
    assert_eq!(link.todo(), [sent(two, Sent::Unanswered)]);
    let three = packet(&mut link);
    link.closed(NOW, 1, None);
    assert!(link.todo().contains(&sent(three, Sent::Lost)));
    assert_eq!(link.wake(), Some(NOW + 3_000), "only the next dial");
}

#[test]
fn someone_who_started_over_is_known_once_the_statement_holds() {
    let mut link = up();
    link.send(NOW, ANA, b"hi", false).unwrap();
    link.todo();
    link.heard(NOW, 1, &words(&format!(r#"{{"moved":"{ANA}","move":{{"v":1}}}}"#)));
    assert_eq!(link.todo(), [Do::Moved { old: ANA.into(), statement: json!({"v": 1}) }]);
    assert_eq!(link.person(ANA).unwrap().refused, None);
    link.moved(ANA);
    assert_eq!(link.person(ANA).unwrap().refused, Some(RelayNo::Moved));
    // Of this account itself, it tries on until that is so, and then no more.
    let mut link = link_refused();
    let old = "0123456789abcdef0123456789abcdef";
    assert_eq!(link.todo().last(), Some(&Do::Moved { old: old.into(), statement: json!({"v": 1}) }));
    assert!(link.wake().is_some());
    link.moved(old);
    assert_eq!((link.wake(), link.trouble.clone()), (None, Some(Trouble::StartedOver)));
}

fn link_refused() -> Link {
    let mut link = link();
    link.start();
    sign_in(&mut link, 1, r#"{"ok":false,"err":"moved","move":{"v":1}}"#);
    link
}

#[test]
fn a_relay_tells_who_is_there_only_of_those_who_were_asked_about() {
    let mut link = up();
    link.send(NOW, ANA, b"hi", false).unwrap();
    for said in [format!(r#"{{"came":"{ANA}"}}"#), format!(r#"{{"here":["{ANA}","x"],"busy":["{ANA}"]}}"#), r#"{"came":"x"}"#.into()] {
        link.heard(NOW, 1, &words(&said));
    }
    assert!(!link.person(ANA).unwrap().here && !link.watches(ANA) && link.person("x").is_none());
    link.watch(&[ANA.into()]);
    link.heard(NOW, 1, &words(&format!(r#"{{"came":"{ANA}"}}"#)));
    assert!(link.person(ANA).unwrap().here && link.watches(ANA));
    // When they last used the app is said as they put it away, not as they take it up again.
    link.heard(NOW, 1, &words(&format!(r#"{{"away":"{ANA}","is":true,"at":500}}"#)));
    link.heard(NOW, 1, &words(&format!(r#"{{"away":"{ANA}","is":false,"at":900}}"#)));
    assert_eq!(link.person(ANA).map(|it| (it.here, it.away, it.seen)), Some((true, false, 500)));
    link.closed(NOW, 1, None);
    assert!(!link.person(ANA).unwrap().here);
}

#[test]
fn nothing_is_said_on_a_connection_that_is_not_signed_in_yet() {
    let mut link = link();
    link.push_is(Some(json!({"kind": "fcm"})));
    link.start();
    link.opened(1, None);
    link.push_is(Some(json!({"kind": "none"})));
    link.push_is(None);
    link.away_is(true);
    link.mode_is(LinkMode::Busy);
    link.watch(&[ANA.into()]);
    link.look(ROOM, TOKEN);
    link.join(NOW, Join { room: ROOM.into(), token: TOKEN.into(), ..Join::default() });
    link.leave(ROOM);
    link.unlook(ROOM);
    assert!(link.ask(NOW, 100, true).is_none() && link.keep(NOW, ROOM, b"hi", 100).is_none());
    assert_eq!(said(&mut link), Vec::<String>::new());
}

#[test]
fn a_refusal_is_told_in_the_relays_words_but_not_at_any_length() {
    let mut link = link();
    link.start();
    sign_in(&mut link, 1, &format!(r#"{{"ok":false,"err":"{}"}}"#, "no ".repeat(500)));
    assert_eq!(link.trouble, Some(Trouble::Refused(Some("no ".repeat(500)[..200].into()))));
    assert_eq!(link.wake(), Some(NOW + 3_000));
}

#[test]
fn a_directory_answer_goes_on_as_it_was_said() {
    let mut link = up();
    for (kind, home) in [("whois", false), ("home", true), ("home?", true), ("later", false)] {
        let answer = format!(r#"{{ "x" : [1.0, 2e3],"dir":"{kind}", "é":"\u00e9" , "x":2}}"#);
        link.heard(NOW, 1, &words(&answer));
        assert_eq!(link.todo(), [if home { Do::Home(answer) } else { Do::Directory(answer) }]);
    }
    let error = r#"{"dir":"err","about":"home?"}"#;
    link.heard(NOW, 1, &words(error));
    assert_eq!(link.todo(), [Do::Home(error.into())]);
}

#[test]
fn a_message_is_told_by_the_first_key_that_is_there() {
    let kind = |words: &str, signed_in| match wire::read(words, signed_in) {
        Some(it) => format!("{it:?}").split(['(', ' ', '{']).next().unwrap().to_owned(),
        None => "none".into(),
    };
    let mut all: Vec<(&str, String)> = vec![
        ("Receipt", r#""receipt":1"#.into()),
        ("Pong", r#""pong":1"#.into()),
        ("Directory", r#""dir":"whois""#.into()),
        ("Moved", r#""moved":"a","move":{}"#.into()),
        ("Took", r#""ack":1"#.into()),
        ("TookNot", r#""nak":1"#.into()),
        ("Room", r#""room":"r","look":[]"#.into()),
        ("Here", r#""here":[]"#.into()),
        ("Came", r#""came":"a""#.into()),
        ("Went", r#""went":"a""#.into()),
        ("Away", r#""away":"a""#.into()),
        ("Busy", r#""busy":"a""#.into()),
    ];
    while !all.is_empty() {
        // Those that come later are written first.
        let words = format!("{{{}}}", all.iter().rev().map(|(_, it)| &**it).collect::<Vec<_>>().join(","));
        assert_eq!(kind(&words, true), all[0].0);
        all.remove(0);
    }
    assert_eq!(kind(&hello(), false), "Hello");
    assert_eq!(kind(r#"{"ok":true,"receipt":1}"#, false), "Welcome");
    assert_eq!(kind(r#"{"hello":"","ok":true,"receipt":1}"#, true), "Receipt");
}

#[test]
fn a_packet_that_is_too_long_is_not_sent() {
    let long = vec![7; 64 << 10];
    let mut link = in_room(false);
    assert!(link.send(NOW, ANA, &long, false).is_some());
    assert!(link.send(NOW, ANA, &vec![7; long.len() + 32], false).is_none());
    assert!(link.send(NOW, "not a name", b"hi", false).is_none());
    assert!(link.send_room(ROOM, &long, How::Now) && !link.send_room(ROOM, &vec![7; long.len() + 32], How::Now));
    assert!(!link.send_room(ANA, b"hi", How::Now), "a room it is not in");
}

#[test]
fn an_address_of_a_relay_has_an_end() {
    let hosted = |via: usize| format!("ghost-relay://{ANA}?via=wss%3A%2F%2F{}.test%2Fhub", "r".repeat(via));
    assert_eq!(Hosted::read(&hosted(185)).unwrap().via.unwrap().len(), 200);
    assert_eq!(Hosted::read(&hosted(186)), None);
    let long = |more: usize| format!("ghost-relay://{ANA}?{}", "x".repeat(more));
    assert!(Hosted::read(&long(353)).is_some() && Hosted::read(&long(354)).is_none());
}

#[test]
fn an_address_that_could_be_two_is_none() {
    for place in ["r.test:080", "r.test:+80", "r.test:65536", "r~.test", "relay.7", "10.1", "1.2.3.256", "me@r.test", "[::1", "[::g]"] {
        let address = format!("wss://{place}/hub");
        assert_eq!(
            (tidy(&address), canonical(&address), bare_host(&address), host_of(&address)),
            (None, None, String::new(), String::new()),
            "{place}"
        );
        assert_eq!(Hosted::read(&format!("ghost-relay://{ANA}?via={address}")), None, "{place}");
    }
    for path in ["/../hub", "/./hub", "/a@b/hub", "/<a>/hub", "/a|b/hub"] {
        assert_eq!((tidy(&format!("r.test{path}")), canonical(&format!("wss://r.test{path}"))), (None, None), "{path}");
    }
    assert_eq!(tidy(&format!("{}.test", "r".repeat(200))), None);
    // One that is only named so has no hub.
    assert_eq!((canonical("wss://hub"), hub("wss://hub")), (Some("wss://hub".into()), None));
    assert_eq!(Hosted::read(&format!("ghost-relay://{ANA}?via=wss://hub")), None);
}

#[test]
fn a_name_is_found_with_the_key_it_is_made_from() {
    let key = public_key(&[9; 32]).unwrap();
    let ask = |id: &str| {
        let mut visit = Visit::whois(URL, "maya", &[5; 32]);
        visit.opened();
        assert!(matches!(visit.heard(&words(&hello())), Some(Next::Say(_))));
        assert_eq!(visit.heard(&words(r#"{"ok":true}"#)), Some(Next::Say(words(r#"{"dir":"whois","name":"maya"}"#))));
        visit.heard(&json!({"dir": "whois", "id": id, "key": crate::text::base64::encode(&key)}).into())
    };
    assert!(matches!(ask(&name_of(&key).unwrap()), Some(Next::Done(Ok(Answer::Found(Some(_)))))));
    assert_eq!(ask(ANA), Some(Next::Done(Err(Why::Unknown(None)))));
}

#[test]
fn a_nearer_relay_is_moved_to_only_for_a_clear_gain() {
    let reach =
        |ms, onward| Reach { up: true, ms: Some(ms), links: vec![choice::Link { to: "sea", up: true, ms: Some(onward) }], ..Reach::default() };
    let to =
        |using: &str, all: &[(&str, Reach)]| faster(using, |it| all.iter().find(|(code, _)| *code == it.code).map(|(_, it)| it)).map(|it| it.code);
    let (sea, yto) = (choice::HOME, "wss://yto.deepspaceshipping.co/hub");
    // More than 25 ms, and more than a quarter of what the one in use takes.
    assert_eq!(to(sea, &[("sea", reach(65, 0)), ("yto", reach(20, 20))]), None);
    assert_eq!(to(sea, &[("sea", reach(66, 0)), ("yto", reach(20, 20))]), Some("yto"));
    assert_eq!(to(sea, &[("sea", reach(533, 0)), ("yto", reach(200, 200))]), None);
    assert_eq!(to(sea, &[("sea", reach(534, 0)), ("yto", reach(200, 200))]), Some("yto"));
    // One that hears no rooms is no use, however near.
    let cut_off = Reach { links: vec![], ..reach(1, 0) };
    assert_eq!(to(sea, &[("sea", reach(900, 0)), ("yto", cut_off.clone())]), None);
    assert_eq!(to(yto, &[("sea", reach(900, 0)), ("yto", cut_off)]), Some("sea"));
    // And the person's own is never left.
    assert_eq!(to("wss://my.relay/hub", &[("sea", reach(1, 0))]), None);
}

/// Answers all that is asked of Uplink's own relays: `far` milliseconds, and `near` for the one in Toronto.
fn answer(relays: &mut Relays, far: i64, near: i64) -> Vec<choice::Do> {
    let mesh = format!(r#"{{"links":[{{"url":"{}","up":true,"ms":10}}]}}"#, choice::HOME);
    let mut rest = Vec::new();
    for one in relays.todo() {
        match one {
            choice::Do::Measure(hub) => relays.measured(&hub, &Measured::Took(if hub.contains("//yto.") { near } else { far }, &mesh)),
            other => rest.push(other),
        }
    }
    rest.extend(relays.todo());
    rest
}

#[test]
fn a_nearer_relay_is_looked_for_now_and_then() {
    let using = |address: &str, picks| {
        let mut relays = Relays::new(NOW, "", picks);
        relays.using = address.into();
        relays
    };
    let yto = official("wss://yto.deepspaceshipping.co/hub").unwrap();
    let mut relays = using(choice::HOME, true);
    relays.woke(NOW + 7_999);
    assert_eq!((relays.wake(), relays.todo().len()), (Some(NOW + 8_000), 0));
    relays.woke(NOW + 8_000);
    assert_eq!((relays.wake(), relays.todo()), (Some(NOW + 8_000 + 15 * 60_000), vec![choice::Do::Look]));
    relays.look(NOW + 8_000);
    assert_eq!(answer(&mut relays, 200, 20), [choice::Do::Use(yto)]);
    // What all of them said is good for a few seconds.
    relays.look(NOW + 15_999);
    assert_eq!(relays.todo(), [choice::Do::Use(yto)]);
    relays.look(NOW + 16_000);
    assert_eq!(answer(&mut relays, 40, 20), []);
    // One that could not be asked is no nearer than one that said nothing.
    relays.look(NOW + 30_000);
    let hubs = relays.todo().into_iter().filter_map(|it| if let choice::Do::Measure(hub) = it { Some(hub) } else { None });
    hubs.for_each(|hub| relays.measured(&hub, if hub.contains("//yto.") { &Measured::Unknown } else { &Measured::Silent }));
    assert_eq!((relays.todo(), relays.reach("wss://yto.deepspaceshipping.co/hub"), relays.all_said()), (vec![], None, true));
    // Not where nobody wants it, and not from a relay of the person's own.
    assert_eq!(using(choice::HOME, false).wake(), None);
    let mut relays = using("wss://my.relay/hub", true);
    relays.look(NOW + 8_000);
    assert_eq!(relays.todo(), []);
}

#[test]
fn relays_are_asked_only_while_they_are_shown() {
    let mine = "wss://my.relay/hub";
    let mut relays = Relays::new(NOW, &format!(r#"["{mine}"]"#), false);
    relays.using = choice::HOME.into();
    relays.show(NOW, Shown::InUse);
    assert_eq!(relays.todo(), [choice::Do::Measure(choice::HOME.into())]);
    relays.measured(choice::HOME, &Measured::Silent);
    assert!(!relays.reach(choice::HOME).unwrap().up);
    relays.woke(NOW + 119_999);
    assert_eq!(relays.todo(), []);
    relays.show(NOW + 119_999, Shown::All);
    assert_eq!(answer(&mut relays, 200, 20), [choice::Do::Check(mine.into())]);
    // Nobody sees them while the app is out of sight.
    relays.sight(NOW + 130_000, false);
    relays.checked(mine, Err(Why::Unreached));
    relays.woke(NOW + 300_000);
    relays.show(NOW + 300_000, Shown::None);
    relays.show(NOW + 300_000, Shown::All);
    assert_eq!(relays.todo(), []);
    relays.sight(NOW + 400_000, true);
    assert_eq!(relays.todo().len(), 21);
    // What was asked and has not answered is not asked twice.
    relays.measured(choice::HOME, &Measured::Took(5, ""));
    relays.woke(NOW + 420_000);
    assert_eq!(relays.todo(), [choice::Do::Measure(choice::HOME.into())]);
}

#[test]
fn a_relay_of_ones_own_is_asked_while_it_is_the_one_in_use() {
    let mine = "wss://my.relay/hub";
    let mut relays = Relays::new(NOW, &format!(r#"["{mine}"]"#), false);
    relays.using = mine.into();
    relays.show(NOW, Shown::InUse);
    assert_eq!(relays.todo(), [choice::Do::Check(mine.into())]);
    relays.checked(mine, Ok((30, &Hello::default())));
    relays.woke(NOW + 119_999);
    assert_eq!(relays.todo(), []);
    relays.woke(NOW + 120_000);
    assert_eq!(relays.todo(), [choice::Do::Check(mine.into())]);
    // One that was only typed in is not asked: nothing shows how it stands.
    relays.using = "wss://other.test/hub".into();
    relays.woke(NOW + 240_000);
    assert_eq!(relays.todo(), []);
}

#[test]
fn a_relay_is_added_once_one_answers_there() {
    let mut relays = Relays::new(NOW, "not a list", true);
    let mine = "wss://my.relay/hub";
    let place = RelayAt { city: "Oslo".into(), lat: 59.9, lon: 10.7 };
    let hello = Hello { place: Some(place.clone()), ..Hello::default() };
    for (typed, why) in [("", choice::NotAdded::NoAddress), ("a b", choice::NotAdded::NoAddress), ("satellite.im", choice::NotAdded::Official)] {
        relays.add(typed);
        assert!(matches!(&relays.todo()[..], [choice::Do::Added(_, Err(no))] if *no == why));
    }
    relays.add("https://My.Relay/");
    assert_eq!(relays.todo(), [choice::Do::Check(mine.into())]);
    relays.checked(mine, Err(Why::NoRelay));
    assert_eq!(relays.todo(), [choice::Do::Added(mine.into(), Err(choice::NotAdded::Why(Why::NoRelay)))]);
    relays.add(mine);
    relays.todo();
    relays.checked(mine, Ok((30, &hello)));
    assert_eq!(relays.todo(), [choice::Do::Added(mine.into(), Ok(())), choice::Do::Keep(format!(r#"["{mine}"]"#))]);
    relays.add(mine);
    assert_eq!(relays.todo(), [choice::Do::Added(mine.into(), Ok(()))]);
    // One that is away is still where it said it was. One that was taken off has no more to say.
    relays.show(NOW, Shown::All);
    relays.checked(mine, Err(Why::Unreached));
    assert_eq!(relays.reach(mine), Some(&Reach { place: Some(place), ..Reach::default() }));
    relays.woke(NOW + 20_000);
    relays.remove(mine);
    assert_eq!(relays.todo().last(), Some(&choice::Do::Keep("[]".into())));
    relays.checked(mine, Ok((30, &hello)));
    assert!(relays.added().is_empty() && relays.reach(mine).is_none());
    // Twenty are kept, also where more are asked at once.
    let asked: Vec<_> = (0..21).map(|i| format!("wss://r{i}.test/hub")).collect();
    asked.iter().for_each(|it| drop(relays.add(it)));
    asked.iter().for_each(|it| relays.checked(it, Ok((30, &hello))));
    assert_eq!(relays.added(), &asked[..20]);
    relays.todo();
    relays.add(&asked[20]);
    assert_eq!(relays.todo(), [choice::Do::Added(asked[20].clone(), Err(choice::NotAdded::TooMany))]);
}

/// Numbers that are the same every time.
struct Rolls(u64);

impl Rolls {
    fn next(&mut self, most: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % most
    }
}

#[test]
fn nothing_a_relay_sends_brings_the_app_down() {
    const KEYS: [&str; 43] = [
        "hello", "ok", "relay", "relaySig", "salt", "place", "pass", "wait", "err", "move", "moved", "held", "now", "since", "shared", "rooms",
        "helpers", "receipt", "kept", "pong", "dir", "about", "ack", "nak", "here", "fed", "waiting", "room", "look", "members", "at", "count",
        "replay", "ice", "retry", "came", "went", "out", "away", "busy", "seen", "is", "door",
    ];
    let hello = hello();
    let values = [
        "true",
        "false",
        "null",
        "1",
        "-1",
        "0",
        "9223372036854775807",
        "-9223372036854775808",
        "1e999",
        "2.5",
        "\"\"",
        "\"home\"",
        "\"full\"",
        "\"é\"",
        "[]",
        "[1,\"a\",null]",
        "{}",
        "{\"id\":\"x\",\"key\":\"AA==\",\"lat\":1e308,\"city\":\"\"}",
        "\"busy\"",
        &format!("\"{ROOM}\""),
        &format!("\"{ANA}\""),
        &format!("[\"{ANA}\"]"),
        &format!("{{\"{ANA}\":-9223372036854775808}}"),
        &format!("\"{}\"", "ab".repeat(32)),
    ]
    .map(str::to_owned);
    let mut rolls = Rolls(1);
    let (mut link, mut now, mut line) = (in_room(true), NOW, 1);
    link.watch(&[ANA.into()]);
    link.look(ANA, TOKEN);
    for _ in 0..60_000 {
        match rolls.next(12) {
            0..=6 => {
                let some = (0..=rolls.next(5)).map(|_| format!("\"{}\":{}", KEYS[rolls.next(KEYS.len())], values[rolls.next(values.len())]));
                let text = format!("{{{}}}", some.collect::<Vec<_>>().join(","));
                link.heard(now, line, &words(&text));
                Visit::check(URL).heard(&words(&text));
            }
            7 | 8 => {
                let mut bytes: Vec<u8> = (0..rolls.next(60)).map(|_| rolls.next(256) as u8).collect();
                if let (Some(kind), true) = (bytes.first_mut(), rolls.next(3) > 0) {
                    *kind = rolls.next(12) as u8;
                }
                if bytes.len() > 17 && rolls.next(2) == 0 {
                    bytes[1..17].copy_from_slice(&unhex(ROOM).unwrap());
                }
                link.heard(now, line, &Said::Bytes(bytes));
            }
            9 => {
                now += rolls.next(9_000) as i64;
                link.woke(now);
            }
            10 => match rolls.next(8) {
                0 => link.closed(now, line, [None, Some(4012), Some(4409)][rolls.next(3)]),
                1 => link.heard(now, line, &words(&hello)),
                2 => drop(link.send(now, ANA, b"hi", false)),
                3 => drop(link.keep(now, ROOM, b"hi", 500)),
                4 => drop(link.ask(now, 500, true)),
                5 => link.room_kept(ROOM, rolls.next(40) as u32),
                6 => link.pass_is("again"),
                _ => link.nudge(now, 60_000),
            },
            _ => link.join(now, Join { room: ROOM.into(), token: TOKEN.into(), own: true, ..Join::default() }),
        }
        for one in link.todo() {
            match one {
                Do::Dial(it) => {
                    line = it;
                    link.opened(line, None);
                    link.heard(now, line, &words(&hello));
                }
                Do::Sign(it, _) => {
                    link.signed(it, b"signed");
                    link.heard(now, line, &words(r#"{"ok":true,"shared":true}"#));
                }
                _ => {}
            }
        }
    }
    for _ in 0..20_000 {
        let some: String = (0..rolls.next(30)).map(|_| char::from_u32(rolls.next(0x300) as u32).unwrap_or('/')).collect();
        for before in ["", "wss://", "ghost-relay://", "ghostmsg://relay?a=", "http://[", "a@b:"] {
            let address = format!("{before}{some}");
            let _ = (tidy(&address), host_of(&address), bare_host(&address), for_links(&address), Hosted::read(&address));
        }
    }
}
