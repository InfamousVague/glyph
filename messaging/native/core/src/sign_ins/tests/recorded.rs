//! What the app's Dart did (`vectors/sign_ins_v1.json`) and the table every app shares (`vectors/sign_in_vectors.json`),
//! done again here.
use super::super::checks::{Answer, Checks, Do as Check, Helper, Stands, is_network};
use super::super::exchanges::{Approval, Asks, Codes, LetIn, Show, Telegram};
use super::super::kept::{SignIn, State};
use super::super::rules::{Case, Failed, Use, choose};
use super::super::switches::{Do, Here, Line, Switches, will_do};
use super::super::{MINUTE, No, SECOND};
use super::world::{SERVICES, World, sign_in, token};
use crate::crypto::tests::fix;
use crate::files::hex;
use crate::json;
use crate::json::{Json, Map};
use std::collections::BTreeMap;
use std::sync::LazyLock;

static DART: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../../vectors/sign_ins_v1.json")).unwrap());

fn all(key: &str) -> impl Iterator<Item = &'static [Json]> {
    DART.get(key).unwrap().list().unwrap().iter().map(|it| it.list().unwrap())
}
fn runs(key: &str) -> &'static [Json] {
    DART.get(key).unwrap().list().unwrap()
}
fn at<'a>(from: &'a Json, key: &str) -> &'a Json {
    from.get(key).unwrap_or_else(|| panic!("no {key}"))
}
fn list(from: &Json) -> &[Json] {
    from.list().unwrap()
}
fn str(from: &Json) -> &str {
    from.str().unwrap()
}
fn int(from: &Json) -> i64 {
    from.int().unwrap()
}
fn is(from: &Json) -> bool {
    from.bool().unwrap_or_else(|| int(from) == 1)
}
fn texts(from: &Json) -> Vec<String> {
    list(from).iter().map(|it| str(it).into()).collect()
}

#[test]
fn the_table_every_app_shares() {
    let table = Json::read(include_str!("../../../vectors/sign_in_vectors.json")).unwrap();
    let cases = list(at(&table, "cases"));
    assert!(cases.len() > 20);
    for case in cases {
        let (it, time, word) = (|key| is(at(case, key)), |key| int(at(case, key)), |key| str(at(case, key)));
        let how = choose(Case {
            mark: word("mark"),
            at: time("at"),
            now: time("now"),
            phone: it("phone"),
            on: it("on"),
            can_connect: it("canConnect"),
            always: it("always"),
            passcode: it("passcode"),
            switched_off: it("switchedOff"),
            asked: it("asked"),
            asked_at: time("askedAt"),
            done: word("done"),
            tried: word("tried"),
            applied: time("applied"),
            failed: &Failed::read(word("failed")),
        });
        let name =
            [("leave", Use::Leave), ("signIn", Use::SignIn), ("askPasscode", Use::AskPasscode)].into_iter().find(|it| it.0 == word("use")).unwrap().1;
        assert_eq!(how, name, "{}", word("what"));
    }
}

#[test]
fn the_same_sign_ins_are_used() {
    for row in all("uses") {
        let [made, now, phone, on, can, always, passcode, off, asked, asked_at, done, tried, applied, failed, how] = row else { panic!() };
        let used = choose(Case {
            mark: "a",
            at: int(made),
            now: int(now),
            phone: is(phone),
            on: is(on),
            can_connect: is(can),
            always: is(always),
            passcode: is(passcode),
            switched_off: is(off),
            asked: is(asked),
            asked_at: int(asked_at),
            done: str(done),
            tried: str(tried),
            applied: int(applied),
            failed: &Failed::read(str(failed)),
        });
        assert_eq!(used, [Use::Leave, Use::SignIn, Use::AskPasscode][int(how) as usize], "{row:?}");
    }
    for row in all("failed") {
        let failed = Failed::read(str(&row[0]));
        assert_eq!(
            (failed.mark.as_str(), failed.times, failed.at, failed.words().as_str()),
            (str(&row[1]), int(&row[2]), int(&row[3]), str(&row[4]))
        );
        let due = [0, 299_999, 300_000, 1_800_000, 10_800_000, 71_999_999, 72_000_000].map(|after| Json::from(failed.due(failed.at + after)));
        assert_eq!(due[..], *list(&row[5]), "{row:?}");
    }
}

