//! How the marketplace was asked in the app and what became of its answers, and each rule in words.
use super::asks::*;
use super::installed::{Do, Here, Installed, Kept, Wanted, hash};
use super::market::*;
use super::review::{Approval, Revocation, Trusted, team, visit_words};
use crate::json;
use crate::json::Json;
use crate::text::base64;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

/// The recording, or a larger one that is not in the repository.
static RECORDED: LazyLock<Json> = LazyLock::new(|| {
    let more = std::env::var("PACKS_MARKET").map(|path| std::fs::read_to_string(path).unwrap());
    Json::read(more.as_deref().unwrap_or(include_str!("../../vectors/packs_market_v1.json")).trim()).unwrap()
});

fn part(name: &str) -> &'static Json {
    RECORDED.get(name).unwrap()
}
fn list(it: &Json) -> &[Json] {
    it.list().unwrap()
}
fn text(it: &Json) -> &str {
    it.str().unwrap()
}
fn is_so(it: &Json) -> bool {
    *it == Json::Bool(true)
}

#[test]
fn the_marketplace_is_beside_the_relays_hub() {
    for it in list(part("places")) {
        let [hub, at, is_own] = list(it) else { panic!() };
        assert_eq!(place(text(hub)).as_deref(), at.str(), "{hub}");
        assert_eq!(market_of(text(hub)) == text(hub), is_so(is_own), "{hub}");
    }
    assert_eq!(asked_what_is_withdrawn("wss://deepspaceshipping.co/hub").len(), 1);
    assert_eq!(asked_what_is_withdrawn("wss://relay.example.com/hub").len(), 2);
}

#[test]
fn a_persons_words_are_sent_as_the_marketplace_takes_them() {
    for it in list(part("words")) {
        let [typed, most, sent, why, start] = list(it) else { panic!() };
        let most = most.int().unwrap() as usize;
        assert_eq!(words(text(typed)), text(sent), "{typed}");
        assert_eq!(check_words(text(sent), most).err(), why.str(), "{typed} {most}");
        assert_eq!(cut(text(sent), most), text(start), "{typed} {most}");
    }
}

#[test]
fn what_a_wallet_signs_is_as_it_was() {
    let sha256 = "ab".repeat(32);
    let own = [visit_words("a key", 5), Approval::team_words("bills", "1.0.0", &sha256), Revocation::team_words("bills", &sha256, 5, "It broke")];
    assert_eq!(Json::from(own.to_vec()), *part("signed"));
    for it in list(part("teams")) {
        let [answer, was] = list(it) else { panic!() };
        assert_eq!(Json::from(team(text(answer))), *was, "{answer}");
    }
}

/// The question that a line of the recording asked.
fn ask(name: &str, args: &[Json]) -> Ask {
    let word = |at: usize| text(&args[at]).to_owned();
    let maybe = |at: usize| args[at].str().map(str::to_owned);
    let file = |it: &str| base64::decode(it).unwrap();
    match name {
        "info" => Ask::Info,
        "catalog" => Ask::Catalog(maybe(0)),
        "revoked" => Ask::Revoked,
        "package" => Ask::Package(word(0)),
        "shot" => Ask::Shot(word(0)),
        "report" => Ask::Report { plugin: word(0), version: word(1), reason: word(2), text: word(3), username: maybe(4) },
        "person" => Ask::ReportPerson(word(0)),
        "submit" => {
            let shot = |it: &Json| if text(it).len() == 64 { Shot::Kept(text(it).into()) } else { Shot::New(file(text(it))) };
            let shots = list(&args[1]).iter().map(shot).collect();
            Ask::Submit { package: file(&word(0)), shots, notes: word(2), is_listed: is_so(&args[3]), agrees: is_so(&args[4]) }
        }
        "check" => Ask::Check(file(&word(0))),
        "code" => Ask::Code,
        "mine" => Ask::Mine,
        "submission" => Ask::Submission(word(0)),
        "submissionpackage" => Ask::SubmissionPackage(word(0)),
        "submissionshot" => Ask::SubmissionShot(word(0), args[1].int().unwrap() as u32),
        "withdraw" => Ask::Withdraw(word(0)),
        "review" => Ask::Review(word(0)),
        "decide" => {
            let revokes = list(&args[4]).iter().filter_map(Revocation::read).collect();
            Ask::Decide { submission: word(0), decision: word(1), note: word(2), approval: Approval::read(&args[3]), revokes }
        }
        "queue" => Ask::Queue,
        "list" => Ask::List { plugin: word(0), is_listed: is_so(&args[1]), note: maybe(2) },
        "revoke" => Ask::Revoke(Revocation::read(&args[0]).unwrap()),
        "reports" => Ask::Reports,
        "settle" => Ask::Settle(word(0)),
        "settleperson" => Ask::SettlePerson(word(0)),
        "block" => Ask::Block { developer: word(0), is_blocked: is_so(&args[1]), note: maybe(2), unlist: is_so(&args[3]) },
        "people" => Ask::PeopleReports,
        other => panic!("{other}"),
    }
}

