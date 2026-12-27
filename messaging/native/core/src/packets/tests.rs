//! What 0.16.6 answered when this was Dart, played again, and each rule by itself.
use super::packet::split;
use super::prekeys::SECRETS;
use super::*;
use crate::chats::chats_begin;
use crate::crypto::tests::fix;
use crate::friends::friends_begin;
use crate::friends::outside::{FriendRecords, Routes};
use crate::json;
use crate::net::board::{Logged, RouteHow, RouteIs, RouteTo, RouteTook};
use crate::net::tests::{ROUTE, Told, bytes, told};
use crate::net::*;
use crate::people::outside::AccountKey;
use crate::people::{new_devices, people_begin};
use crate::running::{Core, tests as running};
use crate::text::base64;
use std::collections::BTreeMap;

const HOUR: i64 = DAY / 24;
/// When the recorded runs begin.
const START: i64 = 1_798_200_000_000;

fn name(text: &str) -> Name {
    digits(text).unwrap()
}

fn b64(it: &Json) -> Vec<u8> {
    base64::decode(it.str().unwrap()).unwrap()
}

fn sha(text: &str) -> String {
    format!("{:016x}", tag(text.as_bytes()))
}

fn joined<'a>(all: impl Iterator<Item = &'a Vec<u8>>) -> String {
    sha(&all.map(|it| base64::encode(it)).collect::<Vec<_>>().join(","))
}

/// What was recorded, with each long text in its place. A longer recording is played where `PACKETS` names one.
fn record(part: &str) -> Vec<Json> {
    let kept = std::env::var("PACKETS").map(|path| std::fs::read_to_string(path).unwrap());
    let all = Json::read(kept.as_deref().unwrap_or(include_str!("../../vectors/packets_v1.json"))).unwrap();
    let texts: Vec<_> = all.get("texts").unwrap().list().unwrap().iter().map(|it| it.str().unwrap()).collect();
    list(&whole(all.get(part).unwrap(), &texts)).to_vec()
}

fn whole(it: &Json, texts: &[&str]) -> Json {
    match it {
        Json::Text(text) => {
            let mut parts = text.split("\"q\":\"#");
            let mut out = parts.next().unwrap().to_owned();
            for part in parts {
                let (at, rest) = part.split_once('"').unwrap();
                out += &format!("\"q\":\"{}\"{rest}", texts[at.parse::<usize>().unwrap()]);
            }
            Json::Text(out)
        }
        Json::List(all) => Json::List(all.iter().map(|it| whole(it, texts)).collect()),
        Json::Map(all) => match &all.0[..] {
            [(key, Json::Int(at))] if key == "#" => whole(&texts[*at as usize].into(), texts),
            all => Json::Map(Map(all.iter().map(|(key, it)| (key.clone(), whole(it, texts))).collect())),
        },
        _ => it.clone(),
    }
}

fn list(it: &Json) -> &[Json] {
    it.list().unwrap()
}

fn str(it: &Json) -> &str {
    it.str().unwrap()
}

/// What an app keeps, which writes it when it is due.
#[derive(Default)]
struct Store {
    all: BTreeMap<String, String>,
    /// Whether the envelopes of a day are recorded in order: whether it is the answer or what it answers that is noted
    /// first says nothing.
    sorted: bool,
    /// Whether it began with keys that couldn't be read.
    locked: bool,
}

impl Store {
    fn get(&self, name: &str) -> &str {
        self.all.get(name).map_or("", String::as_str)
    }

    fn put(&mut self, all: Vec<(String, String)>) {
        self.all.extend(all);
    }

    /// As the recording has it: a long text by its hash, and of devices those that are not too old, by whose they are.
    fn held(&self, now: i64) -> BTreeMap<&str, Json> {
        let new = |at: Option<&Json>| now - at.and_then(Json::int).unwrap() < 7 * DAY;
        let devices = |text: &str, new: &dyn Fn(&Json) -> bool| {
            let Some(Json::Map(mut all)) = Json::read(text) else { panic!("{text}") };
            for (_, devices) in &mut all.0 {
                let Json::Map(devices) = devices else { panic!("{text}") };
                devices.0.retain(|(_, it)| new(it));
            }
            all.0.retain(|(_, it)| !it.map().unwrap().0.is_empty());
            all.0.sort_by(|a, b| a.0.cmp(&b.0));
            Json::Map(all)
        };
        let past = |name: &str| {
            let day = if name == "seen_env_tail" { self.get(name).split(':').next() } else { name.strip_prefix("seen_env_") };
            day.and_then(|day| day.parse::<i64>().ok()).is_some_and(|day| now / DAY - day > 40)
        };
        let all = self.all.iter().filter(|(name, text)| !text.is_empty() && ![SECRETS, "friend_devices"].contains(&name.as_str()) && !past(name));
        all.map(|(name, text)| {
            let said = match name.as_str() {
                "fs_old" => devices(text, &|at| new(Some(at))),
                "fs_peers" => sha(&devices(text, &|it| new(it.get("m"))).to_string()).as_str().into(),
                name if self.sorted && name.starts_with("seen_env_") && !name.ends_with("_fs") => {
                    let (day, tags) = text.split_once(':').map_or((String::new(), text.as_str()), |(day, tags)| (format!("{day}:"), tags));
                    let mut tags: Vec<_> = tags.as_bytes().chunks(16).map(|tag| str::from_utf8(tag).unwrap()).collect();
                    tags.sort_unstable();
                    sha(&(day + &tags.concat())).as_str().into()
                }
                _ if text.len() > 120 => sha(text).as_str().into(),
                _ => text.as_str().into(),
            };
            (name.as_str(), said)
        })
        .collect()
    }

    fn is(&self, now: i64, expected: &Json, at: &str) {
        let mut expected: BTreeMap<_, _> = expected.map().unwrap().0.iter().map(|(name, it)| (name.as_str(), it.clone())).collect();
        let mut ours = self.held(now);
        // What was passed on while the device's keys couldn't be read was forgotten once they could.
        if self.locked {
            assert!(ours.remove("fs_passed").is_some() >= expected.remove("fs_passed").is_some());
        }
        // When someone's old device was last seen is written within the hour.
        let times = |it: Option<Json>| {
            let mut out = BTreeMap::new();
            for (who, devices) in it.iter().filter_map(Json::map).flat_map(|it| &it.0) {
                for (device, at) in &devices.map().unwrap().0 {
                    if now - at.int().unwrap() < 7 * DAY {
                        out.insert((who.clone(), device.clone()), at.int().unwrap());
                    }
                }
            }
            out
        };
        let (old, had) = (times(ours.remove("fs_old")), times(expected.remove("fs_old")));
        assert!(old.keys().eq(had.keys()) && old.iter().all(|(key, at)| (at - had[key]).abs() <= HOUR), "{at}: {old:?} {had:?}");
        assert_eq!(ours, expected, "{at}");
    }
}

#[test]
fn envelopes_are_read_and_written_as_before() {
    for one in record("envelopes") {
        let [bytes, expected] = list(&one) else { panic!() };
        let bytes = bytes.get("b").map_or_else(|| str(bytes).as_bytes().to_vec(), b64);
        let ours = Envelope::read(&bytes).map(|it| {
            let written = String::from_utf8(it.write()).unwrap();
            Json::List(vec![written.into(), it.nobody_wrote().into(), it.passing().into()])
        });
        assert_eq!(ours.unwrap_or(Json::Null), *expected, "{}", String::from_utf8_lossy(&bytes));
    }
}

