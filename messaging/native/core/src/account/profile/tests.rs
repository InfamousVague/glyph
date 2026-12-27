//! A profile against what today's Dart made of it (`vectors/account_profile_v1.json`): what it wears, its links, its notes and
//! signed words, two devices that change and tell it in any order, and what friends are told. Then the rules, by name.
use super::call_sign::{notes, score};
use super::links::Problem;
use super::siblings::{Do, KIND, Siblings};
use super::worn::{Kind, find, listed, offered, sold};
use super::*;
use crate::account::testing::{bent, int, list, read, text};
use crate::crypto::{public_key, sign};
use crate::files::unhex;
use crate::locks::tests::Dice;
use std::sync::LazyLock;

/// A long run of one letter is written `~A48001~`.
static RECORDED: LazyLock<Json> = LazyLock::new(|| {
    let kept = include_str!("../../../vectors/account_profile_v1.json").split('~').enumerate();
    let long = |it: &str| it[..1].repeat(it[1..].parse().unwrap());
    let all: String = kept.map(|(n, it)| if n % 2 == 1 { long(it) } else { it.into() }).collect();
    read(all.trim())
});

fn recorded(name: &str) -> &'static [Json] {
    list(RECORDED.get(name).unwrap())
}
fn texts(it: &Json) -> Vec<String> {
    list(it).iter().map(|it| text(it).into()).collect()
}
fn kind(key: &Json) -> Kind {
    Kind::ALL.into_iter().find(|it| it.key() == text(key)).unwrap()
}
fn all_pieces() -> Vec<&'static Piece> {
    recorded("catalog").iter().map(|it| find(kind(&list(it)[0]), text(&list(it)[1])).unwrap()).collect()
}
/// A text there may be, where an empty one is none.
fn said(it: &Json) -> &str {
    it.str().unwrap_or_default()
}

#[test]
fn what_a_profile_wears_is_what_it_was() {
    for was in recorded("catalog") {
        let [key, id, pack, price, levels, choices, is_retired, shown] = list(was) else { panic!("{was}") };
        let it = find(kind(key), text(id)).unwrap();
        assert_eq!(
            (it.id, it.pack, it.price, it.is_retired, it.shown_as()),
            (text(id), pack.str(), price.int(), is_retired.bool().unwrap(), text(shown).into())
        );
        assert_eq!(it.levels.to_vec(), list(levels).iter().map(int).collect::<Vec<_>>());
        let one =
            |it: &worn::Choice| Json::List([it.key.into(), it.from.into()].into_iter().chain(it.options.iter().map(|it| (*it).into())).collect());
        assert_eq!(it.choices.iter().map(one).collect::<Vec<_>>(), list(choices));
    }
    assert_eq!(sold().map(Piece::item).collect::<Vec<_>>(), texts(RECORDED.get("sold").unwrap()));
    for was in recorded("worn") {
        let [from, read] = list(was) else { panic!("{was}") };
        // The border is in no version's own words any more.
        let read = (!read.is_null()).then(|| Json::Map(Map(read.members().iter().filter(|it| it.0 != "r").cloned().collect())));
        assert_eq!(Worn::read(from).map(|it| it.to_json()), read, "{from}");
    }
    for was in recorded("finds") {
        let [key, id, found] = list(was) else { panic!("{was}") };
        assert_eq!(find(kind(key), text(id)).map(Piece::item).as_deref(), found.str(), "{id}");
    }
}

#[test]
fn who_may_wear_what_is_as_it_was() {
    for was in recorded("shops") {
        let [held, kinds, levelled] = list(was) else { panic!("{was}") };
        let held = texts(held);
        for (key, lists) in kinds.members() {
            let kind = kind(&key.as_str().into());
            let ids = |all: Vec<&Piece>| all.iter().map(|it| it.id.into()).collect::<Vec<String>>();
            assert_eq!([ids(listed(kind, &held)), ids(offered(kind, &held))], [texts(&list(lists)[0]), texts(&list(lists)[1])]);
        }
        for was in list(levelled) {
            let [item, level, price, id] = list(was) else { panic!("{was}") };
            let it = all_pieces().into_iter().find(|it| it.item() == text(item)).unwrap();
            let has = it.level_for(&held);
            assert_eq!((has, it.price_after(has), it.worn_as(has, &["moonfae".into()])), (int(level), price.int(), text(id).into()));
        }
    }
}

