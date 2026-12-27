//! Starting over against what today's Dart did (`vectors/account_afresh_v1.json`): runs cut off at every step, with a relay that
//! says anything; and the files that go over. Then the rules, by name.
use super::afresh::{Afresh, Do, FIRST_TURN, Left, Not, Now, Progress, Relay, number_before};
use super::backup::{Carried, PasswordKey, Stretch};
use super::entry::{self, Here, Me};
use super::my_files::{self, Drive, File, Going};
use super::testing::{bent, int, list, read, text};
use super::words::Words;
use crate::circles::{owner_move_words, was_words};
use crate::crypto::{public_key, signed_by, tests::fix, verify};
use crate::files::{hex, unhex};
use crate::json;
use crate::json::{Json, Map};
use crate::locks::tests::Dice;
use crate::signed::Move;
use std::sync::LazyLock;
use zeroize::Zeroizing;

static RECORDED: LazyLock<Json> = LazyLock::new(|| read(include_str!("../../vectors/account_afresh_v1.json").trim()));

fn recorded(name: &str) -> &'static [Json] {
    list(RECORDED.get(name).unwrap())
}
fn at<'a>(it: &'a Json, key: &str) -> &'a str {
    it.get_str(key).unwrap()
}
fn carried() -> Carried {
    let list = || Zeroizing::new(Json::List(vec![]));
    Carried { username: "maya".into(), name: "".into(), bio: "".into(), lists_key: Zeroizing::default(), friends: list(), circles: list() }
}
fn here(id: &str) -> Here {
    let me = Me { by: id.into(), name: "A device".into(), platform: "macos".into(), hub: String::new() };
    Here { me, keeps_words: true, ..Here::default() }
}
/// The device as it was then.
fn who(it: &Json) -> Now<'_> {
    Now { address: at(it, "address"), device: at(it, "device"), id: at(it, "id") }
}
/// The body of a signed request, without what differs each time.
fn bare(ask: &Json) -> String {
    let mut body = read(at(ask, "body")).into_map();
    body.remove("at");
    Json::from(body).to_string()
}

/// One of the things done, as the recording has it. None for what it hasn't: today's app does it elsewhere.
fn line(it: &entry::Do) -> Option<String> {
    let line = match it {
        entry::Do::WipeInbox => json!(["wipe"]),
        entry::Do::Keep(name, value) => json!(["secret", *name, value.as_str()]),
        entry::Do::Choose(name @ ("acct_joined" | "acct_sealed"), _) => json!(["choice", *name]),
        entry::Do::Choose("kept_not_for" | "acct_note", _) | entry::Do::Turn { .. } | entry::Do::Not(_) => return None,
        entry::Do::Choose(name, value) => json!(["choice", *name, value.as_str()]),
        entry::Do::Become(secret) => json!(["become", hex(secret)]),
        entry::Do::Done { .. } => json!(["restart"]),
        _ => panic!(),
    };
    Some(line.to_string())
}

/// One run as it was, a turn at a time.
struct Run {
    it: Afresh,
    /// What is in the key store.
    kept: String,
    /// The number that the device was given, and by which identity its connection stands.
    number: String,
    by: &'static str,
}

