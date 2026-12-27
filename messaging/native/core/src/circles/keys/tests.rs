use super::*;
use crate::circles::inboxes::tests::{SEED, person, recorded, sign, text};
use crate::crypto::sha256;
use serde_json::{Value, json};

const PURPOSES: [Purpose; 5] = [Purpose::Circle, Purpose::Space, Purpose::Files, Purpose::WebMember, Purpose::Call];

fn purpose(name: &Value) -> Purpose {
    PURPOSES.into_iter().find(|it| it.name() == text(name)).unwrap()
}

fn bytes(hex: &Value) -> Vec<u8> {
    unhex(text(hex)).unwrap()
}

fn number(value: &Value) -> i64 {
    value.as_i64().unwrap()
}

fn all(value: &Value) -> &[Value] {
    value.as_array().unwrap()
}

/// The start of a text's hash, however its fields lie.
fn digest(text: &str) -> String {
    hex(&sha256(Json::read(text).unwrap().sorted().to_string().as_bytes()))[..12].into()
}

/// `got` with one of its bits turned, where `at` says which byte.
fn bent(mut packet: Vec<u8>, at: &Value) -> Vec<u8> {
    if let Some(at) = at.as_u64() {
        packet[at as usize] ^= 1;
    }
    packet
}

/// A message that hands out a key, with the length of all that is another each time it is made.
fn shape(said: &Json) -> String {
    let mut said: Value = serde_json::from_str(&said.to_string()).unwrap();
    for boxed in said["x"].as_array_mut().unwrap() {
        for name in ["o", "c", "s"] {
            if boxed[name].is_string() {
                boxed[name] = json!(text(&boxed[name]).len());
            }
        }
    }
    said.to_string()
}

/// A device of the recording: whose it is, their key pair, its keys, and the text of them last kept.
struct Device {
    id: String,
    own: Vec<u8>,
    by: Vec<u8>,
    keys: CircleKeys,
    kept: String,
}

impl Device {
    fn set(&mut self, own: &Value) {
        (self.keys.inbox.key, self.keys.inbox.kem) = (bytes(&own["i"]).into(), Some(bytes(&own["iq"]).into()));
    }
}

/// Every step of what the Dart did that kept these before (`vectors/keys_v1.json`): what it answered, how the circle then
/// stood, and what it kept.
#[test]
fn a_circle_goes_as_it_was_recorded() {
    let told = recorded();
    let (seed, key) = (text(&told["circle"]["seed"]), bytes(&told["circle"]["key"]));
    let stages: Vec<(Vec<String>, i64)> =
        all(&told["circle"]["stages"]).iter().map(|it| (serde_json::from_value(it["may"].clone()).unwrap(), number(&it["gv"]))).collect();
    let circle = |stage: &Value| {
        let (admins, generation) = &stages[number(stage) as usize];
        Circle { seed, key: &key, admins, generation: *generation }
    };
    for (n, run) in all(&told["runs"]).iter().enumerate() {
        let said: Vec<Json> = all(&run["said"]).iter().map(|it| Json::read(text(it)).unwrap()).collect();
        let inbox = |at: &Value| {
            let it = &run["inboxes"][number(at) as usize];
            let who = &told["people"][text(&run["devices"][number(&it["dev"]) as usize][0])]["id"];
            SaidInbox::read(text(who), &Json::read(&it["said"].to_string()).unwrap()).unwrap().check(seed).unwrap()
        };
        let shapes = |got: &Value| all(got).iter().map(|it| shape(&said[number(it) as usize])).collect::<Vec<_>>();
        let mut devices: Vec<Device> = vec![];
        let mut packets: Vec<Vec<u8>> = vec![];
        for (i, step) in all(&run["steps"]).iter().enumerate() {
            let (now, d, op, got) = (number(&step["now"]), number(&step["d"]) as usize, all(&step["op"]), &step["got"]);
            let at = format!("step {i} of run {n}: {}", step["op"]);
            if d == devices.len() {
                let who = &told["people"][text(&run["devices"][d][0])];
                let keys = CircleKeys::read("", text(&run["devices"][d][1]), now).unwrap();
                devices.push(Device { id: text(&who["id"]).into(), own: bytes(&who["own"]), by: bytes(&who["key"]), keys, kept: String::new() });
                devices[d].set(&step["own"]);
            } else if op[0] == "start" {
                devices[d].keys = CircleKeys::read(&devices[d].kept, "", now).unwrap();
            }
            let device = &mut devices[d];
            let keys = &mut device.keys;
            match text(&op[0]) {
                "start" => {}
                "rotate" => {
                    let circle = circle(&op[1]);
                    let draft = keys.new_key(&circle, &device.by, now);
                    assert_eq!(draft.is_some(), got.is_array(), "{at}");
                    if let Some(mut draft) = draft {
                        draft.0.key = Key::new(bytes(&step["key"]).try_into().unwrap());
                        draft.0.epoch.commit = commit(seed, draft.0.epoch.number, &draft.0.key);
                        let signature = sign(&device.own, &draft.words());
                        let new = keys.made(draft, &signature, now).unwrap();
                        let to: Vec<Inbox> = all(&op[2]).iter().map(inbox).filter(|it| it.id != device.id || it.device != keys.device).collect();
                        let made = hand_out(&key, &new, &to);
                        assert_eq!(made.iter().map(shape).collect::<Vec<_>>(), shapes(got), "{at}");
                        for to in to {
                            let device = devices.iter().find(|it| it.keys.device == to.device).unwrap();
                            let owns = |own: &Own| public_key(&own.key).as_ref() == Some(&to.key);
                            let has = owns(&device.keys.inbox) || device.keys.old.iter().any(|own| owns(own) && !own.is_over(now));
                            let opened = made.iter().find_map(|it| device.keys.unboxed(&circle, &device.id, &new.epoch, it, now));
                            assert_eq!(opened, has.then(|| new.key.clone()), "{at}");
                        }
                    }
                }
                "take" => {
                    let bent = op[2].as_str().map(|it| Json::read(it).unwrap());
                    let said = bent.as_ref().unwrap_or_else(|| &said[number(&op[2]) as usize]);
                    let taken = keys.take(&circle(&op[1]), &device.id, said, now);
                    assert_eq!(json!([taken.key, taken.news]), *got, "{at}");
                }
                "hint" => assert_eq!(keys.hint(seed, number(&op[1]), now), *got, "{at}"),
                "seal" => {
                    let (base, purpose, clear) = (bytes(&told["bases"][text(&op[1])]), purpose(&op[1]), bytes(&op[2]));
                    let sealed = ring(keys, seed).seal(&base, purpose, &clear);
                    assert_eq!(sealed.as_ref().map(Vec::len), got.as_str().map(|it| it.len() / 2), "{at}");
                    if let Some(sealed) = sealed {
                        let theirs = bytes(got);
                        if theirs.starts_with(b"GE1") {
                            assert_eq!(sealed[..11], theirs[..11], "{at}");
                        }
                        assert!(clear.is_empty() || ring(keys, seed).open(&base, purpose, &sealed, now).clear == Some(clear), "{at}");
                        packets.push(theirs);
                    }
                }
                "packet" => packets.push(bytes(got)),
                "open" => {
                    let opened = ring(keys, seed).open(
                        &bytes(&told["bases"][text(&op[2])]),
                        purpose(&op[3]),
                        &bent(packets[number(&op[1]) as usize].clone(), &op[4]),
                        now,
                    );
                    assert_eq!(json!([opened.clear.as_ref().map(|it| hex(it)), opened.unknown, opened.stale]), *got, "{at}");
                }
                "hand" => {
                    let made = hand_on(&key, &keys.owed(seed, number(&op[3]), number(&op[4])), &inbox(&op[2]));
                    assert_eq!(made.iter().map(shape).collect::<Vec<_>>(), shapes(got), "{at}");
                }
                "note" => keys.note_said(seed, now),
                "kept" => {
                    if op[1] == true {
                        keys.kept_inbox(seed, now);
                    }
                    if op[2] == true {
                        keys.changing_again(seed);
                    }
                }
                "renew" => assert_eq!(keys.renew_inbox(now), *got, "{at}"),
                "forget" => keys.forget(seed),
                "wipe" => keys.wipe(now),
                other => panic!("{other}"),
            }
            let device = &mut devices[d];
            if step["own"].is_object() {
                device.set(&step["own"]);
            }
            // The Dart left a circle of which it knew only when something was last said in the text until it next wrote it.
            if let Some(kept) = device.keys.changed().filter(|kept| op[0] != "forget" || digest(kept) == step["kept"]) {
                device.kept = kept;
            }
            let keys = &device.keys;
            let due = |devices, wait| keys.renew_at(seed, devices, wait).is_some_and(|at| at <= now);
            let known = keys.known(seed);
            let bits = [
                keys.lacking(seed),
                keys.circles.get(seed).is_some_and(Held::split),
                keys.should_change_again(seed),
                keys.keep_inbox_now(seed, now),
                due(3, 0),
                due(1001, HOUR),
                due(10_001, 0),
                ring(keys, seed).stale(0, now),
                ring(keys, seed).stale(known.saturating_sub(1), now),
                ring(keys, seed).stale(known, now),
            ];
            let bits: String = bits.map(|it| if it { '1' } else { '0' }).iter().collect();
            assert_eq!(json!([keys.current(seed).map(Epoch::name), keys.newest(seed).map(Epoch::name), known, bits]), step["at"], "{at}");
            assert_eq!(digest(&device.kept), step["kept"], "{at}");
        }
    }
}