/// What the relay said to each of them.
fn answers() -> Vec<(u16, Vec<u8>)> {
    let issues = json!([json!({ "code": "bad_id", "path": "id", "message": "is wrong." }), 5, json!({ "path": "x" })]);
    let said = [
        (200, json!({ "ok": true })),
        (201, json!({ "ok": true, "id": "x", "code": "cd".repeat(16) })),
        (304, json!({ "ok": true })),
        (403, json!({ "ok": false, "error": "not_admin", "message": "Sign in" })),
        (400, json!({ "ok": false, "error": "invalid", "message": "No", "issues": issues })),
        (500, json!({ "ok": "yes" })),
        (200, json!({ "ok": false, "error": "", "message": 5 })),
        (200, json!([])),
    ];
    let mut all: Vec<_> = said.into_iter().map(|(status, body)| (status, body.to_string().into_bytes())).collect();
    all.push((200, b"{\xff}".to_vec()));
    all.push((502, b"<html>".to_vec()));
    all
}

#[test]
fn every_question_goes_out_as_in_the_app_and_its_answers_are_read_so() {
    let key = [4; 33];
    for it in list(part("asked")) {
        let [name, args, visits, sent, said] = list(it) else { panic!() };
        let (ask, visits) = (ask(text(name), list(args)), is_so(visits));
        let place = format!("{name} {args} {visits}");
        let proof = visits.then_some("5.0xmade-up");
        let Some([method, url, headers, body, most, hub, words]) = sent.list() else {
            assert_eq!(ask.request("wss://satellite.im/hub", &key, 5, proof), None, "{place}");
            continue;
        };
        let request = ask.request(text(hub), &key, 1_790_000_000_000, proof).unwrap();
        assert_eq!((request.method, &*request.url, &*request.body), (text(method), text(url), text(body).as_bytes()), "{place}");
        assert_eq!((request.most as i64, request.to_sign.as_deref().unwrap_or_default()), (most.int().unwrap(), text(words)), "{place}");
        let mut own: BTreeMap<_, _> = request.headers.into_iter().collect();
        let mut was: BTreeMap<_, _> = headers.members().iter().map(|(name, value)| (name.as_str(), text(value).to_owned())).collect();
        assert_eq!(request.to_sign.is_some(), was.remove(SIGNATURE).is_some(), "{place}");
        assert_eq!(was.remove("x-ghost-key").is_some(), own.remove("x-ghost-key").is_some_and(|own| own == base64::encode(&key)), "{place}");
        assert_eq!(own, was, "{place}");
        for ((status, body), was) in answers().into_iter().zip(list(said)) {
            let [code, words, issues] = list(was) else { panic!() };
            let own = ask.read(status, body, visits).err();
            // The code for the web has a form that the app that shows it looks at.
            if text(name) == "code" && own.is_none() {
                continue;
            }
            let shown =
                own.map(|no| (no.code, if no.words == "Sign in" || no.words == "No" { no.words } else { String::new() }, no.issues.len() as i64));
            assert_eq!(shown, code.str().map(|code| (code.into(), text(words).into(), issues.int().unwrap())), "{place} {status}");
        }
    }
}