#[test]
fn a_sign_in_is_read_and_written_the_same() {
    for row in all("read") {
        let one = SignIn::read(&row[0]);
        assert_eq!(one.is_some(), !row[1].is_null(), "{}", row[0]);
        if let Some(one) = one {
            assert_eq!(Json::from(one.json(Some("here"))).sorted(), row[1].sorted(), "{}", row[0]);
        }
    }
    for row in all("pairs") {
        let (a, b) = (SignIn::read(&row[0]).unwrap(), SignIn::read(&row[1]).unwrap());
        assert_eq!([a.same(&b), a.completes(&b), b.completes(&a)], [is(&row[2]), is(&row[3]), is(&row[4])], "{row:?}");
    }
    for row in all("marks") {
        let cookies = row[0].map().unwrap().0.iter().map(|(name, one)| (name.clone(), str(one).into())).collect();
        assert_eq!(SignIn { cookies, ..SignIn::default() }.mark(), str(&row[1]));
    }
}

#[test]
fn the_same_lines_win() {
    let line = |on: &Json, made: i64, version: &Json| Line { on: is(on), at: made, version: version.str().map(String::from) };
    for row in all("wins") {
        let (a, b) = (line(&row[1], int(&row[0]), &row[2]), line(&row[4], int(&row[3]), &row[5]));
        assert_eq!(a.wins(&b), is(&row[6]), "{row:?}");
    }
    for row in all("listing") {
        assert_eq!(will_do(str(&row[0]), row[1].str()), is(&row[2]), "{row:?}");
    }
    // Two lists joined, as a device joins the account's into its own.
    for row in all("lists") {
        let list = |kept: &Json| Switches::new("", "", &kept.to_string());
        let said = |it: &Switches| it.lines().iter().map(|(id, line)| format!("{id} {}", line.mark())).collect::<Vec<_>>();
        let mut ours = list(&row[0]);
        assert_eq!(said(&ours), texts(&row[2]), "{}", row[0]);
        ours.sync(0);
        ours.todo();
        // A record in which the list is of another version is left as it is, and says nothing.
        ours.read(Ok(Some(json!({"v": 1, "plugins": row[1].clone()}))), 0);
        assert_eq!(said(&ours), texts(&row[3]), "{row:?}");
        let writes = ours.todo().iter().any(|it| matches!(it, Do::Write(_)));
        if at(&row[1], "v").int() == Some(1) && said(&list(&row[1])).is_empty() {
            assert_eq!(writes, !said(&ours).is_empty());
        }
    }
}

/// A device's plugins, as the recording's had them.
struct Plugins {
    it: Switches,
    on: BTreeMap<String, bool>,
    versions: BTreeMap<String, String>,
    chosen: Vec<String>,
    listings: BTreeMap<String, String>,
    signed_in: bool,
    away: bool,
    read: Option<u32>,
    did: Vec<Json>,
    kept: BTreeMap<&'static str, String>,
}

impl Plugins {
    fn show(&mut self) {
        let here = |(id, on): (&String, &bool)| Here {
            id: id.clone(),
            on: *on,
            signed_in: id == "netslack" && self.signed_in,
            version: self.versions.get(id).cloned(),
            chosen: self.chosen.contains(id),
        };
        self.it.here = self.on.iter().map(here).collect();
    }
}

#[derive(Default)]
struct Account {
    record: Option<Json>,
    writes: u32,
    between: Option<usize>,
}

