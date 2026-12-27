//! Everything the app did with a circle's record before the core did it (`vectors/circle_record_v1.json`, recorded from
//! the app's own code), done again here. Most of what came out then is there as the start of its hash.
use super::blend::{Guest, Host, Invited, Place, Roster, Tag, blend_id, greeting, guest_words, may_moderate, open_said, seal_said};
use super::change::{Change, Draft, Not, Picture, RoleStep};
use super::links::{INVITE_LASTS, Invite, Offer, link_in, split_relay};
use super::pay::{Account, ChainTerms, Receipt, Seen, TakeBack, Terms, access_until, approve_call, short};
use super::record::{Circle, Record, Space, SpaceKind, SpaceWriters, hue_of_seed, owner_move_words, picture_mark};
use super::relays::{self, Limits, Offered, Relays};
use super::rights::{CircleRight, Rights, Role};
use super::welcome::{Note, admins_only_room, news, read_only_room};
use crate::crypto::{chain_sign, name_of, public_key, sha256, sign};
use crate::files::{hex, unhex};
use crate::json;
use crate::json::{Json, Map};
use crate::relays::address::is_relay_host;
use crate::text::units;
use std::collections::BTreeMap;
use std::sync::LazyLock;

pub(super) static RECORDED: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../vectors/circle_record_v1.json").trim()).unwrap());

pub(super) const WHO: [&str; 7] = ["owner", "admin", "keeper", "member", "guest", "other", "next"];
pub(super) const NOW: i64 = 1_800_000_000_000;

/// Someone's private key, public key and id.
pub fn who(name: &str) -> (Vec<u8>, Vec<u8>, String) {
    let own = vec![7 + 2 * WHO.iter().position(|one| *one == name).unwrap() as u8; 32];
    let key = public_key(&own).unwrap();
    let id = name_of(&key).unwrap();
    (own, key, id)
}
pub fn id(name: &str) -> String {
    who(name).2
}
pub(super) fn seed(n: u8) -> String {
    hex(&sha256(&[n]))
}
fn mark(j: &Json) -> String {
    hex(&sha256(j.to_string().as_bytes())[..8])
}
pub(super) fn at<'a>(j: &'a Json, path: &[&str]) -> &'a Json {
    path.iter().fold(j, |j, key| j.get(key).unwrap_or(&Json::Null))
}
pub(super) fn list(j: &Json) -> &[Json] {
    j.list().unwrap()
}
pub(super) fn text(j: &Json) -> &str {
    j.str().unwrap()
}
pub(super) fn or_null<T: Into<Json>>(it: Option<T>) -> Json {
    it.map_or(Json::Null, Into::into)
}
fn some_text(j: Option<&Json>) -> Option<String> {
    j.and_then(Json::str).map(str::to_owned)
}

/// A change signed by whoever makes it, as the app does it: each word it is asked for, one after another.
pub(super) fn finish(mut draft: Draft, by: &str) -> Option<Record> {
    while let Some(words) = draft.words() {
        draft.signed(&sign(&who(by).0, &words).unwrap());
    }
    draft.record()
}
pub(super) fn change(record: &Record, by: &str, change: Change) -> Result<Record, Not> {
    record.apply(&who(by).1, change).map(|draft| finish(draft, by).expect("fits"))
}

pub(super) fn base() -> Circle {
    Circle::read(at(&RECORDED, &["reads", "base"])).unwrap()
}

/// Everything a record says, in the words and the order it was recorded in.
fn look(it: &Record) -> Json {
    if it.owner_id.is_empty() && !it.owner.is_empty() {
        return "no owner".into();
    }
    let ids: Vec<String> = WHO.iter().map(|name| id(name)).chain([String::new()]).collect();
    let writers = |space: &Space| ["h", "m", "a"][space.writers() as usize];
    let flags = it.spaces.iter().map(|s| {
        let said = json!([
            s.kind.word(),
            or_null(s.odd_kind.as_deref()),
            s.admins_only(),
            or_null(s.web()),
            s.is_on_web(),
            s.may_be_on_web(),
            writers(s),
            s.slow(),
            s.read_only(),
            s.is_blend(),
            s.is_shared(),
            or_null(s.host().map(|it| it.write())),
            or_null(s.guest().map(|it| it.write())),
        ]);
        (s.seed.clone(), said)
    });
    let sorted = |all: Vec<(String, Json)>| super::record::by_key(Map(all));
    let texts = |all: &[String]| Json::from(all.to_vec());
    let exceptions =
        it.exceptions.iter().map(|(seed, per)| (seed.clone(), sorted(per.iter().map(|(role, one)| (role.clone(), one.write().into())).collect())));
    let mut comped: Vec<&str> = vec![];
    for one in it.rest.get("pc").and_then(Json::list).unwrap_or_default().iter().filter_map(Json::str) {
        if !comped.contains(&one) {
            comped.push(one);
        }
    }
    assert_eq!(it.comped(), comped.iter().copied().collect());
    let bits = |all: Vec<bool>| all.iter().map(|yes| if *yes { '1' } else { '0' }).collect::<String>();
    let people: Vec<Json> = ids
        .iter()
        .map(|id| {
            let spaces: Vec<String> =
                (it.spaces.iter()).map(|s| format!("{}/{}", it.rights_in(id, &s.seed).letters(), it.direct(id, s).letters())).collect();
            json!([
                it.can_sign(id),
                it.is_admin(id),
                it.rights_of(id).letters(),
                i64::from(it.rank(id)),
                or_null(it.hue_of(id)),
                it.roles_of(id).map(|role| role.id.clone()).collect::<Vec<_>>(),
                spaces,
                bits(ids.iter().map(|other| it.may_remove(id, other)).collect()),
                bits(it.roles.iter().map(|role| it.may_manage(id, &role.id)).collect()),
            ])
        })
        .collect();
    let plugins: Vec<Json> = match it.rest.get("pl") {
        Some(Json::Map(all)) => (all.0.iter()).filter_map(|(id, _)| it.plugin(id).map(|_| json!([id.as_str(), or_null(it.plugin_on(id))]))).collect(),
        _ => vec![],
    };
    json!({
        "head": json!([it.owner.as_str(), it.owner_id.as_str(), it.version, it.name.as_str(), it.hue.as_str(), it.icon.as_str(), or_null(it.picture.as_deref())]),
        "spaces": it.spaces.iter().map(Space::write).collect::<Vec<_>>(),
        "flags": Map(flags.collect()),
        "admins": it.admins_by_id(),
        "list": json!([it.list, or_null(it.list_signature.as_deref()), it.list_holds()]),
        "extra": it.rest.clone(),
        "ordered": it.ordered().iter().map(|s| s.seed.as_str()).collect::<Vec<_>>(),
        "groupings": it.groupings(),
        "roles": it.roles.iter().map(Role::write).collect::<Vec<_>>(),
        "given": sorted(it.given.iter().map(|(id, roles)| (id.clone(), texts(roles))).collect()),
        "everyone": it.everyone().letters(),
        "banned": it.banned.iter().cloned().collect::<Vec<_>>(),
        "kicked": sorted(it.kicked.iter().map(|(id, at)| (id.clone(), (*at).into())).collect()),
        "epoch": it.key_epoch(),
        "comped": comped,
        "look": json!([or_null(it.banner()), or_null(it.banner_file().cloned()), or_null(it.word()), or_null(it.picture_file().cloned())]),
        "plugins": plugins,
        "exceptions": sorted(exceptions.collect()),
        "welcome": json!([it.welcome_text(), or_null(it.welcome_space()), or_null(it.system_space()), or_null(it.greet_space()), or_null(it.general())]),
        "pay": json!([or_null(it.rest.get("pay").and_then(Terms::read).map(|it| it.write())), or_null(it.terms().map(Terms::write)), it.terms_broken()]),
        "fits": it.fits(),
        "who": people,
        "held": it.roles.iter().map(|role| it.holders(&role.id) as i64).collect::<Vec<_>>(),
        "trusted": json!([it.trusted_for(&it.owner), it.trusted_for(&hex(&who("owner").1))]),
    })
}