impl Run {
    /// Does what is to be done, by what happened then.
    fn go(&mut self, events: &[Json], here_: Now, now: i64) {
        let mut events = events.iter().filter(|it| list(it)[0] != "kept".into()).peekable();
        let mut done = vec![];
        loop {
            let todo = self.it.todo();
            if todo.is_empty() {
                break;
            }
            for one in todo {
                match one {
                    Do::Keep(it) => self.kept = it.to_string(),
                    Do::Switch => {
                        let kept = read(&self.kept);
                        if kept.get("nd").is_none() && at(&kept, "od") == here_.device {
                            fix(&unhex(&self.number).unwrap());
                        }
                        self.it.switch(carried(), here(self.by), here_.device, now);
                    }
                    Do::Step(step) => done.extend(line(&step)),
                    Do::Moved(it) => assert_eq!(it.new, here_.id),
                    Do::Ask(ask) => {
                        let [_, was, answer] = list(events.next().unwrap()) else { panic!() };
                        assert_eq!(at(&ask, "dir"), at(was, "dir"));
                        match at(&ask, "dir") {
                            "acct-hello" => assert_eq!(ask, *was),
                            "move" => assert_eq!(ask.get("move").unwrap().get("n"), was.get("n")),
                            "acct-put" => {
                                let body = read(at(&ask, "body"));
                                assert_eq!([at(&body, "a"), at(&body, "id")], [at(was, "a"), at(was, "id")]);
                            }
                            "acct-devices" => {
                                assert!(self.kept.contains(at(read(at(&ask, "body")).get("add").unwrap(), "d")), "its number is kept first");
                                assert_eq!(bare(&ask), bare(was));
                            }
                            "acct-move" => {
                                assert_eq!(
                                    (bare(&ask), at(&ask, "sig").len(), at(&ask, "sig2").len()),
                                    (bare(was), at(was, "sig").len(), at(was, "sig2").len())
                                );
                                assert_ne!(ask.get("sig"), ask.get("sig2"));
                            }
                            other => panic!("{other}"),
                        }
                        self.it.heard(Some(answer).filter(|it| !it.is_null()), here_, now);
                    }
                    Do::Tell => {
                        let mut next = |name: &str| events.next_if(|it| list(it)[0] == name.into());
                        if list(next("ready").unwrap())[1].bool() == Some(false) {
                            continue;
                        }
                        let of = |it: &'static str, all: Option<&Json>| {
                            list(&list(all.unwrap())[1])
                                .iter()
                                .map(|one| (text(&list(one)[0]).to_owned(), list(one)[1].bool().unwrap(), it))
                                .collect::<Vec<_>>()
                        };
                        let (friends, circles) = (of("f", next("friends")), of("c", next("circles")));
                        let computers = next("computers").is_some_and(|it| list(it)[1].bool() == Some(true));
                        let [_, from, to, files, is_over] = list(next("drive").unwrap()) else { panic!() };
                        assert_eq!(self.it.files().unwrap().map(|it| hex(&it)), [text(from), text(to)]);
                        let each = |all: &'_ [(String, bool, &str)]| all.iter().map(|it| (it.0.clone(), it.1)).collect::<Vec<_>>();
                        let (friends, circles) = (each(&friends), each(&circles));
                        fn borrowed(all: &[(String, bool)]) -> Vec<(&str, bool)> {
                            all.iter().map(|it| (it.0.as_str(), it.1)).collect()
                        }
                        self.it.told(
                            &borrowed(&friends),
                            &borrowed(&circles),
                            computers,
                            (files.map().unwrap().clone(), is_over.bool().unwrap()),
                            now,
                        );
                    }
                }
            }
        }
        let is_joined = |it: &Json| list(it).get(1) == Some(&"acct_joined".into());
        let mut was: Vec<_> = events.map(|it| if is_joined(it) { json!(["choice", "acct_joined"]).to_string() } else { it.to_string() }).collect();
        was.sort();
        done.sort();
        assert_eq!(done, was);
    }

    /// What is kept, as it was then. `was`: where the number of the new account isn't in it, as today's app keeps that only once
    /// the account is made, it isn't asked for.
    fn is(&self, was: &Json) {
        let mut ours = Json::read(&self.kept).unwrap_or(Json::Null);
        let theirs = Json::read(was.get_str("kept").unwrap_or_default()).unwrap_or(Json::Null);
        if let Json::Map(all) = &mut ours {
            if all.get("mv").is_some() {
                all.set("mv", 0);
            }
            if theirs.get("nd").is_none() {
                all.remove("nd");
            }
        }
        let sorted = |it: &Json| it.sorted().to_string();
        assert_eq!(sorted(&ours), sorted(&theirs));
        let progress = self.it.progress().map(|it| {
            let Progress { has_switched, is_done, relay, friends, circles, computers, files, are_files_done, problem, .. } = it;
            let number = |it: Option<i64>| it.map_or(Json::Null, Into::into);
            let relay = relay.map_or(Json::Null, |it| match it {
                Relay::Ok => "ok".into(),
                Relay::Contested => "contested".into(),
                Relay::Beaten => "beaten".into(),
            });
            let is_contested = relay != Json::Null && relay != "ok".into();
            let problem = problem.map_or(Json::Null, Into::into);
            json!([
                is_done,
                has_switched,
                relay,
                friends.0 as i64,
                number(friends.1),
                circles.0 as i64,
                number(circles.1),
                computers,
                files.0,
                number(files.1),
                are_files_done,
                problem,
                is_contested
            ])
        });
        assert_eq!(progress.unwrap_or(Json::Null), *was.get("progress").unwrap());
    }
}