fn settle(devices: &mut [Plugins], account: &mut Account, i: usize, now: i64) {
    loop {
        let todo = devices[i].it.todo();
        if todo.is_empty() {
            return;
        }
        for one in todo {
            match one {
                Do::Read => {
                    let device = &mut devices[i];
                    device.read = Some(account.writes);
                    device.it.read(if device.away { Err(No::Away) } else { Ok(account.record.clone()) }, now);
                }
                Do::Write(whole) => {
                    if let Some(other) = account.between.take() {
                        devices[other].it.sync(now);
                        settle(devices, account, other, now);
                    }
                    let changed = devices[i].read != Some(account.writes);
                    if !changed {
                        account.writes += 1;
                        account.record = Some(whole);
                    }
                    devices[i].it.written(if changed { Err(No::Changed) } else { Ok(()) }, now);
                }
                Do::Turn(id, on) => {
                    let device = &mut devices[i];
                    device.did.push(format!("{id} {}", if on { "on" } else { "off" }).into());
                    device.on.insert(id.clone(), on);
                    // The registry tells of it, as of any switch.
                    device.it.switched(&id, on, None, now);
                    device.show();
                    device.it.done(&id, true, now);
                }
                Do::Fetch(id, version) => {
                    let device = &mut devices[i];
                    let pack = id[1..].to_owned();
                    let listed = device.listings.get(&pack).cloned();
                    let done = match listed.as_deref() {
                        Some("never") => true,
                        Some(listed) if will_do(listed, version.as_deref()) => {
                            device.did.push(format!("{pack}@{listed}").into());
                            device.on.insert(id.clone(), true);
                            device.versions.insert(id.clone(), listed.into());
                            device.it.switched(&id, true, Some(listed), now);
                            true
                        }
                        _ => false,
                    };
                    device.show();
                    device.it.done(&id, done, now);
                }
                Do::Keep(name, word) => {
                    devices[i].kept.insert(name, word);
                }
            }
        }
    }
}

#[test]
fn three_devices_switch_the_same() {
    for (number, run) in runs("switches").iter().enumerate() {
        let mut account = Account::default();
        let words = |from: &Json| from.map().unwrap().0.iter().map(|(id, it)| (id.clone(), str(it).to_owned())).collect::<BTreeMap<_, _>>();
        let start = |it: &Json| {
            let mut device = Plugins {
                it: Switches::new("acct", "", ""),
                on: at(it, "plugins").map().unwrap().0.iter().map(|(id, on)| (id.clone(), is(on))).collect(),
                versions: words(at(it, "versions")),
                chosen: texts(at(it, "chosen")),
                listings: words(at(it, "listings")),
                signed_in: false,
                away: false,
                read: None,
                did: vec![],
                kept: BTreeMap::new(),
            };
            device.it.dice = Some(|bytes| bytes.fill(0));
            device.show();
            device
        };
        let mut devices: Vec<_> = list(at(run, "start")).iter().map(start).collect();
        for step in list(at(run, "steps")) {
            let step = list(step);
            let (now, i) = (int(&step[0]), int(&step[1]) as usize);
            let device = &mut devices[i];
            match str(&step[2]) {
                "press" => {
                    let (id, on) = (str(&step[3]), is(&step[4]));
                    device.on.insert(id.into(), on);
                    if !device.chosen.iter().any(|it| it == id) {
                        device.chosen.push(id.into());
                    }
                    if let Some(version) = step[5].str().filter(|_| on) {
                        device.versions.insert(id.into(), version.into());
                    }
                    device.show();
                    device.it.switched(id, on, step[5].str(), now);
                }
                "sync" => device.it.sync(now),
                "clash" => {
                    account.between = Some(int(&step[3]) as usize);
                    device.it.sync(now);
                }
                "away" => device.away = is(&step[3]),
                on @ ("on" | "off") => device.it.set_on(on == "on", now),
                "signed" => {
                    device.signed_in = is(&step[3]);
                    device.show();
                }
                _ => {
                    device.listings.insert(str(&step[3]).into(), "2.0.0".into());
                    device.it.look_again(now);
                }
            }
            settle(&mut devices, &mut account, i, now);
            account.between = None;
        }
        let now = int(at(run, "end"));
        for i in 0..3 {
            devices[i].away = false;
            devices[i].it.set_on(true, now);
            settle(&mut devices, &mut account, i, now);
        }
        for i in [0, 1, 2].repeat(3) {
            devices[i].it.sync(now);
            settle(&mut devices, &mut account, i, now);
        }
        let marks: BTreeMap<_, _> = devices[0].it.lines().iter().map(|(id, line)| (id.clone(), line.mark())).collect();
        assert_eq!(marks, words(at(run, "list")), "run {number}");
        for (device, i) in devices.iter().zip(0..) {
            let on: Map = Map(device.on.iter().map(|(id, on)| (id.clone(), (*on).into())).collect());
            assert_eq!(Json::from(on), at(run, "plugins").list().unwrap()[i].sorted(), "run {number}, device {i}");
            let lines: BTreeMap<_, _> = device.it.lines().iter().map(|(id, line)| (id.clone(), line.mark())).collect();
            assert_eq!(lines, marks);
        }
        // What is kept is of the same form, so an app that has just been updated goes on with it.
        let state = at(run, "state");
        let ours = Json::read(&devices[0].kept[Switches::LIST]).unwrap();
        assert_eq!(ours.sorted(), state.sorted(), "run {number}");
        let again = Switches::new("acct", "", &state.to_string());
        assert_eq!(again.lines().iter().map(|(id, line)| (id.clone(), line.mark())).collect::<BTreeMap<_, _>>(), marks);
    }
}