#[test]
fn packets_are_read_and_cut_as_before() {
    for one in record("packets") {
        let [bytes, expected] = list(&one) else { panic!() };
        let ours = Packet::read(&b64(bytes)).map(|it| {
            let mut all: Vec<Json> = vec![hex(&it.from).into(), format!("{:?}", it.form).into(), base64::encode(&it.body).into()];
            if let Some(piece) = it.piece {
                all.extend([hex(&piece.of).into(), i64::from(piece.index).into(), i64::from(piece.count).into()]);
            } else {
                assert_eq!(wrap(&it.from, it.form, &it.body)[1..], b64(bytes)[1..]);
            }
            Json::List(all)
        });
        assert_eq!(ours.unwrap_or(Json::Null), *expected);
    }
    for one in record("splits") {
        let [packet, max, most, expected @ ..] = list(&one) else { panic!() };
        let expected = expected.first();
        if let Some(Json::List(all)) = expected
            && all[0].int() > Some(1)
        {
            fix(&b64(&all[2])[HEAD..HEAD + 4]);
        }
        let ours = split(&b64(packet), max.int().unwrap() as usize, most.int().unwrap() as usize).map(|all| {
            let ends = [all.first(), all.last()].map(|it| base64::encode(it.unwrap()).into());
            Json::List([vec![(all.len() as i64).into(), joined(all.iter()).into()], ends.to_vec()].concat())
        });
        assert_eq!(ours.as_ref(), expected);
    }
}

#[test]
fn pieces_are_joined_as_before() {
    for run in record("joins") {
        let mut joiner = Joiner::default();
        for step in list(&run) {
            let [now, bytes, expected, done @ ..] = list(step) else { panic!() };
            let Packet { from, form, body, piece } = Packet::read(&b64(bytes)).unwrap();
            let piece = piece.unwrap();
            let all: Vec<_> = joiner.join(now.int().unwrap(), from, form, piece, body).collect();
            match list(expected) {
                [Json::Int(many), hash] => assert_eq!((all.len() as i64, joined(all.iter()).as_str()), (*many, str(hash))),
                expected => assert_eq!(all, expected.iter().map(b64).collect::<Vec<_>>()),
            }
            if !done.is_empty() {
                joiner.done(&from, piece.of);
            }
        }
    }
}

#[test]
fn what_came_is_remembered_as_before() {
    for run in record("seen") {
        let (mut store, mut seen) = (Store::default(), Seen::default());
        for (i, step) in list(&run).iter().enumerate() {
            let [now, op, with @ ..] = list(step) else { panic!() };
            let (now, op) = (now.int().unwrap(), str(op));
            // Where it starts again the clock may have been set. It is closed by the clock from before.
            while let Some(at) = seen.save_at.filter(|at| *at <= if op == "restart" { with[0].int().unwrap() } else { now }) {
                store.put(seen.save(at));
            }
            let at = format!("{i}: {op} {with:?}");
            match (op, with) {
                ("take", [name, made, aged, slow, expected]) => {
                    let made = made.int().unwrap();
                    let ours = if aged.bool() == Some(true) && outside(made, now) {
                        if made < now { "tooOld" } else { "tooNew" }
                    } else if seen.note(str(name), now, slow.bool().unwrap()) {
                        "fresh"
                    } else {
                        "before"
                    };
                    assert_eq!(ours, str(expected), "{at}");
                }
                ("many", [name, many]) => (0..many.int().unwrap()).for_each(|n| assert!(seen.note(&format!("{}{n}", str(name)), now, false))),
                ("note", [name]) => _ = seen.note(str(name), now, false),
                ("had", [name, expected]) => assert_eq!(Some(seen.had(str(name))), expected.bool(), "{at}"),
                ("dated", [made, expected]) => assert_eq!(outside(made.int().unwrap(), now), !expected.is_null(), "{at}"),
                ("save", [expected]) => {
                    store.put(seen.save(now));
                    store.is(now, expected, &at);
                }
                ("restart", [closed, saved, expected]) => {
                    if saved.bool() == Some(true) {
                        store.put(seen.save(closed.int().unwrap()));
                    }
                    seen = Seen::read(now, |name| store.get(name));
                    store.is(now, expected, &at);
                }
                _ => panic!("{at}"),
            }
        }
        store.put(seen.forget());
        assert!(store.held(0).is_empty());
    }
}

/// The system's own store, and the keys a device is recorded to have made.
struct Secrets(String);

impl Secrets {
    /// Has the device make what the recorded one made, and keeps it.
    fn renew(&mut self, prekeys: &mut Prekeys, now: i64, made: &mut Option<&Json>) {
        let made = made.take();
        for one in made.iter().flat_map(|made| list(made.get("new").unwrap())) {
            fix(&["i", "s", "q"].map(|key| unhex(str(one.get(key).unwrap())).unwrap()).concat());
        }
        if let Some(text) = prekeys.renew(now) {
            assert_eq!(prekeys.renew(now).as_ref(), Some(&text));
            assert_eq!(Some(sha(&text).as_str()), made.map(|made| str(made.get("all").unwrap())));
            self.0 = text;
            prekeys.renewed(now);
        } else {
            assert_eq!(made, None);
        }
    }

    fn first(run: &Json) -> Self {
        Self(run.get("secrets").and_then(Json::str).unwrap_or_default().into())
    }
}

fn newer_text(it: &Newer) -> Vec<Json> {
    vec![hex(&it.device).into(), it.replaces.map_or(Json::Null, |it| hex(&it).into()), it.unnamed_old.into()]
}

#[test]
fn keys_are_made_offered_and_taken_as_before() {
    for run in record("prekeys") {
        let id = |key: &str| name(str(run.get(key).unwrap()));
        let (me, device) = (id("me"), id("device"));
        let pair = |who: &str| b64(run.get("pairs").unwrap().get(who).unwrap());
        let (mut store, mut secrets) = (Store::default(), Secrets::first(&run));
        let mut keys = Prekeys::read(device, |_| "");
        keys.unlock(&secrets.0);
        // The device that keeps post-quantum on says so in what it offers.
        keys.wants_pq = run.get("wants").unwrap().bool().unwrap();
        for (i, step) in list(run.get("steps").unwrap()).iter().enumerate() {
            let (now, op) = (step.get("at").unwrap().int().unwrap(), str(step.get("op").unwrap()));
            let with = list(step.get("with").unwrap());
            while let Some(at) = keys.save_at.filter(|at| *at <= now) {
                let _ = at;
                store.put(keys.save());
            }
            let at = format!("{i}: {op}");
            let mut told: Vec<Json> = Vec::new();
            match (op, with) {
                ("heard", [who, said, new]) => {
                    let newer = said.map().and_then(|said| keys.heard(now, &name(str(who)), said));
                    assert_eq!(Some(newer.is_some()), new.bool(), "{at} {said}");
                    told.extend(newer.map(|it| Json::List(newer_text(&it))));
                }
                ("old", [who, which]) => {
                    let which = Some(str(which)).filter(|it| !it.is_empty()).map(name);
                    keys.saw_old(now, &name(str(who)), which);
                    told.extend(which.is_none().then(|| "unnamed".into()));
                }
                ("ask", [who, devices, old, new, pq, ready, sibling]) => {
                    let who = name(str(who));
                    keys.forget_quiet(now, &[who, me]);
                    let theirs: Vec<_> = keys.devices(now, &who).iter().map(|it| Json::Map(it.write())).collect();
                    let short = |it: &Json| Json::List(["d", "p", "m"].map(|key| it.get(key).unwrap().clone()).into());
                    assert_eq!(theirs.iter().map(short).collect::<Vec<_>>(), list(devices), "{at}");
                    let all = theirs.iter().all(|it| it.get("q").is_some());
                    let used = keys.post_quantum(now, &who, &me);
                    let ours = [keys.needs_old(now, &who), keys.read_new(now, &who), used, used && all && !theirs.is_empty()];
                    assert_eq!(ours.map(Some), [old, new, pq, ready].map(Json::bool), "{at}");
                    let wants = keys.devices(now, &me).iter().any(|it| it.write().get("w").is_some());
                    assert_eq!(Some(wants), sibling.bool(), "{at}");
                }
                ("offer", [who, expected]) => {
                    let who = name(str(who));
                    keys.forget_quiet(now, &[who]);
                    if !keys.wants_pq && !keys.devices(now, &who).iter().any(|it| it.write().get("w").is_some()) {
                        keys.forget_quiet(now, &[me]);
                    }
                    let offer = keys.offer(now, &who, &me).unwrap().write();
                    assert_eq!(Json::Map(offer).to_string(), str(expected), "{at}");
                }
                ("open", [from, packet, result, clear]) => {
                    let ends = Ends { from: &name(str(from)), to: &me, pair: &pair(str(from)) };
                    let (ours, said) = match keys.open(now, &ends, &b64(packet)) {
                        Opened::Here { clear, before } => (if before { "replay" } else { "opened" }, String::from_utf8(clear).ok()),
                        Opened::Elsewhere => ("elsewhere", None),
                        Opened::Bad => ("bad", None),
                    };
                    let expected = if ["notForThisDevice", "noPrekey"].contains(&str(result)) { "elsewhere" } else { str(result) };
                    assert_eq!((ours, said.as_deref()), (expected, clear.str()), "{at}");
                }
                ("pass", [tag, Json::Text(op), new]) if op == "mark" => {
                    let tag = u64::from_be_bytes(digits(str(tag)).unwrap());
                    assert_eq!(Some(!keys.was_passed(tag)), new.bool(), "{at}");
                    keys.mark_passed(now, tag);
                }
                ("pass", [tag, _, again, was]) => {
                    let tag = u64::from_be_bytes(digits(str(tag)).unwrap());
                    assert_eq!([keys.pass_again(now, tag), keys.was_passed(tag)].map(Some), [again, was].map(Json::bool), "{at}");
                }
                ("renew", []) => secrets.renew(&mut keys, now, &mut step.get("secrets")),
                ("save", [expected]) => {
                    store.put(keys.save());
                    store.is(now, expected, &at);
                }
                ("restart", [saved, expected]) => {
                    if saved.bool() == Some(true) {
                        store.put(keys.save());
                    }
                    let wants_pq = keys.wants_pq;
                    keys = Prekeys::read(device, |name| store.get(name));
                    assert!(keys.locked() && keys.renew(now).is_none());
                    keys.wants_pq = wants_pq;
                    keys.unlock(&secrets.0);
                    secrets.renew(&mut keys, now, &mut step.get("secrets"));
                    store.is(now, expected, &at);
                }
                _ => panic!("{at}"),
            }
            assert_eq!(told, step.get("told").map(list).unwrap_or_default(), "{at}");
        }
        // The very texts, which another version reads, but for someone who has no device and so holds a place.
        let texts = |text: &str| match Json::read(text) {
            Some(Json::Map(mut all)) => {
                all.0.retain(|(_, it)| it.map().is_none_or(|it| !it.0.is_empty()));
                all.0.sort_by(|a, b| a.0.cmp(&b.0));
                Json::Map(all).to_string()
            }
            _ => text.into(),
        };
        for (name, text) in run.get("kept").unwrap().map().unwrap().0.iter().filter(|(name, _)| name != "fs_old") {
            assert_eq!(texts(store.get(name)), texts(str(text)), "{name}");
        }
        store.put(keys.forget());
        assert!(keys.locked() && store.held(0).is_empty());
    }
}

