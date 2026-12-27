//! What today's Dart asked the relay and kept, step by step, as an account was made, signed in to and sealed again
//! (`vectors/account_entry_v1.json`), done again here; then the rules a recording doesn't show.
use super::backup::*;
use super::entry::*;
use super::testing::{bent, int, list, text};
use super::words::Words;
use super::words_tests::nothing;
use crate::crypto::tests::fix;
use crate::files::{hex, unhex};
use crate::json;
use crate::json::Json;
use crate::locks::tests::Dice;
use crate::text::base64;
use std::iter::Peekable;
use std::slice::Iter;
use std::sync::LazyLock;

static RECORDED: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../vectors/account_entry_v1.json").trim()).unwrap());

fn run(name: &str) -> &'static Json {
    RECORDED.get(name).unwrap()
}
fn log(run: &Json) -> Vec<Json> {
    list(run.get("log").unwrap()).to_vec()
}
fn body(ask: &Json) -> Json {
    Json::read(ask.get_str("body").unwrap()).unwrap()
}
fn password() -> PasswordKey {
    PasswordKey::read(text(run("pk"))).unwrap()
}
fn me(by: &str) -> Me {
    Me { by: by.into(), name: "A device".into(), platform: "macos".into(), hub: String::new() }
}

/// What was done then, a line at a time.
struct Log<'a>(Peekable<Iter<'a, Json>>, bool);

impl Log<'_> {
    /// When the next thing that says so was done.
    fn now(&self) -> i64 {
        let time = |line: &Json| match text(&line.list()?[0]) {
            "ask" => Json::read(line.list()?[1].get_str("body")?)?.get("at")?.int(),
            "choice" if text(&line.list()?[1]) == JOINED => text(&line.list()?[2]).parse().ok(),
            _ => None,
        };
        self.0.clone().find_map(time).unwrap_or(0)
    }

    /// Does what is said, which has to be what was done then; the answer to what was asked, if anything was.
    fn hold(&mut self, all: Vec<Do>) -> Option<Option<Json>> {
        let mut answer = None;
        for one in all {
            let now = match &one {
                Do::Ask(ask) => json!(["ask", ask.clone()]),
                Do::Choose(_, value) if value.is_empty() => continue,
                Do::Choose(name, value) => json!(["choice", *name, value.as_str()]),
                Do::Keep(name, value) => json!(["secret", *name, value.as_str()]),
                Do::Become(key) => json!(["become", hex(key)]),
                Do::Take(with) => json!(["apply", (*with.friends).clone(), with.username.as_str()]),
                Do::Done { again: true } => json!(["restart"]),
                Do::Wait(_) => {
                    self.1 = true;
                    continue;
                }
                _ => continue,
            };
            let then = list(self.0.next().expect("something more was done then"));
            let then = match text(&then[0]) {
                "ask" => {
                    let said = then[2].clone();
                    answer = Some(Some(said).filter(|said| !said.is_null()));
                    json!(["ask", then[1].clone()])
                }
                "apply" => json!(["apply", then[1].get("f").unwrap().clone(), then[1].get("u").unwrap().clone()]),
                _ => Json::List(then.to_vec()),
            };
            assert_eq!(now, then);
        }
        answer
    }
}

/// The name of what a line says was kept.
fn named(line: &Json) -> Option<&str> {
    list(line).get(1)?.str()
}

/// The numbers a run drew as it went: this device's, and what each copy was sealed with.
fn draws(log: &[Json], password: Option<&PasswordKey>) {
    let choice = |name: &str| log.iter().find(|line| named(line) == Some(name)).map(|line| text(&list(line)[2]));
    fix(&unhex(choice(DEVICE).unwrap()).unwrap());
    if password.is_some() {
        let put = body(&log.iter().map(list).find(|line| line[1].get_str("dir") == Some("acct-put")).unwrap()[1]);
        for copy in ["pw", "seed"] {
            fix(&base64::decode(Json::read(put.get_str(copy).unwrap()).unwrap().get_str("c").unwrap()).unwrap()[..12]);
        }
    }
}