#[test]
fn three_devices_end_signed_in_to_the_same() {
    for (number, run) in runs("orders").iter().enumerate() {
        let mut world = World::new(is(at(run, "words")), 0);
        for step in list(at(run, "steps")) {
            let step = list(step);
            world.now = int(&step[0]);
            let i = int(&step[1]) as usize;
            match str(&step[2]) {
                "in" => world.signs_in(i, str(&step[3]), sign_in(str(&step[4]), str(&step[5]))),
                "out" => world.signs_out(i, str(&step[3])),
                "off" => world.switches_off(i, str(&step[3])),
                "on" => world.switches_on(i, str(&step[3])),
                "pull" => world.pull(i),
                "clash" => {
                    world.between = Some(int(&step[3]) as usize);
                    world.pull_sign_ins(i);
                    world.between = None;
                }
                "away" => world.devices[i].away = is(&step[3]),
                "link" => world.link_away = is(&step[3]),
                _ => world.devices[i].refused = is(&step[3]),
            }
        }
        world.comes_level();
        // What differs, in the words of the end that is ours.
        let mut ours = vec![];
        for (i, there) in list(at(run, "in")).iter().enumerate() {
            for id in SERVICES {
                let (theirs, net) = (list(at(there, id)), &world.devices[i].nets[id]);
                let mut tokens = [net.inside.iter().map(token).collect(), texts(&theirs[1])];
                tokens.iter_mut().for_each(|it| it.sort());
                if net.state as i64 != int(&theirs[0]) || tokens[0] != tokens[1] {
                    ours.push(format!("{i} {id} {}", tokens[0].join(" ")));
                }
                assert_eq!(net.asks_passcode && net.state == State::SignedOut, is(&theirs[2]), "run {number}: {id} on {i}");
            }
        }
        for id in SERVICES {
            let theirs = at(run, "kept").get(id);
            let theirs = theirs.map(|it| (int(it.get("at").or(it.get("gone")).unwrap()), it.get("tokens").map(texts).unwrap_or_default()));
            let kept = world.kept(id);
            if kept != theirs {
                ours.push(format!("kept {id} {}", kept.unwrap().1.join(" ")));
            }
        }
        let expected = DIFFERS.iter().find(|it| it.0 == number).map_or(&[][..], |it| it.1);
        assert_eq!(ours, expected, "run {number}");
        for (device, theirs) in world.devices.iter().zip(run.get("choices").and_then(Json::list).unwrap_or_default()) {
            // Kept under the same names. That a sign-in was told, and dealt with, is noted here as soon as it is so.
            let same = |it: &(&String, &str)| {
                it.0.starts_with("curl_") && !it.1.is_empty() && !["due", "applied", "others"].contains(&it.0.split('_').nth(1).unwrap())
            };
            let kept: BTreeMap<_, _> = device.kept.iter().map(|(name, word)| (name, word.as_str())).filter(same).collect();
            assert_eq!(kept, theirs.map().unwrap().0.iter().map(|(name, word)| (name, str(word))).filter(same).collect(), "run {number}");
        }
    }
}