/// Holds what comes out now to the hash of what came out then.
fn check(what: &str, recorded: &Json, now: Option<Json>) {
    assert_eq!(now.as_ref().map(mark), some_text(Some(recorded)), "{what}: {}", or_null(now));
}

#[test]
fn a_record_is_read_as_it_was() {
    let reads = at(&RECORDED, &["reads"]);
    let body = Json::read(text(at(reads, &["base", "m", "b"]))).unwrap();
    let read = |put: &[(&str, &Json)]| {
        let Json::Map(mut all) = body.clone() else { unreachable!() };
        put.iter().for_each(|(key, one)| all.set(key, (*one).clone()));
        let (_, owner, id) = who("owner");
        Record::read(&json!({"b": Json::Map(all).to_string(), "by": id, "k": hex(&owner), "s": Json::Null})).map(|it| look(&it))
    };
    let mut n = 0;
    for case in list(at(reads, &["cases"])) {
        let [key, value, expected] = list(case) else { unreachable!() };
        let value = match value.get("times").and_then(Json::list) {
            Some([letter, times]) => text(letter).repeat(times.int().unwrap() as usize).into(),
            _ => value.clone(),
        };
        n += 1;
        check(&format!("{key} {value}"), expected, read(&[(text(key), &value)]));
    }
    assert!(n > 300);
    let [picture, file, expected] = list(at(reads, &["pictured"])) else { unreachable!() };
    check("pictured", expected, read(&[("p", picture), ("pf", file)]));
}

#[test]
fn what_is_no_record_is_refused() {
    let mut long = [60_000, 59_977, 59_978].into_iter();
    let mut halves = 0;
    for case in list(at(&RECORDED, &["reads", "shapes"])) {
        let [whole, expected] = list(case) else { unreachable!() };
        let whole = if whole.int().is_some_and(|length| length > 500) {
            json!({"b": format!("{{\"o\":\"x\",\"v\":1,\"n\":\"{}\"}}", "n".repeat(long.next().unwrap()))})
        } else {
            whole.clone()
        };
        let read = Record::read(&whole);
        // Half a letter in a name is read as �.
        if let Some(it) = read.as_ref().filter(|it| it.name == "\u{fffd}") {
            halves += 1;
            assert_eq!(it.write(), json!({"b": whole.get("b").unwrap().clone(), "by": Json::Null, "k": Json::Null, "s": Json::Null}));
            continue;
        }
        check("shape", expected, read.map(|it| look(&it)));
    }
    assert_eq!((long.next(), halves), (None, 1));
}

#[test]
fn it_is_held_to_two_lengths_one_in_letters_and_one_in_bytes() {
    let body = Json::read(text(at(&RECORDED, &["reads", "base", "m", "b"]))).unwrap();
    let mut seen = [0; 3];
    for case in list(at(&RECORDED, &["reads", "sizes"])) {
        let [letter, times, fits] = list(case) else { unreachable!() };
        let Json::Map(mut all) = body.clone() else { unreachable!() };
        all.set("zz", text(letter).repeat(times.int().unwrap() as usize));
        let (_, owner, id) = who("owner");
        let got = Record::read(&json!({"b": Json::Map(all).to_string(), "by": id, "k": hex(&owner), "s": "ab".repeat(64)}));
        assert_eq!(got.map(|it| it.fits()), fits.bool(), "{letter} {times}");
        seen[fits.bool().map_or(2, usize::from)] += 1;
    }
    assert!(seen.iter().all(|n| *n > 0), "{seen:?}");
}