fn kept(log: &[Json], name: &str) -> Option<PasswordKey> {
    PasswordKey::read(text(&list(log.iter().find(|line| named(line) == Some(name))?)[2]))
}

/// Goes on until nothing more is asked.
fn go(it: &mut Joining, log: &mut Log) {
    loop {
        match log.hold(it.todo()) {
            Some(answer) => it.heard(answer.as_ref(), log.now()),
            None if std::mem::take(&mut log.1) => it.tick(log.now()),
            None => break,
        }
    }
}

#[test]
fn an_account_is_made_as_it_was() {
    for name in ["bound", "fresh", "lost", "never"] {
        let run = run(name);
        let (words, was) = (Words::read(run.get_str("words").unwrap()).unwrap(), unhex(run.get_str("identity").unwrap()).unwrap());
        let mut log = log(run);
        let password = kept(&log, PASSWORD);
        let Some(password) = password.or_else(|| (name == "never").then(self::password)) else { panic!("{name}") };
        // The identity comes first now, as it always did where someone signs in.
        if let Some(at) = log.iter().position(|line| text(&list(line)[0]) == "become") {
            let line = log.remove(at);
            let at = log.iter().position(|line| named(line) == Some(ADDRESS)).unwrap();
            log.insert(at, line);
            // Whoever ran it started the app again itself.
            log.push(json!(["restart"]));
        }
        let put = body(&list(&log[0])[1]);
        let backup = Backup::open_with_words(put.get_str("seed").unwrap(), &words.keys()).unwrap();
        if name == "never" {
            // Its password's key was kept nowhere, so what was sealed with it can't be made again.
            let mut it = Joining::make(&words, None, nothing(), password, Here::default(), 1);
            assert!(matches!(&*it.todo(), [Do::Ask(_)]));
            it.heard(Some(&json!({"dir": "acct-put", "ok": true})), 2);
            assert!(matches!(&*it.todo(), [Do::Choose(DEVICE, _), Do::Ask(_)]));
            it.heard(None, 3);
            assert!(matches!(&*it.todo(), [Do::Wait(2003)]));
            it.tick(2003);
            assert!(matches!(&*it.todo(), [Do::Ask(_)]));
            it.heard(Some(&json!({"dir": "err", "about": "acct-devices", "err": "no"})), 2004);
            assert!(matches!(&*it.todo(), [Do::Not(Why::NotListed)]), "and nothing is kept");
            continue;
        }
        draws(&log, Some(&password));
        let by = put.get_str("by").unwrap();
        let here = Here { me: me(by), keeps_words: true, ..Here::default() };
        let mut all = Log(log.iter().peekable(), false);
        // It was packed a moment before it was sent.
        let mut it =
            Joining::make(&words, (name == "bound").then_some(&was[..]), backup.carried(), password, here, int(backup.json().get("at").unwrap()));
        let first = it.todo();
        let [Do::Ask(ask)] = &first[..] else { panic!("{name}") };
        let same = |key: &str| assert_eq!(body(ask).get(key), put.get(key), "{key}");
        ["op", "a", "by", "id", "key", "bind", "pw", "pwv", "seed"].iter().for_each(|key| same(key));
        let answer = list(all.0.next().unwrap())[2].clone();
        it.heard(Some(&answer).filter(|it| !it.is_null()), all.now());
        go(&mut it, &mut all);
        assert!(all.0.next().is_none(), "{name}");
    }
}