/// The runs that end otherwise here than in the Dart, and how.
const DIFFERS: [(usize, &[&str]); 10] = [
    // A workspace signed in to on another device a moment before is added, where the Dart wrote over it.
    (10, &["0 slack tok0 tok1 tok2 tok3", "kept slack tok3 tok2 tok0 tok1"]),
    (16, &["0 slack bad1 tok2 tok3", "kept slack tok3 tok2 bad1"]),
    // The one workspace it had and was signed out of is not among those that are added to it later.
    (22, &["0 slack tok2"]),
    // Signing out is kept also where the account had nothing of the network, or only an older signing out.
    (19, &["kept slack "]),
    (23, &["kept slack "]),
    // What was signed out of here is not used again when the phone or the computer that follows it still has it.
    (33, &["1 slack "]),
    (37, &["0 slack "]),
    (67, &["1 slack "]),
    // A phone takes what the account keeps also when it is read for the computer that asked.
    (70, &["0 instagram tok0"]),
    (88, &["0 slack bad3 tok0 tok2 tok4"]),
];

/// Telegram as the recording has it: its state and what it asks for, a digit each.
fn telegram(it: &mut Approval, how: i64, can: bool, off_by_hand: bool, on: i64) {
    let asks = [Asks::Nothing, Asks::Number, Asks::More, Asks::More, Asks::More, Asks::Elsewhere][(how % 10) as usize];
    it.telegram = Telegram { ready: how / 10 == 3, signing_in: how / 10 == 2, asks, can, off_by_hand, on: Some(on) };
}

#[test]
fn a_phone_is_let_in_to_telegram_the_same() {
    const NAMES: [&str; 3] = ["phone", "mac", "pc"];
    for (number, run) in runs("approvals").iter().enumerate() {
        let mut devices = [0, 1, 2].map(|i| {
            fix(&[i; 16]);
            Approval::new("", "")
        });
        let named = |body: &Json| {
            let words = (0..3).fold(body.to_string(), |all, i| all.replace(&hex(&[i; 16]), NAMES[i as usize]));
            Json::read(&words).unwrap()
        };
        let (mut on, mut off, mut had, mut up) = ([0; 3], [false; 3], [10, 20, 20], true);
        let mut kept = [(); 3].map(|_| [String::new(), String::new()]);
        let mut link = String::new();
        for (count, step) in list(run).iter().enumerate() {
            let step = list(step);
            let (now, i, what) = (int(&step[0]), int(&step[1]) as usize, str(&step[2]));
            let states: Vec<_> = list(&step[4]).iter().map(int).collect();
            match what {
                "on" => on[i] = now,
                "off" => on[i] = 0,
                "hand" => off[i] = !off[i],
                "up" => up = !up,
                _ => {}
            }
            if !matches!(what, "say" | "read" | "wait") {
                had[i] = states[i];
            }
            for k in 0..3 {
                telegram(&mut devices[k], had[k], k == 0, off[k], on[k]);
            }
            match what {
                "say" => devices[i].say(),
                "read" => devices[i].read(),
                // Closed, it is signed out for a moment, and may then begin anew by itself.
                "closed" => {
                    telegram(&mut devices[i], 10, i == 0, off[i], on[i]);
                    devices[i].changed();
                    telegram(&mut devices[i], states[i], i == 0, off[i], on[i]);
                }
                _ => {}
            }
            devices[i].changed();
            let (mut said, mut asks, mut approved) = (vec![], 0, vec![]);
            if what == "link" {
                link = format!("tg://login?token={count}");
                devices[0].link(Some(&link));
            }
            for now in (now..=now + if what == "wait" { 21 * SECOND } else { 0 }).step_by(1000) {
                devices.iter_mut().for_each(|it| it.tick(now));
                loop {
                    let todo: Vec<_> = (0..3).flat_map(|k| devices[k].todo().into_iter().map(move |one| (k, one))).collect();
                    if todo.is_empty() {
                        break;
                    }
                    for (k, one) in todo {
                        match one {
                            LetIn::Say(ref body) | LetIn::SayLink(ref body) => {
                                said.push(json!([NAMES[k], up, named(body)]));
                                if matches!(one, LetIn::Say(_)) {
                                    devices[k].sent(up, now);
                                }
                                (0..3).filter(|it| *it != k && up).for_each(|it| devices[it].heard(body));
                            }
                            LetIn::Begin => {
                                said.push(json!([NAMES[k], "on"]));
                                telegram(&mut devices[k], states[k], k == 0, off[k], on[k]);
                                devices[k].begun(now);
                            }
                            // One it gave and that was not used yet is given again.
                            LetIn::AskLink if states[0] == 25 => devices[k].link(Some(&link)),
                            LetIn::AskLink => asks += 1,
                            LetIn::Approve(link) => approved.push(json!([k as i64, link])),
                            LetIn::Keep(name, word) => kept[k][usize::from(name == Approval::IN_ON)] = word,
                        }
                    }
                }
            }
            had.copy_from_slice(&states);
            let here = format!("run {number}, step {count}: {}", Json::from(step.to_vec()));
            assert_eq!(Json::from(said), step[3], "{here}");
            assert_eq!((asks, Json::from(approved)), (int(&step[5]), step[6].clone()), "{here}");
            assert_eq!(kept.iter().map(|it| it.concat()).collect::<Vec<_>>(), texts(&step[7]), "{here}");
        }
    }
}