#[test]
fn what_a_person_sent_in_is_heard_of_once() {
    for (run, steps) in list(part("news")).iter().enumerate() {
        let mut own = Own::default();
        for (step, it) in list(steps).iter().enumerate() {
            let [op, heard, kept] = list(it) else { panic!() };
            let op = list(op);
            let news = if text(&op[0]) == "sent" {
                own.sent(text(&op[1]), text(&op[2]));
                Vec::new()
            } else {
                let news = own.hear(op[1].map().unwrap());
                if is_so(&op[2]) { news } else { Vec::new() }
            };
            let words = |one: &News| {
                let named = format!("{} {}", one.name, one.version);
                match one.what {
                    "changes_requested" => format!("{named}: changes asked for. See Settings › Plugins › My submissions."),
                    "listed" => format!("{named} was approved and is listed."),
                    "approved" => format!("{named} was approved. List it from My submissions when you're ready."),
                    "rejected" => format!("{named} wasn't accepted."),
                    _ => format!("{} was taken off the Marketplace.", one.name),
                }
            };
            let news: Vec<_> = news.iter().map(|one| Json::from(vec![one.plugin.clone(), words(one)])).collect();
            assert_eq!(Json::List(news), *heard, "run {run}, step {step}");
            assert_eq!(Json::read(&own.to_keep()).unwrap().sorted().to_string(), kept.clone().sorted().to_string(), "run {run}, step {step}");
            assert_eq!(Own::open(Some(kept)), own);
        }
    }
}

/// A device that has the marketplace, with its files.
struct Device {
    market: Market,
    packs: Installed,
    files: BTreeMap<String, Vec<u8>>,
    now: i64,
}

impl Device {
    fn install(&mut self, sha256: &str, is_on: bool, agreed: Option<String>) -> Result<(), &'static str> {
        let (entry, _) = self.market.listings().find(|(entry, _)| entry.sha256 == sha256).unwrap();
        let (approval, listed_at) = (entry.approval.json(), entry.listed_at);
        let Some(package) = self.files.get(sha256).cloned() else { return Err("fetch_failed") };
        let wanted = Wanted { package, approval, listed_at, is_on, agreed, replaces: None };
        let ready = self.packs.check_wanted(wanted, self.now)?;
        self.packs.install(ready)
    }
    fn view(&self, ids: &Json) -> Json {
        let app = &self.packs.here.app;
        let listings = self.market.listings().map(|(entry, pack)| json!([entry.sha256[..8].to_owned(), needs_newer_app(pack, app), entry.listed_at]));
        let store = self.packs.store.iter().map(|one| json!([one.id.clone(), one.version.clone(), one.is_running]));
        let updates = self.market.updates(&self.packs).into_iter().map(|(one, entry)| json!([one.id.clone(), entry.version.clone()]));
        let others = list(ids).iter().filter(|id| self.market.is_anothers(text(id), &self.packs)).cloned();
        let versions = list(ids).iter().map(|id| Json::from(self.market.version_of(text(id))));
        let all = [listings.collect(), store.collect(), updates.collect(), others.collect(), versions.collect(), list(ids).to_vec()];
        Json::List(all.into_iter().map(Json::List).collect())
    }
}