/// A whole device: a core with the switchboard, which has three routes, and its stores.
struct Device<'a> {
    it: running::Device,
    me: Name,
    device: Name,
    wants_pq: bool,
    pairs: BTreeMap<Name, [u8; 32]>,
    /// Who started over with new keys.
    gone: Name,
    /// The private keys of those it seals for.
    theirs: &'a [Json],
    store: Store,
    secrets: Secrets,
    joiner: Joiner,
    /// What this step is recorded to have made, and what was said in it.
    made: Option<&'a Json>,
    said: Vec<Json>,
}

impl<'a> Device<'a> {
    /// What goes out, as whoever it is for would read it.
    fn goes(&mut self, by: &str, to: &Name, packet: &[u8]) {
        let pair = &self.pairs[to];
        let ends = Ends { from: &self.me, to, pair };
        let it = Packet::read(packet).unwrap();
        let clear = match it.form {
            Form::Shared => sealed::open_pair(pair, &it.body),
            Form::Directed => sealed::open_one_way(&ends, &it.body),
            _ => self.theirs.iter().find_map(|own| {
                let [device, key, s, q] = ["d", "i", "s", "q"].map(|part| unhex(str(own.get(part).unwrap())).unwrap());
                let named = sealed::packet_outside(&it.body)?.entries.iter().any(|it| (it.device, it.prekey) == (&device, &key));
                sealed::packet_open(&self.me, to, pair, &it.body, &device, &s, Some(&q)).filter(|_| named)
            }),
        };
        let outside = sealed::packet_outside(&it.body).filter(|_| it.form == Form::Secret);
        let mut devices: Vec<Json> = Vec::new();
        if let Some(outside) = &outside {
            devices.push(if outside.post_quantum { i64::from(it.body[1]) } else { 0 }.into());
            devices.extend(outside.entries.iter().map(|it| hex(it.device).into()));
        }
        let clear = clear.filter(|it| it.len() < 20_000).map(|it| {
            let Some(Json::Map(mut all)) = Json::read(str::from_utf8(&it).unwrap()) else { panic!() };
            if [ANSWER, ASK].contains(&str(all.get("k").unwrap())) {
                all.remove("a");
            }
            Json::Map(all).to_string()
        });
        let clear = clear.map_or(Json::Null, Json::from);
        self.said.push(json!(["sent", by, hex(to), format!("{:?}", it.form), devices, clear]));
    }

    /// With the same bytes for chance it comes out the same, byte for byte.
    fn is_sealed_the_same(&self, bytes: &[u8]) {
        let Some(Packet { from, form, body, piece: None }) = Packet::read(bytes) else { return };
        let Some(pair) = self.pairs.get(&from).filter(|_| matches!(form, Form::Shared | Form::Directed)) else { return };
        let ends = Ends { from: &from, to: &self.me, pair };
        let shared = form == Form::Shared;
        let Some(clear) = (if shared { sealed::open_pair(pair, &body) } else { sealed::open_one_way(&ends, &body) }) else { return };
        fix(&body[..12]);
        let again = if shared { sealed::seal_pair(pair, &clear) } else { sealed::seal_one_way(&ends, &clear) };
        assert_eq!(wrap(&from, form, &again), bytes);
    }

    fn start(&mut self) {
        self.it.open_again();
        let (me, device, gone) = (hex(&self.me), hex(&self.device), hex(&self.gone));
        assert!(self.it.turn(|core| net_begin(core, &me, &device, None, 0)));
        let names: Vec<_> = self.pairs.iter().map(|(who, key)| (hex(who), *key)).collect();
        self.it.turn(|core| {
            net_post_quantum(core, self.wants_pq);
            net_log(core, true);
            chats_begin(core, None, None, 0, None, None, false).unwrap();
            friends_begin(core, false, Routes { up: false, relay: String::new(), device: None });
            people_begin(core, AccountKey { id: String::new(), key: String::new() }, "[]");
            net_keys(core, true, names.iter().map(|(who, key)| NetKey { who, key: Some(key) }).collect());
            core.net.moves.went(&gone);
            let one = RouteIs { id: "hub", up: true, max_packet: packet::MOST as u32, max_parts: 1, live: true, answer_within: 1_000, ..ROUTE };
            route_is(core, RouteIs { id: "own", named: true, ..one });
            route_is(core, RouteIs { id: "sms", max_packet: 133, max_parts: 6, ..one });
            route_is(core, one);
        });
    }

    fn unlock(&mut self) {
        let secrets = self.secrets.0.clone();
        self.turn(|core| net_unlock(core, &secrets));
    }

    /// Has it make the keys that the recorded one made next.
    fn makes(&self) {
        for one in self.made.iter().flat_map(|made| list(made.get("new").unwrap())) {
            fix(&["i", "s", "q"].map(|key| unhex(str(one.get(key).unwrap())).unwrap()).concat());
        }
    }

