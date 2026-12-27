//! The rules of installing and of keeping the same, each in words, and files that nobody wrote for this app.
use super::asks::Ask;
use super::format::{Asked, MOST, read};
use super::installed::*;
use super::market::{EVERY, Fetch, Market, Own};
use super::phrases::{Phrase, Text};
use super::portable::{Document, Not, Topic, connection, settings, workspace};
use super::review::{Approval, Revocation, Trusted};
use crate::crypto::p256;
use crate::json;
use crate::json::{Json, Map};
use crate::text::base64;
use std::sync::LazyLock;

static PACKS: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../vectors/packs_v1.json").trim()).unwrap());
const NOW: i64 = 1_790_000_000_000;

/// A pack of the recording's, with a picture and somebody who made it.
fn pack(name: &str, changes: Json) -> Map {
    let all = PACKS.get("packs").unwrap();
    let mut it = all.get(name).unwrap().clone().into_map();
    it.set("icon", all.get("bills").unwrap().get("icon").unwrap().clone());
    it.set("developer", "maya");
    changes.members().iter().for_each(|(name, value)| it.set(name, value.clone()));
    it
}
fn bytes(pack: &Map) -> Vec<u8> {
    Json::Map(pack.clone()).sorted().to_string().into_bytes()
}
fn key(own: u8) -> String {
    base64::encode(&p256::public_key(&[own; 32]).unwrap())
}
fn sign(own: u8, words: &str) -> String {
    base64::encode(&p256::sign(&[own; 32], words.as_bytes()).unwrap())
}
fn approval(own: u8, id: &str, version: &str, sha256: &str) -> Json {
    let sig = sign(own, &Approval::words(id, version, sha256));
    json!({ "v": 1, "plugin": id, "version": version, "sha256": sha256, "key": key(own), "sig": sig, "at": 1 })
}
fn wanted(own: u8, pack: &Map) -> Wanted {
    let package = bytes(pack);
    let text = |name| pack.get(name).and_then(Json::str).unwrap();
    let approval = approval(own, text("id"), text("version"), &hash(&package));
    Wanted { agreed: Some(hash(&package)), package, approval, is_on: true, ..Wanted::default() }
}
fn revocation(own: u8, id: &str, sha256: &str) -> Json {
    let sig = sign(own, &Revocation::words(id, sha256, 5, "It broke"));
    json!({ "v": 1, "plugin": id, "sha256": sha256, "at": 5, "why": "It broke", "key": key(own), "sig": sig })
}

fn here() -> Here {
    Here { app: "0.16.6".into(), on_phone: true, has_store: true, has_drafts: true, has_services: true }
}
fn trusted() -> Trusted {
    Trusted { keys: vec![key(1), key(2)], ..Trusted::default() }
}
fn device(kept: Kept) -> Installed {
    Installed::open(here(), trusted(), Kept { is_developer: true, ..kept })
}
impl Installed {
    fn add(&mut self, wanted: Wanted) -> Result<(), &'static str> {
        let ready = self.check_wanted(wanted, NOW)?;
        self.install(ready)
    }
    fn kept(&mut self) -> Vec<Do> {
        std::mem::take(&mut self.to_do)
    }
}