#[test]
fn rooms_and_keys_come_to_the_same() {
    let (circle, rooms) = (base(), at(&RECORDED, &["reads", "rooms"]));
    let made = [circle.room(), circle.token(), hex(&circle.key()), circle.room_hash(), picture_mark("cGlj")];
    assert_eq!(made.to_vec(), ["room", "token", "key", "hash", "mark"].map(|key| text(at(rooms, &[key])).to_owned()).to_vec());
    let hues: Vec<_> = (0..12).map(|n| Json::from(hue_of_seed(&seed(n)))).collect();
    assert_eq!(hues, list(at(rooms, &["hues"])));
    for case in list(at(rooms, &["spaces"])) {
        let space = circle.record.space(text(at(case, &["s"]))).unwrap();
        let channel = circle.channel(space);
        let of = |key| at(case, &[key]).clone();
        assert_eq!(
            json!([channel.owner, channel.blend, or_null(channel.only_admins_of), or_null(channel.web)]),
            json!([of("owner"), of("blend"), of("only"), of("web")])
        );
        let read_only = read_only_room(&circle.record, space);
        assert_eq!(
            json!([or_null(read_only.as_ref().map(|it| it.room.as_str())), or_null(read_only.map(|it| it.join))]),
            json!([of("ro"), of("join")])
        );
        assert_eq!(or_null(admins_only_room(&circle.record, space).map(|it| json!([it.room, it.join]))), of("adm"));
    }
}

#[test]
fn the_same_record_is_taken_of_two() {
    let all = at(&RECORDED, &["follows"]);
    let seed = text(at(all, &["seed"]));
    let records: Vec<_> = at(all, &["records"]).map().unwrap().0.iter().map(|(name, j)| (name, Record::read(j))).collect();
    // The one numbered to the very top, which the app had made but would not read either.
    assert_eq!(records.iter().filter(|(_, it)| it.is_none()).map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["top"]);
    for (i, (held_name, held)) in records.iter().enumerate() {
        let Some(held) = held else { continue };
        let circle = Circle { seed: seed.into(), owner: held.owner.clone(), record: held.clone(), mine: false };
        for (k, (name, heard)) in records.iter().enumerate().filter_map(|(k, (name, heard))| Some((k, (name, heard.as_ref()?)))) {
            let recorded = |table: &str| text(&list(at(all, &[table]))[i]).as_bytes()[k];
            assert_eq!(heard.follows(held, &held.owner), recorded("follows") == b'1', "{name} after {held_name}");
            let taken = circle.with(heard.clone(), NOW).map_or(b'0', |now| if now.owner == held.owner { b'1' } else { b'2' });
            assert_eq!(taken, recorded("taken"), "{name} after {held_name}");
        }
        let hops = held.owner_moves(seed, NOW).unwrap_or_default().into_iter().map(|one| json!([one.from, one.to, one.at, one.device]));
        assert_eq!(at(all, &["hops", held_name]).list().unwrap_or_default(), hops.collect::<Vec<_>>(), "{held_name}");
        assert_eq!(held.has_owner_move(), at(all, &["hops", held_name]).list().is_some());
        // Letter for letter what came.
        assert_eq!(held.write(), *at(all, &["records", held_name]));
    }
    let first = records[0].1.as_ref().unwrap();
    for case in list(at(all, &["circles"])) {
        let [s, o, mine, expected] = list(case) else { unreachable!() };
        let mut whole = json!({"s": s.clone(), "o": o.clone(), "m": if s == expected { Json::Null } else { first.write() }});
        if let (Json::Map(whole), false) = (&mut whole, mine.is_null()) {
            whole.set("mine", mine.clone());
        }
        let waiting = expected.list().is_some_and(|it| it[1] == Json::Bool(true));
        if let (Json::Map(whole), true) = (&mut whole, waiting) {
            whole.set("m", at(all, &["records", "from a link"]).clone());
        }
        let got = Circle::read(&whole).map(|it| json!([it.mine, it.is_waiting()]));
        assert_eq!(or_null(got), if o.is_null() { Json::Null } else { expected.clone() });
    }
}

#[test]
fn an_owner_who_started_over_hands_the_circle_to_the_new_key() {
    let all = at(&RECORDED, &["follows"]);
    let record = Record::read(at(all, &["records", "base"])).unwrap();
    let circle = Circle { seed: text(at(all, &["seed"])).into(), owner: record.owner.clone(), record, mine: true };
    let (own, key, _) = who("next");
    let word = sign(&who("owner").0, &owner_move_words(&circle.seed, &key)).unwrap();
    assert_eq!(hex(&word), text(at(all, &["handed", "old"])));
    let made = finish(circle.hand_over(at(all, &["handed", "move"]), &word, &key).unwrap(), "next").unwrap();
    assert_eq!(made.write(), *at(all, &["handed", "made"]));
    assert_eq!(circle.with(made, NOW).unwrap().owner, hex(&public_key(&own).unwrap()));
    // Not without the old key's word on this very circle.
    let other = sign(&who("owner").0, &owner_move_words(&seed(3), &key)).unwrap();
    assert!(circle.hand_over(at(all, &["handed", "move"]), &other, &key).is_none());
}