#[test]
fn a_code_is_on_the_computer_the_same() {
    for (number, run) in runs("codes").iter().enumerate() {
        let (mut phone, mut mac) = (Codes::new(false, "Phone"), Codes::new(true, " Mac "));
        let (service, mut up, mut now) = (str(at(run, "service")), true, 0);
        // Which linking a word is of, by the order they began in.
        let mut linkings: Vec<String> = vec![];
        for (count, step) in list(at(run, "steps")).iter().enumerate() {
            let step = list(step);
            let was_asking = phone.asking();
            let mut waits = 0;
            match str(&step[0]) {
                "show" => phone.show(service, str(&step[1]), now),
                "refresh" => phone.refresh(str(&step[1])),
                "end" => phone.end(),
                "close" => mac.put_away(),
                "up" => up = !up,
                "wait" => waits = 6,
                "long" => waits = 180,
                _ => {
                    let [to, body] = list(&step[1]) else { panic!() };
                    if int(to) == 1 { &mut mac } else { &mut phone }.heard(body, now);
                }
            }
            let mut said = vec![];
            for _ in 0..=waits {
                phone.tick(now);
                mac.tick(now);
                loop {
                    let todo: Vec<_> = phone.todo().into_iter().map(|it| (true, it)).chain(mac.todo().into_iter().map(|it| (false, it))).collect();
                    if todo.is_empty() {
                        break;
                    }
                    for (by_phone, one) in todo {
                        let asked = matches!(one, Show::Ask(_));
                        let (Show::Ask(body) | Show::Say(body)) = one else { continue };
                        let (from, to) = if by_phone { (&mut phone, &mut mac) } else { (&mut mac, &mut phone) };
                        let id = str(at(&body, "id")).to_owned();
                        if !linkings.contains(&id) {
                            linkings.push(id.clone());
                        }
                        let mut tidy = body.map().unwrap().clone();
                        tidy.set("id", linkings.iter().position(|it| *it == id).unwrap() as i64);
                        said.push(json!([if by_phone { "Phone" } else { " Mac " }, tidy]));
                        if up {
                            to.heard(&body, now);
                        }
                        if asked {
                            from.sent(up);
                        }
                    }
                }
                now += SECOND;
            }
            now -= SECOND;
            let here = format!("run {number}, step {count}: {}", Json::from(step.to_vec()));
            assert_eq!(Json::from(said), step[2], "{here}");
            let shown = mac.shown().map_or(Json::Null, |it| json!([it.service.as_str(), it.code.as_str(), it.from.as_str()]));
            assert_eq!((shown, phone.on(), phone.asking()), (step[3].clone(), step[4].str(), is(&step[5])), "{here}");
            // Each that pressed for it is told how it went.
            let told = list(&step[6]).iter().map(|it| is(&list(it)[1])).next_back();
            assert_eq!(told, (was_asking || str(&step[0]) == "show").then(|| phone.on().is_some()).filter(|_| !phone.asking()), "{here}");
        }
    }
}

