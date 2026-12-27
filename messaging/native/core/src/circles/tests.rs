//! The rules of a circle's record in plain words, and what no one should be able to upset.
use super::blend::{Guest, Host, MOST_CIRCLES, Roster, Said, Tag, greeting, open_said};
use super::change::{Change, Draft, Not, Picture, RoleStep};
use super::links::{INVITE_LASTS, Invite, Offer, link_in, split_relay};
use super::pay::{Account, ChainTerms, Receipt, TakeBack, Terms, access_until};
use super::record::{Circle, HUES, Record, SpaceKind, SpaceWriters, TOP, owner_move_words};
use super::record_tests::{NOW, RECORDED, WHO, at, base, change, finish, id, list, seed, text, who, with};
use super::relays::{self, CircleRelayState, Limits, Next, Offered, Relays};
use super::rights::{CircleRight, EVERYONE, Rights, Role};
use super::welcome::{CircleNews, Note, admins_only_room, news, read_only_room, welcome_for};
use crate::crypto::{name_of, public_key, sha256, sign};
use crate::files::{hex, unhex};
use crate::json;
use crate::json::{Json, Map};
use crate::relays::address::is_relay_host;
use crate::text::{base64, units};

const DAY: i64 = 86_400_000;

/// A record of just this text, signed by `by`.
fn signed(body: &str, by: &str) -> Record {
    let (own, key, id) = who(by);
    let words = format!("ghost-circle manifest|{body}|{id}|{}", hex(&key));
    Record::read(&json!({"b": body, "by": id, "k": hex(&key), "s": hex(&sign(&own, words.as_bytes()).unwrap())})).unwrap()
}
/// A new circle's first record, with one text space in it.
fn first() -> Record {
    let blank = Record::blank(&hex(&who("owner").1), "Larks", "mint");
    let record = finish(Draft::first(blank, &who("owner").1), "owner").unwrap();
    change(&record, "owner", Change::AddSpace { seed: seed(1), name: "talk".into(), kind: SpaceKind::Text, grouping: None, rest: Map::default() })
        .unwrap()
}
fn admin(record: &Record, name: &str, on: bool) -> Record {
    change(record, "owner", Change::Admin { id: id(name), on }).unwrap()
}
fn called(name: &str) -> Change {
    Change::Look { name: Some(name.into()), hue: None, icon: None, picture: None, banner: None }
}
fn role(id: &str, rights: &[CircleRight]) -> Role {
    Role { id: id.into(), name: id.into(), hue: "none".into(), rights: Rights::of(rights) }
}
fn body(record: &Record) -> String {
    text(at(&record.write(), &["b"])).into()
}

// The record.