    /// One turn, what the app does as it is asked, and what is said of it in the recording.
    fn turn(&mut self, what: impl FnOnce(&mut Core)) {
        self.it.turn(what);
        while !self.it.asked.is_empty() {
            for one in std::mem::take(&mut self.it.asked) {
                let mut answer = None;
                match told(one.question, &one.given) {
                    Told::Reaches(_) => answer = Some(bytes(["hub", "own", "sms"].map(|id| RouteTo { id: id.into(), linked: false }).to_vec())),
                    Told::Secret(name, text) => {
                        assert_eq!((&*name, Some(&*sha(&text))), (SECRETS, self.made.take().map(|made| str(made.get("all").unwrap()))));
                        self.secrets.0 = text;
                        answer = Some(bytes(true));
                    }
                    Told::Carry(by, to, packet, ..) => {
                        let Packet { from, form, body, piece } = Packet::read(&packet).unwrap();
                        assert!(packet.len() <= if by == "sms" { 133 } else { packet::MOST });
                        let whole = match piece {
                            Some(piece) => self.joiner.join(self.it.now, from, form, piece, body).next(),
                            None => Some(body),
                        };
                        match whole {
                            Some(body) if form == Form::Passed => self.said.push(json!(["passed", by, hex(&from), sha(&base64::encode(&body))])),
                            Some(body) => self.goes(&by, &name(&to), &wrap(&from, form, &body)),
                            None => {}
                        }
                        answer = Some(bytes(RouteTook { how: RouteHow::Passed, why: String::new() }));
                    }
                    Told::Logged(Logged::Unopened, who, ..) => self.said.push(json!(["shut", who])),
                    Told::Logged(Logged::Came, who, id, _) => self.said.push(json!(["came", who, id])),
                    Told::Logged(Logged::Answered, _, id, _) => self.said.push(json!(["acked", id])),
                    Told::Logged(..) | Told::Came(_) => {}
                    Told::Other("friend_records") => {
                        answer = Some(bytes(FriendRecords { all: Vec::new(), listed: Vec::new(), blocked: Vec::new() }));
                    }
                    Told::Other(_) => self.it.answer(one.ticket, None),
                    other => panic!("{other:?}"),
                }
                if let Some(answer) = answer {
                    self.it.answer(one.ticket, Some(&answer));
                }
            }
        }
        self.store.all = self.it.kept.iter().map(|(name, value)| (name.clone(), value.clone())).collect();
    }
}

/// What was said in a step, of these sorts.
fn said_of(step: &Json, sorts: &[&str]) -> Vec<Json> {
    step.get("said").map(list).unwrap_or_default().iter().filter(|it| sorts.contains(&str(&list(it)[0]))).cloned().collect()
}

/// Has the devices of others that are recorded to have been told of noted, by a core that does nothing else.
fn notes(core: &mut Core, now: i64, told: &Json) {
    core.now = now;
    match list(told) {
        [_, who, device, replaces, unnamed_old] => new_devices::heard(core, str(who), str(device), replaces.str(), unnamed_old.bool().unwrap()),
        [_, who] => new_devices::heard_unnamed(core, str(who)),
        _ => panic!("{told:?}"),
    }
}

#[test]
fn what_comes_is_taken_and_what_goes_is_sealed_as_before() {
    for (n, run) in record("boards").iter().enumerate() {
        let part = |key: &str| run.get(key).unwrap();
        let (me, device) = (name(str(part("me"))), name(str(part("device"))));
        let pairs = part("pairs").map().unwrap().0.iter().map(|(who, key)| (name(who), b64(key).try_into().unwrap()));
        let began_locked = part("locked").bool().unwrap();
        let mut locked = began_locked;
        let mut passed = Vec::new();
        let mut noted = Core::default();
        let mut it = Device {
            me,
            device,
            wants_pq: part("wants").bool().unwrap(),
            pairs: pairs.collect(),
            gone: name(str(part("gone"))),
            theirs: list(part("keys")),
            it: running::Device::new([]),
            joiner: Joiner::default(),
            store: Store { sorted: true, locked: began_locked, ..Store::default() },
            secrets: Secrets::first(run),
            made: None,
            said: Vec::new(),
        };
        let steps = list(part("steps"));
        it.it.now = steps[0].get("at").unwrap().int().unwrap();
        it.start();
        if !locked {
            it.it.now = START;
            it.unlock();
        }
        for (i, step) in steps.iter().enumerate() {
            let now = step.get("at").unwrap().int().unwrap();
            let (op, with) = (str(step.get("op").unwrap()), list(step.get("with").unwrap()));
            while let Some(at) = it.it.wake.filter(|at| *at <= now) {
                it.it.now = at.max(it.it.now);
                it.turn(|_| {});
            }
            it.it.now = now;
            if !locked {
                let all: Vec<_> = it.pairs.keys().copied().collect();
                it.turn(|core| core.net.board.packets.prekeys.forget_quiet(now, &all));
            }
            it.made = step.get("secrets");
            if op != "take" {
                it.makes();
            }
            it.said.clear();
            let expected = said_of(step, &["sent", "passed", "came", "acked", "shut"]);
            // What a stranger says waits for the list of people.
            it.turn(|core| core.people.ready = said_of(step, &["stranger"]).is_empty());
            let at = format!("{n}.{i}: {op}");
            match (op, with) {
                ("send", [to, by, envelope]) => {
                    let mut envelope = Json::read(str(envelope)).unwrap();
                    if let (Some(long), Json::Map(all)) = (envelope.get("long").and_then(Json::int), &mut envelope) {
                        all.remove("long");
                        all.set("b", json!({"t": "x".repeat(long as usize)}));
                    }
                    let (key, envelope) = (it.pairs[&name(str(to))], envelope.to_string().into_bytes());
                    let (only, line) = (Some(vec![str(by).into()]), 0);
                    let (sealed, metered, urgent, links_only) = (true, false, false, false);
                    let send = NetSend {
                        number: 0,
                        to: str(to),
                        key: Some(&key),
                        envelope: &envelope,
                        sealed,
                        metered,
                        urgent,
                        only,
                        links_only,
                        quiet: false,
                        answers: None,
                        line,
                    };
                    it.turn(|core| net_send(core, send));
                }
                ("take", [by, from, bytes, used]) => {
                    let bytes = b64(bytes);
                    it.is_sealed_the_same(&bytes);
                    // What answers it is named as the recorded one is.
                    let sent = expected.iter().filter_map(|it| Json::read(list(it).get(5)?.str()?));
                    for own in sent.filter(|it| [ANSWER, ASK].contains(&str(it.get("k").unwrap()))) {
                        fix(&unhex(str(own.get("i").unwrap())).unwrap());
                    }
                    it.makes();
                    it.turn(|core| {
                        route_came(core, RouteCame { route: str(by), from: from.str(), device: None, address: None, line: 0, packet: &bytes })
                    });
                    if let Some(used) = used.str() {
                        let all = routes_used(&it.it.core, true).unwrap().used;
                        assert!(all.iter().any(|it| it.who == used && it.came_by == str(by) && it.came_at == now), "{at}");
                    }
                }
                ("save", [held]) => {
                    it.turn(net_save);
                    it.store.is(now, held, &at);
                }
                ("restart", [held]) => {
                    it.turn(net_save);
                    it.start();
                    if !locked {
                        it.unlock();
                    }
                    it.store.is(now, held, &at);
                }
                ("unlock", []) => {
                    locked = false;
                    it.unlock();
                }
                _ => panic!("{at}"),
            }
            assert!(it.made.is_none(), "{at}");
            // What is not to be answered is not logged.
            let taken = &it.it.core.net.board.packets.lately;
            let lately = |who: &Json, id: &Json| taken.contains(&tag(super::name(&name(str(who)), str(id)).as_bytes()));
            let quiet = |one: &&Json| !it.said.contains(one) && matches!(list(one), [_, who, id] if lately(who, id));
            let quiet: Vec<_> = expected.iter().filter(quiet).cloned().collect();
            it.said.extend(quiet);
            let sorted = |all: &[Json]| {
                // Where the keys couldn't be read, what was passed on then could be again.
                let again = |it: &String| began_locked && it.starts_with("[\"passed\"") && passed.contains(it);
                let mut all: Vec<_> = all.iter().map(Json::to_string).filter(|it| !again(it)).collect();
                all.sort();
                all
            };
            assert_eq!(sorted(&it.said), sorted(&expected), "{at}");
            let of_others = |told: &&Json| list(told)[1].str() != Some(&hex(&me));
            said_of(step, &["device", "unnamed"]).iter().filter(of_others).for_each(|told| notes(&mut noted, now, told));
            assert_eq!(noted.kept("friend_devices"), it.it.core.kept("friend_devices"), "{at}");
            assert!(said_of(step, &["stranger"]).iter().all(|told| it.it.core.net.board.waits.has_of(&name(str(&list(told)[1])))), "{at}");
            passed.extend(it.said.iter().map(Json::to_string));
        }
    }
}