#[test]
fn links_are_as_they_were() {
    let problems = [
        None,
        Some(Problem::NoName),
        Some(Problem::LongName),
        Some(Problem::UnseenName),
        Some(Problem::NotSecure),
        Some(Problem::NoSite),
        Some(Problem::Gaps),
        Some(Problem::NoAddressAtAll),
        Some(Problem::LongAddress),
        Some(Problem::NoAddress),
    ];
    assert_eq!(recorded("problems").len(), problems.len());
    for was in recorded("links") {
        let [name, address, tidy_name, tidy_address, problem] = list(was) else { panic!("{was}") };
        let link = Link::new(text(name), text(address));
        assert_eq!(link.clone().err(), problems[int(problem) as usize], "{was}");
        if let Ok(link) = link {
            assert_eq!((link.name.as_str(), link.address.as_str()), (text(tidy_name), text(tidy_address)));
        }
    }
    for was in recorded("lists") {
        let [from, read] = list(was) else { panic!("{was}") };
        assert_eq!(Link::read_all(from).map(|all| Json::List(all.iter().map(Link::to_json).collect())).unwrap_or(Json::Null), *read, "{from}");
    }
}

#[test]
fn notes_are_as_they_were() {
    for was in recorded("signs") {
        let [name, own, first, second, third, fourth] = list(was) else { panic!("{was}") };
        assert_eq!(score(text(name)), text(own), "{name}");
        for (note, was) in notes(text(own)).unwrap().into_iter().zip([first, second, third, fourth]) {
            assert_eq!((Some(note.at), Some(note.long), i64::from(note.step)), (list(was)[0].real(), list(was)[1].real(), int(&list(was)[2])));
        }
    }
    for was in recorded("scores") {
        assert_eq!(notes(text(&list(was)[0])).is_some(), list(was)[1].bool().unwrap(), "{was}");
    }
}

#[test]
fn signed_words_are_as_they_were() {
    use super::proof::{Bad, MOST, Not, Statement, check, did, key_of};
    let to_sign = |words: &str| Statement::new(words, &public_key(&[1; 32]).unwrap().try_into().unwrap(), 0);
    for was in recorded("proofs") {
        let [secret, words, at, name, proof] = list(was) else { panic!("{was}") };
        let key = public_key(&unhex(text(secret)).unwrap()).unwrap().try_into().unwrap();
        assert_eq!((did(&key).as_str(), key_of(text(name))), (text(name), Some(key)));
        let it = Statement::new(text(words), &key, int(at)).unwrap();
        // A signature differs each time; the rest of the lines doesn't.
        let ours = it.proof(&sign(&unhex(text(secret)).unwrap(), it.to_sign().as_bytes()).unwrap());
        let others = |proof: &str| proof.lines().filter(|it| !it.starts_with("Signature")).map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(others(&ours), others(text(proof)));
        let both = [check(&ours), check(text(proof))].map(Result::unwrap);
        assert_eq!(both[0], both[1]);
        assert_eq!((both[0].at, both[0].key), (int(at), key));
    }
    let why = [None, Some(Bad::Signature), Some(Bad::Account), Some(Bad::NoProof), Some(Bad::Changed), Some(Bad::Long)];
    for was in recorded("checks") {
        let [told, _, problem, name, words, at] = list(was) else { panic!("{was}") };
        let it = check(text(told));
        let expected = why[int(problem) as usize];
        // A time that is on no calendar is said to be changed before the signature is looked at.
        assert!(it.as_ref().err() == expected.as_ref() || it == Err(Bad::Changed) && text(told).contains("T25"), "{told}: {it:?}");
        if let Ok(it) = it {
            assert_eq!((it.key, it.words.as_str(), it.at), (key_of(text(name)).unwrap(), text(words), int(at)));
        }
    }
    for was in recorded("refused") {
        assert_eq!(to_sign(text(&list(was)[0])).is_ok(), list(was)[1].bool().unwrap(), "{was}");
    }
    assert_eq!([to_sign(" ").err(), to_sign(&"é".repeat(MOST + 1)).err()], [Some(Not::Empty), Some(Not::Long)]);
    let mut dice = Dice(6);
    for was in recorded("proofs") {
        for _ in 0..200 {
            let proof = list(was)[4].clone();
            let changed = bent(&proof, &mut dice);
            assert!(check(said(&changed)).is_err() || said(&changed).contains(text(&proof)) || changed == proof, "{changed}");
        }
    }
}