#[test]
fn of_all_that_is_wrong_with_a_pack_the_first_is_told() {
    let bills = pack("bills", json!({}));
    let hash_of = |package: &[u8]| hash(package);
    // Each is wrong together with all that come after it.
    type Fault = (&'static str, fn(&mut Installed, &mut Map, &mut Wanted));
    let faults: Vec<Fault> = vec![
        ("bad_approval", |_, _, it| it.approval = json!({ "v": 1 })),
        ("not_here", |all, _, _| all.here.has_store = false),
        ("too_large", |_, _, it| it.package = vec![b' '; MOST + 1]),
        ("sha_mismatch", |_, _, it| it.approval = approval(3, "bills", "1.0.0", &hash(b"another"))),
        ("revoked", |all, _, it| {
            let id = it.approval.get_str("plugin").unwrap();
            all.withdraw(&json!({ "revoked": vec![revocation(1, id, &hash(&it.package))] }), NOW);
        }),
        ("needs_newer_app", |all, _, _| all.here.app = "0.0.1".into()),
        ("invalid", |_, pack, _| drop(pack.remove("icon"))),
        ("not_canonical", |_, _, it| it.package.push(b'\n')),
        ("bad_approval", |_, _, it| it.approval = approval(3, "others", "1.0.0", &hash(&it.package))),
        ("untrusted_key", |_, _, it| it.approval = approval(3, "bills", "1.0.0", &hash(&it.package))),
        ("id_installed", |all, _, _| {
            let mut scratch = device(Kept::default());
            scratch.load(bytes(&pack("bills", json!({}))), Json::Null, false, NOW).unwrap();
            all.drafts.append(&mut scratch.drafts);
        }),
        ("not_newer", |all, _, _| {
            let floor = json!({ "bills": json!({ "version": "1.0.1", "sha256": "ab" }) });
            let mut other = device(Kept { floor: Some(floor), ..Kept::default() });
            other.store.append(&mut all.store);
            other.drafts.append(&mut all.drafts);
            *all = other;
        }),
        ("developer_changed", |all, _, _| {
            let mut scratch = device(Kept::default());
            scratch.add(wanted(1, &pack("bills", json!({ "developer": "sam", "version": "0.9.0" })))).unwrap();
            all.store.append(&mut scratch.store);
        }),
        ("needs_consent", |_, _, it| it.agreed = None),
        ("too_many_packs", |all, _, _| {
            let mut scratch = device(Kept::default());
            scratch.add(wanted(1, &pack("bills", json!({})))).unwrap();
            let one = scratch.store.remove(0);
            for n in 0..16 {
                all.store.push(one.clone());
                all.store[n].id = format!("pack{n}");
            }
        }),
    ];
    for first in 0..=faults.len() {
        let (mut all, mut pack) = (device(Kept::default()), bills.clone());
        pack.set("minApp", "0.1.0");
        let mut it = wanted(1, &pack);
        // What is of the pack itself goes before what is signed of it, and that before the device.
        let mut late = faults[first..].iter().rev().collect::<Vec<_>>();
        late.sort_by_key(|(code, _)| match *code {
            "invalid" => 0,
            "not_canonical" | "too_large" => 1,
            _ => 2,
        });
        for (code, fault) in late {
            fault(&mut all, &mut pack, &mut it);
            if *code == "invalid" {
                it = wanted(1, &pack);
            } else if matches!(*code, "not_canonical" | "too_large") {
                it.approval = approval(1, "bills", "1.0.0", &hash_of(&it.package));
                it.agreed = Some(hash_of(&it.package));
            }
        }
        assert_eq!(all.add(it).err(), faults.get(first).map(|(code, _)| *code), "{first}");
    }
}

#[test]
fn what_is_signed_has_its_names_in_the_order_of_utf_16() {
    let json = Json::read("{\"\u{ffff}\":1,\"\u{10000}\":{\"b\":2,\"a\":3}}").unwrap();
    assert_eq!(json.sorted().to_string(), "{\"\u{10000}\":{\"a\":3,\"b\":2},\"\u{ffff}\":1}");
}

#[test]
fn a_file_is_measured_before_it_is_read() {
    let mut package = bytes(&pack("bills", json!({})));
    package.resize(MOST, b' ');
    assert!(read(&package, Asked::default()).pack.is_some());
    package.push(b' ');
    let checked = read(&package, Asked::default());
    assert_eq!((checked.pack, checked.issues[0].code), (None, "too_large"));
}

#[test]
fn of_a_pack_that_names_nobody_no_version_follows_another() {
    let mut all = device(Kept::default());
    let mut bills = pack("bills", json!({}));
    bills.remove("developer");
    assert_eq!(all.add(wanted(1, &bills)), Ok(()));
    bills.set("version", "1.0.1");
    assert_eq!(all.add(wanted(1, &bills)), Err("developer_changed"));
}

#[test]
fn there_is_room_for_so_many_packs_and_phrases() {
    let wide = |id: &str| {
        let mut it = pack("oldform", json!({ "id": id, "format": "ghost-plugin/1", "permissions": json!(["sort"]) }));
        let tag = |n: usize| json!({ "tag": format!("t{n}"), "any": (0..30).map(|k| format!("wide phrase {n} {k}")).collect::<Vec<_>>() });
        let takes = json!({ "tagged": (0..5).map(|n| format!("t{n}")).collect::<Vec<_>>() });
        let section = json!({ "key": "wide", "label": "Wide", "icon": "mail", "kind": "tab", "takes": takes });
        it.set("rules", json!({ "tags": (0..5).map(tag).collect::<Vec<_>>(), "sections": vec![section] }));
        it
    };
    let mut all = device(Kept::default());
    for n in 0..10 {
        assert_eq!(all.add(wanted(1, &wide(&format!("wide{}", char::from(b'a' + n))))), Ok(()));
    }
    // Ten of 150 leave room for a hundred.
    let one_more = wide("another");
    assert_eq!(all.add(wanted(1, &one_more)), Err("too_many_phrases"));
    // A newer version takes the place of the one that is here.
    let mut newer = wide("widea");
    newer.set("version", "2.0.0");
    assert_eq!(all.add(wanted(1, &newer)), Ok(()));
    let small = |n: u8| pack("oldform", json!({ "id": format!("form{}", char::from(b'a' + n)) }));
    for n in 0..6 {
        assert_eq!(all.add(wanted(1, &small(n))), Ok(()));
    }
    assert_eq!(all.add(wanted(1, &small(6))), Err("too_many_packs"));
}

#[test]
fn no_older_version_comes_back_not_even_once_the_pack_was_removed() {
    let mut all = device(Kept::default());
    let old = pack("bills", json!({}));
    assert_eq!(all.add(wanted(1, &old)), Ok(()));
    assert_eq!(all.add(wanted(1, &pack("bills", json!({ "version": "1.10.0" })))), Ok(()));
    assert!(all.remove("bills", true) && !all.remove("bills", true));
    assert_eq!(all.add(wanted(1, &old)), Err("not_newer"));
    // Nor another copy that says it is the same version.
    assert_eq!(all.add(wanted(1, &pack("bills", json!({ "version": "1.10.0", "tagline": "Other" })))), Err("not_newer"));
    assert_eq!(all.add(wanted(1, &pack("bills", json!({ "version": "1.10.0" })))), Ok(()));
}

#[test]
fn what_was_withdrawn_stops_and_stays_out() {
    let mut all = device(Kept::default());
    let bills = pack("bills", json!({}));
    let sha256 = hash(&bytes(&bills));
    all.add(wanted(1, &bills)).unwrap();
    all.kept();
    // Nobody who isn't believed can stop it, nor can other words than those that were signed.
    let mut other = revocation(1, "bills", &sha256).into_map();
    other.set("why", "For another reason");
    all.withdraw(&json!({ "revoked": vec![revocation(3, "bills", &sha256), other.into()] }), NOW);
    assert!(all.store[0].is_running && !all.is_revoked("bills", &sha256));
    all.withdraw(&json!({ "revoked": vec![revocation(1, "bills", &sha256)] }), NOW);
    assert_eq!((all.store[0].is_running, all.store[0].problem), (false, Some("revoked")));
    assert_eq!(all.revocation("bills", &sha256).unwrap().why, "It broke");
    let done = all.kept();
    assert!(done.contains(&Do::Tell("withdrawn", "bills".into())) && !done.iter().any(|one| matches!(one, Do::Delete(_))));
    all.remove("bills", false);
    assert_eq!(all.add(wanted(1, &bills)), Err("revoked"));
}

#[test]
fn a_key_that_was_given_up_counts_for_nothing_new_and_what_it_took_back_stays_so() {
    let mut all = device(Kept::default());
    let (bills, parcels) = (pack("bills", json!({})), pack("parcels", json!({})));
    all.add(wanted(2, &bills)).unwrap();
    all.add(wanted(1, &parcels)).unwrap();
    let gone = hash(b"some copy");
    let retired = |own: u8, by: u8| {
        let words = super::review::Retirement::words(&key(own));
        json!({ "v": 1, "key": key(own), "at": 5, "sig": sign(by, &words) })
    };
    // Only the key itself can say so.
    all.withdraw(&json!({ "revoked": vec![revocation(2, "bills", &gone)], "retired": vec![retired(1, 2)] }), NOW);
    assert!(all.store.iter().all(|one| one.is_running));
    all.withdraw(&json!({ "retired": vec![retired(2, 2)] }), NOW);
    assert_eq!((all.store[0].problem, all.store[1].problem), (Some("untrusted_key"), None));
    assert!(all.is_revoked("bills", &gone));
    // Said again it is kept once.
    all.kept();
    all.withdraw(&json!({ "retired": vec![retired(2, 2)] }), NOW);
    let Some(Do::Write(_, kept)) = all.kept().into_iter().next() else { panic!() };
    let kept = Json::read(&String::from_utf8(kept).unwrap()).unwrap();
    assert_eq!(["revoked", "retired"].map(|part| kept.get(part).unwrap().list().unwrap().len()), [1, 1]);
    assert_eq!(all.add(wanted(2, &pack("bills", json!({ "version": "3.0.0" })))), Err("untrusted_key"));
}

#[test]
fn a_file_that_was_changed_never_runs() {
    let bills = pack("bills", json!({}));
    let all = device(Kept::default());
    let ready = all.check_wanted(wanted(1, &bills), NOW).unwrap();
    let file = |name: &str| ready.files.iter().find(|(path, _)| path.ends_with(name)).unwrap().1.clone();
    let json = |bytes: Vec<u8>| Json::read(&String::from_utf8(bytes).unwrap());
    let copy = |package: Vec<u8>| Copy {
        id: "bills".into(),
        version: "1.0.0".into(),
        package: Some(package),
        approval: json(file("approval.json")),
        listing: json(file("listing.json")),
        changed: 0,
    };
    let problem = |copy: Copy| device(Kept { copies: vec![copy], ..Kept::default() }).store[0].problem;
    assert_eq!(problem(copy(file(PACKAGE))), None);
    assert_eq!(problem(copy(bytes(&pack("bills", json!({ "tagline": "Other" }))))), Some("bad_approval"));
    assert_eq!(problem(copy(b"{}".to_vec())), Some("bad_approval"));
    assert_eq!(problem(Copy { package: None, ..copy(Vec::new()) }), Some("io"));
    assert_eq!(problem(Copy { version: "1.0.1".into(), ..copy(file(PACKAGE)) }), Some("bad_approval"));
}

#[test]
fn only_a_readable_wallet_copy_needs_the_roster_before_signature_checks() {
    use super::device::{plugin_folder, plugin_roster_candidates, plugin_roster_copy};
    use super::turns::PackCopy;
    let package = bytes(&pack("bills", json!({})));
    let receipt =
        |v: i64, bytes: &[u8]| json!({"v":v, "plugin":"bills", "version":"1.0.0", "sha256":hash(bytes), "at":1, "key":"", "sig":""}).to_string();
    let ordinary = receipt(1, &package);
    let wallet = receipt(2, &package);
    assert_eq!(plugin_roster_candidates(vec![&ordinary, r#"{"v":2}"#, "null", &wallet]), [3]);
    let copy = |bytes: Option<Vec<u8>>, approval: String| PackCopy {
        id: "bills".into(),
        version: "1.0.0".into(),
        package: bytes,
        approval,
        listing: "null".into(),
        changed: 0,
    };
    let asks = |copy| plugin_folder("null", "null", true, plugin_roster_copy("0.16.6", copy), Some(true)).ask;
    assert!(!asks(copy(None, wallet.clone())));
    assert!(!asks(copy(Some(package.clone()), ordinary)));
    assert!(!asks(copy(Some(package.clone()), receipt(2, b"other"))));
    assert!(!asks(copy(Some(package.clone()), r#"{"v":2}"#.into())));
    let mut pretty = package.clone();
    pretty.push(b' ');
    let mut no_icon = pack("bills", json!({}));
    no_icon.remove("icon");
    for bad in [vec![], pretty, bytes(&no_icon), bytes(&pack("bills", json!({"minApp": "1.0.0"})))] {
        let approval = receipt(2, &bad);
        assert!(!asks(copy(Some(bad), approval)));
    }
    assert!(asks(copy(Some(package), wallet)));
}

#[test]
fn removing_a_readable_pack_only_resets_its_own_incoming_settings() {
    let current = wanted(1, &pack("bills", json!({})));
    let old = Copy {
        id: "bills".into(),
        version: "0.9.0".into(),
        package: Some(br#"{"rules":{"incoming":[{"setting":"older"},{"setting":"older"}]}}"#.to_vec()),
        ..Copy::default()
    };
    let newest =
        Copy { id: "bills".into(), version: "1.0.0".into(), package: Some(current.package), approval: Some(current.approval), ..Copy::default() };
    let clear = |copies| {
        let mut all = device(Kept { copies, ..Kept::default() });
        all.kept();
        assert!(all.remove("bills", false));
        all.kept()
            .into_iter()
            .filter_map(|job| match job {
                Do::Keep(name, _) if name.starts_with("plugin_xbills_") => Some(name),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(clear(vec![old.clone(), newest.clone()]), ["plugin_xbills_autoread"]);
    assert_eq!(clear(vec![newest, old.clone()]), ["plugin_xbills_autoread"]);
    assert_eq!(clear(vec![old]), ["plugin_xbills_older"]);
}

#[test]
fn a_switch_is_never_on_for_more_than_it_was_switched_on_for() {
    let mut all = device(Kept::default());
    all.add(wanted(1, &pack("bills", json!({})))).unwrap();
    let off = Do::Keep("plugin_xbills_autoread".into(), String::new());
    assert!(all.kept().contains(&off));
    // The same jobs again leave the person's choice.
    all.add(wanted(1, &pack("bills", json!({ "version": "1.0.1" })))).unwrap();
    assert!(!all.kept().contains(&off));
    let mut more = Json::Map(pack("bills", json!({ "version": "1.0.2" }))).to_string();
    more = more.replace("[\"markread\"]", "[\"markread\",\"mute\"]").replace("\"markread\",\"ui.card\"", "\"markread\",\"mute\",\"ui.card\"");
    all.add(wanted(1, &Json::read(&more).unwrap().into_map())).unwrap();
    assert!(all.kept().contains(&off));
}

#[test]
fn a_pause_is_for_the_copy_that_was_slow() {
    let mut all = device(Kept::default());
    all.add(wanted(1, &pack("bills", json!({})))).unwrap();
    let forgotten = Do::Keep("plugins_paused".into(), "{}".into());
    all.slowed("bills");
    assert!(all.store[0].is_paused);
    all.add(wanted(1, &pack("bills", json!({ "version": "1.0.1" })))).unwrap();
    assert!(!all.store[0].is_paused && all.kept().contains(&forgotten));
    all.slowed("bills");
    all.go_on("bills");
    assert!(!all.store[0].is_paused && all.kept().contains(&forgotten));
}

#[test]
fn a_pack_somebody_makes_is_agreed_to_again_once_it_does_more() {
    let mut all = device(Kept::default());
    let form = pack("draftdemo", json!({}));
    all.load(bytes(&form), json!({ "kind": "paste" }), true, NOW).unwrap();
    assert!(all.kept().contains(&Do::Switch("xdraftdemo".into(), false)));
    assert_eq!(all.agree("draftdemo", "another hash"), Err("changed"));
    let sha256 = all.draft("draftdemo").unwrap().sha256.clone().unwrap();
    all.agree("draftdemo", &sha256).unwrap();
    assert_eq!(all.draft_problem(all.draft("draftdemo").unwrap()), None);
    let bills = pack("bills", json!({ "id": "draftdemo" }));
    all.load(bytes(&bills), json!({ "kind": "paste" }), true, NOW).unwrap();
    assert_eq!(all.draft_problem(all.draft("draftdemo").unwrap()), Some("needs_consent"));
    // One that is no pack leaves the one before running.
    assert_eq!(all.load(br#"{"id":"draftdemo"}"#.to_vec(), Json::Null, true, NOW), Err("invalid"));
    assert!(all.draft("draftdemo").unwrap().is_running);
    all.develop(false);
    assert!(!all.draft("draftdemo").unwrap().is_running);
    assert_eq!(all.load(bytes(&form), Json::Null, true, NOW), Err("dev_mode_off"));
}

#[test]
fn the_accounts_own_lines_go_through_a_document_untouched() {
    let own = json!({ "n": 1, "d": 7, "odd": "x", "value": json!({ "until": 1 }) });
    let read = json!({ "v": 1, "more": 5, "items": json!({ "own:profile": own.clone() }) }).into_map();
    for topic in [Topic::Drafts, Topic::Filters] {
        let mut document = Document::default();
        document.edit("line", &json!({ "text": "x", "until": NOW + 1 }), "phone");
        let next = document.meet(topic, &read, "3", "e1", NOW).unwrap().unwrap();
        assert_eq!(next.get("items").unwrap().get("own:profile"), Some(&own));
        assert_eq!(next.get("more"), Some(&Json::Int(5)));
        assert!(!document.to_keep().contains("own:"));
        // The relay lost the record: the person is asked before anything is written.
        assert_eq!(document.meet(topic, &Map::default(), "0", "e1", NOW), Err(Not::Lost));
        assert_eq!(document.meet(topic, &read, "4", "e2", NOW), Err(Not::Lost));
        // Mended, it has what either relay's copy and this device had.
        let copy = json!({ "v": 1, "items": json!({ "own:look": json!({ "n": 2, "d": "desk", "value": 1 }) }) }).into_map();
        let sound = json!({ "v": 1, "items": json!({}) }).into_map();
        let mended = document.mend(topic, Some(&copy), &sound, NOW).unwrap();
        let names: Vec<_> = mended.get("items").unwrap().members().iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!((names.contains(&"own:look"), names.contains(&"line")), (true, true));
        document.mended(&mended, "e2").unwrap();
        assert!(!document.is_pending);
        assert_eq!(document.meet(topic, &mended, "1", "e2", NOW), Ok(None));
    }
}

#[test]
fn unfinished_messages_that_are_too_many_stay_on_the_device() {
    let (mut document, long) = (Document::default(), "x".repeat(8192));
    assert_eq!(document.write(("a", "chat"), &format!("{long}x"), None, "new", "phone", NOW), None);
    for chat in 0..12 {
        let is_full = document.meet(Topic::Drafts, &Map::default(), "0", "", NOW) == Err(Not::Full);
        assert!(!is_full, "{chat}");
        document.write(("a", &chat.to_string()), &long, None, "new", "phone", NOW).unwrap();
    }
    assert_eq!(document.meet(Topic::Drafts, &Map::default(), "0", "", NOW), Err(Not::Full));
    assert!(document.is_pending && document.drafts(NOW).len() == 12);
}

#[test]
fn a_reminder_taken_away_on_one_device_is_gone_on_all() {
    let (mut phone, mut desk) = (Document::default(), Document::default());
    let here = |until: i64| json!({ "space:a:b": until }).into_map();
    assert!(phone.look(Topic::Reminders, &here(NOW + 9), "phone", |_| false));
    let record = phone.meet(Topic::Reminders, &Map::default(), "0", "", NOW).unwrap().unwrap();
    desk.meet(Topic::Reminders, &record, "1", "e", NOW).unwrap();
    assert_eq!(desk.reminders("desk", NOW), (vec![], vec![("space:a:b", NOW + 9)]));
    assert_eq!(phone.reminders("phone", NOW), (vec![], vec![]));
    assert_eq!(desk.reminders("desk", NOW + 9).0, ["space:a:b"]);
    // What another device keeps isn't this one's to say anything of.
    assert!(!desk.look(Topic::Reminders, &here(5), "desk", |_| true));
    phone.written(&record, "e");
    assert!(phone.look(Topic::Reminders, &Map::default(), "phone", |_| false));
    let record = phone.meet(Topic::Reminders, &record, "1", "e", NOW).unwrap().unwrap();
    desk.meet(Topic::Reminders, &record, "2", "e", NOW).unwrap();
    assert_eq!(desk.reminders("desk", NOW), (vec!["space:a:b"], vec![]));
}

#[test]
fn a_workspace_is_kept_or_hidden_only_as_was_said_of_that_one() {
    let (parent, _) = connection("a", "slack", "u1");
    let (name, value) = workspace("a", "slack", "u1", ("T1", "  Work  "), Some((true, false)));
    assert_eq!(value.get_str("label"), Some("Work"));
    let mut document = Document::default();
    document.look(Topic::Connections, &Map(vec![(name.clone(), value)]), "phone", |_| false);
    assert_eq!(document.workspace(&name, "slack", &parent), (Some(true), Some(false)));
    assert_eq!(document.workspace(&name, "discord", &parent), (None, None));
    assert_eq!(document.workspace(&name, "slack", "another"), (None, None));
}

#[test]
fn settings_are_the_same_everywhere_but_not_of_a_pack_that_acts_by_itself() {
    let mut all = device(Kept::default());
    all.add(wanted(1, &pack("effects", json!({})))).unwrap();
    all.add(wanted(1, &pack("bills", json!({})))).unwrap();
    assert!(all.may_draw("sparks") && !all.may_draw("bills") && !all.may_draw("nobody"));
    let own = settings("a", &all);
    assert_eq!(own.iter().map(|one| one.choice.as_str()).collect::<Vec<_>>(), ["plugin_xsparks_on", "plugin_xsparks_much", "plugin_xsparks_colour"]);
    assert_eq!(own[0].values, ["on", "off"]);
    // Another copy's are others.
    let before = own[0].name.clone();
    all.add(wanted(1, &pack("effects", json!({ "version": "1.0.1" })))).unwrap();
    assert_ne!(settings("a", &all)[1].name, own[1].name);
    assert!(settings("a", &all).iter().all(|one| one.name != before));
}

#[test]
fn a_pack_that_would_not_be_added_is_tried_again_ever_later() {
    let mut market = Market::default();
    let all = device(Kept::default());
    assert_eq!(market.fetch("bills", None, &all, NOW), Fetch::Later);
    let form = pack("oldform", json!({}));
    let it = wanted(1, &form);
    let sha256 = hash(&it.package);
    let line = json!({ "id": "standup", "version": "1.0.0", "sha256": sha256.clone(), "approval": it.approval.clone(), "updatedAt": 1 });
    let list = json!({ "plugins": vec![line] }).into_map();
    market.listed(Ok(Some((list.clone(), None))), NOW);
    assert_eq!(market.look(&all), std::slice::from_ref(&sha256));
    // Another package than the one that was approved is not shown, though it says it is that.
    let mut copy = Market::default();
    copy.listed(Ok(Some((list.clone(), None))), NOW);
    copy.look(&all);
    assert!(!copy.take(&sha256, Some(&bytes(&pack("oldform", json!({ "tagline": "Another" }))))) && copy.listing("standup").is_none());
    assert!(market.take(&sha256, Some(&it.package)));
    let now = Fetch::Now(sha256.clone());
    let mut at = NOW;
    for minutes in [1, 2, 4, 8, 16, 32, 32] {
        assert_eq!(market.fetch("standup", None, &all, at), now);
        assert!(!market.fetched(&sha256, Err("io"), at));
        assert_eq!(market.fetch("standup", None, &all, at + minutes * 60_000 - 1), Fetch::Later);
        at += minutes * 60_000;
    }
    assert!(market.fetched(&sha256, Err("developer_changed"), at) && market.fetched(&sha256, Ok(()), at));
    // One that the list no longer has was taken off it on purpose.
    assert_eq!(market.fetch("standup", Some("2.0.0"), &all, at), Fetch::Later);
    assert_eq!(market.fetch("bills", None, &all, at), Fetch::Never);
    let mut own = Own::default();
    assert!(!own.is_wanted());
    own.sent("one", "in_review");
    assert!(own.is_wanted());
    own.hear(json!({ "submissions": vec![json!({ "sid": "one", "status": "rejected" })] }).map().unwrap());
    assert!(!own.is_wanted());
    own.hear(json!({ "plugins": vec![json!({ "id": "standup", "listing": "listed" })] }).map().unwrap());
    assert!(own.is_wanted());
    assert!(!market.is_due(NOW + EVERY - 1, false) && market.is_due(NOW + EVERY, false) && market.is_due(NOW + 600_000, true));
}

#[test]
fn a_relay_has_no_more_read_than_there_is_room_for() {
    let read = |ask: Ask, body: String| ask.read(200, body.into_bytes(), false).map_err(|no| no.code);
    let list = |most| format!(r#"{{"ok":true,"plugins":[{}]}}"#, vec!["0"; most].join(","));
    assert!(read(Ask::Catalog(None), list(2000)).is_ok() && read(Ask::Package(String::new()), "x".repeat(MOST)).is_ok());
    assert_eq!(read(Ask::Catalog(None), list(2001)), Err("too_large".into()));
    assert_eq!(read(Ask::Package(String::new()), "x".repeat(MOST + 1)), Err("too_large".into()));
    let line = |n: i64| {
        let (id, sha256) = (format!("pack{}", "a".repeat(n as usize % 20 + 1)), hash(&n.to_be_bytes()));
        json!({ "id": id.clone(), "version": "1.0.0", "sha256": sha256.clone(), "approval": approval(1, &id, "1.0.0", &sha256), "updatedAt": n })
    };
    let mut market = Market::default();
    market.listed(Ok(Some((json!({ "plugins": (0..201).map(line).collect::<Vec<_>>() }).into_map(), None))), NOW);
    let recorded = Json::read(include_str!("../../vectors/market_priority_v9.json")).unwrap();
    let hashes = |key| recorded.get(key).unwrap().list().unwrap().iter().map(|it| hash(&it.int().unwrap().to_be_bytes())).collect::<Vec<_>>();
    let pending = market.look_with(&device(Kept::default()), |_| true, |_, _| {});
    assert_eq!(pending, hashes("asked"));
    let first = super::market_device::market_workers(pending.len() as u32) as usize;
    assert_eq!(&pending[..first], hashes("first").as_slice());
    for item in recorded.get("team").unwrap().list().unwrap() {
        let r = item.list().unwrap();
        let rows = (0..201i64)
            .map(|n| {
                let version = if r[0].int() == Some(n) { 2i64 } else { 1 };
                json!({"updatedAt":n,"approval":json!({"v":version})})
            })
            .collect::<Vec<_>>();
        let catalog = Market::open(Some(&json!({"catalog":json!({"plugins":rows})})));
        assert_eq!(Some(catalog.needs_team()), r[1].bool());
    }
    let asked = market.look(&device(Kept::default()));
    assert_eq!((asked.len(), asked.contains(&hash(&0i64.to_be_bytes()))), (200, false));
}

#[test]
fn no_text_takes_long_to_look_through() {
    let phrases = [
        "a {words:0-4} b",
        "{email} a",
        "a {code:4-24} {digits} {amount} {time}",
        "a b",
        "{phone} {date} {words:0-4} {url}",
        "{word} {word} {word} {word}",
        "{number}, {number}, {number}, {number}",
        "{amount} {email} {date} {word}",
    ];
    let phrases = phrases.map(|phrase| Phrase::read(phrase).unwrap());
    let texts =
        ["a", "1", " ", "1 ", "a ", "1.1", "a@a.a.a.", "1:11 pm ", "may 1st ", "$1,111 ", "www.a", "1-(", "€usd "].map(|part| part.repeat(2000));
    let start = std::time::Instant::now();
    for text in &texts {
        let text = Text::of(text);
        phrases.iter().for_each(|phrase| _ = phrase.find(&text));
    }
    // All of them take some hundredths of a second, even in a build for tests.
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

/// A small generator, the same on every run.
struct Chance(u64);

impl Chance {
    fn below(&mut self, most: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % most
    }
}

#[test]
fn no_file_brings_the_app_down_or_is_read_for_what_it_is_not() {
    let mut chance = Chance(7);
    let names: Vec<_> = PACKS.get("packs").unwrap().members().iter().map(|(name, _)| name.clone()).collect();
    let odd = [
        &b"null"[..],
        b"-1",
        b"1e999",
        b"[[[[[[[[[",
        b"\"\"",
        b"\\ud800",
        b"\xff",
        b"{}",
        b"9223372036854775807",
        b"\0",
        b"{digits}",
        b"\xe2\x80\x8b",
    ];
    let (mut right, mut all) = (0, device(Kept::default()));
    for round in 0..4000 {
        let mut it = bytes(&pack(&names[round % names.len()], json!({})));
        for _ in 0..=chance.below(3) {
            let at = chance.below(it.len());
            match chance.below(4) {
                0 => it[at] = chance.below(256) as u8,
                1 => drop(it.drain(at..(at + chance.below(40)).min(it.len()))),
                2 => drop(it.splice(at..at, odd[chance.below(odd.len())].iter().copied())),
                _ => {
                    let end = (at + chance.below(200)).min(it.len());
                    let part = it[at..end].to_vec();
                    it.splice(at..at, part);
                }
            }
        }
        let checked = read(&it, Asked { app: "0.16.6", to_send: round % 2 == 0 });
        assert!(checked.issues.len() <= 99);
        let Some(pack) = checked.pack else { continue };
        right += 1;
        let (canonical, sha256) = checked.canonical.unwrap();
        // What is signed is read as the same, whatever way it was written.
        let again = read(&canonical, Asked::default());
        assert_eq!((again.pack, again.canonical), (Some(pack.clone()), Some((canonical.clone(), sha256))));
        all.load(it, Json::Null, true, NOW).ok();
        assert!(all.drop_draft(&pack.id) || pack.id == "performance");
    }
    assert!(right > 50, "{right}");
}

#[test]
fn what_a_relay_or_another_device_says_is_never_too_much() {
    let mut chance = Chance(9);
    let approval = approval(1, "bills", "1.0.0", &hash(b"x"));
    let rows = json!({ "v": 1, "items": json!({ "a:b": json!({ "n": 1, "d": "phone", "value": json!({ "text": "x", "until": 5 }) }) }) });
    let items = rows.get("items").unwrap().clone();
    let whole = json!({ "v": 1, "plugins": vec![approval.clone()], "revoked": vec![approval], "retired": json!([]), "items": items });
    let texts = [whole.to_string(), rows.to_string()];
    for round in 0..6000 {
        let mut it = texts[round % texts.len()].clone().into_bytes();
        for _ in 0..=chance.below(3) {
            let at = chance.below(it.len());
            match chance.below(3) {
                0 => it[at] = b"0123456789-\"{}[]:,.eE"[chance.below(21)],
                1 => it[at..].rotate_left(1),
                _ => drop(it.splice(at..at, b"99999999999999999999".iter().copied())),
            }
        }
        let Some(said) = std::str::from_utf8(&it).ok().and_then(Json::read) else { continue };
        let Some(map) = said.map() else { continue };
        for topic in [Topic::Drafts, Topic::Connections] {
            let mut document = Document::default();
            if let Ok(Some(next)) = document.meet(topic, map, "1", "e", NOW) {
                document.written(&next, "e");
            }
            assert_eq!(Document::read(&document.to_keep()), Some(document));
        }
        let mut market = Market::default();
        let mut all = device(Kept { revoked: Some(said.clone()), ..Kept::default() });
        all.withdraw(&said, NOW);
        market.listed(Ok(Some((map.clone(), None))), NOW);
        assert!(market.look(&all).len() <= 1);
        Own::default().hear(map);
        Ask::Catalog(None).read(200, it, false).ok();
    }
}