// Each rule by itself.

const PAIR: [u8; 32] = [7; 32];
const ANNA: Name = [0xa; 16];
const BEN: Name = [0xb; 16];

/// A device of someone's, with all it keeps.
struct Phone {
    me: Name,
    device: Name,
    it: Packets,
    kept: BTreeMap<String, String>,
}

impl Phone {
    fn new(me: Name, device: u8) -> Self {
        let mut phone = Self { me, device: [device; 16], it: Packets::read(me, [device; 16], START, |_| ""), kept: BTreeMap::new() };
        phone.unlock(START);
        phone
    }

    /// Starts again from what it kept, and without its keys as after a phone was switched on.
    fn start(&mut self, now: i64) {
        self.kept.extend(self.it.save(now));
        self.it = Packets::read(self.me, self.device, now, |name| self.kept.get(name).map_or("", |it| it));
    }

    fn unlock(&mut self, now: i64) {
        self.it.prekeys.unlock(self.kept.get(SECRETS).map_or("", |it| it));
        self.renew(now);
    }

    fn renew(&mut self, now: i64) {
        if let Some(text) = self.it.prekeys.renew(now) {
            self.kept.insert(SECRETS.into(), text);
            self.it.prekeys.renewed(now);
        }
    }

    /// Each packet it sends, the copy for an old device last.
    fn seal(&mut self, now: i64, to: Name, envelope: &Envelope) -> Vec<Vec<u8>> {
        self.renew(now);
        let (packet, copy) = self.it.seal(now, &to, &PAIR, envelope, packet::MOST);
        [packet].into_iter().chain(copy).collect()
    }

    fn take(&mut self, now: i64, bytes: &[u8]) -> Option<Taken> {
        let from = Packet::read(bytes).map(|it| if it.form == Form::Passed { self.me } else { it.from });
        self.it.take(now, &Came { bytes, from, small: false, passes: true }, |_| Some(Known { key: PAIR, gone: false }))
    }

    /// Says something to the other and takes the answer.
    fn tell(&mut self, now: i64, other: &mut Self, id: &str) {
        let packets = self.seal(now, other.me, &text(id, now));
        let What::Said { envelope, new: true } = other.take(now, &packets[0]).unwrap().what else { panic!() };
        let answer = other.seal(now, self.me, &envelope.answer(now).unwrap());
        assert!(matches!(self.take(now, &answer[0]).unwrap().what, What::Answered(answered) if answered == id));
    }
}

fn text(id: &str, at: i64) -> Envelope {
    let mut body = Map::default();
    body.set("t", "Tea at four?");
    Envelope { id: id.into(), kind: "text".into(), body, at, ack: true, fs: None }
}

fn form(packet: &[u8]) -> Form {
    Packet::read(packet).unwrap().form
}

fn is_new(taken: Option<Taken>) -> Option<bool> {
    if let What::Said { new, .. } = taken?.what { Some(new) } else { None }
}

#[test]
fn waiting_for_friends_only_undoes_what_the_envelope_recorded() {
    let (mut anna, mut ben) = (Phone::new(ANNA, 1), Phone::new(BEN, 2));
    let message = text("1", START);
    let sent = anna.it.seal_small(START, &BEN, &PAIR, &message);
    assert_eq!(is_new(ben.take(START, &sent)), Some(true));
    ben.start(START);

    // The short list of recent names was lost at restart. A typing notice of the same name can wait for friends
    // without disturbing the record of the text that was already delivered.
    let typing = Envelope { kind: "typing".into(), ..message };
    let notice = anna.it.seal_small(START, &BEN, &PAIR, &typing);
    let taken = ben.take(START, &notice).unwrap();
    assert!(matches!(taken.what, What::Said { new: true, .. }));
    ben.it.untake(&ANNA, &typing, taken.once);
    assert_eq!(is_new(ben.take(START, &sent)), Some(false));
}

#[test]
fn a_repeat_is_answered_again_and_handed_on_once_whenever_it_comes() {
    let (mut anna, mut ben) = (Phone::new(ANNA, 1), Phone::new(BEN, 2));
    let shared = anna.seal(START, BEN, &text("1", START)).remove(0);
    let anna_offer = ben.take(START, &shared).unwrap();
    assert!(matches!(anna_offer.device, Some(Newer { device, .. }) if device == [1; 16]));
    // Now that each heard of the other's key.
    anna.take(START, &ben.seal(START, ANNA, &text("2", START))[0]);
    let secret = anna.seal(START, BEN, &text("3", START)).remove(0);
    assert_eq!((form(&shared), form(&secret)), (Form::Shared, Form::Secret));
    assert_eq!(is_new(ben.take(START, &secret)), Some(true));
    for now in [START, START + 30 * DAY] {
        for packet in [&shared, &secret] {
            let What::Said { envelope, new: false } = ben.take(now, packet).unwrap().what else { panic!() };
            assert!(envelope.answer(now).is_some());
        }
        ben.start(now);
        ben.unlock(now);
    }
}

#[test]
fn what_opens_for_ever_is_held_to_its_date_and_not_answered_past_it() {
    let (mut anna, mut ben) = (Phone::new(ANNA, 1), Phone::new(BEN, 2));
    for (n, (at, taken)) in [(-31 * DAY, true), (-31 * DAY - 1, false), (DAY, true), (DAY + 1, false)].into_iter().enumerate() {
        let packet = anna.it.seal_small(START, &BEN, &PAIR, &text(&n.to_string(), START + at));
        let what = ben.take(START, &packet).unwrap().what;
        assert_eq!(matches!(what, What::Said { new: true, .. }), taken);
        assert_eq!(matches!(what, What::Dropped), !taken);
    }
    // What is sealed for a device opens only as long as it keeps the key.
    anna.tell(START, &mut ben, "a");
    let packet = anna.seal(START, BEN, &text("b", START - 300 * DAY)).remove(0);
    assert_eq!((form(&packet), is_new(ben.take(START, &packet))), (Form::Secret, Some(true)));
}

#[test]
fn a_packet_is_post_quantum_where_either_wants_it_and_a_route_can_carry_it() {
    let (mut anna, mut ben) = (Phone::new(ANNA, 1), Phone::new(BEN, 2));
    let scheme = |packet: &[u8]| (form(packet) == Form::Secret).then(|| packet[HEAD..HEAD + 2].to_vec()).filter(|it| it[0] == 0).map(|it| it[1]);
    ben.it.prekeys.wants_pq = true;
    let mut schemes = Vec::new();
    for i in 0..3 {
        let packet = anna.seal(START, BEN, &text(&format!("a{i}"), START)).remove(0);
        assert_eq!(is_new(ben.take(START, &packet)), Some(true));
        schemes.push(scheme(&packet));
        anna.take(START, &ben.seal(START, ANNA, &text(&format!("b{i}"), START))[0]);
    }
    assert_eq!(schemes, [None, Some(2), Some(2)]);
    // Its ML-KEM key, 1,184 bytes, is said until each of theirs holds it, and to anyone new again.
    let kem = |phone: &Phone, to| phone.it.prekeys.offer(START, to, &phone.me).unwrap().kem.is_some();
    assert_eq!((kem(&anna, &BEN), kem(&ben, &ANNA), kem(&ben, &[0xc; 16])), (false, false, true));
    // The most that fits goes so, and one byte more goes without.
    let mut long = text("long", START);
    let size = |anna: &mut Phone, long: &Envelope| anna.seal(START, BEN, long).remove(0);
    let room = packet::MOST - size(&mut anna, &long).len();
    long.body.set("t", "Tea at four?".to_owned() + &"x".repeat(room));
    let most = size(&mut anna, &long);
    assert_eq!((most.len(), scheme(&most)), (packet::MOST, Some(2)));
    long.body.set("t", "Tea at four?".to_owned() + &"x".repeat(room + 1));
    let more = size(&mut anna, &long);
    assert_eq!((form(&more), scheme(&more), more.len() < packet::MOST), (Form::Secret, None, true));
    assert_eq!(is_new(ben.take(START, &more)), Some(true));
}