#[test]
fn what_was_kept_is_read_as_it_was_recorded() {
    for case in all(&recorded()["kept"]) {
        let (what, now, before) = (text(&case["what"]), number(&case["now"]), text(&case["text"]));
        let mut keys = CircleKeys::read(before, &"e".repeat(32), now).unwrap();
        assert_eq!(keys.changed().is_some(), case["wrote"], "{what}");
        keys.kept_inbox("z", now);
        let mut kept = Json::read(&keys.changed().unwrap()).unwrap();
        let Json::Map(map) = &mut kept else { panic!() };
        let newer = Json::read(before).and_then(|it| it.get("new").cloned());
        assert_eq!(map.remove("new"), newer, "{what}: what a newer build keeps survives");
        let then = text(&case["then"]);
        let Some(mut then) = Json::read(then).filter(|it| it.map().is_some()) else {
            assert_eq!(digest(&kept.to_string()), then, "{what}");
            continue;
        };
        let Json::Map(told) = &mut then else { panic!() };
        // What was made anew is another each time, and a circle of which nothing is known is not kept any more.
        for name in ["i", "iq"].iter().filter(|name| !before.contains(told.get(name).unwrap().str().unwrap())) {
            assert_eq!(map.get(name).unwrap().str().map(str::len), told.get(name).unwrap().str().map(str::len), "{what}");
            map.set(name, told.get(name).unwrap().clone());
        }
        if let Some(Json::Map(circles)) = &mut told.0.iter_mut().find(|(name, _)| name == "c").map(|it| &mut it.1) {
            circles.0.retain(|(_, it)| it.to_string() != r#"{"h":[],"k":{}}"#);
        }
        assert_eq!(kept.sorted().to_string(), then.to_string(), "{what}");
    }
}

#[test]
fn a_blend_goes_as_it_was_recorded() {
    let told = recorded();
    for (n, run) in all(&told["blends"]).iter().enumerate() {
        let seed = |at: &Value| text(&run["seeds"][number(at) as usize]);
        let base = |name: &Value| bytes(&run["bases"][text(name)]);
        let (mut keys, mut other) = (BlendKeys::default(), BlendKeys::default());
        let mut packets = vec![];
        for (i, step) in all(&run["steps"]).iter().enumerate() {
            let (now, op, got) = (number(&step["now"]), all(&step["op"]), &step["got"]);
            let at = format!("step {i} of blend {n}: {}", step["op"]);
            if step["turn"] == true {
                std::mem::swap(&mut keys, &mut other);
            }
            match text(&op[0]) {
                "wait" => {}
                "take" => {
                    let key = &bytes(&run["keys"][number(&op[3]) as usize])[usize::from(op[5] == true)..];
                    assert_eq!(keys.take(seed(&op[1]), number(&op[2]), key, op[4] == true, now), *got, "{at}");
                }
                "seal" => {
                    let (seed, clear) = (seed(&op[1]), bytes(&op[3]));
                    let sealed = keys.seal(seed, &base(&op[2]), purpose(&op[2]), &clear);
                    assert_eq!(sealed.is_some(), got.is_string(), "{at}");
                    if let Some(sealed) = sealed {
                        let theirs = bytes(got);
                        assert_eq!((sealed.len(), &sealed[..7]), (theirs.len(), &theirs[..7]), "{at}");
                        assert!(clear.is_empty() || keys.open(seed, &base(&op[2]), purpose(&op[2]), &sealed, now).clear == Some(clear), "{at}");
                        packets.push(theirs);
                    }
                }
                "packet" => packets.push(bytes(got)),
                "open" => {
                    let packet = bent(packets[number(&op[1]) as usize].clone(), &op[5]);
                    let it = keys.open(seed(&op[2]), &base(&op[3]), purpose(&op[4]), &packet, now);
                    assert_eq!(json!([it.clear.as_ref().map(|it| hex(it)), it.unknown, it.stale, it.plain]), *got, "{at}");
                }
                "forget" => keys.forget(seed(&op[1])),
                "settled" => assert_eq!(keys.settled(seed(&op[1])), *got, "{at}"),
                "open again" => keys = BlendKeys::read(&keys.json()),
                other => panic!("{other}"),
            }
            for (stands, seed) in all(&step["at"]).iter().zip(all(&run["seeds"])) {
                let newest = keys.newest(text(seed));
                assert_eq!(newest, stands[0], "{at}");
                assert!(newest == 0 || keys.stale(text(seed), newest - 1, now) == stands[1], "{at}");
            }
            assert_eq!(digest(&keys.json().to_string()), step["kept"], "{at}");
        }
    }
    for case in all(&told["blends kept"]) {
        let read = BlendKeys::read(&Json::read(text(&case[0])).unwrap());
        assert_eq!(read.json().sorted().to_string(), text(&case[1]));
    }
}

/// `vectors/seals_v1.json`: what an app in use kept, was handed and sealed.
#[test]
fn what_is_out_there_opens() {
    let told: Value = serde_json::from_str(include_str!("../../../vectors/seals_v1.json")).unwrap();
    let (seed, admins) = (text(&told["circle"]["s"]), [text(&told["same"]["id"]).to_owned()]);
    let key = hmac(&unhex(seed).unwrap(), b"ghost-net circle key\x01");
    let circle = Circle { seed, key: &key, admins: &admins, generation: 0 };
    let mut keys = CircleKeys::read(text(&told["circle inbox"]), "", NOW).unwrap();
    let me = name_of(&public_key(&sha256(b"sealed forms: them")).unwrap()).unwrap();
    for said in all(&told["circle keys"]).iter().flat_map(all) {
        assert!(keys.take(&circle, &me, &Json::read(&said.to_string()).unwrap(), NOW).key);
    }
    let sealed = base64::decode(text(&told["circle words"])).unwrap();
    let clear = "Tea at four? 🫖 \"quoted\" \\ and a line\nbreak";
    assert_eq!(keys.open(seed, &key, Purpose::Circle, &sealed, NOW).clear.as_deref(), Some(clear.as_bytes()));
}

#[test]
fn keys_go_into_messages_of_the_sizes_they_did_and_grow_as_old() {
    let told = recorded();
    let epoch = Epoch::read(&Json::read(&header()).unwrap()).unwrap();
    for case in all(&told["batches"]) {
        let boxes = all(&case[0]).iter().map(|size| json!({"s": "x".repeat(number(size) as usize)}));
        let made = messages(&epoch, boxes.map(|it| Json::read(&it.to_string()).unwrap()));
        let shapes = made.iter().map(|it| json!([it.get("t").unwrap().str(), it.get("x").unwrap().list().unwrap().len()]));
        assert_eq!(Value::from_iter(shapes), case[1]);
    }
    for case in all(&told["every"]) {
        assert_eq!(renew_every(number(&case[0]) as usize), number(&case[1]));
    }
}

// --- the rules, each by itself: person 1 is the owner, 2 an admin, 3 and 4 members -----------------------------------

const NOW: i64 = 1_800_000_000_000;
const KEY: [u8; 32] = [7; 32];
const BASE: [u8; 32] = [8; 32];

fn header() -> String {
    let (own, by, id) = person(1);
    let mut epoch =
        Epoch { seed: SEED.into(), number: 1, commit: "ab".repeat(32), by: id, by_key: hex(&by), at: NOW, admins: 3, signature: String::new() };
    epoch.signature = hex(&sign(&own, &epoch.words()));
    epoch.json().to_string()
}

fn admins() -> Vec<String> {
    vec![person(1).2, person(2).2]
}

fn circle(admins: &[String]) -> Circle<'_> {
    Circle { seed: SEED, key: &KEY, admins, generation: 3 }
}