struct Device {
    profile: Profile,
    kept: BTreeMap<String, String>,
    /// The highest count of the account's record that it saw.
    seen: i64,
}

impl Device {
    fn new(kept: &Json) -> Self {
        let kept: BTreeMap<String, String> = kept.members().iter().map(|(name, it)| (name.clone(), text(it).into())).collect();
        let get = |name: &str| kept.get(name).cloned().unwrap_or_default();
        Self { profile: Profile::new(&get("acct_address"), &get("me_username"), get), kept, seen: 0 }
    }
}

#[test]
fn two_devices_go_on_as_they_did() {
    for run in recorded("runs") {
        let [started, steps] = list(run) else { panic!() };
        let mut devices: Vec<_> = list(started).iter().map(Device::new).collect();
        for step in list(steps) {
            let [who, now, did, gave, after] = list(step) else { panic!("{step}") };
            let it = &mut devices[int(who) as usize];
            // The clock went on while the step was taken: what it wrote says when that was.
            let wrote = after.members().iter().find(|it| it.0.starts_with("me_at_")).map(|it| text(&it.1).parse().unwrap());
            let (now, did) = (wrote.unwrap_or(int(now)), list(did));
            let (profile, seen) = (&mut it.profile, &mut it.seen);
            match text(&did[0]) {
                "words" => profile.set_words(did[1].str(), did[2].str(), did[3].str(), now),
                "shares" => profile.set_shares_accounts(did[1].bool().unwrap(), now),
                "links" => {
                    let all: Vec<_> = list(&did[1])
                        .iter()
                        .map(|it| Link { name: text(it.get("l").unwrap()).into(), address: text(it.get("u").unwrap()).into() })
                        .collect();
                    profile.set_links(&all, now);
                }
                "wears" => profile.set_worn(&Worn::read(&did[1]).unwrap(), now),
                "picks" => {
                    let piece = all_pieces().into_iter().find(|it| it.item() == text(&did[1])).unwrap();
                    profile.set_picked(piece, &texts(&did[2]), now);
                    assert_eq!(profile.picked(piece), texts(gave));
                }
                "picture" => {
                    profile.set_picture(said(&did[1]), said(&did[2]), said(&did[3]), now);
                    assert_eq!(
                        (profile.large(), profile.picture(), profile.past()),
                        (text(&list(gave)[0]), text(&list(gave)[1]), texts(&list(gave)[2]))
                    );
                }
                "banner" => profile.set_banner(said(&did[1]), now),
                "sign" => {
                    profile.set_notes(text(&did[1]), now);
                    assert_eq!(profile.notes_key(), text(gave));
                }
                "told" => {
                    let taken = profile.take(Part::named(text(&did[1])).unwrap(), int(&did[2]), &did[3]);
                    assert_eq!(taken, gave.bool().unwrap(), "{step}");
                }
                "pieces" => {
                    let part = Part::named(text(&did[1])).unwrap();
                    assert_eq!((profile.at(part), profile.pieces(part)), (int(&list(gave)[0]), list(&list(gave)[1]).to_vec()));
                }
                "sync" => {
                    // The record's own count is another module's. One that went back is not looked at.
                    let count = |it: &Json| it.get("n").and_then(Json::int).unwrap_or(0);
                    let bare = |it: &Json| it.map().map(|it| Map(it.0.iter().filter(|it| it.0 != "n").cloned().collect()));
                    let was = Some(&did[1]).filter(|it| !it.is_null());
                    if was.is_some_and(|it| (1..*seen).contains(&count(it))) {
                        assert_eq!(did[1], *gave);
                    } else {
                        *seen = count(gave);
                        let next = profile.with_record(was).unwrap_or_else(|| did[1].clone());
                        assert_eq!(bare(&next), bare(gave), "{step}");
                    }
                }
                other => panic!("{other}"),
            }
            let mut ours: BTreeMap<String, String> = it.profile.changes().into_iter().collect();
            let was = |name: &String| it.kept.get(name).cloned().unwrap_or_default();
            ours.retain(|name, value| *value != was(name));
            let theirs: BTreeMap<_, _> =
                after.members().iter().map(|(name, value)| (name.clone(), text(value).into())).filter(|(name, value)| *value != was(name)).collect();
            assert_eq!(ours, theirs, "{step}");
            it.kept.extend(theirs);
        }
    }
}