#[test]
fn an_envelope_is_known_for_forty_days_wherever_the_app_stopped() {
    let mut kept = BTreeMap::<String, String>::new();
    let mut seen = Seen::default();
    let mut known: Vec<(String, i64)> = Vec::new();
    let mut now = START;
    let mut all = 0;
    for i in 0..100 {
        // Some days few come, and some more than the short list holds.
        let many = if i % 12 == 1 { 300 } else { 1 + i % 3 };
        for n in 0..many {
            known.push((format!("{i}.{n}"), now));
            assert!(seen.note(&known.last().unwrap().0, now, false));
        }
        assert_eq!(seen.save_at, Some(now + SOON));
        let writes = seen.save(now);
        // Stopped after any of its writes it has forgotten nothing that was kept before.
        let before = known.len() - many;
        for stop in 0..=writes.len() {
            let mut kept = kept.clone();
            kept.extend(writes[..stop].iter().cloned());
            let again = Seen::read(now, |name| kept.get(name).map_or("", |it| it));
            let first = if stop < writes.len() { before } else { known.len() };
            for (name, at) in known[..first].iter().rev().filter(|(_, at)| now / DAY - at / DAY <= KEPT_DAYS).step_by(5) {
                assert!(again.had(name), "{name} of {at}, stopped at {stop}");
            }
        }
        all += writes.len();
        kept.extend(writes);
        assert!(kept["seen_env_tail"].len() <= 6 + 16 * 256);
        now += [HOUR, 9 * HOUR, 30 * HOUR][i % 3];
    }
    assert!(all < 330, "{all}");
    let days = kept.iter().filter(|(name, text)| name.starts_with("seen_env_2") && !text.is_empty()).count();
    let past = known.iter().filter(|(_, at)| now / DAY - at / DAY > KEPT_DAYS + 1).inspect(|(name, _)| assert!(!seen.had(name))).count();
    assert!(days <= 41 && past > 0);

    // A clock set back for one start loses none of the days since; one set far ahead lets go of them.
    let read = |now| Seen::read(now, |name| kept.get(name).map_or("", |it| it));
    let last = &known.last().unwrap().0;
    assert!(read(0).had(last) && read(0).save_at.is_none());
    assert!(!read(now + 50 * DAY).had(last) && read(now + 50 * DAY).save_at.is_some());
}

const KEPT_DAYS: i64 = 40;

#[test]
fn a_day_is_written_when_the_short_list_is_full_and_before_that_is_emptied() {
    let mut seen = Seen::default();
    let mut save = |names: std::ops::Range<i32>| {
        names.for_each(|n| assert!(seen.note(&n.to_string(), START, false)));
        seen.save(START).into_iter().map(|(name, text)| (name, text.len())).collect::<Vec<_>>()
    };
    let write = |name: &str, length| (name.to_owned(), length);
    assert_eq!(save(0..256), [write("seen_env_tail", 6 + 16 * 256)]);
    let day = format!("seen_env_{}", START / DAY);
    assert_eq!(save(256..257), [write("seen_env", 7), write(&day, 16 * 257), write("seen_env_tail", 0)]);
}

#[test]
fn a_key_is_sealed_to_for_a_week_and_opens_for_thirty_eight_days() {
    let (mut anna, mut ben) = (Phone::new(ANNA, 1), Phone::new(BEN, 2));
    ben.tell(START, &mut anna, "1");
    let packet = |anna: &mut Phone, now, id| anna.seal(now, BEN, &text(id, now)).remove(0);
    let week = START + 7 * DAY;
    let last = packet(&mut anna, week - 1, "2");
    assert_eq!((form(&last), form(&packet(&mut anna, week, "3"))), (Form::Secret, Form::Shared));
    // It opens to the last moment, and comes too late the next.
    let mut late = Phone { it: Packets::read(BEN, ben.device, START, |_| ""), kept: ben.kept.clone(), ..ben };
    late.it.prekeys.unlock(&ben.kept[SECRETS]);
    assert_eq!(is_new(ben.take(START + 38 * DAY - 1, &last)), Some(true));
    let What::Shut { ask: Some(ask), pass: None } = late.take(START + 38 * DAY, &last).unwrap().what else { panic!() };
    assert!(ask.kind == ASK && ask.body.0.is_empty() && !ask.ack);

    // A new one is made every six hours, and an old one deleted with what it opened.
    let keys = &mut ben.it.prekeys;
    assert!(keys.renew(START + 6 * HOUR - 1).is_none() && keys.renew(START + 6 * HOUR).is_some());
    ben.renew(START + 38 * DAY);
    assert_eq!(Json::read(&ben.kept[SECRETS]).unwrap().list().unwrap().len(), 1);
    ben.start(START + 38 * DAY);
    assert_eq!(ben.kept["fs_seen"], "[]");
}

#[test]
fn a_new_key_is_offered_only_when_the_store_has_it() {
    let mut anna = Phone::new(ANNA, 1);
    let offered = |anna: &Phone, now| Json::Map(anna.it.prekeys.offer(now, &BEN, &ANNA).unwrap().write()).get("p").unwrap().clone();
    let later = START + 7 * HOUR;
    let first = offered(&anna, START);
    let text = anna.it.prekeys.renew(later).unwrap();
    assert_eq!((offered(&anna, later), anna.it.prekeys.renew(later)), (first.clone(), Some(text.clone())));
    anna.it.prekeys.renewed(later);
    let kept = Json::read(&text).unwrap();
    assert_eq!(kept.list().unwrap()[1].get("i"), Some(&offered(&anna, later)));
    assert!(offered(&anna, later) != first && anna.it.prekeys.renew(later).is_none());
    // With the clock set back, one from more than a day ahead is not offered: nobody would take it.
    assert_ne!(offered(&anna, later - DAY), first);
    assert_eq!(offered(&anna, later - DAY - 1), first);
    assert!(anna.it.prekeys.renew(START - DAY).is_none() && anna.it.prekeys.renew(START - DAY - 1).is_some());

    // Restored from another device's backup it says for thirty days whose place it took.
    anna.it.prekeys.replaced = Some(([9; 16], START));
    let replaces = |now| anna.it.prekeys.offer(now, &BEN, &ANNA).unwrap().write().get("r").cloned();
    assert_eq!([-1, 0].map(|more| replaces(START + 30 * DAY + more)), [Some(hex(&[9; 16]).into()), None]);

    // One from before post-quantum is given its other half, and stays the same key.
    let old = json!([json!({"i": "01020304", "s": "11".repeat(32), "m": START})]).to_string();
    let mut keys = Prekeys::read([1; 16], |_| "");
    keys.unlock(&old);
    let new = Json::read(&keys.renew(START + HOUR).unwrap()).unwrap();
    let [one] = new.list().unwrap() else { panic!() };
    assert_eq!((one.get("i").unwrap().str(), one.get("q").unwrap().str().unwrap().len()), (Some("01020304"), 128));
}

#[test]
fn under_a_name_that_started_over_only_the_word_of_the_move_is_taken() {
    let (mut anna, mut ben) = (Phone::new(ANNA, 1), Phone::new(BEN, 2));
    let mut take = |id: &str, kind: &str| {
        let bytes = anna.it.seal_small(START, &BEN, &PAIR, &Envelope { kind: kind.into(), ..text(id, START) });
        let came = Came { bytes: &bytes, from: Some(ANNA), small: false, passes: true };
        ben.it.take(START, &came, |_| Some(Known { key: PAIR, gone: true })).unwrap().what
    };
    assert!(matches!(take("1", "text"), What::Dropped) && matches!(take("2", "moved"), What::Said { new: true, .. }));
}

#[test]
fn that_something_came_is_kept_in_two_seconds_and_what_only_passes_in_minutes() {
    let (mut anna, mut ben) = (Phone::new(ANNA, 1), Phone::new(BEN, 2));
    anna.tell(START, &mut ben, "1");
    anna.it.save(START);
    ben.it.save(START);
    for (kind, wait) in [("typing", LATER), ("home", SOON), ("ping", LATER), ("text", SOON)] {
        let packet = anna.seal(START, BEN, &Envelope { kind: kind.into(), ..text(kind, START) }).remove(0);
        assert_eq!((form(&packet), is_new(ben.take(START, &packet)), ben.it.save_at()), (Form::Secret, Some(true), Some(START + wait)));
        assert!(!ben.it.save(START).is_empty() && ben.it.save_at().is_none() && ben.it.save(START).is_empty());
    }
}