/// A recorded change as it is asked for now; none where nothing was asked of the record itself.
fn asked(step: &Json, record: &Record) -> Option<Change> {
    let of = |key: &str| at(step, &[key]);
    let some = |key: &str| some_text(Some(of(key)));
    let word = |key: &str| text(of(key)).to_owned();
    let on = of("on").bool().unwrap_or_default();
    let place = of("to").int().unwrap_or_default().max(0) as usize;
    let right = || CircleRight::ALL[Rights::read(text(of("right"))).letters().chars().map(|c| "csriwvfaxd".find(c).unwrap()).next().unwrap()];
    let picture = |key: &str| some(key).map(|small| Picture { small: Some(small).filter(|it| !it.is_empty()), file: of("file").map().cloned() });
    let cleared = |name: Option<String>| name.map(|name| Some(name).filter(|name| !name.is_empty()));
    Some(match text(of("do")) {
        "look" => Change::Look { name: some("name"), hue: some("hue"), icon: some("icon"), picture: picture("picture"), banner: picture("banner") },
        "word" => Change::Word(some("word")),
        "automod" => Change::Automod(of("rules").clone()),
        "welcome" => Change::Welcome { text: word("text"), space: some("space") },
        "greet" => Change::GreetSpace(some("space")),
        "system" => Change::SystemSpace(some("space")),
        "plugin" => Change::Plugin { id: word("id"), on, choices: of("choices").map().unwrap().clone() },
        "add" => {
            let rest = of("extra").map().unwrap().clone();
            let seed = some("space").unwrap_or_else(|| seed(97));
            Change::AddSpace { seed, name: word("name"), kind: SpaceKind::of(text(of("kind"))), grouping: some("section"), rest }
        }
        "edit" => Change::EditSpace {
            space: word("space"),
            name: some("name"),
            kind: some("kind").map(|it| SpaceKind::of(&it)),
            grouping: cleared(some("section")),
        },
        "slow" => Change::SlowMode { space: word("space"), seconds: of("seconds").int().unwrap() },
        "read only" => Change::ReadOnly { space: word("space"), on },
        "agents" => {
            let who = SpaceWriters::ALL["hma".find(text(of("mode"))).unwrap()];
            Change::Writers { space: word("space"), who }
        }
        "admins only" => Change::AdminsOnly { space: word("space"), on },
        "web" if on => Change::OpenToWeb { space: word("space"), fresh: some("fresh").unwrap_or_else(|| seed(96)), at: of("at").int().unwrap_or(5) },
        "web" => Change::CloseToWeb(word("space")),
        "remove space" => Change::RemoveSpace(word("space")),
        "move space" => Change::MoveSpace { space: word("space"), to: place },
        "place" => Change::PlaceSpace { space: word("space"), grouping: some("grouping"), before: some("before") },
        "add grouping" => Change::AddGrouping(word("name")),
        "rename grouping" => Change::RenameGrouping { from: word("from"), to: word("to") },
        "remove grouping" => Change::RemoveGrouping(word("name")),
        "move grouping" => Change::MoveGrouping { name: word("name"), to: place },
        "host" => match step.get("host") {
            Some(host) => Change::Blend { space: word("space"), host: Host::read(host) },
            None => Change::Blend {
                host: Some(Host::new(&[9; 32])),
                space: record.space(text(of("space"))).filter(|it| it.host().is_none())?.seed.clone(),
            },
        },
        "save role" => Change::SaveRole(Role::read(of("role")).unwrap()),
        "delete role" => Change::DeleteRole(word("role")),
        "move role" => Change::MoveRole { role: word("role"), to: place },
        "everyone" => Change::Everyone(Rights::read(text(of("rights")))),
        "except" => Change::Except { space: word("space"), role: word("role"), right: right(), state: of("state").bool() },
        "clear" => Change::ClearExceptions { space: word("space"), role: word("role") },
        "roles of" => Change::RolesOf { id: word("id"), roles: list(of("roles")).iter().map(|it| text(it).into()).collect() },
        "step" => {
            let step = match text(of("step")) {
                "add" => RoleStep::Add,
                "remove" => RoleStep::Remove,
                "promote" => RoleStep::Promote,
                _ => RoleStep::Demote,
            };
            Change::Step { ids: list(of("ids")).iter().map(|it| text(it).into()).collect(), step, role: word("role") }
        }
        "direct" => Change::Direct { id: word("id"), space: word("space"), right: right(), on },
        "admin" => Change::Admin { id: word("id"), on },
        "ban" => Change::Ban(word("id")),
        "back" => Change::LetBack(word("id")),
        "kick" => Change::Kick { id: word("id"), at: of("at").int().unwrap() },
        "epoch" => Change::KeyEpoch(of("epoch").int().unwrap()),
        "pay" => Change::Pay(Terms::read(of("terms"))),
        "comped" => Change::Comped { id: word("id"), on },
        other => panic!("{other}"),
    })
}

#[test]
fn every_change_makes_the_same_record() {
    let names: BTreeMap<String, &str> = WHO.iter().map(|name| (id(name), *name)).collect();
    let told = |was: &Record, now: &Record| {
        let notes = news(was, now, |id| names.get(id).copied().unwrap_or_default().to_owned(), 5);
        json!([now.write(), look(now), notes.iter().map(Note::write).collect::<Vec<_>>()])
    };
    let (mut made, mut refused) = (0, 0);
    let runs = list(at(&RECORDED, &["changes"]));
    let first = Circle::read(at(&runs[0], &["from"])).unwrap().record;
    for (run, all) in runs.iter().enumerate() {
        let mut record = first.clone();
        for (n, step) in list(at(all, &["steps"])).iter().enumerate() {
            let (by, expected) = (text(at(step, &["by"])), text(at(step, &["made"])));
            // A record that grew long was put away for the first one, once all that belonged to the change was done.
            let mut tries = vec![&record];
            if units::length(text(record.write().get("b").unwrap())) > 9000 {
                tries.push(&first);
            }
            let mut got = vec![];
            for was in tries {
                let Some(asked) = asked(step, was) else { continue };
                let result = change(was, by, asked);
                got.push(match result {
                    Ok(now) => (told(was, &now), Some(now)),
                    Err(Not::Allowed) => ("no".into(), None),
                    Err(Not::Needed) => ("same".into(), None),
                });
            }
            let same = |j: &Json| j.str().map_or_else(|| mark(j) == expected, |word| word == expected);
            let out = at(step, &["out"]) == &Json::Bool(true) && expected == "no";
            if got.is_empty() || out {
                continue;
            }
            match got.iter().find(|(j, _)| same(j)) {
                Some((_, Some(now))) => (record, made) = (now.clone(), made + 1),
                Some(_) => refused += 1,
                None => panic!("{run}/{n} {step}: {}", got[0].0),
            }
        }
        assert_eq!(record.write(), *at(all, &["end"]));
    }
    assert!(made > 300 && refused > 100, "{made} {refused}");
}