fn device(n: u8) -> CircleKeys {
    CircleKeys::read("", &hex(&[n; 16]), NOW).unwrap()
}

/// The inbox of person `n`'s device, as the others have it.
fn inbox(keys: &CircleKeys, n: u8) -> Inbox {
    let (own, by, id) = person(n);
    let said = keys.inbox(&by, true).unwrap();
    let signatures = said.words(SEED).iter().map(|words| sign(&own, words)).collect();
    SaidInbox::read(&id, &said.signed(signatures)).unwrap().check(SEED).unwrap()
}

/// Person `n` changes the circle's key.
fn change(keys: &mut CircleKeys, n: u8, to: &[Inbox], now: i64) -> Vec<Json> {
    let (own, by, _) = person(n);
    let draft = keys.new_key(&circle(&admins()), &by, now).unwrap();
    let signature = sign(&own, &draft.words());
    hand_out(&KEY, &keys.made(draft, &signature, now).unwrap(), to)
}

fn give(keys: &mut CircleKeys, n: u8, said: &[Json], now: i64) -> Vec<Taken> {
    said.iter().map(|said| keys.take(&circle(&admins()), &person(n).2, said, now)).collect()
}

/// The keys of a circle after they went to where they are used.
fn ring(keys: &CircleKeys, seed: &str) -> Ring {
    Ring::read(&keys.ring(seed).write()).unwrap()
}