#[test]
fn an_offer_is_taken_only_where_it_is_newer_and_no_more_than_a_day_ahead() {
    let mut anna = Phone::new(ANNA, 1).it.prekeys;
    let offer = Phone::new(BEN, 2).it.prekeys.offer(START, &ANNA, &BEN).unwrap().write();
    let mut hear = |made: i64, name: &str, reads: i64| {
        let mut said = offer.clone();
        said.set("m", made);
        said.set("p", name);
        said.set("v", reads);
        (anna.heard(START, &BEN, &said).is_some(), anna.read_new(START, &BEN))
    };
    assert_eq!(hear(START + DAY + 1, "00000001", 2), (false, false));
    assert_eq!(hear(START, "00000002", 2), (true, true));
    // Neither the same said again nor one that is no newer takes away what the device reads.
    for (made, name) in [(START, "00000002"), (START, "00000003"), (START - 1, "00000003")] {
        assert_eq!(hear(made, name, 0), (false, true));
    }
    assert_eq!(hear(START + DAY, "00000004", 0), (true, false));
    // Nothing can be sealed to a key that is no point on the curve.
    let mut said = offer.clone();
    said.set("k", base64::encode(&[[2].as_slice(), &[0xff; 32]].concat()));
    said.set("m", START + DAY);
    assert!(anna.heard(START, &[0xc; 16], &said).is_none());
}

#[test]
fn someone_is_asked_again_once_in_ten_minutes_by_name() {
    let (mut anna, mut ben, mut other) = (Phone::new(ANNA, 1), Phone::new(BEN, 2), Phone::new(BEN, 3));
    ben.tell(START, &mut anna, "1");
    let asks = |other: &mut Phone, now, packet: &[u8]| {
        let What::Shut { ask, .. } = other.take(now, packet).unwrap().what else { panic!() };
        ask
    };
    let packet = anna.seal(START, BEN, &text("2", START)).remove(0);
    let ask = asks(&mut other, START, &packet).unwrap();
    assert!(asks(&mut other, START + 10 * MINUTE - 1, &packet).is_none() && asks(&mut other, START + 10 * MINUTE, &packet).is_some());
    // It brings the key, and what is said again opens on both.
    let bytes = other.seal(START, ANNA, &ask).remove(0);
    let taken = anna.take(START, &bytes).unwrap();
    assert!(matches!(taken.what, What::Again) && taken.device.is_some_and(|it| it.device == [3; 16]));
    let packet = anna.seal(START, BEN, &text("2", START)).remove(0);
    assert_eq!([&mut ben, &mut other].map(|it| is_new(it.take(START, &packet))), [Some(true); 2]);
}

#[test]
fn its_own_handed_back_is_nobodys() {
    let mut anna = Phone::new(ANNA, 1);
    let mut packet = anna.seal(START, BEN, &text("1", START)).remove(0);
    assert_eq!(form(&packet), Form::Shared);
    packet[1..HEAD].copy_from_slice(&BEN);
    assert!(anna.take(START, &packet).is_none());
    anna.start(START + DAY);
    assert!(anna.take(START + DAY, &packet).is_none());
    // From longer ago than it remembers, it is still not taken for theirs, whatever it is.
    let mut packet = anna.it.seal_small(START, &BEN, &PAIR, &Envelope { kind: "typing".into(), ..text("2", START) });
    packet[1..HEAD].copy_from_slice(&BEN);
    let mut anna = Phone::new(ANNA, 1);
    assert!(matches!(anna.take(START + 45 * DAY, &packet).unwrap().what, What::Dropped));
}

#[test]
fn what_is_for_another_device_is_passed_on_once() {
    let (mut anna, mut ben, mut other) = (Phone::new(ANNA, 1), Phone::new(BEN, 2), Phone::new(BEN, 3));
    ben.tell(START, &mut anna, "1");
    let mut big = text("2", START);
    big.body.set("t", "x".repeat(50_000));
    let mut packet = |id: &str| anna.seal(START, BEN, &Envelope { id: id.into(), ..big.clone() }).remove(0);
    let pass = |phone: &mut Phone, packet: &[u8]| {
        let What::Shut { pass, .. } = phone.take(START, packet).unwrap().what else { panic!() };
        pass
    };
    let first = packet("2");
    let Pass { tag, packet: passed } = pass(&mut other, &first).unwrap();
    // Not while it is on its way, but again where no route took it.
    assert!(pass(&mut other, &first).is_none());
    other.it.passed(START, tag, false);
    assert!(pass(&mut other, &first).is_some());
    other.it.passed(START, tag, true);
    assert!(pass(&mut other, &first).is_none());
    // The one it is for opens it, though this account sent it on, and as from whom it was.
    let taken = ben.take(START, &passed).unwrap();
    assert!(taken.from == ANNA && matches!(taken.what, What::Said { new: true, .. }));
    // Come back to the one that passed it on it goes three times in all, and never what another passed on.
    other.start(START);
    other.unlock(START);
    assert_eq!([(); 3].map(|()| pass(&mut other, &passed).is_some()), [true, true, false]);
    assert!(pass(&mut Phone::new(BEN, 4), &passed).is_none());
    // No more than so much in a while.
    assert_eq!((3..9).map(|i| pass(&mut other, &packet(&i.to_string())).is_some()).filter(|it| *it).count(), 3);
    // Not where the route brought it to all of them, nor what is for this device alone.
    let came = Came { bytes: &first, from: None, small: false, passes: false };
    let taken = Phone::new(BEN, 5).it.take(START, &came, |_| Some(Known { key: PAIR, gone: false }));
    assert!(matches!(taken.unwrap().what, What::Shut { pass: None, .. }));
}

#[test]
fn a_device_that_cant_read_its_keys_says_so_and_gets_a_copy_until_it_can() {
    let (mut anna, mut ben) = (Phone::new(ANNA, 1), Phone::new(BEN, 2));
    ben.tell(START, &mut anna, "1");
    anna.tell(START, &mut ben, "2");
    ben.start(START);
    let packet = anna.seal(START, BEN, &text("3", START)).remove(0);
    let What::Shut { ask: Some(ask), .. } = ben.take(START, &packet).unwrap().what else { panic!() };
    let asked = ben.seal(START, ANNA, &ask);
    assert_eq!((asked.len(), form(&asked[0]), ask.says("d")), (1, Form::Shared, Some(&*hex(&ben.device))));
    let taken = anna.take(START, &asked[0]).unwrap();
    assert!(matches!(taken.what, What::Again) && !taken.unnamed);
    assert_eq!([-1, 0].map(|more| anna.it.prekeys.needs_old(START + 7 * DAY + more, &BEN)), [true, false]);
    let packets = anna.seal(START, BEN, &text("3", START));
    assert_eq!(packets.iter().map(|it| form(it)).collect::<Vec<_>>(), [Form::Secret, Form::Shared]);
    assert_eq!(is_new(ben.take(START, &packets[1])), Some(true));
    // What was kept is not written over meanwhile.
    ben.start(START);
    assert!(ben.kept["seen_env_tail_fs"].len() > 10);
    ben.unlock(START);
    assert_eq!(is_new(ben.take(START, &packets[0])), Some(false));
    ben.tell(START, &mut anna, "4");
    assert_eq!(anna.seal(START, BEN, &text("5", START)).len(), 1);

    // One that can't say which it is gets no copy, and is told of.
    let mut before = Phone::new(BEN, 3);
    before.it.prekeys = Prekeys::read([3; 16], |_| "");
    for (n, (at, shows)) in [(-5 * MINUTE - 1, false), (-5 * MINUTE, true), (5 * MINUTE, true), (5 * MINUTE + 1, false)].into_iter().enumerate() {
        let packet = before.seal(START, ANNA, &text(&format!("6.{n}"), START + at)).remove(0);
        // Only what is new and of now shows what they have now.
        assert_eq!(anna.take(START, &packet).unwrap().unnamed, shows);
        assert!(!anna.take(START, &packet).unwrap().unnamed);
    }
    assert_eq!(anna.seal(START, BEN, &text("7", START)).len(), 1);
}