#[test]
fn a_run_goes_on_where_it_was_as_it_did() {
    for run in recorded("runs") {
        let [turns, first] = [run.get("turns").unwrap(), run.get("first").unwrap()];
        let made = read(at(run, "made"));
        let now = int(made.get("at").unwrap());
        let states = || [first].into_iter().chain(list(turns).iter().map(|it| &list(it)[3]));
        let number = states().filter_map(|it| Some(Json::read(it.get_str("kept")?)?.get_str("nd")?.to_owned())).next();
        let mut it = Run {
            it: Afresh::open(&made.to_string(), who(run), now),
            kept: made.to_string(),
            number: number.unwrap_or_else(|| "ab".repeat(16)),
            by: at(run, "id"),
        };
        it.it.tick(who(run), now);
        it.go(list(run.get("begun").unwrap()), who(run), now);
        it.is(first);
        for turn in list(turns) {
            let [_, before, events, after] = list(turn) else { panic!() };
            if after.get("progress").unwrap().is_null() && list(events).is_empty() {
                break;
            }
            let was = Json::read(after.get_str("kept").unwrap_or_default());
            let now = was.and_then(|it| it.get("done")?.int()).unwrap_or(now);
            // Now and then the app starts again in between.
            if now % 2 == 0 {
                it.it = Afresh::open(&it.kept, who(before), now);
            }
            it.it.tick(who(before), now);
            it.go(list(events), who(before), now);
            it.is(after);
        }
    }
}

fn drive(it: &Json) -> Drive {
    let file = |it: &Json| {
        let [id, name, folder, size] = list(it) else { panic!() };
        File { id: text(id).into(), name: text(name).into(), folder: folder.str().map(Into::into), size: int(size) }
    };
    let folders = list(it.get("folders").unwrap()).iter().map(|it| text(it).into()).collect();
    Drive { files: list(it.get("files").unwrap()).iter().map(file).collect(), folders }
}

#[test]
fn the_files_go_over_as_they_did() {
    for turn in recorded("drives").iter().flat_map(list) {
        let [kept, old, new, events, after, is_over] = list(turn) else { panic!() };
        let (mut it, old) = (Going::read(kept), drive(old));
        let mut done = vec![];
        for (step, was) in it.next(&old, &drive(new)).into_iter().zip(list(events)) {
            let went = list(was).get(2).and_then(Json::bool);
            match &step {
                my_files::Do::Folder(folder) => done.push(json!(["folder", folder.as_str()])),
                my_files::Do::Copy(file) => {
                    done.push(json!(["copy", file.as_str(), went.unwrap()]));
                    if went == Some(true) {
                        it.is_going(file);
                    }
                }
                my_files::Do::Delete(file) => {
                    done.push(json!(["delete", file.as_str(), went.unwrap()]));
                    if went == Some(true) {
                        it.is_gone(file);
                    }
                }
            }
        }
        assert_eq!(done, list(events));
        assert_eq!(it.is_over(&old), is_over.bool().unwrap());
        assert_eq!(Json::Map(it.to_json()).to_string(), after.to_string());
    }
}