fn seals(keys: &CircleKeys, clear: &str) -> Option<Vec<u8>> {
    ring(keys, SEED).seal(&BASE, Purpose::Space, clear.as_bytes())
}

fn opens(keys: &CircleKeys, packet: &[u8], now: i64) -> Opened {
    ring(keys, SEED).open(&BASE, Purpose::Space, packet, now)
}

fn fresh(clear: &str) -> Opened {
    Opened { clear: Some(clear.into()), ..Opened::default() }
}

/// Written out here as everyone else's app has it.
#[test]
fn a_packet_is_laid_out_as_ever_and_bound_to_its_head_and_its_purpose() {
    let mut keys = device(1);
    change(&mut keys, 1, &[], NOW);
    let (epoch, key) = keys.circles[SEED].current().map(|(epoch, key)| (epoch.clone(), key.clone())).unwrap();
    assert_eq!(epoch.commit, hex(&hmac(&key[..], format!("ghost-circle commit v1|{SEED}|1").as_bytes())));
    for (purpose, name) in PURPOSES.into_iter().zip(["circle", "space", "files", "web member", "call"]) {
        let head = [&b"GE1\0\0\0\x01"[..], &unhex(&epoch.commit[..8]).unwrap()].concat();
        let under = hkdf(&BASE, &key[..], format!("ghost-circle epoch v1|{name}|1").as_bytes(), 32);
        let theirs = [&head[..], &seal(&under, &[&head[..], b"|", name.as_bytes()].concat(), b"tea")].concat();
        assert_eq!(ring(&keys, SEED).open(&BASE, purpose, &theirs, NOW), fresh("tea"));

        let ours = ring(&keys, SEED).seal(&BASE, purpose, b"tea").unwrap();
        assert_eq!((ours.len(), &ours[..11]), (theirs.len(), &head[..]));
        for other in PURPOSES {
            assert_eq!(ring(&keys, SEED).open(&BASE, other, &ours, NOW).clear.is_some(), other == purpose);
        }
        for at in 0..ours.len() {
            assert_eq!(ring(&keys, SEED).open(&BASE, purpose, &bent(ours.clone(), &json!(at)), NOW).clear, None, "byte {at}");
        }
    }
    let mut blends = BlendKeys::default();
    blends.take(SEED, 258, &KEY, false, NOW);
    let under = hkdf(&BASE, &KEY, b"ghost-blend v1|call|258", 32);
    let theirs = [&b"GB1\0\0\x01\x02"[..], &seal(&under, b"GB1\0\0\x01\x02|call", b"tea")].concat();
    assert_eq!(blends.open(SEED, &BASE, Purpose::Call, &theirs, NOW), fresh("tea"));
    assert_eq!(blends.open(SEED, &BASE, Purpose::Space, &theirs, NOW).clear, None);
}

#[test]
fn a_key_reaches_each_device_it_was_boxed_for_and_no_other() {
    let (mut owner, mut maya, mut sam) = (device(1), device(3), device(4));
    let said = change(&mut owner, 1, &[inbox(&maya, 3)], NOW);
    assert_eq!(give(&mut maya, 3, &said, NOW), [Taken { news: true, key: true }]);
    assert_eq!(give(&mut sam, 4, &said, NOW), [Taken { news: true, key: false }]);
    let packet = seals(&owner, "hello").unwrap();
    assert_eq!(opens(&maya, &packet, NOW), fresh("hello"));
    assert_eq!(opens(&sam, &packet, NOW), Opened { unknown: true, ..Opened::default() });
    // The same again tells nobody anything.
    assert_eq!(give(&mut maya, 3, &said, NOW), [Taken::default()]);
    assert_eq!(give(&mut sam, 4, &said, NOW), [Taken::default()]);
    // Sam's name on Maya's box opens nothing.
    let hers = said[0].to_string().replace(&person(3).2, &person(4).2).replace(&maya.device, &sam.device);
    assert_eq!(give(&mut sam, 4, &[Json::read(&hers).unwrap()], NOW), [Taken::default()]);
}

#[test]
fn a_key_is_boxed_with_ml_kem_too_where_an_inbox_has_it_and_the_circle_is_not_too_large() {
    let (mut owner, maya) = (device(1), device(3));
    let kem = |said: &[Json]| said[0].get("x").unwrap().list().unwrap()[0].get("c").is_some();
    let mut to = vec![inbox(&maya, 3)];
    assert!(kem(&change(&mut owner, 1, &to, NOW)));
    // These have no key at all, and get no box.
    to.resize(MOST_KEM_BOXES, Inbox { key: vec![], ..to[0].clone() });
    assert!(kem(&change(&mut owner, 1, &to, NOW)));
    to.push(to[1].clone());
    let said = change(&mut owner, 1, &to, NOW);
    assert!(!kem(&said));
    assert_eq!(said.len(), 1);
}