#[test]
fn an_account_is_signed_in_to_as_it_was() {
    for name in ["with words", "with password", "not backed up"] {
        let run = run(name);
        let (words, was) = (Words::read(run.get_str("words").unwrap()).unwrap(), unhex(run.get_str("identity").unwrap()).unwrap());
        let lines = log(run);
        let password = kept(&lines, PASSWORD);
        draws(&lines, password.as_ref().filter(|_| name == "not backed up"));
        let mut all = Log(lines.iter().peekable(), false);
        let by = lines.iter().find_map(|line| Some(Json::read(list(line).get(1)?.get_str("body")?)?.get_str("by")?.to_owned())).unwrap();
        let (mut it, mut next) = match name {
            "with password" => SignIn::with_password(Given { username: " @Maya".into(), ..Given::default() }, me(&by)),
            _ => SignIn::with_words(words.clone(), me(&by), all.now()),
        };
        let opened = loop {
            next = match next {
                Do::Opened(opened) => break *opened,
                Do::Stretch(_) => it.stretched(password.clone().unwrap()),
                next => {
                    let answer = all.hold(vec![next]).expect("an answer");
                    it.heard(answer.as_ref(), all.now())
                }
            };
        };
        assert_eq!((opened.sealed.is_some(), opened.password.is_some()), (name != "not backed up", name == "with password"));
        assert_eq!(opened.backup.words().text(), words.text());
        let here = Here { me: me(&by), keeps_words: true, was: Some(was.into()), ..Here::default() };
        if name == "not backed up" {
            assert!(Joining::finish(opened.clone(), None, here.clone(), 0).is_none(), "a backup needs a password");
            // Sealed at another moment than then, so only the order and what is kept are held to it.
            let mut it = Joining::finish(opened, password, here, all.now()).unwrap();
            assert!(matches!(&*it.todo(), [Do::Ask(_)]));
            all.0.next();
            it.heard(Some(&json!({"dir": "acct-put", "ok": true})), all.now());
            let said = it.todo();
            assert!(matches!(&said[..], [Do::Choose(DEVICE, _), Do::Ask(_)]));
            it.heard(Some(&json!({"dir": "acct-devices", "list": json!([])})), all.now());
            let kinds: Vec<_> = it.todo().iter().map(std::mem::discriminant).collect();
            let with = [
                Do::Keep("", String::new().into()),
                Do::Keep("", String::new().into()),
                Do::Keep("", String::new().into()),
                Do::Become(vec![].into()),
                Do::Take(nothing()),
                Do::Turn { to: String::new(), moved: false },
            ];
            assert_eq!(kinds[..6], with.iter().map(std::mem::discriminant).collect::<Vec<_>>());
            continue;
        }
        let mut it = Joining::finish(opened, None, here, all.now()).unwrap();
        go(&mut it, &mut all);
        assert!(all.0.next().is_none(), "{name}");
    }
}

#[test]
fn every_answer_to_a_password_means_what_it_meant() {
    let mut seen = std::collections::BTreeSet::new();
    for run in list(run("ins")) {
        let maybe = |key: &str| run.maybe_str(key).unwrap();
        let is = |key: &str| run.get(key).unwrap().bool().unwrap();
        let given = Given { username: "Maya".into(), code: maybe("code"), number: maybe("number"), approve: is("approve"), text: is("auto") };
        let lines = log(run);
        let mut all = Log(lines.iter().peekable(), false);
        let (mut it, mut next) = SignIn::with_password(given, me(run.get_str("by").unwrap()));
        let end = loop {
            next = match next {
                Do::Stretch(_) => it.stretched(password()),
                Do::Ask(_) => it.heard(all.hold(vec![next]).unwrap().as_ref(), 0),
                end => break end,
            };
        };
        assert!(all.0.next().is_none());
        let said = match end {
            Do::Opened(it) => json!(["open", it.backup.words().keys().address(), it.backup.json().clone()]),
            Do::Not(Why::Nobody) => json!(["nobody"]),
            Do::Not(Why::NeedsCode { approves, sent }) => json!(["code", approves, sent]),
            Do::Not(Why::MustWait(until)) => json!(["wait", until]),
            Do::Not(Why::NeedsApproval { request, code, online }) => json!(["approve", request, code, online]),
            Do::Not(Why::WrongPassword) => json!(["error", "That password isn't right."]),
            Do::Not(Why::Unreadable) => json!(["error", "That account could not be read."]),
            Do::Not(Why::Refused(words)) => json!(["error", words]),
            _ => panic!("{run}"),
        };
        assert_eq!(&said, run.get("said").unwrap(), "{run}");
        seen.insert(list(&said)[0].to_string());
    }
    assert_eq!(seen.len(), 5);
}