#[test]
fn a_file_leaves_the_old_drive_only_for_one_of_its_own() {
    let file = |id: &str, size: i64| File { id: id.into(), name: "a.png".into(), folder: None, size };
    let old = Drive { files: vec![file("a", 5), file("b", 5)], folders: vec![] };
    let mut it = Going::default();
    let on_new = |sizes: &[i64]| Drive { files: sizes.iter().map(|size| file("n", *size)).collect(), folders: vec![] };
    let [copy, delete] = [my_files::Do::Copy, my_files::Do::Delete].map(|step| ["a", "b"].map(|id| step(id.into())));
    assert_eq!(it.next(&old, &on_new(&[])), copy);
    ["a", "b"].into_iter().for_each(|id| it.is_going(id));
    // One of the two came: it can't be said which.
    assert_eq!(it.next(&old, &on_new(&[5, 6])), []);
    assert_eq!(it.next(&old, &on_new(&[5, 5])), delete);
    it.is_gone("a");
    assert!(!it.is_over(&old));
    it.is_gone("b");
    assert!(it.is_over(&old));
}

// --- the rules

const NOW: i64 = 1_765_000_000_000;

fn password() -> PasswordKey {
    Stretch::new().work_quickly()
}
fn started() -> (Afresh, Words, Words) {
    let (old, new) = (Words::new(), Words::new());
    let keys = old.keys();
    let left = Left { words: &old, identity: &keys.identity(), address: keys.address(), device: &"ab".repeat(16) };
    (Afresh::begin(left, &new, &password(), NOW).ok().unwrap(), old, new)
}
fn last_kept(all: &[Do]) -> Option<Json> {
    all.iter().rev().find_map(|it| if let Do::Keep(it) = it { Some(Json::read(it).unwrap_or(Json::Null)) } else { None })
}

#[test]
fn all_is_kept_before_anything_is_done() {
    let (mut it, old, new) = started();
    let [Do::Keep(kept), Do::Switch] = &it.todo()[..] else { panic!() };
    let kept = read(kept);
    let names: Vec<_> = kept.members().iter().map(|it| it.0.as_str()).collect();
    let was = read(at(&recorded("runs")[0], "made"));
    assert_eq!(names, was.members().iter().map(|it| it.0.as_str()).collect::<Vec<_>>(), "in the order in which they were");
    assert_eq!([at(&kept, "ow"), at(&kept, "nw"), at(&kept, "step")], [old.text(), new.text(), "made"]);
    let made = Move::check(kept.get("mv").unwrap(), NOW, None).unwrap();
    let id = |words: &Words| crate::crypto::name_of(&public_key(&words.keys().identity()).unwrap()).unwrap();
    assert_eq!([&made.old, &made.new], [&id(&old), &id(&new)]);
    assert_eq!(number_before(&kept.to_string(), old.keys().address()), Some("ab".repeat(16)));
    assert_eq!(number_before(&kept.to_string(), new.keys().address()), None);
    // Not with the words one has, nor from an account that these words don't open.
    let (keys, words) = (old.keys(), &old);
    let begin =
        |address: &str, new: &Words| Afresh::begin(Left { words, identity: &keys.identity(), address, device: "" }, new, &password(), NOW).err();
    assert_eq!([begin(keys.address(), &old), begin(new.keys().address(), &new)], [Some(Not::SameWords), Some(Not::Unreadable)]);
}