#[test]
fn only_the_owner_and_the_admins_change_a_circles_key() {
    let mut keys = device(3);
    assert!(keys.new_key(&circle(&admins()), &person(3).1, NOW).is_none());
    let mut admin = device(2);
    let said = change(&mut admin, 2, &[inbox(&keys, 3)], NOW);
    let owner_only = [person(1).2];
    assert_eq!(keys.take(&circle(&owner_only), &person(3).2, &said[0], NOW), Taken::default());
    assert_eq!(keys.known(SEED), 0);
    // Nor is it another circle's, whoever signed it.
    let everyone = admins();
    let other = Circle { seed: "another", ..circle(&everyone) };
    assert_eq!(keys.take(&other, &person(3).2, &said[0], NOW), Taken::default());

    assert!(give(&mut keys, 3, &said, NOW)[0].key);
    // Whoever made it is no admin any more, and it is still the circle's key: the one before is the one to fear.
    assert_eq!(keys.take(&circle(&owner_only), &person(3).2, &said[0], NOW), Taken::default());
    assert_eq!(keys.current(SEED).unwrap().number, 1);
}

#[test]
fn a_header_counts_only_as_it_was_signed() {
    let good = Json::read(&header()).unwrap();
    let trusted = |header: &Json| Epoch::read(header).is_some_and(|it| it.trusted(&admins()));
    assert!(trusted(&good));
    let (_, by, id) = person(2);
    let changes: [(&str, Json); 8] = [
        ("s", "another".into()),
        ("e", 2.into()),
        ("c", "ac".repeat(32).into()),
        ("by", id.into()),
        ("k", hex(&by).into()),
        ("at", (NOW + 1).into()),
        ("gv", 4.into()),
        ("sig", "00".repeat(64).into()),
    ];
    for (name, one) in changes {
        let mut changed = good.map().unwrap().clone();
        changed.set(name, one);
        assert!(!trusted(&changed.into()), "{name}");
    }
    for number in [0, -1, LAST_EPOCH + 1, 1 << 32, i64::MAX] {
        let mut changed = good.map().unwrap().clone();
        changed.set("e", number);
        assert_eq!(Epoch::read(&changed.into()), None);
    }
}

#[test]
fn a_signature_over_other_words_makes_no_key() {
    let mut keys = device(1);
    let draft = keys.new_key(&circle(&admins()), &person(1).1, NOW).unwrap();
    let signature = sign(&person(2).0, &draft.words());
    assert!(keys.made(draft, &signature, NOW).is_none());
    assert_eq!(keys.known(SEED), 0);
}

#[test]
fn a_box_with_another_key_than_its_header_names_is_not_taken() {
    let (mut owner, mut maya) = (device(1), device(3));
    let to = inbox(&maya, 3);
    change(&mut owner, 1, &[], NOW);
    let mut key = owner.owed(SEED, 0, 0).remove(0);
    key.key[0] ^= 1;
    let said = hand_on(&KEY, &[key], &to);
    assert_eq!(give(&mut maya, 3, &said, NOW), [Taken { news: true, key: false }]);
    assert!(maya.lacking(SEED));
}