#[test]
fn a_forged_piece_loses_nothing_and_fills_nothing() {
    let (mut anna, mut ben) = (Phone::new(ANNA, 1), Phone::new(BEN, 2));
    let packet = anna.it.seal_small(START, &BEN, &PAIR, &text("1", START));
    let pieces = split(&packet, 60, 6).unwrap();
    assert!(pieces.len() > 2);
    let mut opened = 0;
    for piece in pieces.iter().rev() {
        let mut forged = piece.clone();
        *forged.last_mut().unwrap() ^= 1;
        for bytes in [&forged, piece, piece] {
            opened += usize::from(is_new(ben.take(START, bytes)) == Some(true));
        }
    }
    assert_eq!(opened, 1);

    let mut joiner = Joiner::default();
    let mut join = |of: u32, index, count, size| {
        let piece = packet::Piece { of: of.to_be_bytes(), index, count };
        joiner.join(START, ANNA, Form::Shared, piece, vec![index; size]).count()
    };
    // Longer than any packet is.
    assert_eq!((join(1, 0, 2, packet::MOST), join(1, 1, 2, 9)), (0, 0));
    assert_eq!((join(2, 0, 2, packet::MOST - 1), join(2, 1, 2, 9)), (0, 1));
    // Of the sixty-four begun before it the first is let go of.
    (3..67).for_each(|of| _ = join(of, 0, 2, 9));
    assert_eq!((join(3, 1, 2, 9), join(2, 1, 2, 9)), (1, 0));
    // Four are kept for one place, and so many ways to put them together are tried.
    let mut ways = |form: Form, count: u8| {
        let mut join = |index, body: u8| {
            let piece = packet::Piece { of: [form as u8, count, 9, 9], index, count };
            joiner.join(START, ANNA, form, piece, vec![body; 9]).count()
        };
        (1..count).for_each(|index| (0..5).for_each(|body| assert_eq!(join(index, body), 0)));
        join(0, 0)
    };
    assert_eq!([2, 5, 6].map(|count| ways(Form::Shared, count)), [4, 256, 256]);
    assert_eq!([2, 3, 4].map(|count| ways(Form::Secret, count)), [4, 16, 16]);
}

#[test]
fn no_list_grows_without_end() {
    let (mut anna, mut ben) = (Phone::new(ANNA, 1), Phone::new(BEN, 2));
    ben.tell(START, &mut anna, "1");
    for n in 0..1_100u64 {
        anna.it.prekeys.mark_passed(START, n);
    }
    assert!(!anna.it.prekeys.was_passed(99) && anna.it.prekeys.was_passed(100));
    // Devices they say they have: those with the newest keys are held, and eight at most that can't be sealed to so.
    let real = ben.it.prekeys.offer(START, &ANNA, &BEN).unwrap().write();
    for n in 10..40u8 {
        let mut said = real.clone();
        said.set("d", hex(&[n; 16]));
        said.set("m", START + i64::from(n));
        assert!(anna.it.prekeys.heard(START, &BEN, &said).is_some());
        anna.it.prekeys.saw_old(START + i64::from(n), &BEN, Some([n; 16]));
    }
    let held: Vec<_> = anna.it.prekeys.devices(START, &BEN).iter().map(|it| it.device[0]).collect();
    assert_eq!(held, (32..40).collect::<Vec<_>>());
    // Of the keys they say they hold, two for each device.
    let mut said = real.clone();
    said.set("m", START + DAY);
    said.set("h", (0..99u8).map(|n| hex(&[n; 4])).collect::<Vec<_>>());
    anna.it.prekeys.heard(START, &BEN, &said);
    anna.start(START);
    assert_eq!(anna.kept["fs_peers"].matches(&hex(&[9; 4])).count(), 1);
    assert_eq!((anna.kept["fs_peers"].contains("0f0f0f0f"), anna.kept["fs_peers"].contains("10101010")), (true, false));
    let old = Json::read(&anna.kept["fs_old"]).unwrap();
    assert_eq!(old.get(&hex(&BEN)).unwrap().map().unwrap().0.len(), 8);
    // Of the packets that came the last five thousand.
    let all: Vec<_> = (0..5_300u64).map(|n| vec![format!("{n:016x}"), "01020304".into()]).collect();
    // One sealed to a key since deleted pushes none of them out.
    let gone = vec!["ffffffffffffffff".to_owned(), "0a0b0c0d".into()];
    let (whole, short) = (Json::from(all[..5_000].to_vec()).to_string(), Json::from([&all[5_000..], &[gone]].concat()).to_string());
    let mut keys = Prekeys::read([1; 16], |name| match name {
        "fs_seen" => &whole,
        "seen_env_tail_fs" => &short,
        _ => "",
    });
    keys.unlock(&json!([json!({"i": "01020304", "s": "11".repeat(32), "m": START, "q": "22".repeat(64)})]).to_string());
    keys.save_at = Some(START);
    let writes = keys.save();
    assert_eq!(writes.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["fs_seen", "seen_env_tail_fs"]);
    assert_eq!((writes[0].1.as_str(), writes[1].1.as_str()), (Json::from(all[300..].to_vec()).to_string().as_str(), ""));
}

/// Numbers that look like chance and are the same each time.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % sides
    }

    fn spoil(&mut self, bytes: &mut Vec<u8>) {
        for _ in 0..=self.roll(3) {
            let at = self.roll(bytes.len().max(1));
            match self.roll(6) {
                0 => bytes.truncate(at),
                1 => bytes.insert(at.min(bytes.len()), self.roll(256) as u8),
                2 => bytes.extend_from_within(at.min(bytes.len())..),
                _ if at < bytes.len() => bytes[at] = [0, 0xff, b'"', b'{', b'9', self.roll(256) as u8][self.roll(6)],
                _ => {}
            }
        }
    }
}

#[test]
fn nothing_that_comes_or_was_kept_breaks_it() {
    let mut dice = Dice(1);
    let times = if std::env::var("PACKETS").is_ok() { 20 } else { 1 };
    let (mut anna, mut ben) = (Phone::new(ANNA, 1), Phone::new(BEN, 2));
    ben.it.prekeys.wants_pq = true;
    for i in 0..3 {
        ben.tell(START, &mut anna, &format!("b{i}"));
        anna.tell(START, &mut ben, &format!("a{i}"));
    }
    let packets: Vec<_> = record("boards").iter().take(1).flat_map(|run| list(run.get("steps").unwrap()).to_vec()).collect();
    let mut packets: Vec<_> =
        packets.iter().filter(|it| str(it.get("op").unwrap()) == "take").map(|it| b64(&list(it.get("with").unwrap())[2])).collect();
    let small = anna.it.seal_small(START, &BEN, &PAIR, &text("s", START));
    packets.extend(anna.seal(START, BEN, &text("x", START)));
    packets.extend(split(&small, 60, 6).unwrap());
    for i in 0..400 * times {
        let mut bytes = packets[dice.roll(packets.len())].clone();
        dice.spoil(&mut bytes);
        let now = START + i * 1000;
        ben.take(now, &bytes);
        // The same where it is what was sealed that is spoilt.
        let mut clear = Envelope { fs: anna.it.prekeys.offer(now, &BEN, &ANNA).map(|it| it.write()), ..text("y", now) }.write();
        dice.spoil(&mut clear);
        ben.take(now, &wrap(&ANNA, Form::Shared, &sealed::seal_pair(&PAIR, &clear)));
    }
    // Neither does what is kept, in which each number may be any.
    ben.start(START + 3 * HOUR);
    for i in 0..100 * times {
        let mut kept = ben.kept.clone();
        for text in kept.values_mut() {
            let mut bytes = std::mem::take(text).into_bytes();
            dice.spoil(&mut bytes);
            *text =
                String::from_utf8_lossy(&bytes).replace(&START.to_string()[..9], ["1", "-9223372036854775808", "9223372036854775807"][dice.roll(3)]);
        }
        let now = START + i * HOUR;
        let mut it = Phone { it: Packets::read(BEN, ben.device, now, |name| kept.get(name).map_or("", |it| it)), kept, ..ben };
        it.unlock(now);
        it.seal(now, ANNA, &text("z", now));
        it.take(now, &small);
        it.start(now);
    }
}