#[test]
fn links_are_made_and_read_the_same() {
    let all = at(&RECORDED, &["links"]);
    let circle = base();
    let invite = Invite {
        seed: seed(1),
        secret: seed(2),
        owner: circle.owner.clone(),
        host_name: "Larks\0 🐦".into(),
        host_hue: "rose".into(),
        name: " Dawn ".into(),
        kind: SpaceKind::Voice,
        made: 1_700_000_123_456,
    };
    let bare = Invite { host_name: String::new(), host_hue: "plaid".into(), name: "x".repeat(120), kind: SpaceKind::Text, made: 0, ..invite.clone() };
    for case in list(at(all, &["made"])) {
        let relay = case.list().unwrap()[0].str();
        match list(case) {
            [_, Json::Null, _, one, other] => assert_eq!([invite.link(relay), bare.link(relay)], [text(one), text(other)]),
            [_, name, owner, link] => {
                let record = Record::blank(text(owner), text(name), "blue");
                assert_eq!(Circle { owner: text(owner).into(), record, ..circle.clone() }.link(relay), text(link));
            }
            _ => unreachable!(),
        }
    }
    for case in list(at(all, &["read"])) {
        let [link, split, circle, circle_in, blend, blend_in] = list(case) else { unreachable!() };
        let link = text(link);
        // `true` stands for the text itself.
        let same = |j: &Json| if *j == Json::Bool(true) { Some(link.to_owned()) } else { some_text(Some(j)) };
        let (bare, relay) = split_relay(link);
        assert_eq!((Some(bare.to_owned()), relay), (same(&list(split)[0]), some_text(Some(&list(split)[1]))), "{link}");
        let got = Circle::from_link(link)
            .map(|c| json!([c.seed.as_str(), c.owner.as_str(), c.record.name.as_str(), c.record.hue.as_str(), c.record.version, c.is_waiting()]));
        assert_eq!(or_null(got), *circle, "{link}");
        let got = Invite::from_link(link).map(|it| {
            let lapsed = [0, 1].map(|more| it.lapsed(1_700_000_123_000 + INVITE_LASTS + more));
            let id = blend_id(&it.secret);
            json!([it.seed, it.secret, id, it.owner, it.host_name, it.host_hue, it.name, it.kind.word(), it.made, lapsed[0], lapsed[1]])
        });
        assert_eq!(or_null(got), *blend, "{link}");
        let (circle_in, blend_in) = (same(circle_in), same(blend_in));
        assert_eq!((Circle::link_in(link), Invite::link_in(link)), (circle_in.as_deref(), blend_in.as_deref()), "{link}");
        assert_eq!(link_in(link), circle_in.as_deref().or(blend_in.as_deref()));
    }
    for case in list(at(all, &["hosts"])) {
        let [host, good] = list(case) else { unreachable!() };
        let read = split_relay(&format!("x@{}", text(host))).1;
        assert_eq!(Some(read.is_some()), good.bool(), "{host}");
        assert!(read.is_none_or(|host| is_relay_host(&host)));
    }
}

/// `j` with one thing in it another.
pub(super) fn with(j: &Json, key: &str, one: &Json) -> Json {
    let Json::Map(mut all) = j.clone() else { unreachable!() };
    all.set(key, one.clone());
    all.into()
}

#[test]
fn a_blends_records_are_read_the_same() {
    let all = at(&RECORDED, &["blend"]);
    let cases = |table: &str, read: &dyn Fn(&str, &Json) -> Json| {
        for case in list(at(all, &[table])) {
            let [key, value, expected] = list(case) else { unreachable!() };
            check(&format!("{table} {key} {value}"), expected, Some(read(text(key), value)));
        }
    };
    let host = |circle: Json| or_null(Host::read(&json!({"e": 1, "k": seed(50), "c": json!([circle])})).map(|it| it.write()));
    cases("hosts", &|key, one| host(with(at(all, &["circle"]), key, one)));
    cases("guests", &|key, one| or_null(Guest::read(&with(at(all, &["guest"]), key, one)).map(|it| it.write())));
    cases("tags", &|key, one| {
        let member = with(at(all, &["member"]), key, one);
        json!([or_null(Tag::read(&member).map(|it| it.write())), or_null(Place::read(&member).map(|it| it.write()))])
    });
    for case in list(at(all, &["many"])) {
        let [j, expected] = list(case) else { unreachable!() };
        assert_eq!(or_null(Host::read(j).map(|it| it.write())), *expected);
    }
    for (n, id) in (0..).zip(list(at(all, &["ids"]))) {
        assert_eq!(blend_id(&seed(n)), text(id));
    }
}

#[test]
fn a_blends_list_is_believed_and_opened_by_the_same() {
    let all = at(&RECORDED, &["blend"]);
    let owners = [hex(&who("owner").1), hex(&who("next").1)];
    let mut read = vec![];
    for case in list(at(all, &["rosters"])) {
        let [j, expected] = list(case) else { unreachable!() };
        let got = Roster::read(j);
        let said = got.as_ref().map(|it| {
            let keys: Vec<Json> = (51..55).map(|n| or_null(it.key_for(&seed(n)).map(|key| hex(&key)))).collect();
            let boxes = at(&Json::read(text(at(j, &["b"]))).unwrap(), &["x"]).map().cloned().unwrap_or_default();
            let boxes = Map(boxes.0.into_iter().filter(|(_, one)| one.str().is_some()).collect());
            assert!(boxes.0.iter().all(|(id, _)| it.has_box(id)) && !it.has_box("x"));
            let places: Vec<Json> = it.places.iter().map(Place::write).collect();
            json!([
                it.seed.as_str(),
                it.epoch,
                it.at,
                it.version,
                places,
                super::record::by_key(boxes),
                it.trusted_for(&owners[0]),
                it.trusted_for(&owners[1]),
                keys
            ])
        });
        assert_eq!(or_null(said), *expected, "{j}");
        read.extend(got.inspect(|it| assert_eq!(it.write(), *j)));
    }
    for (one, row) in read.iter().zip(list(at(all, &["older"]))) {
        let bits: String = read[..7].iter().map(|other| if one.is_older_than(other) { '1' } else { '0' }).collect();
        assert_eq!(bits, text(row));
    }
}