#[test]
fn friends_are_told_what_they_were() {
    for was in recorded("told") {
        let [kept, accounts, bodies, heard] = list(was) else { panic!() };
        let profile = Device::new(kept).profile;
        let mut told = json!({"s": "me"}).into_map();
        told.0.extend(profile.for_friends("sam", accounts.map().unwrap()).0);
        told.set("vo", json!([]));
        let apart = profile.add_banner(&mut told);
        let told: Vec<Json> = [told.into()].into_iter().chain(apart).collect();
        assert_eq!(told, list(bodies));
        for (body, heard) in told.iter().zip(list(heard)) {
            let [picture, status, accounts, worn, banner, links] = list(heard) else { panic!() };
            let it = Said::read(body);
            assert_eq!([it.picture.as_deref(), it.status.as_deref(), it.banner.as_deref()], [picture.str(), status.str(), banner.str()]);
            let map = |all: Vec<(String, String)>| Json::Map(Map(all.into_iter().map(|(at, it)| (at, it.into())).collect()));
            assert_eq!(it.accounts.map_or(Json::Null, map), *accounts);
            assert_eq!(it.worn.map_or(Json::Null, |it| it.to_json()), *worn);
            assert_eq!(it.links.map_or(Json::Null, |all| Json::List(all.iter().map(Link::to_json).collect())), *links);
        }
    }
    for was in recorded("marks") {
        assert_eq!(mark(text(&list(was)[0])), text(&list(was)[1]));
    }
}

/// What is told and asked, as it goes, and whether it is kept.
fn went(siblings: &mut Siblings) -> Vec<String> {
    let mut all = vec![];
    for one in siblings.todo() {
        match one {
            Do::Tell { pieces, is_kept, .. } => all.extend(pieces.iter().map(|it| format!("{it} {is_kept}"))),
            Do::Ask { body, is_kept } => all.push(format!("{body} {is_kept}")),
            Do::Record | Do::Keep(_) => {}
        }
    }
    all.sort();
    all
}

#[test]
fn a_device_that_asks_is_answered_as_it_was() {
    for was in recorded("tells") {
        let [kept, asks] = list(was) else { panic!() };
        let mut profile = Device::new(kept).profile;
        let mut siblings = Siblings::new("");
        for one in list(asks) {
            let [asked, answers] = list(one) else { panic!() };
            assert!(!siblings.heard(asked, &mut profile, NOW));
            let mut answers: Vec<_> = list(answers).iter().map(|it| format!("{} {}", list(it)[0], list(it)[1])).collect();
            answers.sort();
            assert_eq!(went(&mut siblings), answers, "{asked}");
        }
    }
}

// --- the rules

const NOW: i64 = 1_765_000_000_000;

fn device() -> Profile {
    Profile::new("0xAb", "", |_| String::new())
}
fn join(all: Vec<Json>) -> Json {
    Json::Map(Map(all.into_iter().flat_map(|it| it.into_map().0).collect()))
}

#[test]
fn a_change_is_told_once_the_person_is_done_and_until_it_went() {
    assert_eq!(KIND, "profile-mine");
    let (mut mac, mut phone) = (device(), device());
    let (mut from, mut to) = (Siblings::new(""), Siblings::new("banner,nothing"));
    mac.set_picture("c2hhcnA=", "c21hbGw=", "", NOW);
    from.changed(Part::Picture, NOW);
    from.changed(Part::Picture, NOW + 500);
    assert_eq!((from.todo(), from.wake()), (vec![Do::Keep("picture".into())], Some(NOW + 2500)));
    from.tick(&mac, false, NOW + 2400);
    assert_eq!(from.todo(), []);
    from.tick(&mac, false, NOW + 2500);
    let [Do::Tell { part, at, pieces, is_kept: true }] = &from.todo()[..] else { panic!() };
    // It didn't go: it is told again, and then no more.
    from.told(*part, *at, false, &mac);
    from.catch_up(&mac, NOW + 9000);
    let again = from.todo();
    assert!(matches!(&again[..], [Do::Ask { is_kept: false, .. }, Do::Tell { .. }, Do::Record]), "{again:?}");
    from.asked(true);
    from.told(*part, *at, true, &mac);
    assert_eq!(from.todo(), [Do::Keep(String::new())]);
    from.catch_up(&mac, NOW + 9000);
    assert_eq!(from.todo(), [Do::Record]);
    // The pieces come in any order, and count once all are here.
    assert!(!to.heard(&pieces[1], &mut phone, NOW) && !to.heard(&pieces[1], &mut phone, NOW) && to.heard(&pieces[0], &mut phone, NOW));
    assert_eq!((phone.picture(), phone.small(), phone.at(Part::Picture)), ("c2hhcnA=", "c21hbGw=", *at));
    assert!(!to.heard(&pieces[0], &mut phone, NOW) && !to.heard(&pieces[1], &mut phone, NOW));
}