#[test]
fn the_shelf_is_what_checked_out_as_in_the_app() {
    let recorded = part("markets");
    let of = |name: &str| list(recorded.get(name).unwrap());
    let icon = recorded.get_str("icon").unwrap();
    let texts = |name: &str| of(name).iter().map(|one| text(one).to_owned()).collect::<Vec<_>>();
    let packages: BTreeMap<_, _> =
        of("packages").iter().map(|one| text(one).replace("$icon", icon).into_bytes()).map(|one| (hash(&one), one)).collect();
    let trusted = Trusted { keys: texts("keys"), team: Some(texts("team")), ..Trusted::default() };
    for (run, it) in of("runs").iter().enumerate() {
        let [has_store, steps] = list(it) else { panic!() };
        let here = Here { app: "0.16.6".into(), on_phone: true, has_store: is_so(has_store), has_drafts: true, has_services: true };
        let packs = Installed::open(here, trusted.clone(), Kept { is_developer: true, ..Kept::default() });
        let mut device = Device { market: Market::default(), packs, files: BTreeMap::new(), now: 0 };
        let (mut view, mut list_kept, mut news_of) = (Json::Null, None, None);
        for (step, it) in list(steps).iter().enumerate() {
            let [now, op, said, shown] = list(it) else { panic!() };
            device.now = now.int().unwrap();
            let op = list(op);
            let place = format!("run {run}, step {step}: {} {:?}", text(&op[0]), op.get(1));
            match text(&op[0]) {
                "restart" => {
                    device.market = Market::open(list_kept.as_ref());
                    continue;
                }
                "refresh" => {
                    let got = match text(&op[1]) {
                        "" if op[2].str().is_some() && op[2].str() == device.market.mark() => Ok(None),
                        "" => {
                            let list = json!({ "ok": true, "v": 1, "at": 5, "plugins": op[3].clone() }).into_map();
                            Ok(Some((list, op[2].str().map(Into::into))))
                        }
                        "off" => Err("off"),
                        _ => Err("unreachable"),
                    };
                    device.market.listed(got, device.now);
                    list_kept = device.market.to_keep().and_then(|kept| Json::read(&kept));
                    let is_told = text(&op[1]).is_empty() && op[4].members().iter().any(|(_, all)| !list(all).is_empty());
                    if is_told {
                        device.packs.withdraw(&op[4], device.now);
                    }
                    let had: BTreeSet<_> = list(&op[5]).iter().map(text).collect();
                    let mut fetched = Vec::new();
                    for sha256 in device.market.look(&device.packs) {
                        let kept = device.files.get(&sha256).cloned();
                        if kept.is_none() {
                            fetched.push(sha256[..8].to_owned());
                        }
                        let mut there = packages.get(&sha256).cloned().filter(|_| had.iter().any(|one| one.starts_with(&sha256[..8])));
                        // The relay may have other bytes under that name.
                        there.iter_mut().filter(|_| !had.contains(&sha256[..8])).for_each(|package| package[9] ^= 1);
                        let package = kept.or(there);
                        if device.market.take(&sha256, package.as_deref()) {
                            device.files.insert(sha256, package.unwrap());
                        }
                    }
                    assert_eq!(device.market.waiting(), 0);
                    let [problem, asked] = list(said) else { panic!() };
                    assert_eq!(device.market.problem, problem.str(), "{place}");
                    let asked: Vec<_> = list(asked).iter().map(|one| text(one).to_owned()).collect();
                    assert!(fetched == asked || !text(&op[1]).is_empty(), "{place}: {fetched:?} {asked:?}");
                }
                "install" => {
                    let whole =
                        device.market.listings().map(|(entry, _)| entry.sha256.clone()).find(|sha256| sha256.starts_with(text(&op[1]))).unwrap();
                    let agreed = is_so(&op[2]).then(|| whole.clone());
                    assert_eq!(device.install(&whole, true, agreed).err(), said.str(), "{place}");
                }
                "fetch" => {
                    let what = device.market.fetch(text(&op[1]), op[2].str(), &device.packs, device.now);
                    let ended = match &what {
                        Fetch::Never => "never",
                        Fetch::Later => "later",
                        Fetch::Now(sha256) => {
                            let ended = device.install(sha256, true, None);
                            let is_settled = device.market.fetched(sha256, ended, device.now);
                            if ended.is_ok() {
                                "done"
                            } else if is_settled {
                                "never"
                            } else {
                                "later"
                            }
                        }
                    };
                    assert_eq!(ended, text(said), "{place}");
                }
                _ => drop(device.packs.remove(text(&op[1]), false)),
            }
            device.packs.to_do.retain(|one| matches!(one, Do::Tell(..)));
            if !shown.is_null() {
                (view, news_of) = (shown.clone(), Some(step));
            }
            let own = device.view(&list(&view)[5]);
            assert_eq!(own, view, "{place} (since {news_of:?})\n  was {view}\n  now {own}");
        }
    }
}

#[test]
fn released_submission_index_accepts_numeric_version_one() {
    // MarketState._mineKept compares against the number 1 and keeps only string statuses.
    for (version, wanted) in [("1", true), ("1.0", true), ("1.5", false), (r#""1""#, false), ("2", false)] {
        let source = format!(r#"{{"v":{version},"seen":{{"abc":"in_review","other":0}},"plugins":{{"writing":"listed"}}}}"#);
        let own = Own::open(Json::read(&source).as_ref());
        assert_eq!(own.is_wanted(), wanted, "{version}");
        let kept = Json::read(&own.to_keep()).unwrap();
        assert_eq!(kept.get("seen").unwrap().get_str("abc"), wanted.then_some("in_review"));
        assert!(kept.get("seen").unwrap().get("other").is_none());
    }
}