/// The circle of the recording, hosting the recorded blend in its first space.
fn hosting() -> (Record, Space) {
    let all = at(&RECORDED, &["blend"]);
    let record = Record::read(at(all, &["record"])).unwrap();
    let mut record = change(&record, "owner", Change::Admin { id: id("keeper"), on: false }).unwrap();
    record.version = 6;
    let mut space = record.spaces[0].clone();
    space.rest.set("bl", at(all, &["host"]).clone());
    (record, space)
}

#[test]
fn a_blends_list_is_made_the_same() {
    let (record, space) = hosting();
    for (by, recorded) in ["owner", "admin"].iter().zip(list(at(&RECORDED, &["blend", "made"]))) {
        let (own, key, _) = who(by);
        // The nonces it was recorded with stand at the start of each box.
        let body = Json::read(text(at(recorded, &["b"]))).unwrap();
        let ids: Vec<String> = space.host().unwrap().circles.iter().map(Invited::id).collect();
        let mut nonces = ids.iter().map(|id| unhex(&text(at(&body, &["x", id]))[..24]).unwrap().try_into().unwrap());
        let made = Roster::new(&record, &space, &key, 1000, || nonces.next().unwrap()).unwrap();
        let signature = sign(&own, made.words().as_bytes()).unwrap();
        assert_eq!(made.signed(&signature).write(), *recorded);
    }
    assert!(Roster::new(&record, &space, &who("member").1, 1000, || [0; 12]).is_none());
}

#[test]
fn a_blend_is_joined_and_greeted_the_same() {
    let all = at(&RECORDED, &["blend"]);
    let was = Record::read(at(all, &["joined", "was"])).unwrap();
    let invite = Invite::from_link(text(at(all, &["joined", "link"]))).unwrap();
    let join = Change::JoinBlend { invite: invite.clone(), grouping: Some("Talk".into()), now: NOW };
    let now = change(&was, "owner", join).unwrap();
    assert_eq!(now.write(), *at(all, &["joined", "now"]));

    let space = now.space(&invite.seed).unwrap();
    let guest = space.guest().unwrap();
    let invited = Invited { secret: guest.secret.clone(), ..Invited::default() };
    let body = greeting(&now);
    for (by, recorded) in ["owner", "admin"].iter().zip(list(at(all, &["his"]))) {
        let sealed = text(at(recorded, &["b"]));
        let said = open_said(&invited, "hi", &invite.seed, sealed).unwrap();
        assert_eq!((said.body.clone(), said.owner.as_str()), (body.clone(), now.owner.as_str()));
        let (own, key, _) = who(by);
        let signature = sign(&own, guest_words("hi", &invite.seed, &guest.id(), &body).as_bytes()).unwrap();
        let nonce = unhex(&sealed[..24]).unwrap().try_into().unwrap();
        assert_eq!(seal_said(&now, space, "hi", body.clone(), &key, &signature, &nonce).as_ref(), Some(recorded));
        // Not as a goodbye, of another space, or in another owner's name than before.
        assert_eq!(open_said(&invited, "bye", &invite.seed, sealed), None);
        assert_eq!(open_said(&invited, "hi", &seed(9), sealed), None);
        let other = Invited { owner: hex(&who("next").1), ..invited.clone() };
        assert_eq!(open_said(&other, "hi", &invite.seed, sealed), None);
    }
}

#[test]
fn what_a_circle_asks_is_read_and_said_to_the_chain_the_same() {
    let all = at(&RECORDED, &["pay"]);
    let owner = hex(&who("owner").1);
    for case in list(at(all, &["reads"])) {
        let [key, value, expected] = list(case) else { unreachable!() };
        let got = Terms::read(&with(at(all, &["terms"]), text(key), value)).map(|it| {
            let signature = or_null(it.signature.as_deref());
            json!([it.words(), signature, it.is_signed_by(&owner), it.is_here(), it.sells_access(), it.days == 0, it.bills_posts()])
        });
        check(&format!("terms {key} {value}"), expected, got);
    }
    let (wallet, member) = (text(at(all, &["wallet"])), id("member"));
    let mut last = Json::Null;
    for pass in list(at(all, &["passes"])) {
        let of = |key: &str| at(pass, &[key]);
        let terms = Terms::read(of("terms")).unwrap();
        let receipt = Receipt::read(of("receipt")).unwrap();
        assert_eq!(terms.write().to_string().to_lowercase(), of("terms").to_string().to_lowercase());
        assert_eq!((receipt.write(), Some(terms.names_posts())), (of("receipt").clone(), of("names").bool()));
        let (hash, post) = terms.next_receipt(&member, "room/post", 3, receipt.total);
        assert_eq!((hex(&hash).as_str(), post), (text(of("digest")), receipt.post));
        assert_eq!(chain_sign(&[0x21; 32], &hash).unwrap(), receipt.signature);
        let signed =
            [(&member, "room/post"), (&member, "room/other"), (&id("admin"), "room/post")].map(|(id, post)| receipt.is_for(&terms, id, post));
        assert_eq!(Json::from(signed.to_vec()), *of("signed"));
        let calls = [
            terms.set_terms_call(wallet),
            terms.buy_call(&member, 2, 99),
            terms.access_until_call(&member),
            terms.terms_of_call(),
            terms.deposit_call(&member, 5),
            terms.account_of_call(&member, wallet),
            terms.leave_call(&member),
            terms.withdraw_call(&member),
            terms.collect_call(&member, &receipt),
            approve_call(&terms.contract, 5),
        ];
        assert_eq!(Json::from(calls.to_vec()), *of("calls"));
        assert!(calls[2].contains(text(of("member"))));
        last = of("receipt").clone();
    }
    for case in list(at(all, &["receipts"])) {
        let [key, value, expected] = list(case) else { unreachable!() };
        let got = Receipt::read(&with(&last, text(key), value)).map(|it| it.write());
        // A sum no one has is not read any more.
        if at(expected, &["n"]).str().is_none_or(|n| n.parse::<u128>().is_ok()) {
            assert_eq!(or_null(got), *expected, "{key} {value}");
        } else {
            assert_eq!(got, None);
        }
    }
}