#[test]
fn nothing_is_sealed_while_a_newer_key_is_known_and_not_held() {
    let (mut owner, mut maya) = (device(1), device(3));
    let to = [inbox(&maya, 3)];
    // Before the first, everything goes by the link's own key.
    let plain = seals(&maya, "hello").unwrap();
    assert_eq!(opens(&owner, &plain, NOW), Opened { plain: true, ..fresh("hello") });
    // The circle's record names the first.
    assert!(maya.hint(SEED, 1, NOW));
    assert!(maya.lacking(SEED) && seals(&maya, "hello").is_none());
    let said = change(&mut owner, 1, &to, NOW);
    give(&mut maya, 3, &said, NOW);
    assert!(!maya.lacking(SEED) && seals(&maya, "hello").is_some());
    // The second's header comes with no box in it.
    change(&mut owner, 1, &[], NOW);
    let hint = owner.newest(SEED).unwrap().said();
    assert_eq!(give(&mut maya, 3, &[hint], NOW), [Taken { news: true, key: false }]);
    assert!(maya.lacking(SEED) && seals(&maya, "hello").is_none());
    // It asks with the one it has, is handed what it lacks, and goes on.
    assert_eq!(maya.asking(SEED, Json::Null).to_string(), r#"{"t":"k?","ke":1,"ik":null}"#);
    let owed = hand_on(&KEY, &owner.owed(SEED, 1, 0), &to[0]);
    assert_eq!(give(&mut maya, 3, &owed, NOW), [Taken { news: true, key: true }]);
    assert!(seals(&maya, "hello").unwrap().starts_with(b"GE1\0\0\0\x02"));
}

#[test]
fn a_hint_is_news_only_where_it_names_a_later_epoch_than_was_known() {
    let mut keys = device(3);
    let said = change(&mut device(1), 1, &[], NOW);
    assert_eq!([0, -1, LAST_EPOCH + 1, i64::MAX, i64::MIN].map(|number| keys.hint(SEED, number, NOW)), [false; 5]);
    give(&mut keys, 3, &said, NOW);
    assert_eq!([1, 3, 3, 2].map(|number| keys.hint(SEED, number, NOW)), [false, true, false, false]);
    assert_eq!(keys.known(SEED), 3);
    assert!(keys.hint(SEED, LAST_EPOCH, NOW));
    // There is no number left for one more.
    assert!(keys.new_key(&circle(&admins()), &person(1).1, NOW).is_none());
}

#[test]
fn what_comes_under_an_older_key_is_taken_for_two_minutes() {
    let (mut owner, mut maya) = (device(1), device(3));
    let to = [inbox(&maya, 3)];
    let plain = seals(&owner, "before any").unwrap();
    let said = change(&mut owner, 1, &to, NOW);
    give(&mut maya, 3, &said, NOW);
    let first = seals(&owner, "under the first").unwrap();
    let said = change(&mut owner, 1, &to, NOW);
    give(&mut maya, 3, &said, NOW + 5 * MINUTE);
    let learned = NOW + 5 * MINUTE;
    for (packet, stale) in [(&plain, true), (&first, true), (&seals(&owner, "now").unwrap(), false)] {
        assert!(!opens(&maya, packet, learned + 2 * MINUTE).stale);
        let late = opens(&maya, packet, learned + 2 * MINUTE + 1);
        assert_eq!((late.stale, late.clear.is_some()), (stale, true));
        // Whoever has just started has heard nothing on its way.
        let again = CircleKeys::read(
            &maya
                .changed()
                .or_else(|| {
                    maya.changed = true;
                    maya.changed()
                })
                .unwrap(),
            "",
            learned,
        )
        .unwrap();
        assert_eq!(opens(&again, packet, learned).stale, stale);
    }
}

#[test]
fn what_was_sealed_long_ago_still_opens() {
    let mut owner = device(1);
    let mut sealed = vec![];
    for week in 0..120 {
        let now = NOW + week * 7 * DAY;
        change(&mut owner, 1, &[], now);
        sealed.push(ring(&owner, SEED).seal(&BASE, Purpose::Files, week.to_string().as_bytes()).unwrap());
        owner.renew_inbox(now);
    }
    let now = NOW + 1000 * DAY;
    let owner = CircleKeys::read(&owner.changed().unwrap(), "", now).unwrap();
    for (week, packet) in sealed.iter().enumerate() {
        assert_eq!(ring(&owner, SEED).open(&BASE, Purpose::Files, packet, now).clear, Some(week.to_string().into()));
    }
}

#[test]
fn of_two_keys_made_at_once_the_lower_commitment_stands_and_the_others_maker_changes_it_once() {
    let (mut owner, mut admin, mut maya) = (device(1), device(2), device(3));
    let to = [inbox(&maya, 3)];
    let by_owner = change(&mut owner, 1, &[to[0].clone(), inbox(&admin, 2)], NOW);
    let by_admin = change(&mut admin, 2, &[to[0].clone(), inbox(&owner, 1)], NOW);
    let [ours, theirs] = [&owner, &admin].map(|it| it.newest(SEED).unwrap().commit.clone());
    let lowest = ours.clone().min(theirs);
    give(&mut owner, 1, &by_admin, NOW);
    give(&mut admin, 2, &by_owner, NOW);
    // In whichever order they come.
    let mut sam = device(4);
    give(&mut sam, 4, &by_owner, NOW);
    give(&mut sam, 4, &by_admin, NOW);
    give(&mut maya, 3, &by_admin, NOW);
    give(&mut maya, 3, &by_owner, NOW);
    for keys in [&mut owner, &mut admin, &mut maya, &mut sam] {
        assert_eq!(keys.newest(SEED).unwrap().commit, lowest);
        // None is due by the calendar until that is settled.
        keys.note_said(SEED, NOW + 1);
        assert_eq!(keys.renew_at(SEED, 1, 0), None);
    }
    assert_eq!(opens(&maya, &seals(&owner, "hello").unwrap(), NOW + DAY), fresh("hello"));
    assert!(!maya.should_change_again(SEED));
    let (loser, winner) = if ours == lowest { (&mut admin, &owner) } else { (&mut owner, &admin) };
    assert!(loser.should_change_again(SEED) && !winner.should_change_again(SEED));
    loser.changing_again(SEED);
    assert!(!loser.should_change_again(SEED));
}

#[test]
fn a_device_long_away_is_owed_every_key_since_and_whoever_came_back_only_those_after() {
    let (mut owner, mut maya) = (device(1), device(3));
    let to = [inbox(&maya, 3)];
    let packets: Vec<_> = (0..4)
        .map(|day| {
            let said = change(&mut owner, 1, if day == 0 { &to } else { &[] }, NOW + day * DAY);
            give(&mut maya, 3, &said, NOW + day * DAY);
            seals(&owner, &day.to_string()).unwrap()
        })
        .collect();
    let numbers = |since, after| owner.owed(SEED, since, after).iter().map(|it| it.epoch.number).collect::<Vec<_>>();
    assert_eq!((numbers(1, 0), numbers(0, NOW + DAY), numbers(9, 0), numbers(0, i64::MAX)), (vec![2, 3, 4], vec![3, 4], vec![], vec![]));
    let owed = hand_on(&KEY, &owner.owed(SEED, 1, 0), &to[0]);
    assert!(give(&mut maya, 3, &owed, NOW + 4 * DAY).iter().all(|it| it.key));
    for (day, packet) in packets.iter().enumerate() {
        assert_eq!(opens(&maya, packet, NOW).clear, Some(day.to_string().into()));
    }
}

#[test]
fn a_new_key_is_due_by_the_circles_size_once_something_was_said_under_the_last() {
    let mut keys = device(1);
    assert_eq!(keys.renew_at(SEED, 1, 0), None);
    keys.note_said(SEED, NOW);
    assert_eq!(keys.renew_at(SEED, 1, HOUR), Some(NOW + HOUR));
    change(&mut keys, 1, &[], NOW);
    assert_eq!(keys.renew_at(SEED, 1, 0), None);
    keys.note_said(SEED, NOW + 1);
    let due = |devices| keys.renew_at(SEED, devices, HOUR).map(|at| (at - HOUR - NOW) / DAY);
    assert_eq!([1, 1000, 1001, 10_000, 10_001].map(due), [Some(7), Some(7), Some(14), Some(14), Some(30)]);
}

#[test]
fn the_owner_and_admins_here_take_turns_and_so_do_the_devices_of_one() {
    let here = ["a", "b", "c"].map(String::from);
    let wait = |me, device| turn(me, device, &here);
    assert_eq!(wait("a", "0000"), 0);
    assert_eq!(wait("c", "0000"), 2 * HOUR);
    assert_eq!(wait("b", "001fffff"), HOUR + MINUTE);
    assert_eq!((wait("a", "é"), wait("a", "")), (0, 0));
}

#[test]
fn a_device_has_another_inbox_each_week_and_opens_boxes_for_the_old_one_for_38_days() {
    let (mut owner, mut maya) = (device(1), device(3));
    let old = inbox(&maya, 3);
    assert!(!maya.renew_inbox(NOW + 7 * DAY - 1));
    assert_eq!(maya.inbox_at(), NOW + 7 * DAY);
    let put_away = NOW + 7 * DAY;
    assert!(maya.renew_inbox(put_away));
    assert_ne!(inbox(&maya, 3).key, old.key);
    let said = change(&mut owner, 1, std::slice::from_ref(&old), NOW);
    let kept = maya.changed().unwrap();
    let takes = |now| give(&mut CircleKeys::read(&kept, "", put_away).unwrap(), 3, &said, now)[0].key;
    assert!(takes(put_away + 38 * DAY - 1));
    assert!(!takes(put_away + 38 * DAY));
    // They are gone from what is kept, too.
    let mut later = CircleKeys::read(&kept, "", put_away + 38 * DAY).unwrap();
    assert!(!later.changed().unwrap().contains(r#""q":"#));
    // A clock that was a day or more ahead when it was made is no reason to keep it for longer.
    assert!(!maya.renew_inbox(put_away - DAY));
    assert!(maya.renew_inbox(put_away - DAY - 1));
}

#[test]
fn a_device_says_its_inbox_to_be_kept_once_a_day_and_when_it_is_another() {
    let mut keys = device(1);
    assert!(keys.keep_inbox_now(SEED, NOW));
    keys.kept_inbox(SEED, NOW);
    assert!(!keys.keep_inbox_now(SEED, NOW + DAY));
    assert!(keys.keep_inbox_now(SEED, NOW + DAY + 1));
    keys.kept_inbox(SEED, NOW + 7 * DAY - 1);
    keys.renew_inbox(NOW + 7 * DAY);
    assert!(keys.keep_inbox_now(SEED, NOW + 7 * DAY));
}

#[test]
fn it_asks_for_a_key_once_in_half_a_minute_and_at_once_for_a_newer_one() {
    let mut keys = device(3);
    assert!(keys.may_ask(SEED, NOW) && !keys.may_ask(SEED, NOW + ASK_EVERY - 1) && keys.may_ask(SEED, NOW + ASK_EVERY));
    keys.hint(SEED, 1, NOW);
    assert!(keys.may_ask(SEED, NOW + ASK_EVERY) && !keys.may_ask(SEED, NOW + ASK_EVERY));
    keys.ask_again(SEED);
    assert!(keys.may_ask(SEED, NOW + ASK_EVERY));
}

#[test]
fn a_text_that_can_not_be_read_is_not_written_over() {
    for kept in ["{", "nothing", "[]", "5", "null"] {
        assert!(CircleKeys::read(kept, "", NOW).is_none(), "{kept}");
    }
}

#[test]
fn what_a_newer_version_keeps_survives() {
    let kept = format!(r#"{{"c":{{"{SEED}":{{"h":[],"k":{{}},"z":1}}}},"y":[2]}}"#);
    let mut keys = CircleKeys::read(&kept, "", NOW).unwrap();
    change(&mut keys, 1, &[], NOW);
    let kept = Json::read(&keys.changed().unwrap()).unwrap();
    assert_eq!(kept.get("y").unwrap().to_string(), "[2]");
    assert_eq!(kept.get("c").unwrap().get(SEED).unwrap().get("z"), Some(&Json::Int(1)));
}

#[test]
fn whoever_leaves_or_signs_out_leaves_no_key_behind() {
    let mut keys = device(1);
    change(&mut keys, 1, &[], NOW);
    keys.note_said(SEED, NOW);
    keys.kept_inbox(SEED, NOW);
    keys.renew_inbox(NOW + 7 * DAY);
    let mut left = CircleKeys::read(&keys.changed().unwrap(), "", NOW).unwrap();
    left.forget(SEED);
    assert!(!left.changed().unwrap().contains(SEED));
    keys.wipe(NOW);
    let kept = keys.changed().unwrap();
    assert!(!kept.contains(SEED) && kept.contains(r#""io":[]"#) && !kept.contains(&hex(&left.inbox.key)));
}

#[test]
fn a_blend_keeps_six_keys_and_replaces_one_only_by_the_hosts_own_record() {
    let mut keys = BlendKeys::default();
    let packets: Vec<_> = (1..=7u8)
        .map(|n| {
            assert!(keys.take(SEED, n.into(), &[n; 32], false, NOW + i64::from(n)));
            keys.seal(SEED, &BASE, Purpose::Space, &[n]).unwrap()
        })
        .collect();
    let open = |keys: &BlendKeys, n: usize, now| keys.open(SEED, &BASE, Purpose::Space, &packets[n - 1], now);
    // The first has gone, and is no newer one that could be asked for.
    assert_eq!(open(&keys, 1, NOW), Opened::default());
    let learned = NOW + 7;
    assert!(!open(&keys, 6, learned + 2 * MINUTE).stale);
    assert!(open(&keys, 6, learned + 2 * MINUTE + 1).stale);
    assert!(!open(&keys, 7, learned + DAY).stale);

    assert!(!keys.take(SEED, 7, &[9; 32], false, NOW) && open(&keys, 7, NOW).clear.is_some() && !keys.settled(SEED));
    assert!(keys.take(SEED, 7, &[9; 32], true, NOW) && open(&keys, 7, NOW).clear.is_none());
    assert!(!keys.take(SEED, 7, &[9; 32], true, NOW));
    // To be said again, once, whenever the chat next opens.
    let mut keys = BlendKeys::read(&keys.json());
    assert!(keys.settled(SEED) && !keys.settled(SEED));

    let mut other = BlendKeys::default();
    assert_eq!(other.seal(SEED, &BASE, Purpose::Space, b"tea"), None);
    assert!(open(&other, 7, NOW).unknown);
    for (epoch, key) in [(0, 32), (-1, 32), (1 << 32, 32), (1, 31), (1, 33), (1, 0)] {
        assert!(!other.take(SEED, epoch, &vec![1; key], true, NOW));
    }
    let plain = seal(&BASE, BOUND, b"tea");
    assert_eq!(other.open(SEED, &BASE, Purpose::Space, &plain, NOW), Opened { plain: true, ..fresh("tea") });
}

// --- what is out to do harm ------------------------------------------------------------------------------------------

/// An admin who makes a header a second takes neither the room for them nor the place of the key that is held.
#[test]
fn headers_without_a_key_are_kept_up_to_a_number() {
    let (mut owner, mut maya) = (device(1), device(3));
    let said = change(&mut owner, 1, &[inbox(&maya, 3)], NOW);
    give(&mut maya, 3, &said, NOW);
    for _ in 0..MOST_UNHELD + 20 {
        let said = change(&mut owner, 1, &[], NOW);
        assert!(give(&mut maya, 3, &said, NOW)[0].news);
    }
    let held = &maya.circles[SEED];
    assert_eq!((held.epochs.len(), held.known() as usize), (MOST_UNHELD + 1, MOST_UNHELD + 21));
    assert_eq!(maya.current(SEED).unwrap().number, 1);
    // One older than all of them is passed over, however often it is said.
    let old = owner.owed(SEED, 1, 0).remove(0).epoch.said();
    assert_eq!(give(&mut maya, 3, &[old.clone(), old], NOW), [Taken::default(); 2]);
}

/// Made from the number before, the same each time.
struct Dice(u64);

impl Dice {
    fn below(&mut self, most: usize) -> usize {
        self.0 = self.0.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(0x1405_7b7e_f767_814f);
        (self.0 >> 33) as usize % most
    }
    /// The text with some of it lost, doubled, or put for something else.
    fn spoil(&mut self, text: &str) -> String {
        let mut all: Vec<char> = text.chars().collect();
        for _ in 0..1 + self.below(3) {
            let at = self.below(all.len());
            match self.below(5) {
                0 => all.truncate(at),
                1 => all[at] = ['0', '"', '}', ']', '-', 'é', '9', '\u{1f375}'][self.below(8)],
                2 => all.insert(at, ['0', '"', ',', '9', 'A', 'z'][self.below(6)]),
                3 => drop(all.drain(at..(at + self.below(40)).min(all.len()))),
                _ => all.extend_from_within(at..),
            }
            if all.is_empty() {
                all.push('{');
            }
        }
        all.into_iter().collect()
    }
    /// The JSON with one of the things in it put for something else, however deep.
    fn swap(&mut self, it: &mut Json) {
        match it {
            Json::List(all) if !all.is_empty() && self.below(4) > 0 => {
                let at = self.below(all.len());
                self.swap(&mut all[at]);
            }
            Json::Map(all) if !all.0.is_empty() && self.below(6) > 0 => {
                let at = self.below(all.0.len());
                self.swap(&mut all.0[at].1);
            }
            _ => {
                let odd = [
                    "null",
                    "0",
                    "-1",
                    "1e3",
                    "9223372036854775807",
                    "-9223372036854775808",
                    "4294901760",
                    "\"\"",
                    "\"é\"",
                    "\"00\"",
                    "[]",
                    "{}",
                    "[null]",
                    "true",
                ];
                *it = Json::read(odd[self.below(odd.len())]).unwrap();
            }
        }
    }
}

#[test]
fn nothing_said_or_kept_stops_it() {
    let mut dice = Dice(1);
    let (mut owner, maya) = (device(1), device(3));
    let to = inbox(&maya, 3);
    let mut said = change(&mut owner, 1, std::slice::from_ref(&to), NOW);
    said.extend(hand_on(&KEY, &owner.owed(SEED, 0, 0), &to));
    let ik = {
        let (own, by, _) = person(3);
        let draft = maya.inbox(&by, true).unwrap();
        let signatures = draft.words(SEED).iter().map(|words| sign(&own, words)).collect();
        draft.signed(signatures)
    };
    owner.renew_inbox(NOW + 7 * DAY);
    owner.note_said(SEED, NOW);
    let kept = owner.changed().unwrap();
    let packet = seals(&owner, "hello").unwrap();
    let mut keys = device(3);
    let mut book = super::super::inboxes::Inboxes::default();
    for _ in 0..500 {
        for of in [&said[0], &said[1], &ik] {
            let spoilt = if dice.below(2) == 0 {
                Json::read(&dice.spoil(&of.to_string()))
            } else {
                let mut swapped = of.clone();
                dice.swap(&mut swapped);
                Some(swapped)
            };
            let Some(spoilt) = spoilt else { continue };
            keys.take(&circle(&admins()), &person(3).2, &spoilt, NOW);
            if let Some(said) = SaidInbox::read(&person(3).2, &spoilt) {
                book.heard(SEED, said, dice.below(2) == 0);
            }
        }
        let now = [0, NOW, i64::MAX, i64::MIN][dice.below(4)];
        let mut swapped = Json::read(&kept).unwrap();
        dice.swap(&mut swapped);
        for kept in [dice.spoil(&kept), swapped.to_string()] {
            if let Some(mut odd) = CircleKeys::read(&kept, "", now) {
                odd.renew_inbox(now);
                odd.note_said(SEED, now);
                odd.renew_at(SEED, 1, i64::MAX);
                odd.keep_inbox_now(SEED, now);
                odd.may_ask(SEED, now);
                opens(&odd, &packet, now);
                seals(&odd, "hello");
                odd.changed();
            }
            if let Some(kept) = Json::read(&kept) {
                BlendKeys::read(&kept).json();
            }
        }
        let mut bytes = packet[..dice.below(packet.len() + 1)].to_vec();
        if !bytes.is_empty() {
            let at = dice.below(bytes.len());
            bytes[at] = dice.below(256) as u8;
        }
        opens(&owner, &bytes, now);
        BlendKeys::default().open(SEED, &BASE, Purpose::Call, &bytes, now);
    }
    assert!(book.count() <= 8);
    assert!(keys.known(SEED) <= 1);
}