#[test]
fn a_device_that_came_is_asked_once_all_it_was_handed_is_in() {
    let (mut profile, mut it) = (device(), Siblings::new(""));
    it.is_here("desk", NOW);
    it.heard(&json!({"m": "banner", "t": 5, "i": 0, "of": 1, "bp": "AAAA"}), &mut profile, NOW + 4000);
    assert_eq!(it.wake(), Some(NOW + 14_000));
    it.tick(&profile, true, NOW + 14_000);
    assert_eq!((it.todo(), it.wake()), (vec![], Some(NOW + 24_000)));
    it.catch_up(&profile, NOW + 15_000);
    assert_eq!(it.todo(), [Do::Record], "it is about to be asked");
    it.tick(&profile, false, NOW + 24_000);
    let [Do::Ask { body, is_kept: true }] = &it.todo()[..] else { panic!() };
    assert_eq!(body.to_string(), r#"{"q":{"words":0,"picture":0,"banner":5,"callsign":0},"k":1}"#);
    it.is_here("desk", NOW + 200_000);
    assert_eq!(it.wake(), None, "once for each device");
    // One that asks in the meantime said what it has.
    it.is_here("phone", NOW + 200_000);
    it.heard(&read(r#"{"q":{"banner":5}}"#), &mut profile, NOW + 201_000);
    assert_eq!((it.wake(), it.todo()), (None, vec![]));
}

#[test]
fn the_newer_of_two_stays_everywhere() {
    let (mut a, mut b) = (device(), device());
    a.set_words(Some("Maya"), None, Some("Out"), NOW);
    b.set_words(Some("May"), None, None, NOW - 5);
    let of = |it: &Profile| join(it.pieces(Part::Words));
    assert!(!a.take(Part::Words, b.at(Part::Words), &of(&b)) && b.take(Part::Words, a.at(Part::Words), &of(&a)));
    assert_eq!((b.name(), b.status(), of(&a)), ("Maya", "Out", of(&b)));
    // A clock that is behind doesn't take a later change back.
    b.set_words(None, None, Some("Home"), NOW - 1000);
    assert_eq!(b.at(Part::Words), NOW + 1);
    // Two that chose notes at one time end with the same ones.
    a.set_notes("orbit-7", NOW);
    b.set_notes("orbit-12", NOW);
    let (from_a, from_b) = (join(a.pieces(Part::Notes)), join(b.pieces(Part::Notes)));
    assert!(!a.take(Part::Notes, NOW, &from_b) && b.take(Part::Notes, NOW, &from_a));
    assert_eq!([a.notes_key(), b.notes_key()], ["orbit-7"; 2]);
    a.set_notes("0xab", NOW + 9);
    assert_eq!((a.notes_key(), join(a.pieces(Part::Notes)).to_string()), ("0xab", r#"{"key":""}"#.into()));
}

#[test]
fn a_record_that_cant_be_read_is_never_written_over() {
    let mut it = device();
    assert_eq!(it.with_record(None), None, "nothing to say");
    it.set_words(Some("Maya"), None, None, NOW);
    for no in [r#"{"v":2}"#, "{}", r#"{"v":1,"profile":5}"#, r#"{"v":1,"profile":{"words":"x"}}"#, r#"{"v":1,"profile":{"words":{"t":"x"}}}"#] {
        assert_eq!(it.with_record(Some(&read(no))), None, "{no}");
    }
    let next = it.with_record(Some(&read(r#"{"v":1,"entries":{"a":1},"z":2,"profile":{"words":{"more":3,"t":5},"y":4}}"#))).unwrap();
    assert!(next.to_string().starts_with(r#"{"v":1,"entries":{"a":1},"z":2,"profile":{"words":{"more":3,"t":1765000000000,"n":"Maya""#), "{next}");
    assert!(next.to_string().ends_with(r#""y":4}}"#), "{next}");
    assert_eq!(it.with_record(Some(&next)), None);
}

#[test]
fn what_no_device_says_harms_nobody() {
    let (mut dice, mut profile, mut siblings) = (Dice(4), device(), Siblings::new(""));
    profile.set_picture("c2hhcnA=", "c21hbGw=", "", NOW);
    profile.set_words(Some("Maya"), Some("x"), Some("y"), NOW);
    let good: Vec<Json> = recorded("told").iter().flat_map(|it| list(&list(it)[2])).cloned().collect();
    for n in 0..6000 {
        let part = Part::ALL[dice.below(4)];
        let piece = dice.one(&profile.pieces(part));
        let mut body = json!({"m": part.name(), "t": NOW + i64::from(n), "i": dice.below(3) as i64, "of": dice.below(6) as i64}).into_map();
        body.0.extend(piece.into_map().0);
        siblings.heard(&bent(&body.into(), &mut dice), &mut profile, NOW);
        siblings.heard(&bent(&read(r#"{"q":{"words":5,"banner":0},"k":1}"#), &mut dice), &mut profile, NOW);
        siblings.todo();
        profile.with_record(Some(&bent(
            &read(r#"{"v":1,"profile":{"words":{"t":1765000000000,"n":"x"},"callsign":{"t":2,"key":"orbit-1"}}}"#),
            &mut dice,
        )));
        profile.changes();
        let told = bent(&dice.one(&good), &mut dice);
        let said = Said::read(&told);
        assert!(said.picture.is_none_or(|it| units::length(&it) <= MOST_PICTURE) && said.links.is_none_or(|it| it.len() <= links::MOST));
        assert!(profile.small().len() <= 4 * MOST_SMALL && profile.links().len() <= links::MOST && profile.past().len() <= MOST_PAST);
        assert!(profile.banner().is_empty() || is_banner(profile.banner()));
        assert!(is_notes(profile.own_notes()));
    }
}

#[test]
fn a_name_has_no_sign_before_it() {
    assert_eq!([bare_name(" @@ Maya "), bare_name("@"), bare_name("Maya @x")], ["Maya", "", "Maya @x"]);
}

#[test]
fn the_device_picker_matches_the_recorded_stock_and_level_order() {
    use crate::me::rules::{wardrobe_held, wardrobe_level, wardrobe_matches, wardrobe_order, wardrobe_sold, wardrobe_stock};
    let stock = wardrobe_stock();
    let sold = wardrobe_sold(stock.clone());
    let items = sold.iter().map(|&i| format!("{}:{}", stock[i as usize].kind, stock[i as usize].id)).collect::<Vec<_>>();
    assert_eq!(items, texts(RECORDED.get("sold").unwrap()));
    for was in recorded("catalog") {
        let [key, id, _, _, _, _, _, shown] = list(was) else { panic!("{was}") };
        let piece = stock.iter().find(|it| it.kind == text(key) && it.id == text(id)).unwrap();
        assert_eq!(wardrobe_level(piece.clone(), 1, vec![]).preview, text(shown));
        assert!(wardrobe_matches(piece.clone(), text(shown)));
    }
    for was in recorded("shops") {
        let [held, kinds, levelled] = list(was) else { panic!("{was}") };
        let held = texts(held);
        for (key, lists) in kinds.members() {
            let group = stock.iter().filter(|it| &it.kind == key).cloned().collect::<Vec<_>>();
            for (&locked, was) in [true, false].iter().zip(list(lists)) {
                let order = wardrobe_order(group.clone(), held.clone(), locked);
                let ids = order.iter().map(|&i| group[i as usize].id.clone()).collect::<Vec<_>>();
                assert_eq!(ids, texts(was));
            }
        }
        for was in list(levelled) {
            let [item, level, price, id] = list(was) else { panic!("{was}") };
            let piece = stock.iter().find(|it| format!("{}:{}", it.kind, it.id) == text(item)).unwrap();
            let has = wardrobe_held(piece.clone(), held.clone());
            let got = wardrobe_level(piece.clone(), has, vec!["moonfae".into()]);
            assert_eq!((has, got.next, got.worn.as_str()), (int(level), price.int(), text(id)));
        }
    }
}