fn words(of: &[u128]) -> Vec<u8> {
    of.iter().flat_map(|n| [[0; 16], n.to_be_bytes()].concat()).collect()
}

#[test]
fn answers_of_the_chain_are_read_the_same() {
    let all = at(&RECORDED, &["pay"]);
    for case in list(at(all, &["accounts"])) {
        let [said, account, back] = list(case) else { unreachable!() };
        let it = Account::read(&words(&list(said).iter().map(|n| n.int().unwrap() as u128).collect::<Vec<_>>())).unwrap();
        assert_eq!(json!([it.deposited.to_string(), it.collected.to_string(), it.leaving_at, it.epoch, it.is_open()]), *account);
        let of = |state: usize, rest: u128, days: i64| json!([state == 0, state == 1, state == 2, rest.to_string(), days]);
        let got = it.take_back(1000).map(|it| match it {
            TakeBack::Open(rest) => of(0, rest, 0),
            TakeBack::Waiting(rest, days) => of(1, rest, days),
            TakeBack::Ready(rest) => of(2, rest, 0),
        });
        assert_eq!(or_null(got), *back);
    }
    let [payee, price, days, post] = list(at(all, &["onchain"])) else { unreachable!() };
    let number = |j: &Json| text(j).parse::<u128>().unwrap();
    let mut answer = words(&[0, number(price), days.int().unwrap() as u128, number(post)]);
    answer[12..32].fill(0xab);
    let expected = ChainTerms { payee: text(payee).into(), price: number(price), days: days.int().unwrap(), post_price: number(post) };
    assert_eq!(ChainTerms::read(&answer), Some(expected));
    assert_eq!((ChainTerms::read(&answer[..127]), Account::read(&answer[..127])), (None, None));
    // Bought for good, for a time, and nothing yet.
    assert_eq!([&words(&[u64::MAX.into()])[..], &[0xff; 32], &words(&[7]), &[]].map(access_until), [None, None, Some(7), Some(0)]);
}

#[test]
fn a_circles_relays_come_to_stand_the_same() {
    let all = at(&RECORDED, &["relays"]);
    let of = |key: &str| {
        let record = Record::read(at(all, &[key])).unwrap();
        Circle { seed: text(at(all, &["seed"])).into(), owner: record.owner.clone(), record, mine: false }
    };
    let (first, later) = (of("record"), of("later"));
    let pool = list(at(all, &["pool"]));
    let name = |n: usize| format!("{n:a>32}");
    let mut taken = 0;
    for (run, case) in list(at(all, &["runs"])).iter().enumerate() {
        let mut held = Relays::new();
        let mut notes: Vec<Note> = vec![];
        let mut circle = &first;
        for (n, step) in list(at(case, &["steps"])).iter().enumerate() {
            let [now, swapped, which, took, fresh, expected] = list(step) else { unreachable!() };
            if swapped.int() == Some(1) {
                circle = &later;
            }
            let (record, now) = (&circle.record, now.int().unwrap());
            let heard = relays::hear(&mut held, circle, &pool[which.int().unwrap() as usize], now, |_| String::new());
            assert_eq!(heard.is_some(), took.int() == Some(1), "{run}/{n}");
            taken += usize::from(heard.is_some());
            let note = heard.flatten().filter(|note| !notes.contains(note));
            assert_eq!(fresh.int(), Some(i64::from(note.is_some())), "{run}/{n}");
            notes.extend(note);
            let state = |n: usize| held.get(&name(n)).map(|it| ["offered", "accepted", "declined", "withdrawn"][it.state(record, now) as usize]);
            let told = |it: &relays::Word, who: &str, rest: &[Json]| {
                let limits = [it.limits.disk, it.limits.up, it.limits.down].map(Json::from);
                let named = [it.relay.as_str().into(), who.into(), it.address.as_str().into(), or_null(it.direct.as_deref())];
                Json::List([&named[..], &limits, rest].concat())
            };
            let waiting = held.values().filter(|relay| relay.state(record, now) == relays::CircleRelayState::Offered);
            let mut waiting: Vec<_> = waiting.filter_map(|relay| relay.offer.as_ref()).collect();
            waiting.sort_by_key(|offer| offer.at);
            let waiting: Vec<_> = waiting.iter().map(|it| told(it, &it.by, &[it.at.into()])).collect();
            let live = relays::in_use(&held, record, now).into_iter();
            let live: Vec<_> = live.map(|(it, host)| told(it, host.unwrap_or_default(), &[it.until.into(), it.by.as_str().into()])).collect();
            let ended = [1, 2].map(|n| i64::from(held.get(&name(n)).is_some_and(|it| it.ended_by_circle(record, now))));
            // Of a relay of which nothing believed was ever heard, the app could say it was offered.
            let states = |none: [Option<&str>; 2]| [1, 2].map(|n| or_null(state(n).or(none[n - 1])));
            let all = |none| json!([states(none).to_vec(), waiting.clone(), live.clone(), ended.to_vec()]);
            let words = [None, Some("empty"), Some("offered")];
            assert!(words.iter().flat_map(|a| words.map(|b| [*a, b])).any(|none| mark(&all(none)) == text(expected)), "{run}/{n}");
        }
        notes.sort_by_key(|note| note.at);
        check("notes", at(case, &["notes"]), Some(notes.iter().map(Note::write).collect::<Vec<_>>().into()));
    }
    assert!(taken > 80, "{taken}");
}