#[test]
fn what_is_signed_is_the_text_as_it_was_written() {
    let owner = hex(&who("owner").1);
    // Not as this version would write it: other gaps, another order, a number with a point.
    let odd = format!(r#"{{ "n":"Larks" ,"later":[1.50, {{"b":1,"a":2}}],"v": 1,"o":"{owner}" }}"#);
    let record = signed(&odd, "owner");
    assert!(record.trusted_for(&owner));
    assert_eq!(body(&record), odd);
    assert!(Record::read(&record.write()).unwrap().trusted_for(&owner));
    // The same said in this version's words was never signed.
    let tidy = Json::read(&odd).unwrap().to_string();
    assert!(!Record::read(&with(&record.write(), "b", &tidy.into())).unwrap().trusted_for(&owner));
}

#[test]
fn what_is_not_known_is_kept_and_stands_first() {
    let owner = hex(&who("owner").1);
    let was =
        signed(&format!(r#"{{"o":"{owner}","v":3,"zz":{{"b":1,"a":2.50}},"n":"Larks","sp":[{{"s":"{}","n":"a","q":[null]}}]}}"#, seed(1)), "owner");
    let now = body(&admin(&change(&was, "owner", called("Owls")).unwrap(), "admin", true));
    assert!(now.starts_with(r#"{"zz":{"b":1,"a":2.5},"o":""#), "{now}");
    assert!(now.contains(&format!(r#""sp":[{{"q":[null],"s":"{}","n":"a","o":0}}]"#, seed(1))), "{now}");
    let Some(Json::Map(all)) = Json::read(&now) else { unreachable!() };
    let keys: Vec<_> = all.0.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(keys, ["zz", "o", "v", "n", "h", "i", "sp", "g", "gv", "gs"]);
}

#[test]
fn a_record_too_long_for_either_limit_is_not_made() {
    let record = first();
    let grown = |letter: &str, times| record.apply(&who("owner").1, Change::Automod(letter.repeat(times).into())).map(|draft| finish(draft, "owner"));
    assert!(grown("n", 58_000).unwrap().is_some());
    assert!(grown("n", 60_000).unwrap().is_none());
    // Few enough letters, but three bytes each.
    assert!(grown("€", 21_000).unwrap().is_none());
    // A longer one that came is not read, and one of many bytes is.
    let of = |name: String| Record::read(&json!({"b": json!({"o": "x", "v": 1, "n": name}).to_string()}));
    assert!(of("n".repeat(60_000)).is_none());
    assert!(of("€".repeat(59_000)).is_some_and(|it| !it.fits()));
}

#[test]
fn an_admins_record_counts_only_with_the_list_of_admins_that_is_held() {
    let (owner, one) = (hex(&who("owner").1), admin(&first(), "admin", true));
    let theirs = change(&one, "admin", called("Owls")).unwrap();
    assert!(theirs.follows(&one, &owner) && !one.follows(&theirs, &owner));
    // Taken off the list, they cannot bring the old one back, however high they number it.
    let gone = admin(&one, "admin", false);
    let mut last = theirs.clone();
    for _ in 0..5 {
        last = change(&last, "admin", called("Larks")).unwrap();
    }
    assert!(gone.follows(&last, &owner) && !last.follows(&gone, &owner));
    assert_eq!((gone.list, gone.version), (2, 1));
    // Nor say who else is one.
    assert_eq!(one.apply(&who("admin").1, Change::Admin { id: id("member"), on: true }).err(), Some(Not::Allowed));
    let mut more = theirs.clone();
    more.admins.insert(id("member"), more.admins[&id("admin")].clone());
    more.version += 1;
    more.write_text();
    let more = signed(&body(&more), "admin");
    assert!(!more.is_admin(&id("member")) && !more.follows(&theirs, &owner));
    // Nobody else's record counts, nor this one in another circle.
    assert!(!signed(&body(&one), "member").trusted_for(&owner) && !one.trusted_for(&hex(&who("next").1)) && !one.trusted_for(""));
}

#[test]
fn a_change_asks_for_one_word_after_another() {
    let record = first();
    let (owner, member) = (hex(&who("owner").1), id("member"));
    let mut draft = record.apply(&who("owner").1, Change::Admin { id: member.clone(), on: true }).unwrap();
    let mut asked = vec![];
    while let Some(words) = draft.words() {
        assert!(draft.clone().record().is_none());
        draft.signed(&sign(&who("owner").0, &words).unwrap());
        asked.push(String::from_utf8(words).unwrap());
    }
    assert_eq!(asked[0], format!("ghost-circle admin|{owner}|{member}"));
    assert!(asked[1].starts_with(&format!("ghost-circle grants|{owner}|1|{{\"{member}\":\"")));
    assert!(asked[2].starts_with("ghost-circle manifest|{"));
    assert_eq!(asked.len(), 3);
    assert!(draft.record().unwrap().follows(&record, &owner));
}

#[test]
fn two_changes_at_once_both_come_to_be() {
    let one = change(&first(), "owner", called("Owls")).unwrap();
    let both = change(&one, "owner", Change::SlowMode { space: seed(1), seconds: 30 }).unwrap();
    assert_eq!((both.name.as_str(), both.spaces[0].slow(), both.version), ("Owls", 30, one.version + 1));
}

#[test]
fn an_admin_who_is_put_out_is_no_admin_any_more_in_the_same_record() {
    let was = admin(&first(), "admin", true);
    for (out, told) in [(Change::Ban(id("admin")), CircleNews::Banned), (Change::Kick { id: id("admin"), at: 5 }, CircleNews::Kicked)] {
        let now = change(&was, "owner", out).unwrap();
        assert!(!now.is_admin(&id("admin")) && now.follows(&was, &was.owner));
        assert_eq!((now.list, now.version), (was.list + 1, 1));
        let says = |news| Note { news, id: id("admin"), name: "Ann".into(), more: String::new(), at: 7 };
        assert_eq!(news(&was, &now, |_| "Ann".into(), 7), [says(CircleNews::NoAdmin), says(told)]);
    }
    // Who was put out twice since is told of once.
    let kicked = change(&was, "owner", Change::Kick { id: id("member"), at: 5 }).unwrap();
    let both = change(&kicked, "owner", Change::Ban(id("member"))).unwrap();
    assert_eq!(news(&was, &both, |_| String::new(), 7).iter().map(|note| note.news).collect::<Vec<_>>(), [CircleNews::Banned]);
    let banned = change(&was, "owner", Change::Ban(id("admin"))).unwrap();
    assert_eq!(banned.apply(&who("owner").1, Change::Admin { id: id("admin"), on: true }).err(), Some(Not::Allowed));
    assert_eq!(banned.apply(&who("admin").1, called("Owls")).err(), Some(Not::Allowed));
}

#[test]
fn from_the_highest_number_only_the_owner_begins_again() {
    let mut was = admin(&first(), "admin", true);
    was.version = TOP - 1;
    was.write_text();
    let top = signed(&body(&was), "admin");
    let last = change(&top, "admin", called("Owls"));
    assert_eq!(last.err(), Some(Not::Allowed));
    let again = change(&top, "owner", called("Owls")).unwrap();
    assert_eq!((again.list, again.version), (top.list + 1, 1));
    assert!(again.follows(&top, &top.owner) && again.is_admin(&id("admin")));
}

#[test]
fn an_owner_starts_over_no_later_than_now() {
    let follows = at(&RECORDED, &["follows"]);
    let moved = Record::read(at(follows, &["records", "moved"])).unwrap();
    let moves = |now| moved.owner_moves(text(at(follows, &["seed"])), now);
    let made = moves(NOW).unwrap()[0].at;
    // A clock may be ten minutes behind.
    assert!(moves(made - 600_000).is_some() && moves(made - 600_001).is_none());
}

/// The move of whoever has the private key of `from` everywhere to that of `to`, and the word that hands a circle on.
fn hop(seed: &str, from: u8, to: u8) -> Json {
    let [old, new] = [from, to].map(|n| [n; 32]);
    let [old_key, new_key] = [old, new].map(|own| public_key(&own).unwrap());
    let ids = [&old_key, &new_key].map(|key| name_of(key).unwrap());
    let bytes = ids.clone().map(|id| unhex(&id).unwrap());
    let words = [&b"ghost-move v1\n"[..], &bytes[0], &old_key, &bytes[1], &new_key, &5i64.to_be_bytes(), &[0]].concat();
    let said = sign(&old, &words).unwrap();
    let agreed = sign(&new, &[&words[..], &said].concat()).unwrap();
    let [from, to] = ids;
    let [old_key, new_key, said, agreed] = [old_key, new_key, said, agreed].map(|bytes| base64::encode(&bytes));
    let made = json!({"v": 1, "o": from, "ok": old_key, "n": to, "nk": new_key, "t": 5, "d": "", "so": said, "sn": agreed});
    json!({"mv": made, "s": hex(&sign(&old, &owner_move_words(seed, &public_key(&new).unwrap())).unwrap())})
}

#[test]
fn an_owner_starts_over_only_so_often() {
    let moved = |times: u8| {
        let mut record = Record::blank(&hex(&public_key(&[50 + times; 32]).unwrap()), "Larks", "mint");
        record.rest.set("om", (0..times).map(|n| hop(&seed(1), 50 + n, 51 + n)).collect::<Vec<_>>());
        record
    };
    assert_eq!(moved(8).owner_moves(&seed(1), NOW).map(|all| all.len()), Some(8));
    assert!(moved(9).owner_moves(&seed(1), NOW).is_none());
    // Each leads on from the one before it, to the key the circle now has, and is of this circle.
    let first = hex(&public_key(&[50; 32]).unwrap());
    assert_eq!(moved(3).owner_moves_from(&first, &seed(1), NOW).map(|all| all.len()), Some(3));
    assert!(moved(3).owner_moves(&seed(2), NOW).is_none());
}

#[test]
fn nothing_is_signed_over_a_circle_that_is_only_known_by_its_link() {
    let circle = Circle { record: first(), owner: hex(&who("owner").1), ..base() };
    let linked = Circle::from_link(&circle.link(None)).unwrap();
    assert!(linked.is_waiting());
    assert_eq!(linked.record.apply(&who("owner").1, called("Owls")).err(), Some(Not::Allowed));
    assert!(linked.with(circle.record.clone(), NOW).is_some_and(|it| !it.is_waiting()));
}

#[test]
fn names_colours_and_pictures_are_held_to_what_can_be_read() {
    let record = first();
    let named = |name: &str| change(&record, "owner", called(name)).unwrap().name;
    assert_eq!((named("  "), named(" Owls "), units::length(&named(&"n".repeat(300)))), ("Larks".into(), "Owls".into(), 100));
    let look = |hue: Option<&str>, small: Option<String>| Change::Look {
        name: None,
        hue: hue.map(Into::into),
        icon: None,
        picture: Some(Picture { small, file: Some(Map(vec![("id".into(), 1.into())])) }),
        banner: None,
    };
    assert!(HUES.iter().all(|hue| change(&record, "owner", look(Some(hue), None)).is_ok()));
    assert_eq!(change(&record, "owner", look(Some("plaid"), None)).err(), Some(Not::Allowed));
    assert_eq!(change(&record, "owner", look(None, Some("p".repeat(24_001)))).err(), Some(Not::Allowed));
    let pictured = change(&record, "owner", look(None, Some("cGlj".into()))).unwrap();
    assert!(pictured.picture_file().is_some());
    // An older version puts another picture in place, and leaves the file of the first.
    let other = with(&Json::read(&body(&pictured)).unwrap(), "p", &"b3RoZXI=".into());
    assert!(signed(&other.to_string(), "owner").picture_file().is_none());
}

// Who may do what.

#[test]
fn a_role_that_signs_makes_an_admin_and_only_the_owner_gives_it() {
    let record = admin(&first(), "admin", true);
    let record = change(&record, "owner", Change::SaveRole(role("mods", &[CircleRight::Roles, CircleRight::Invite]))).unwrap();
    let record = change(&record, "owner", Change::SaveRole(role("hosts", &[CircleRight::Voice]))).unwrap();
    let given = |by, role: &str| change(&record, by, Change::RolesOf { id: id("member"), roles: vec![role.into()] });
    assert_eq!(given("admin", "mods").err(), Some(Not::Allowed));
    assert!(given("admin", "hosts").is_ok_and(|it| !it.is_admin(&id("member"))));
    let mods = given("owner", "mods").unwrap();
    assert!(mods.is_admin(&id("member")) && mods.may(&id("member"), None, CircleRight::Roles) && !mods.may(&id("member"), None, CircleRight::Spaces));
    // And the owner's trust goes with it.
    assert!(!change(&mods, "owner", Change::DeleteRole("mods".into())).unwrap().is_admin(&id("member")));
    let named = Role { name: " Hosts ".into(), ..role("hosts", &[]) };
    assert!(body(&change(&record, "owner", Change::SaveRole(named)).unwrap()).contains(r#""n":"Hosts""#));
    // A role named so that it could not be read again is not made.
    let long = Role { name: "n".repeat(41), ..role("long", &[]) };
    assert_eq!(change(&record, "owner", Change::SaveRole(long)).err(), Some(Not::Allowed));
}

#[test]
fn a_space_allows_and_refuses_whatever_the_circle_says() {
    let record = change(&first(), "owner", Change::SaveRole(role("quiet", &[]))).unwrap();
    let record = change(&record, "owner", Change::RolesOf { id: id("member"), roles: vec!["quiet".into()] }).unwrap();
    let except =
        |record: &Record, role: &str, right, state| change(record, "owner", Change::Except { space: seed(1), role: role.into(), right, state });
    let shut = except(&record, EVERYONE, CircleRight::Write, Some(false)).unwrap();
    let may = |record: &Record, who: &str| record.may(&id(who), Some(&seed(1)), CircleRight::Write);
    assert!(may(&record, "guest") && !may(&shut, "guest") && !may(&shut, "member") && may(&shut, "owner"));
    let open = except(&shut, "quiet", CircleRight::Write, Some(true)).unwrap();
    assert!(may(&open, "member") && !may(&open, "guest"));
    assert_eq!(except(&open, "quiet", CircleRight::Write, Some(true)).err(), Some(Not::Needed));
    // Nobody talks in a space of texts.
    assert_eq!(except(&open, "quiet", CircleRight::Voice, Some(true)).err(), Some(Not::Allowed));
    // A role's word goes with the role, and a space's with the space.
    assert!(change(&open, "owner", Change::DeleteRole("quiet".into())).unwrap().exceptions[&seed(1)].len() == 1);
    assert!(change(&open, "owner", Change::RemoveSpace(seed(1))).unwrap().exceptions.is_empty());
}

#[test]
fn who_started_over_keeps_the_roles_that_do_not_sign() {
    let mut record = admin(&first(), "admin", true);
    for one in [role("mods", &[CircleRight::Roles]), role("hosts", &[CircleRight::Voice])] {
        record = change(&record, "owner", Change::SaveRole(one)).unwrap();
    }
    let both = Change::RolesOf { id: id("member"), roles: vec!["mods".into(), "hosts".into()] };
    let record = change(&record, "owner", both).unwrap();
    let carry = Change::CarryRoles { from: id("member"), to: id("next") };
    let now = change(&record, "owner", carry.clone()).unwrap();
    assert_eq!(now.given.get(&id("next")), Some(&vec!["hosts".into()]));
    assert!(!now.given.contains_key(&id("member")));
    assert_eq!(change(&now, "owner", carry).err(), Some(Not::Needed));
    assert_eq!(change(&record, "admin", Change::CarryRoles { from: id("member"), to: id("next") }).err(), Some(Not::Allowed));
}

#[test]
fn a_step_is_taken_for_all_or_for_none() {
    let record = admin(&first(), "admin", true);
    let record = change(&record, "owner", Change::SaveRole(role("hosts", &[CircleRight::Voice]))).unwrap();
    let step = |names: &[&str]| Change::Step { ids: names.iter().map(|name| id(name)).collect(), step: RoleStep::Add, role: "hosts".into() };
    assert_eq!(change(&record, "admin", step(&["member", "guest"])).unwrap().holders("hosts"), 2);
    assert_eq!(change(&record, "admin", step(&["member", "owner"])).err(), Some(Not::Allowed));
    assert_eq!(change(&record, "admin", step(&[])).err(), Some(Not::Allowed));
}

// Its spaces.

#[test]
fn a_space_on_the_web_starts_anew_and_whatever_names_it_follows() {
    let was = change(&first(), "owner", Change::Welcome { text: "Hi {name}".into(), space: Some(seed(1)) }).unwrap();
    let open = |space: String| Change::OpenToWeb { space, fresh: seed(2), at: 5 };
    let now = change(&was, "owner", open(seed(1))).unwrap();
    assert_eq!((now.space(&seed(1)).is_none(), now.welcome_space()), (true, Some(seed(2).as_str())));
    assert!(now.spaces[0].is_on_web());
    assert_eq!(change(&now, "owner", Change::OpenToWeb { space: seed(2), fresh: seed(3), at: 6 }).err(), Some(Not::Needed));
    let shut = change(&now, "owner", Change::CloseToWeb(seed(2))).unwrap();
    assert_eq!((shut.spaces[0].web(), shut.spaces[0].is_on_web()), (Some(0), false));
    // Not one that admins alone write in, nor one of agents, nor in a circle that is paid for.
    let read_only = change(&was, "owner", Change::ReadOnly { space: seed(1), on: true }).unwrap();
    let agents = change(&was, "owner", Change::Writers { space: seed(1), who: SpaceWriters::Agents }).unwrap();
    let paid = change(&was, "owner", Change::Pay(Terms::read(at(&RECORDED, &["pay", "terms"])))).unwrap();
    for one in [read_only, agents, paid] {
        assert_eq!(change(&one, "owner", open(seed(1))).err(), Some(Not::Allowed));
    }
}

#[test]
fn a_space_waits_only_as_long_as_can_be_chosen() {
    let slow = |seconds| change(&first(), "owner", Change::SlowMode { space: seed(1), seconds }).map(|it| it.spaces[0].slow());
    assert_eq!((slow(3600), slow(7), slow(0)), (Ok(3600), Err(Not::Allowed), Ok(0)));
    assert_eq!(slow(-5), Err(Not::Allowed));
    let mut odd = first();
    odd.spaces[0].rest.set("slow", 7);
    assert_eq!(odd.spaces[0].slow(), 0);
}

#[test]
fn a_newcomer_reads_the_welcome_by_name() {
    assert_eq!(welcome_for("Hi {name}, {name}!", " Ann "), "Hi Ann, Ann!");
    assert_eq!(welcome_for("Hi {name}", " "), "Hi friend");
    let long = change(&first(), "owner", Change::Welcome { text: "w".repeat(3000), space: None }).unwrap();
    assert_eq!(units::length(&long.welcome_text()), 1000);
    // Greeted in the general chat until nowhere is chosen.
    let named = Change::EditSpace { space: seed(1), name: Some("General".into()), kind: None, grouping: None };
    let record = change(&first(), "owner", named).unwrap();
    assert_eq!(record.greet_space(), Some(seed(1).as_str()));
    assert_eq!(change(&record, "owner", Change::GreetSpace(None)).unwrap().greet_space(), None);
}

// Blends.

#[test]
fn a_blend_has_room_for_so_many_and_a_new_key_once_one_goes() {
    let mut host = Host::new(&[1; 32]);
    let invited = (0..).map_while(|n| {
        host = host.inviting(&[n; 32], " Ann ", NOW)?;
        Some(host.circles.last().unwrap().id())
    });
    let ids: Vec<_> = invited.collect();
    assert_eq!((ids.len(), host.epoch, host.circles[0].to.as_str()), (MOST_CIRCLES - 1, 1, "Ann"));
    assert_eq!(host.not_sent(&ids[0]).map(|it| (it.circles.len(), it.key == host.key)), Some((6, true)));

    let said = Said { body: json!({"n": "Larks", "h": "mint", "m": vec![id("other")]}), owner: hex(&who("other").1) };
    let joined = host.heard(&ids[0], &said, 9).unwrap();
    assert_eq!(joined.joined().map(|one| (one.name.as_str(), one.joined)).collect::<Vec<_>>(), [("Larks", 9)]);
    // Said again it is nothing new, and who is in cannot be taken for one that was never asked.
    assert_eq!((joined.heard(&ids[0], &said, 10), joined.heard("x", &said, 10), joined.not_sent(&ids[0])), (None, None, None));
    let after = joined.without(&[2; 32], |one| one.id() == ids[0]).unwrap();
    assert_eq!((after.epoch, after.key == joined.key, after.circles.len()), (2, false, 6));
    assert_eq!(joined.without(&[2; 32], |_| false), None);
}

#[test]
fn a_blend_is_ended_before_its_space_is_taken_away() {
    let host = Host::new(&[1; 32]).inviting(&[2; 32], "", NOW).unwrap();
    let blend = |host| Change::Blend { space: seed(1), host };
    let record = change(&first(), "owner", blend(Some(host.clone()))).unwrap();
    assert!(record.spaces[0].is_blend() && !record.spaces[0].is_shared());
    assert_eq!(change(&record, "owner", Change::RemoveSpace(seed(1))).err(), Some(Not::Allowed));
    let invite = host.invite(&record, &record.spaces[0], &host.circles[0].id()).unwrap();
    assert_eq!(Invite::from_link(&invite.link(None)).map(|it| it.made), Some(NOW));
    let ended = change(&record, "owner", blend(None)).unwrap();
    assert!(change(&ended, "owner", Change::RemoveSpace(seed(1))).unwrap().spaces.is_empty());
    assert_eq!(change(&ended, "owner", blend(None)).err(), Some(Not::Allowed));
    // An invite is taken up in its days, and once.
    let join = |now| Change::JoinBlend { invite: Invite { seed: seed(5), ..invite.clone() }, grouping: None, now };
    assert_eq!(change(&ended, "owner", join(NOW + INVITE_LASTS + 1)).err(), Some(Not::Allowed));
    let guest = change(&ended, "owner", join(NOW)).unwrap();
    assert_eq!(change(&guest, "owner", join(NOW)).err(), Some(Not::Allowed));
}

// What it asks for.

#[test]
fn what_a_circle_asks_is_signed_in_this_order_and_by_its_owner_alone() {
    let terms = Terms::read(at(&RECORDED, &["pay", "terms"])).unwrap();
    let said = Json::read(terms.words().strip_prefix("Uplink circle pay ").unwrap()).unwrap();
    assert_eq!(said.map().unwrap().0.iter().map(|(key, _)| key.as_str()).collect::<Vec<_>>(), ["o", "t", "c", "a", "p", "d", "pp"]);
    let record = admin(&first(), "admin", true);
    let paid = change(&record, "owner", Change::Pay(Some(Terms { signature: None, ..terms.clone() }))).unwrap();
    assert!(paid.terms().is_some_and(|it| it.price == terms.price) && !paid.terms_broken());
    // An admin passes them on as they are, and another price is not the owner's.
    let passed = change(&paid, "admin", called("Owls")).unwrap();
    assert!(passed.terms().is_some());
    assert_eq!(change(&paid, "admin", Change::Pay(None)).err(), Some(Not::Allowed));
    let mut other = passed.clone();
    other.rest.set("pay", with(&paid.terms().unwrap().write(), "p", &"1".into()));
    other.write_text();
    assert!(other.terms().is_none() && other.terms_broken());
    assert!(!change(&paid, "owner", Change::Pay(None)).unwrap().terms_broken());
}

#[test]
fn what_was_put_in_is_spent_and_taken_back() {
    let account = Account { deposited: 40, collected: 6, leaving_at: 0, epoch: 1 };
    assert_eq!([account.left(0), account.left(10), account.left(50)], [34, 30, 0]);
    assert_eq!(account.take_back(5), Some(TakeBack::Open(34)));
    let leaving = Account { leaving_at: 100_000, ..account };
    assert_eq!((leaving.left(0), leaving.take_back(5), leaving.take_back(100_000)), (0, Some(TakeBack::Waiting(34, 2)), Some(TakeBack::Ready(34))));
    assert_eq!(Account { collected: 40, ..leaving }.take_back(5), None);
}

#[test]
fn a_receipt_counts_only_as_the_contract_takes_it() {
    let pass = &list(at(&RECORDED, &["pay", "passes"]))[0];
    let terms = Terms::read(at(pass, &["terms"])).unwrap();
    let receipt = Receipt::read(at(pass, &["receipt"])).unwrap();
    assert!(receipt.is_for(&terms, &id("member"), "room/post"));
    // The other of a signature's two forms is as good to the curve, and the contract refuses it.
    let order = unhex("fffffffffffffffffffffffffffffffebaaedce6af48a03bbfd25e8cd0364141").unwrap();
    let (mut other, mut less) = (receipt.clone(), 0);
    for i in (0..32).rev() {
        let left = i32::from(order[i]) - i32::from(receipt.signature[32 + i]) - less;
        less = i32::from(left < 0);
        other.signature[32 + i] = left.rem_euclid(256) as u8;
    }
    other.signature[64] = 55 - receipt.signature[64];
    assert!(!other.is_for(&terms, &id("member"), "room/post"));
}

// Its relays.

fn own() -> Offered {
    let relay = "ab".repeat(16);
    let address = relays::address_of(&relay, "wss://box.test/hub").unwrap();
    Offered { relay, address, direct: None, limits: Limits { disk: 20, up: 5, down: 5 } }
}
/// Says what a host is asked to say next until there is nothing more, and how the relay then stands.
fn settle(all: &mut Relays, circle: &Circle, own: &Offered, by: &str, chosen: bool, now: i64) -> (usize, Option<CircleRelayState>) {
    let (mut said, (own_key, key, me)) = (0, who(by));
    while let Some(next) = relays::next(all, &circle.record, own, chosen, &me, now + said as i64) {
        let at = now + said as i64;
        let words = match next {
            Next::Offer(it) => relays::offer(circle, &it, &key, at),
            Next::Grant(it) => relays::grant(circle, &it, &key, at),
            Next::End => relays::end(circle, &own.relay, &key, at),
        };
        let word = words.clone().signed(&sign(&own_key, words.words().as_bytes()).unwrap());
        assert!(relays::hear(all, circle, &word, at, |_| String::new()).is_some());
        said += 1;
        assert!(said < 5);
    }
    (said, all.get(&own.relay).map(|it| it.state(&circle.record, now + said as i64)))
}

#[test]
fn a_host_offers_a_relay_and_grants_it_where_they_may() {
    let (circle, own) = (base(), own());
    let mut all = Relays::new();
    assert_eq!(settle(&mut all, &circle, &own, "member", true, NOW), (1, Some(CircleRelayState::Offered)));
    let mut all = Relays::new();
    assert_eq!(settle(&mut all, &circle, &own, "owner", true, NOW), (2, Some(CircleRelayState::Accepted)));
    // More room is offered and granted again.
    let more = Offered { limits: Limits { disk: 50, ..own.limits }, ..own.clone() };
    settle(&mut all, &circle, &more, "owner", true, NOW + 10);
    let used = relays::in_use(&all, &circle.record, NOW + 20);
    assert_eq!(used.iter().map(|(grant, host)| (grant.limits.disk, *host)).collect::<Vec<_>>(), [(50, Some(circle.record.owner_id.as_str()))]);
    // It is theirs alone to speak of, and is not used in a circle it is not chosen for.
    assert_eq!(relays::next(&all, &circle.record, &own, true, &id("member"), NOW), None);
    assert_eq!(settle(&mut all, &circle, &more, "owner", false, NOW + 30), (1, Some(CircleRelayState::Withdrawn)));
}

#[test]
fn what_the_circle_declined_or_ended_is_not_offered_again() {
    let (circle, own, (own_key, key, _)) = (base(), own(), who("owner"));
    let signed = |word: relays::Unsigned| word.clone().signed(&sign(&own_key, word.words().as_bytes()).unwrap());
    let silent = |_: &str| String::new();
    let end = signed(relays::end(&circle, &own.relay, &key, NOW + 9));
    for (granted, news, state) in
        [(false, CircleNews::RelayDeclined, CircleRelayState::Declined), (true, CircleNews::RelayWithdrawn, CircleRelayState::Withdrawn)]
    {
        let mut all = Relays::new();
        settle(&mut all, &circle, &own, "member", true, NOW);
        if granted {
            assert!(relays::hear(&mut all, &circle, &signed(relays::grant(&circle, &own, &key, NOW + 5)), NOW + 5, silent).is_some());
        }
        let told = relays::hear(&mut all, &circle, &end, NOW + 9, |id| id.into()).unwrap().unwrap();
        assert_eq!((told.news, told.id, told.name, told.at), (news, own.relay.clone(), id("member"), NOW + 9));
        assert_eq!(settle(&mut all, &circle, &own, "member", true, NOW + 20), (0, Some(state)));
        // Nothing is believed that is no newer, or that was changed on its way.
        assert!(relays::hear(&mut all, &circle, &end, NOW + 20, silent).is_none());
        assert!(relays::hear(&mut all, &circle, &with(&end, "at", &(NOW + 20).into()), NOW + 20, silent).is_none());
    }
}

#[test]
fn a_grant_is_renewed_by_who_made_it_in_its_last_month() {
    let (circle, own, me) = (base(), own(), id("owner"));
    let mut all = Relays::new();
    settle(&mut all, &circle, &own, "owner", true, NOW);
    let due = |now, me: &str| relays::due(&all, &circle.record, me, now).len();
    assert_eq!([due(NOW + 59 * DAY, &me), due(NOW + 61 * DAY, &me), due(NOW + 61 * DAY, &id("admin")), due(NOW + 91 * DAY, &me)], [0, 1, 0, 0]);
    // A keeper's card is made anew after a month, and for another one at once.
    let (own_key, key, _) = who("owner");
    let card = relays::keeper_card(&own.relay, None, &key, NOW).unwrap();
    let card = card.clone().signed(&sign(&own_key, card.words().as_bytes()).unwrap());
    let again = |key: &[u8], now| relays::keeper_card(&own.relay, Some(&card), key, now).is_some();
    assert_eq!([again(&key, NOW + 29 * DAY), again(&key, NOW + 30 * DAY), again(&who("next").1, NOW)], [false, true, true]);
}

#[test]
fn only_so_many_relays_are_kept_and_one_in_use_goes_last() {
    let circle = base();
    let mut all = Relays::new();
    settle(&mut all, &circle, &own(), "owner", true, NOW);
    for n in 0..230 {
        let relay = format!("{n:032x}");
        let one = Offered { address: relays::address_of(&relay, "wss://box.test/hub").unwrap(), relay, ..own() };
        settle(&mut all, &circle, &one, "member", true, NOW + 10 + n);
    }
    assert_eq!(all.len(), 200);
    assert!(all.contains_key(&own().relay) && !all.contains_key(&format!("{:032x}", 0)) && all.contains_key(&format!("{:032x}", 229)));
}

// What no one should be able to upset.

/// Small numbers, the same each time.
pub(super) struct Dice(pub u64);

impl Dice {
    pub(super) fn roll(&mut self, below: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as usize) % below.max(1)
    }

    /// The same with a few things in it changed.
    pub(super) fn bent(&mut self, j: &Json) -> Json {
        let mut j = j.clone();
        (0..=self.roll(3)).for_each(|_| self.bend(&mut j));
        j
    }

    /// Something else in the place of a value, or somewhere in it.
    fn bend(&mut self, j: &mut Json) {
        let odd = [Json::Null, true.into(), 0.into(), (-1).into(), i64::MAX.into(), i64::MIN.into(), "".into(), "é🐦".into(), json!([]), json!({})];
        match j {
            Json::List(all) if !all.is_empty() && self.roll(6) > 0 => match self.roll(5) {
                0 => drop(all.remove(self.roll(all.len()))),
                1 => all.push(all[self.roll(all.len())].clone()),
                _ => self.bend_one(all),
            },
            Json::Map(all) if !all.0.is_empty() && self.roll(6) > 0 => {
                let at = self.roll(all.0.len());
                match self.roll(8) {
                    0 => drop(all.0.remove(at)),
                    1 => all.0[at].0 = "\u{fffd}".into(),
                    _ => self.bend(&mut all.0[at].1),
                }
            }
            // A text that is JSON itself is bent inside.
            Json::Text(words) if self.roll(4) > 0 => match Json::read(words) {
                Some(mut inner @ Json::Map(_)) => {
                    self.bend(&mut inner);
                    *j = inner.to_string().into();
                }
                _ => {
                    let mut letters: Vec<char> = words.chars().collect();
                    let at = self.roll(letters.len());
                    match self.roll(4) {
                        0 => letters.truncate(at),
                        1 => letters.insert(at, ['\0', '€', '%', '@', '.', '#', '🐦', '"'][self.roll(8)]),
                        2 if !letters.is_empty() => letters[at] = ['0', 'z', 'é', ' ', '/', ':'][self.roll(6)],
                        _ => letters = [letters.clone(), letters].concat(),
                    }
                    *j = letters.into_iter().collect::<String>().into();
                }
            },
            _ => *j = odd[self.roll(odd.len())].clone(),
        }
    }
    fn bend_one(&mut self, all: &mut [Json]) {
        let at = self.roll(all.len());
        self.bend(&mut all[at]);
    }
}

/// One of the changes that touch what is there already.
fn some_change(record: &Record, dice: &mut Dice) -> Change {
    let space = record.spaces.first().map_or_else(|| seed(1), |it| it.seed.clone());
    let role = record.roles.first().map_or_else(String::new, |it| it.id.clone());
    let (member, heading) = (id("member"), record.groupings().first().cloned().unwrap_or_default());
    let place = dice.roll(3);
    match dice.roll(16) {
        0 => called("Owls"),
        1 => Change::Plugin { id: "x".into(), on: true, choices: Map::default() },
        2 => Change::AddSpace { seed: seed(90), name: String::new(), kind: SpaceKind::Files, grouping: None, rest: Map::default() },
        3 => Change::OpenToWeb { space, fresh: seed(91), at: 5 },
        4 => Change::RemoveSpace(space),
        5 => Change::MoveSpace { space, to: place },
        6 => Change::PlaceSpace { space, grouping: Some(heading), before: None },
        7 => Change::RenameGrouping { from: heading, to: "Other".into() },
        8 => Change::MoveRole { role, to: place },
        9 => Change::DeleteRole(role),
        10 => Change::Except { space, role: EVERYONE.into(), right: CircleRight::Write, state: Some(false) },
        11 => Change::RolesOf { id: member, roles: vec![role] },
        12 => Change::Direct { id: member, space, right: CircleRight::Write, on: place > 0 },
        13 => Change::Admin { id: member, on: place > 0 },
        14 => Change::Ban(id("admin")),
        _ => Change::Kick { id: member, at: i64::MAX },
    }
}

/// Everything there is to ask of a record that came from anyone.
fn ask(record: &Record) {
    let ids: Vec<_> = WHO.iter().map(|name| id(name)).chain([String::new()]).collect();
    let circle = Circle { seed: seed(1), owner: record.owner.clone(), record: record.clone(), mine: false };
    let _ = (record.fits(), record.groupings(), record.owner_moves(&seed(1), NOW), record.terms_broken(), record.comped().len());
    let _ = (record.welcome_text(), record.welcome_space(), record.system_space(), record.greet_space(), record.key_epoch(), record.word());
    let _ = (record.banner(), record.banner_file(), record.picture_file(), record.plugin_on("x"), greeting(record));
    for space in &record.spaces {
        let _ = (circle.channel(space), read_only_room(record, space), admins_only_room(record, space), space.tag(record), space.is_shared());
        let _ = space.host().map(|host| host.places(record).len());
        for id in &ids[..3] {
            assert!(record.rights_in(id, &space.seed).within(Rights::ALL));
        }
    }
    for id in &ids {
        let _ = (record.rank(id), record.hue_of(id), record.may_remove(id, &ids[3]), record.may_edit_quickly(&ids[1], id));
    }
    assert_eq!(Record::read(&record.write()).unwrap().write(), record.write());
}

#[test]
fn nothing_that_comes_can_upset_it() {
    let mut dice = Dice(7);
    let records: Vec<_> = at(&RECORDED, &["follows", "records"]).map().unwrap().0.iter().map(|(_, j)| j.clone()).collect();
    let (blend, pay, words) = (at(&RECORDED, &["blend"]), at(&RECORDED, &["pay"]), at(&RECORDED, &["relays"]));
    let links: Vec<_> = list(at(&RECORDED, &["links", "read"])).iter().map(|case| list(case)[0].clone()).collect();
    let rosters: Vec<_> = list(at(blend, &["rosters"])).iter().map(|case| list(case)[0].clone()).collect();
    let (circle, invited) = (base(), Host::read(at(blend, &["host"])).unwrap().circles[0].clone());
    let (mut relays, mut read) = (Relays::new(), [0; 4]);
    for round in 0..500 {
        let of = |all: &[Json]| all[round % all.len()].clone();
        if let Some(record) = Record::read(&dice.bent(&of(&records))) {
            ask(&record);
            read[0] += 1;
            // Whatever it was, what its owner makes of it takes its place, and is read as it was made.
            if let Ok(Some(made)) = record.apply(&who("owner").1, some_change(&record, &mut dice)).map(|draft| finish(draft, "owner")) {
                let again = Record::read(&made.write()).unwrap();
                assert!(again.follows(&record, &record.owner), "{record:?}");
                ask(&again);
                read[3] += 1;
            }
        }
        let link = dice.bent(&of(&links));
        if let Some(link) = link.str() {
            let _ = (split_relay(link), link_in(link), Circle::from_link(link), Invite::from_link(link), is_relay_host(link));
            read[1] += usize::from(link_in(link).is_some());
        }
        if let Some(roster) = Roster::read(&dice.bent(&of(&rosters))) {
            let _ = (roster.trusted_for(&circle.owner), roster.key_for(&seed(51)), roster.is_older_than(&roster));
            read[2] += 1;
        }
        let word = dice.bent(&of(list(at(words, &["pool"]))));
        let _ = relays::hear(&mut relays, &circle, &word, NOW, |_| String::new());
        let _ = (
            Host::read(&dice.bent(at(blend, &["host"]))),
            Guest::read(&dice.bent(at(blend, &["guest"]))),
            Tag::read(&dice.bent(at(blend, &["member"]))),
        );
        let _ = (Terms::read(&dice.bent(at(pay, &["terms"]))).map(|it| (it.words(), it.set_terms_call("0x"))), Offer::read(&json!({"l": link})));
        let _ = dice.bent(at(&list(at(pay, &["passes"]))[0], &["receipt"])).map().and_then(|it| Receipt::read(&it.clone().into()));
        let _ = Circle::read(&dice.bent(at(&RECORDED, &["reads", "base"]))).map(|it| it.link(Some("box.test")));
        let _ = Note::read(&dice.bent(&json!({"k": "j", "i": "x", "n": "Ann", "at": 5}))).map(|it| it.write());
        let sealed = hex(&sha256(&[round as u8])).repeat(round % 5);
        assert!(open_said(&invited, "hi", &seed(1), &sealed).is_none());
        let answer: Vec<u8> = sha256(&[round as u8]).repeat(round % 6);
        let _ = (Account::read(&answer).map(|it| (it.take_back(NOW), it.left(1))), ChainTerms::read(&answer), access_until(&answer));
    }
    // Most of it was still something, so the insides were reached too.
    assert!(read.iter().all(|n| *n > 40), "{read:?}");
}

#[test]
fn a_full_record_is_read_in_a_moment() {
    // As many people, spaces, headings or roles as there is room for.
    let crowds = [
        ("g", (0..5000).map(|n| format!(r#""{n}":"x""#)).collect::<Vec<_>>().join(","), "{", "}"),
        ("rm", (0..8000).map(|n| format!(r#""{n}""#)).collect::<Vec<_>>().join(","), "[", "]"),
        ("sp", (0..640).map(|n| format!(r#"{{"s":"{n:064}","n":"{n}","g":"{n}"}}"#)).collect::<Vec<_>>().join(","), "[", "]"),
        ("zz", "[".repeat(50_000), "", ""),
    ];
    for (key, all, open, shut) in crowds {
        let body = format!(r#"{{"o":"{}","v":1,"n":"x","{key}":{open}{all}{shut}}}"#, hex(&who("owner").1));
        assert!(body.len() < 60_000, "{key} {}", body.len());
        let read = Record::read(&json!({"b": body}));
        assert_eq!(read.is_some(), key != "zz");
        if let Some(record) = read {
            ask(&record);
        }
    }
}