/// What is in both copies a backup was sent in, but for when it was made.
fn inside(ask: &Json, words: &Words, password: &PasswordKey) -> (Json, Vec<Json>) {
    let mut said = body(ask).into_map();
    let copies = ["pw", "seed"].map(|key| text(&said.remove(key).unwrap()).to_owned());
    said.remove("at");
    let keys = words.keys();
    let open = [Backup::open_with_password(&copies[0], password, keys.address()), Backup::open_with_words(&copies[1], &keys)];
    let inside = open.map(|it| {
        let mut it = it.unwrap().json().clone().into_map();
        it.remove("at");
        it.into()
    });
    (said.into(), inside.into())
}

#[test]
fn the_backup_is_sealed_again_as_it_was() {
    for name in ["again", "too big"] {
        let run = run(name);
        let (words, identity) = (Words::read(run.get_str("words").unwrap()).unwrap(), unhex(run.get_str("identity").unwrap()).unwrap());
        let list_of = |key: &str| run.get(key).unwrap().clone().into();
        let with = Carried {
            username: "maya".into(),
            name: "Maya \"é\" Chen".into(),
            bio: "hi 🚀".into(),
            friends: list_of("friends"),
            circles: list_of("circles"),
            ..nothing()
        };
        let lines = log(run);
        let mut all = lines.iter().map(list);
        let by = body(&list(&lines[0])[1]).get_str("by").unwrap().to_owned();
        let own = Backup::new(&words, &identity, with, 1);
        let (mut it, next) = Renewal::again(own.clone(), password(), &by, body(&list(&lines[0])[1]).get("at").unwrap().int().unwrap());
        let mut next = vec![next];
        while let [Do::Ask(ask)] = &next[..] {
            let line = all.next().unwrap();
            if ask.get_str("dir") == Some("acct-put") {
                assert_eq!(inside(ask, &words, &password()), inside(&line[1], &words, &password()), "{name}");
            } else {
                assert_eq!(ask, &line[1]);
            }
            // The friend in the kept copy has no key, so is none that can come back.
            next = it.heard(Some(&line[2]), false, |line, _| line == Line::Circle, 1_798_282_000_000);
        }
        let [Do::Choose(SEALED, _), Do::Choose(RENEWED, day), Do::Choose(RENEWED_WITH, with), Do::Done { again: false }] = &next[..] else {
            panic!("{name}")
        };
        assert_eq!(text(&all.next().unwrap()[1]), SEALED);
        assert_eq!((day.as_str(), with.as_str()), (text(&all.next().unwrap()[2]), text(&all.next().unwrap()[2])));
    }
}