#[test]
fn an_address_and_a_list_of_admins_are_judged_the_same() {
    let all = at(&RECORDED, &["relays"]);
    let relay = format!("{:a>32}", 1);
    for case in list(at(all, &["addresses"])) {
        let [address, good] = list(case) else { unreachable!() };
        assert_eq!(Some(relays::is_address(text(address), &relay)), good.bool(), "{address}");
    }
    let record = Record::read(at(all, &["record"])).unwrap();
    for case in list(at(all, &["rosters"])) {
        let [roster, bits] = list(case) else { unreachable!() };
        let got: String = WHO.iter().map(|name| if relays::roster_names(text(roster), &record.owner_id, &id(name)) { '1' } else { '0' }).collect();
        assert_eq!(got, text(bits));
    }
}

#[test]
fn a_relays_words_are_signed_the_same() {
    let all = at(&RECORDED, &["relays"]);
    let record = Record::read(at(all, &["record"])).unwrap();
    let circle = Circle { seed: text(at(all, &["seed"])).into(), owner: record.owner.clone(), record, mine: false };
    let mut said = 0;
    for word in list(at(all, &["pool"])) {
        let of = |key: &str| at(word, &[key]);
        let number = |key: &str| of(key).int().unwrap_or(-1);
        let Some((own, key, _)) = WHO.iter().map(|name| who(name)).find(|(_, key, _)| Some(hex(key).as_str()) == of("key").str()) else { continue };
        let limits = Limits { disk: number("disk"), up: number("up"), down: number("down") };
        let offered = Offered {
            relay: some_text(Some(of("relay"))).unwrap(),
            address: some_text(Some(of("addr"))).unwrap_or_default(),
            direct: some_text(Some(of("direct"))),
            limits,
        };
        let made = match of("t").str().unwrap() {
            "relay-offer" => relays::offer(&circle, &offered, &key, number("at")),
            "relay-grant" => relays::grant(&circle, &offered, &key, number("until") - 90 * 86_400_000),
            "relay-withdraw" => relays::end(&circle, &offered.relay, &key, number("at")),
            _ => continue,
        };
        let made = made.clone().signed(&sign(&own, made.words().as_bytes()).unwrap());
        said += usize::from(made == *word);
    }
    // The rest were changed after they were made, or said something odd on purpose.
    assert!(said >= 38, "{said}");
}

#[test]
fn an_invite_waits_and_lapses_the_same() {
    let more = at(&RECORDED, &["more"]);
    for case in list(at(more, &["days"])) {
        let [made, now, left, lapsed, lapsed_in] = list(case) else { unreachable!() };
        let one = Invited { made: made.int().unwrap(), ..Invited::default() };
        let now = now.int().unwrap();
        assert_eq!((Some(one.days_left(now)), Some(one.lapsed(now))), (left.int(), lapsed.bool()), "{case}");
        assert_eq!(Some(Invited { joined: 1, ..one }.lapsed(now)), lapsed_in.bool());
    }
    for case in list(at(more, &["offers"])) {
        let [j, expected] = list(case) else { unreachable!() };
        assert_eq!(or_null(Offer::read(j).map(|it| it.write())), *expected);
    }
}

#[test]
fn a_blends_moderators_are_the_same() {
    let more = at(&RECORDED, &["more"]);
    let record = Record::read(at(more, &["record"])).unwrap();
    let places = record.space(&seed(1)).unwrap().host().unwrap().places(&record);
    for case in list(at(more, &["moderate"])) {
        let (tag, rows) = list(case).split_first().unwrap();
        let tag = tag.str().map(|id| Tag { id: id.into(), name: "n".into(), hue: "blue".into() });
        for (by, row) in WHO.iter().zip(rows) {
            let may = |to: &&str| if may_moderate(&places, &record.owner_id, &[&id(by)], &[&id(to)], tag.as_ref()) { '1' } else { '0' };
            assert_eq!(WHO.iter().map(may).collect::<String>(), text(row), "{by} {tag:?}");
        }
    }
}

#[test]
fn a_post_is_paid_for_by_the_same_receipts() {
    let all = at(&RECORDED, &["more"]);
    let (wallet, member) = (text(at(all, &["wallet"])), id("member"));
    let mut terms = Terms::read(at(&RECORDED, &["pay", "terms"])).unwrap();
    let (mut seen, mut last) = (Seen::new(), Json::Null);
    let mut paid = 0;
    for case in list(at(all, &["paid"])) {
        let [said, price, total, epoch, post, says, pays, left] = list(case) else { unreachable!() };
        if *said != last {
            seen.clear();
            last = said.clone();
        }
        terms.post_price = price.int().unwrap() as u128;
        let account = Account::read(&words(&list(said).iter().map(|n| n.int().unwrap() as u128).collect::<Vec<_>>())).unwrap();
        let (total, epoch, post) = (total.int().unwrap() as u128, epoch.int().unwrap(), text(post));
        let (hash, named) = terms.next_receipt(&member, text(says), epoch, total);
        let receipt =
            Receipt { wallet: wallet.into(), epoch, total, signature: chain_sign(&[0x21; 32], &hash).unwrap().try_into().unwrap(), post: named };
        let good = terms.is_paid(&account, &member, post, &receipt, &seen);
        assert_eq!(Some(good), pays.bool(), "{case}");
        if good {
            seen.entry(total).or_insert((short(post), terms.post_price));
            paid += 1;
        }
        assert_eq!(account.left(seen.keys().next_back().copied().unwrap_or(0)).to_string(), text(left), "{case}");
    }
    assert!(paid > 10, "{paid}");
}