#[test]
fn the_connections_are_seen_to_the_same() {
    const STANDS: [Stands; 8] =
        [Stands::Nowhere, Stands::Connecting, Stands::Up, Stands::Silent, Stands::Lost, Stands::Down, Stands::Offline, Stands::Held];
    for (number, run) in runs("checks").iter().enumerate() {
        let mut checks = Checks::default();
        checks.online = true;
        let ids = ["a", "b"];
        let mut says = [(); 2].map(|_| Some(json!({"connected": true, "answered": true})));
        let (mut begins, mut there) = ([true; 2], [true; 2]);
        for (count, step) in list(run).iter().enumerate() {
            let step = list(step);
            let (now, what, more) = (int(&step[0]), str(&step[1]), &step[2]);
            let (id, value) = more.list().map_or((more, more), |it| (&it[0], &it[1]));
            let i = usize::from(id.str() == Some("b"));
            let signed_in = |there: [bool; 2]| ids.iter().zip(there).filter(|it| it.1).map(|it| it.0.to_string()).collect::<Vec<_>>();
            match what {
                "start" => {
                    if is(more) {
                        says = [(); 2].map(|_| Some(json!({"connected": false})));
                    }
                    checks.signed_in(&signed_in(there), now);
                }
                "look" | "sleep" => checks.look(now),
                "says" => says[i] = Some(value.clone()).filter(|it| !it.is_null()),
                "up" | "down" => checks.said(ids[i], what == "up", now),
                "hand" | "check" => checks.check(ids[i], what == "hand", now),
                "online" => checks.online = is(more),
                "seen" => checks.seen(is(more), now),
                "out" => {
                    there[i] = is(value);
                    checks.signed_in(&signed_in(there), now);
                }
                _ => begins[i] = is(value),
            }
            let mut did = vec![];
            loop {
                let mut todo = checks.todo();
                if todo.is_empty() {
                    break;
                }
                // Whether the device is online is looked up for one that did not answer, while the others do.
                let well = |id: &str| says[usize::from(id == "b")].as_ref().is_some_and(|it| Answer::read(it, false).answered);
                todo.sort_by_key(|it| matches!(it, Check::Ask { id, .. } if !well(id)));
                for one in todo {
                    match one {
                        Check::Ask { number, id, by_hand } => {
                            let i = usize::from(id == "b");
                            did.push(json!([id, if by_hand { "ask now" } else { "ask" }]));
                            checks.answered(number, says[i].as_ref().map(|it| Answer::read(it, false)), now);
                        }
                        Check::Slept(id) => did.push(json!([id, "slept"])),
                        Check::Begin(id) => {
                            let i = usize::from(id == "b");
                            did.push(json!([id.as_str(), "begin", begins[i]]));
                            if begins[i] {
                                checks.begun(&id, now);
                            }
                        }
                        Check::Changed => {}
                    }
                }
            }
            let here = format!("run {number}, step {count}: {}", Json::from(step.to_vec()));
            // What one of them does first says nothing of the other.
            let each = |all: &[Json]| ids.map(|id| all.iter().filter(|it| str(&list(it)[0]) == id).cloned().collect::<Vec<_>>());
            assert_eq!(each(&did), each(list(&step[3])), "{here}");
            assert_eq!(ids.map(|id| checks.stands(id, now)), [0, 1].map(|i| STANDS[int(&list(&step[4])[i]) as usize]), "{here}");
        }
    }
}

#[test]
fn an_answer_is_read_the_same() {
    for row in all("answers") {
        let read = Answer::read(&row[0], is(&row[1]));
        let theirs = Answer {
            connected: is(&row[2]),
            answered: is(&row[3]),
            heard: row[4].int(),
            took: row[5].int(),
            held: row[6].str().map(String::from),
            phone_idle: is(&row[7]),
            out: texts(&row[8]),
        };
        assert_eq!(read, theirs, "{row:?}");
    }
    for row in all("networks") {
        assert_eq!(is_network(str(&row[0])), is(&row[1]), "{row:?}");
    }
    let mut helper = Helper::default();
    for (ends, seconds) in runs("waits").iter().enumerate().skip(1) {
        helper.up(0);
        helper.ended(true, MINUTE);
        assert_eq!(helper.wake(), Some(MINUTE + int(seconds) * SECOND), "after {ends}");
    }
}