#[test]
fn a_backup_is_never_sealed_over_one_that_cannot_be_read() {
    let words = Words::new();
    let own = Backup::new(&words, &words.keys().identity(), nothing(), 1);
    let key = || Stretch::new().work_quickly();
    for answer in [None, Some(json!({"dir": "acct-seed", "blob": "x"})), Some(json!({"dir": "err", "err": "Slow down."}))] {
        let (mut it, _) = Renewal::again(own.clone(), key(), "b", 1);
        assert!(matches!(&*it.heard(answer.as_ref(), true, |_, _| true, 2), [Do::Not(_)]));
    }
    // Nothing is there: this device's own goes there.
    let (mut it, _) = Renewal::again(own.clone(), key(), "b", 1);
    assert!(matches!(&*it.heard(Some(&json!({"dir": "acct-seed", "none": true})), true, |_, _| true, 2), [Do::Ask(_)]));
    // One that is lost on the way is sent once more, and no more than that.
    assert!(matches!(&*it.heard(None, true, |_, _| true, 3), [Do::Ask(_)]));
    assert!(matches!(&*it.heard(None, true, |_, _| true, 4), [Do::Not(Why::Unanswered)]));

    let (mut it, ask) = Renewal::with_password(own, key(), "b", true, 1);
    assert!(matches!(ask, Do::Ask(_)));
    let done = it.heard(Some(&json!({"dir": "acct-put", "ok": true})), true, |_, _| true, 2);
    assert!(matches!(&done[..], [Do::Choose(SEALED, _), Do::Choose(NO_PASSWORD, _), Do::Keep(PASSWORD, _), Do::Done { again: false }]));
}

#[test]
fn a_browser_keeps_no_words() {
    let words = Words::new();
    let here = Here { was: Some(vec![1; 32].into()), is_computer: true, ..Here::default() };
    let opened = Opened {
        backup: Backup::new(&words, &words.keys().identity(), nothing(), 1),
        sealed: Some("{}".into()),
        password: Some(Stretch::new().work_quickly()),
    };
    let mut it = Joining::finish(opened, None, here, 1).unwrap();
    it.todo();
    it.heard(Some(&json!({"dir": "acct-devices", "list": json!([json!({"d": "another"})])})), 2);
    let all = it.todo();
    let kept: Vec<_> = all.iter().filter_map(|one| if let Do::Keep(name, value) = one { Some((*name, value.len())) } else { None }).collect();
    assert_eq!(kept, [(MINE, 64)]);
    assert!(all.iter().any(|one| matches!(one, Do::Choose("desktop_initial_sync", to) if to == "history")));
}

#[test]
fn a_sign_in_that_was_cut_short_is_gone_on_with() {
    let words = Words::new();
    let keys = words.keys();
    let backup = Backup::new(&words, &keys.identity(), nothing(), 1);
    let (known, kept) = (json!({"dir": "acct-hello", "known": true}), json!({"dir": "acct-seed", "blob": backup.for_words(&keys), "pw": "{}"}));
    let start = |identity| Resuming::new(&words, "d", identity, "b");
    let (mut it, ask) = start(keys.identity());
    assert!(matches!(ask, Do::Ask(ask) if ask.get_str("a") == Some(keys.address())));
    assert!(matches!(&*it.heard(Some(&known), 2), [Do::Ask(_)]));
    let done = it.heard(Some(&kept), 3);
    assert!(matches!(&done[0], Do::Choose(ADDRESS, at) if at == keys.address()) && matches!(done.last(), Some(Do::Done { again: false })));
    // Somebody else is here now, or the account doesn't list this device: nothing is done.
    let (mut it, _) = start(vec![7; 32].into());
    it.heard(Some(&known), 2);
    assert!(it.heard(Some(&kept), 3).is_empty());
    let (mut it, _) = start(keys.identity());
    assert!(it.heard(Some(&json!({"dir": "acct-hello", "known": false})), 2).is_empty());
}

#[test]
fn no_answer_upsets_it() {
    let mut dice = Dice(4);
    let runs = list(run("ins"));
    for at in 0..1500 {
        let run = &runs[at % runs.len()];
        let mut answers = list(run.get("log").unwrap()).iter().map(|line| bent(&list(line)[2], &mut dice));
        let (mut it, mut next) = SignIn::with_password(Given { username: "maya".into(), text: true, ..Given::default() }, me("b"));
        loop {
            next = match next {
                Do::Stretch(_) => it.stretched(password()),
                Do::Ask(_) => it.heard(answers.next().as_ref(), 0),
                _ => break,
            };
        }
    }
}