#[test]
fn a_device_taken_off_its_account_goes_on_with_nothing() {
    let (mut it, old, _) = started();
    let kept = last_kept(&it.todo()).unwrap().to_string();
    let (address, device) = (old.keys().address().to_owned(), "ab".repeat(16));
    let out = Now { address: "", device: &device, id: "x" };
    let mut it = Afresh::open(&kept, out, NOW);
    assert_eq!((last_kept(&it.todo()), it.wake(), it.progress()), (Some(Json::Null), None, None));
    // Where it has another number by now the relay is asked, and is right.
    let other = Now { device: "cd", ..out };
    let listed = Now { address: &address, ..other };
    for (other, answer, goes_on) in [
        (other, Some(json!({"moved": Map::default(), "account": true})), Some(false)),
        (listed, Some(json!({"moved": Map::default(), "account": true})), Some(true)),
        (other, Some(json!({"account": true})), Some(false)),
        (other, Some(json!({})), Some(false)),
        (other, Some(json!({"known": true})), Some(true)),
        (other, Some(json!({"account": false})), None),
        (other, None, None),
    ] {
        let mut it = Afresh::open(&kept, other, NOW);
        assert_eq!((it.wake(), it.todo().len()), (Some(NOW + FIRST_TURN), 0));
        it.tick(other, NOW);
        assert!(matches!(&it.todo()[..], [Do::Ask(ask)] if at(ask, "a") == address && at(ask, "d") == device));
        it.heard(answer.as_ref(), other, NOW);
        let todo = it.todo();
        assert_eq!((it.is_underway(), matches!(todo[..], [Do::Switch])), (goes_on != Some(false), goes_on == Some(true)));
    }
    // One that is left while it goes over does nothing more of it.
    let mut it = Afresh::open(&kept, other, NOW);
    it.switch(carried(), here("x"), &device, NOW);
    it.heard(Some(&json!({"ok": true})), other, NOW);
    it.forget();
    assert_eq!(last_kept(&it.todo()), Some(Json::Null));
    it.heard(Some(&json!({"ok": true})), other, NOW);
    assert!(it.todo().is_empty());
}

#[test]
fn a_circle_hears_it_from_both_keys() {
    let (it, old, _) = started();
    let seed = "5e".repeat(32);
    let said = it.to_circle(&seed).unwrap();
    let made = Move::check(it.to_friend().unwrap().get("m").unwrap(), NOW, None).unwrap();
    assert_eq!(said.get("mv"), Some(&made.to_json()));
    // A version that reads only the pair finds the old one by it, in this circle alone.
    let [key, signature] = ["k", "sig"].map(|it| unhex(at(&said, it)).unwrap());
    assert!(signed_by(&made.old, &key, &was_words(&seed, &made.new), &signature));
    assert!(!signed_by(&made.old, &key, &was_words(&"5f".repeat(32), &made.new), &signature));
    let (statement, word) = it.hand_over(&seed).unwrap();
    assert_eq!(statement, made.to_json());
    let old = public_key(&old.keys().identity()).unwrap();
    assert!(verify(&old, &owner_move_words(&seed, &made.new_key), &word));
}

#[test]
fn what_no_relay_and_no_disk_says_harms_nobody() {
    let mut dice = Dice(5);
    let (mut it, old, _) = started();
    let made = last_kept(&it.todo()).unwrap();
    let run = &recorded("runs")[0];
    let switched = read(at(run.get("first").unwrap(), "kept"));
    let address = old.keys().address().to_owned();
    for n in 0..600 {
        let kept = bent(if n % 2 == 0 { &made } else { &switched }, &mut dice);
        let who = Now { address: dice.one(&["", &address]), device: dice.one(&["", "ab"]), id: "x" };
        let mut it = Afresh::open(&kept.to_string(), who, NOW);
        for _ in 0..3 {
            it.tick(who, NOW);
            it.progress();
            it.to_circle("x");
            it.told(&[("a", true)], &[], true, (Map::default(), true), NOW);
            for one in it.todo() {
                match one {
                    Do::Ask(_) => it.heard(Some(&bent(&json!({"ok": true, "known": true, "contested": true}), &mut dice)), who, NOW),
                    Do::Switch if n % 40 == 0 => it.switch(carried(), here("x"), "ab", NOW),
                    _ => {}
                }
            }
        }
        Going::read(&bent(&json!({"q": Json::List(vec!["a".into()]), "of": 3}), &mut dice)).to_json();
    }
}
