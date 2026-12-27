//! What the app's Dart answered (`vectors/space_words_v1.json`) and what the SDK's libraries hold to, answered here.
use super::cards;
use super::file::{File, clean_folder, clean_name};
use super::message::{self, Mention, Message, Reply, WIRE_MOST};
use super::packets::{Ask, Packet, What};
use super::polls::{self, Poll, Vote};
use super::roster::{ADMIN, Kind, LISTENER, Notice, PERMS, Perm, Role, Roster};
use super::seals::{self, Check, Known};
use super::web_roster::{Draft, Named, WebRoster};
use crate::crypto::{name_of, public_key, sha256, sign};
use crate::files::hex;
use crate::json;
use crate::json::{Json, Map};
use std::collections::BTreeSet;
use std::sync::LazyLock;

static DART: LazyLock<Json> = LazyLock::new(|| read(include_str!("../../vectors/space_words_v1.json")));
/// The people of the recording: their private keys are the numbers from one up.
const PEOPLE: [&str; 5] = ["owner", "admin", "moderator", "member", "other"];
const ROOM: &str = "0123456789abcdef0123456789abcdef";

fn read(text: &str) -> Json {
    Json::read(text).unwrap()
}
fn all(key: &str) -> &'static [Json] {
    DART.get(key).unwrap().list().unwrap()
}
fn str<'a>(j: &'a Json, key: &str) -> &'a str {
    j.get(key).unwrap().str().unwrap()
}
fn int(j: &Json, key: &str) -> i64 {
    j.get(key).unwrap().int().unwrap()
}
fn is(j: &Json, key: &str) -> bool {
    j.get(key).unwrap().bool().unwrap()
}
fn own(who: usize) -> Vec<u8> {
    [&[0; 31][..], &[who as u8 + 1]].concat()
}
fn key(who: usize) -> Vec<u8> {
    public_key(&own(who)).unwrap()
}
fn id(who: usize) -> String {
    name_of(&key(who)).unwrap()
}
fn sealed(who: usize, words: Option<Vec<u8>>) -> String {
    seals::pack(&key(who), &sign(&own(who), &words.unwrap()).unwrap())
}
fn hold(checks: Option<Vec<Check>>) -> bool {
    checks.is_some_and(|all| Known::default().check(&all).iter().all(|it| *it))
}
/// The same with � for each half letter: only the way they are written differs.
fn mended(j: &Json) -> Json {
    match j {
        Json::Halves(_) => j.text().unwrap().into_owned().into(),
        Json::List(all) => Json::List(all.iter().map(mended).collect()),
        Json::Map(all) => Map(all.0.iter().map(|(key, one)| (key.clone(), mended(one))).collect()).into(),
        _ => j.clone(),
    }
}
/// What went in, where the recording says that the same came out.
fn came_out(one: &Json, out: &Json) -> Option<String> {
    match out {
        Json::Null => None,
        Json::Bool(_) => Some(mended(&read(str(one, "in"))).to_string()),
        _ => Some(mended(&read(&out.text().unwrap())).to_string()),
    }
}
fn message(text: &str) -> Message {
    Message::read(&read(text), &id(0)).unwrap()
}

#[test]
fn the_recording_is_of_these_people() {
    for (i, name) in PEOPLE.iter().enumerate() {
        assert_eq!(str(DART.get("keys").unwrap(), name), hex(&key(i)));
    }
}

#[test]
fn messages_are_read_and_written_as_ever() {
    for one in all("messages") {
        let said = read(str(one, "in"));
        let from = str(one, "from");
        let got = Message::read(&said, from);
        assert_eq!(got.as_ref().map(|it| Json::Map(it.write()).to_string()), came_out(one, one.get("out").unwrap()), "{said}");
        let Some(got) = got else { continue };
        let text = |key: &str, or: &str| one.get(key).map_or_else(|| or.to_string(), |it| it.text().unwrap().into_owned());
        assert_eq!(got.summary(), text("summary", &got.text));
        assert_eq!(Reply::to(&got).text, text("quote", &got.summary()));
        assert_eq!(got.automod_text(), text("automod", &got.text));
        let words = seals::words_hash(&got.text, &got.mentions);
        assert_eq!(hex(&words)[..16], *str(one, "words"), "{said}");
        let signed = seals::message_words(ROOM, from, said.map().unwrap(), &words).map(|it| hex(&sha256(&it))[..16].to_string());
        assert_eq!(signed.as_deref(), one.get("signed").unwrap().str(), "{said}");
        assert_eq!(got.editable(), one.get("editable").is_none());
        assert_eq!(got.can_be_handed_on(), one.get("handable").is_some());
        // It can be a row's body.
        assert_eq!(Message::read_stored(&read(&Json::Map(got.stored()).to_string())), Some(got));
    }
}

#[test]
fn names_are_made_safe_as_ever() {
    let two = |one: &Json| (one.list().unwrap()[0].text().unwrap().into_owned(), one.list().unwrap()[1].clone());
    for (name, clean) in all("names").iter().map(two) {
        assert_eq!(clean_name(&name), clean.text().unwrap(), "{name}");
    }
    for (path, clean) in all("folders").iter().map(two) {
        assert_eq!(clean_folder(&path).as_deref(), clean.text().as_deref(), "{path}");
    }
    let lost: Vec<_> = all("lost").iter().flat_map(|it| it.list().unwrap()[0].int().unwrap()..=it.list().unwrap()[1].int().unwrap()).collect();
    let now: Vec<_> = ('\0'..=char::MAX).filter(|c| clean_name(&format!("a{c}b")) == "ab").map(|c| i64::from(u32::from(c))).collect();
    assert_eq!(now, lost);
}

#[test]
fn mentions_are_believed_as_ever() {
    for one in all("mentions") {
        let mentions = Mention::read(Some(&read(str(one, "mn"))), &one.get("text").unwrap().text().unwrap());
        assert_eq!(Json::from(mentions.iter().map(Mention::write).collect::<Vec<_>>()).to_string(), str(one, "is"), "{one}");
    }
    let far = |start: i64, length: i64| Mention { start, length, id: "a".into() };
    assert!(Mention::checked(vec![far(i64::MAX, 2), far(i64::MAX, i64::MAX), far(i64::MIN, 4)], "@a @b").is_empty());
}

#[test]
fn a_message_is_made_to_go_in_a_packet_and_a_history_in_lots() {
    for one in all("fitted") {
        let thumbs: Vec<_> = one.get("thumbs").unwrap().list().unwrap().iter().map(|it| it.int().unwrap()).collect();
        let file = |(i, bytes): (usize, &i64)| File {
            id: "ab".repeat(16),
            name: format!("f{i}.png"),
            size: 9,
            mime: "image/png".into(),
            sha: String::new(),
            key: [0; 32],
            prefix: [0; 8],
            chunk: 1 << 18,
            folder: None,
            thumb: usize::try_from(*bytes).ok().map(|it| vec![0; it]),
            width: 0,
            height: 0,
        };
        let text = "é".repeat(int(one, "words") as usize);
        let files = thumbs.iter().enumerate().map(file).collect();
        let fitted = Message { id: "m1".into(), from: id(0), name: "Mira".into(), text, at: 5, files, ..Message::default() }.fitted();
        let left: Vec<_> = fitted.files.iter().map(|it| it.thumb.is_some()).collect();
        assert_eq!(Json::from(left.clone()).to_string(), one.get("left").unwrap().to_string());
        let bytes = Json::Map(Packet { to: None, what: What::Message(fitted.into(), None) }.write()).to_string().len();
        assert_eq!(bytes as i64, int(one, "size"));
        assert!(bytes <= WIRE_MOST || !left.contains(&true));
    }
    for one in all("lots") {
        let message = |(i, bytes): (usize, &Json)| Message {
            id: format!("m{i}"),
            from: id(0),
            name: "Mira".into(),
            text: "w".repeat(bytes.int().unwrap() as usize),
            at: i as i64,
            ..Message::default()
        };
        let messages: Vec<_> = one.get("sizes").unwrap().list().unwrap().iter().enumerate().map(message).collect();
        let lots: Vec<_> = message::lots(&messages).iter().map(|lot| lot.len() as i64).collect();
        assert_eq!(Json::from(lots).to_string(), one.get("lots").unwrap().to_string());
    }
}

#[test]
fn a_recording_line_is_said_without_its_emoji() {
    let line = message::recording_line;
    assert_eq!(line("🔴\u{fe0f} Maya started recording this call."), Some("Maya started recording this call."));
    assert_eq!(line("⏹ Maya\nthen stopped recording"), Some("Maya\nthen stopped recording"));
    for none in ["🔴 Maya started recordings", "Maya started recording this call.", "🔴", "🔴started recording"] {
        assert_eq!(line(none), None, "{none}");
    }
}

#[test]
fn json_is_signed_in_one_form() {
    for one in all("canonical") {
        assert_eq!(hex(seals::canonical(&read(str(one, "json"))).as_bytes()), str(one, "is"));
    }
    let canonical = |text| seals::canonical(&read(text));
    assert_eq!(
        canonical(r#"{"b": 1.0, "a": -0.0, "\ue000": 0.5, "😀": 9007199254740992}"#),
        "{\"a\":0,\"b\":1,\"😀\":9007199254740992,\"\u{e000}\":f3fe0000000000000}"
    );
    assert_eq!(canonical("[9007199254740994, -9007199254740994.0]"), "[f4340000000000001,fc340000000000001]");
}

/// The bytes each thing is signed in, as every app has them.
#[test]
fn what_is_signed_is_what_every_app_signs() {
    let vectors = read(include_str!("../../vectors/space_seals_vectors.json"));
    let row = |j: &Json| {
        let hash = || seals::unpack_hash(&seals::pack_hash(&crate::files::unhex(str(j, "words")).unwrap().try_into().unwrap())).unwrap();
        let choices = || j.get("choices").unwrap().list().unwrap().iter().filter_map(Json::int).collect::<Vec<_>>();
        match str(j, "kind") {
            "words" => Some(seals::words_hash(str(j, "text"), &Mention::read(j.get("mentions"), str(j, "text"))).into()),
            "msg" => seals::message_words(str(j, "room"), str(j, "author"), j.get("message").unwrap().map().unwrap(), &hash()),
            "edit" => seals::edit_words(str(j, "room"), str(j, "editor"), str(j, "id"), int(j, "at"), &hash()),
            "del" => seals::delete_words(str(j, "room"), str(j, "by"), str(j, "id")),
            "vote" => seals::vote_words(str(j, "room"), str(j, "voter"), str(j, "poll"), int(j, "at"), &choices()),
            _ => seals::reaction_words(str(j, "room"), str(j, "who"), str(j, "message"), str(j, "emoji"), is(j, "on"), int(j, "at")),
        }
    };
    let rows = vectors.get("bytes").unwrap().list().unwrap();
    for one in rows {
        assert_eq!(hex(&row(one).unwrap()), str(one, "hex"));
    }
    let seal = vectors.get("seal").unwrap();
    let by = seals::signer(str(seal, "sl")).unwrap();
    let words = crate::files::unhex(str(seal, "bytes"));
    assert!(hold(seals::check(str(seal, "sl"), &by, words.clone()).map(|it| vec![it])));
    assert_eq!(seals::check(str(seal, "sl"), &id(1), words), None);

    assert_eq!(seals::delete_words(ROOM, "a", &"x".repeat(0x10000)), None);
    assert_eq!(seals::vote_words(ROOM, "a", "p", 5, &[0; 256]), None);
    assert_eq!((seals::vote_words(ROOM, "a", "p", 5, &[256]), seals::vote_words(ROOM, "a", "p", -1, &[])), (None, None));
    for none in ["", "x", &seals::pack(&[4; 33], &[1; 64]), &seals::pack(&key(0), &[1; 63]), &format!("{} ", seals::pack(&key(0), &[1; 64]))] {
        assert_eq!(seals::signer(none), None, "{none}");
    }
}

#[test]
fn what_the_sdk_signs_holds_by_its_text() {
    for one in all("sdk") {
        let text = str(one, "text");
        let check = seals::sdk_check(text, read(text).map().unwrap(), ROOM, str(one, "from"));
        assert_eq!(check.map(|it| hold(Some(vec![it]))), one.get("holds").unwrap().bool(), "{text}");
    }
    let deletion = Packet { to: None, what: What::Delete { id: "m \"1\" é 😀".into(), seal: Some("s".into()) } }.write();
    let fields = seals::sdk_fields(&deletion, &key(0));
    let signature = sign(&own(0), &seals::sdk_words(ROOM, "del", &fields)).unwrap();
    let packet = seals::sdk_packet("del", fields, &signature);
    let check = |who| seals::sdk_check(&Json::Map(packet.clone()).to_string(), &packet, ROOM, &id(who));
    assert!(hold(Some(vec![check(0).unwrap()])));
    assert_eq!(check(1), None);
}

#[test]
fn many_signatures_are_checked_and_the_newest_answers_kept() {
    let signed = |n: usize| {
        let message = n.to_be_bytes().to_vec();
        Check { by: key(0).try_into().unwrap(), signature: sign(&own(0), &message).unwrap().try_into().unwrap(), message }
    };
    let (good, mut bad) = (signed(1), signed(2));
    bad.message.push(0);
    let mut known = Known::default();
    assert_eq!(known.check(&[good.clone(), bad.clone(), good.clone()]), [true, false, true]);
    assert_eq!(known.answers.len(), 2);
    // An answer is only for the same three together.
    assert_eq!(known.check(&[Check { by: key(1).try_into().unwrap(), ..good.clone() }]), [false]);
    // Of one valid signature there are two forms, and either is taken.
    assert_eq!(known.check(&[Check { signature: other_form(good.signature), ..good.clone() }]), [true]);

    // More than are kept, none of them any signature: each is answered, the first too.
    let filler = |n: u32| Check { by: [0; 33], message: n.to_be_bytes().into(), signature: [0; 64] };
    let lot: Vec<_> = [good.clone(), bad].into_iter().chain((0..5000).map(filler)).chain([good]).collect();
    let answers = known.check(&lot);
    assert_eq!(answers.len(), 5003);
    assert_eq!(answers.iter().enumerate().filter(|it| *it.1).map(|it| it.0).collect::<Vec<_>>(), [0, 5002]);
    assert_eq!(known.answers.len(), 4096);
}

/// The other s that a signature holds with: the curve's order without it.
fn other_form(mut signature: [u8; 64]) -> [u8; 64] {
    let order = crate::files::unhex("ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551").unwrap();
    let mut borrow = 0;
    for i in (0..32).rev() {
        let left = i16::from(order[i]) - i16::from(signature[32 + i]) - borrow;
        borrow = i16::from(left < 0);
        signature[32 + i] = (left & 255) as u8;
    }
    signature
}

#[test]
fn polls_are_counted_as_ever() {
    // Two devices of one person: their ids are the same but for the last letter.
    let person_of = |id: &str| id[..id.len().max(1) - 1].to_string();
    for one in all("polls") {
        let options: Vec<_> = (0..int(one, "options")).map(|i| format!("o{i}")).collect();
        let poll = Poll { options, multi: is(one, "multi"), shown: false, gathering: None };
        let vote = |it: &Json| {
            let [id, choices, at] = it.list().unwrap() else { panic!() };
            (id.str().unwrap().to_string(), Vote { choices: choices.list().unwrap().iter().filter_map(Json::int).collect(), at: at.int().unwrap() })
        };
        let votes: Vec<_> = one.get("votes").unwrap().list().unwrap().iter().map(vote).collect();
        let got = poll.tally(votes.iter().map(|(id, vote)| (&**id, vote)), person_of, str(one, "me"));
        assert_eq!(Json::from(got.people.iter().map(|it| it.len() as i64).collect::<Vec<_>>()), *one.get("counts").unwrap());
        assert_eq!(got.voters as i64, int(one, "voters"));
        assert_eq!(Json::from(got.mine.iter().map(|it| *it as i64).collect::<Vec<_>>()), *one.get("mine").unwrap());
        assert_eq!(Json::from(got.people), *one.get("people").unwrap());
    }
    // Nobody is asked for more than ten answers.
    for one in all("asked").iter().filter(|it| it.get("options").unwrap().list().unwrap().len() <= polls::MOST) {
        let got = Poll::read(&json!({"o": one.get("options").unwrap().clone()}), false).map(|it| Json::from(it.options).to_string());
        assert_eq!(got, one.get("is").filter(|it| !it.is_null()).map(|it| mended(it).to_string()));
    }
    for one in all("gatherings") {
        let ask = json!({"o": one.get("options").unwrap().clone(), "m": i64::from(is(one, "multi")), "g": one.get("g").unwrap().clone()});
        let got = Poll::read(&ask, false).unwrap().gathering_at(int(one, "posted"));
        assert_eq!(got.is_some(), is(one, "is"), "{one}");
    }
}

#[test]
fn rosters_say_who_may_do_what_as_ever() {
    let ids: Vec<_> = (0..5).map(id).collect();
    let bits = |all: Vec<bool>| all.iter().map(|it| if *it { '1' } else { '0' }).collect::<String>();
    let owner = hex(&key(0));
    for one in all("rosters") {
        let got = Roster::read(&read(str(one, "in")));
        let out = one.get("out").unwrap();
        let same = |it: &Roster| Json::Map(it.write()).to_string();
        let expected = if out.is_null() { None } else { Some(out.text().map_or_else(|| str(one, "in").to_string(), Into::into)) };
        assert_eq!(got.as_ref().map(same), expected);
        let Some(got) = got else { continue };
        assert_eq!(hex(&sha256(&got.words_to_sign())), str(one, "signed"));
        assert_eq!(got.trusted(&owner), is(one, "trusted"), "{one}");
        assert!(!got.trusted(&hex(&key(2))) && !got.trusted(""));
        // The Dart had no answer where a grant or a key was no hex.
        let Some(roles) = one.get("roles").and_then(Json::list) else { continue };
        let named: Vec<_> = ids.iter().map(|it| &*got.role_of(it).id).collect();
        assert_eq!(Json::from(named), roles.to_vec().into());
        for (i, id) in ids.iter().enumerate() {
            assert_eq!(bits(PERMS.iter().map(|it| got.can(id, it.0)).collect()), one.get("can").unwrap().list().unwrap()[i].str().unwrap(), "{one}");
            assert_eq!(bits(ids.iter().map(|it| got.outranks(id, it)).collect()), one.get("outranks").unwrap().list().unwrap()[i].str().unwrap());
        }
        assert_eq!(bits(ids.iter().map(|it| got.can_manage(it)).collect()), str(one, "manage"));
    }
}

fn signed(mut roster: Roster, who: usize) -> Roster {
    roster.signature = Some(hex(&sign(&own(who), &roster.words_to_sign()).unwrap()));
    roster
}
/// A roster of the owner's in which `admin` is one.
fn with_admin() -> Roster {
    let first = Roster::first(&hex(&key(0)), false);
    assert!(!first.can_manage(&id(1)));
    let next = first.next(&key(0), |it| {
        it.grants.insert(id(1), hex(&sign(&own(0), &first.grant_to_sign(&id(1))).unwrap()));
        it.assigned.insert(id(1), ADMIN.into());
    });
    signed(next, 0)
}

#[test]
fn only_the_owner_makes_an_admin() {
    let owner = hex(&key(0));
    let roster = with_admin();
    assert!(roster.trusted(&owner) && roster.can_manage(&id(1)));
    // An admin signs the next one, and gives out what is below them.
    let next = |who, change: &dyn Fn(&mut Roster)| signed(roster.next(&key(who), change), who);
    let moderated = next(1, &|it| drop(it.assigned.insert(id(2), "moderator".into())));
    assert!(moderated.trusted(&owner) && moderated.version == 2 && moderated.can(&id(2), Perm::MuteOthers));
    // Not another admin, by nobody's word or their own, nor the owner's end.
    assert!(!next(1, &|it| drop(it.assigned.insert(id(2), ADMIN.into()))).trusted(&owner));
    let grant = hex(&sign(&own(1), &roster.grant_to_sign(&id(2))).unwrap());
    let own_word = |it: &mut Roster| {
        it.assigned.insert(id(2), ADMIN.into());
        it.grants.insert(id(2), grant.clone());
    };
    assert!(!next(1, &own_word).trusted(&owner) && !next(1, &own_word).can_manage(&id(2)));
    assert!(
        !next(1, &|it| {
            it.banned.insert(id(0));
        })
        .trusted(&owner)
            && !next(1, &|it| {
                it.muted.insert(id(0));
            })
            .trusted(&owner)
    );
    assert!(!next(1, &|it| it.newcomer = ADMIN.into()).trusted(&owner) && !next(1, &|it| it.newcomer = "none".into()).trusted(&owner));
    assert!(!next(2, &|_| {}).trusted(&owner));
    // A stage's audience writes and listens.
    let stage = next(0, &|it| {
        it.roles.push(Role::listener());
        it.newcomer = LISTENER.into();
    });
    assert!(stage.trusted(&owner) && stage.can(&id(4), Perm::Chat) && !stage.can(&id(4), Perm::Speak));
    assert_eq!(stage.ranked().iter().map(|it| it.rank).collect::<Vec<_>>(), [30, 20, 10, 5]);
}

#[test]
fn what_a_later_version_wrote_on_a_role_is_kept() {
    let text = concat!(
        r##"{"o":"","v":1,"roles":[{"icon":"star","id":"dj","n":"DJ","p":["speak","chat","spin"],"r":12,"c":"#a0b1c2"}],"##,
        r#""a":{},"g":{},"b":[],"m":[],"n":"dj","by":null,"k":null,"s":null}"#
    );
    let roster = Roster::read(&read(text)).unwrap();
    assert_eq!(Json::Map(roster.write()).to_string(), text);
    let first = Role::first(true);
    assert_eq!(first.iter().map(|it| it.perms.len()).collect::<Vec<_>>(), [10, 9, 5]);
    assert_eq!((Perm::to_write(true), Perm::to_write(false)), (Perm::Comment, Perm::Chat));
}

#[test]
fn descriptions_and_pins_are_believed_as_ever() {
    let trusted = |it: &Notice, room: &str, roster: &Roster| roster.can_manage(&it.by) && it.is_signed(room);
    let roster = Roster::read(&read(str(&all("rosters")[3], "in"))).unwrap();
    for one in all("notes") {
        let kind = if str(one, "kind") == "pin" { Kind::Pin } else { Kind::About };
        let got = Notice::read(kind, &read(str(one, "in")));
        assert_eq!(got.as_ref().map(|it| Json::Map(it.write()).to_string()).as_deref(), one.get("out").unwrap().text().as_deref());
        assert_eq!(got.is_some_and(|it| trusted(&it, ROOM, &roster)), is(one, "trusted"), "{one}");
    }

    let roster = with_admin();
    let next = |words: &str, held: Option<&Notice>, who| {
        let mut it = Notice::next(Kind::About, words, held, &key(who)).unwrap();
        it.signature = hex(&sign(&own(who), &it.words_to_sign(ROOM)).unwrap());
        it
    };
    let (one, two) = (next(" one ", None, 0), next("two", None, 1));
    assert!(trusted(&one, ROOM, &roster) && trusted(&two, ROOM, &roster) && !trusted(&one, "other", &roster));
    assert!(!trusted(&next("three", None, 2), ROOM, &roster));
    assert_eq!((one.words.str(), one.version), (Some("one"), 1));
    // Of two at once every device keeps the same one.
    assert!(one.replaces(Some(&two)) != two.replaces(Some(&one)) && !one.replaces(Some(&one)));
    let three = next("three", Some(&one), 1);
    assert!(one.replaces(None) && three.replaces(Some(&one)) && three.replaces(Some(&two)) && !one.replaces(Some(&three)));
    assert_eq!(Notice::next(Kind::Pin, &"p".repeat(65), None, &key(0)), None);
}

#[test]
fn rosters_for_pages_are_believed_as_every_app_does() {
    let owner = hex(&key(0));
    let mut good = Vec::new();
    for one in all("webs") {
        let got = WebRoster::read(&read(str(one, "json")), &owner, ROOM);
        assert_eq!(got.is_some(), is(one, "read"), "{one}");
        let (Some(got), Some(replaces)) = (got, one.get("replaces")) else { continue };
        assert_eq!((got.epoch, got.version), (int(one, "epoch"), int(one, "version")));
        good.push((got, replaces.str().unwrap()));
    }
    for (one, replaces) in &good {
        let now: String = good.iter().map(|(held, _)| if one.replaces(Some(held)) { '1' } else { '0' }).collect();
        assert_eq!(now, *replaces);
        assert!(one.replaces(None));
    }
    let vectors = read(include_str!("../../vectors/web_roster_vectors.json"));
    let (owner, room) = (str(&vectors, "owner"), str(&vectors, "room"));
    for one in vectors.get("rosters").unwrap().list().unwrap() {
        let json = one.get("json").unwrap();
        assert!(WebRoster::read(json, owner, room).is_some());
        assert!(WebRoster::read(json, owner, ROOM).is_none() && WebRoster::read(json, &hex(&key(0)), room).is_none());
    }
}

#[test]
fn a_circle_says_who_runs_its_open_space() {
    let owner = hex(&key(0));
    let set = |all: &[usize]| all.iter().map(|it| id(*it)).collect::<BTreeSet<_>>();
    let (admins, moderators, removed, none) = (set(&[1, 3]), set(&[1, 2]), set(&[4]), set(&[]));
    let named = Named { admins: &admins, moderators: &moderators, removed: &removed };
    let whole = |mut draft: Draft, who: usize| {
        let signature = sign(&own(who), &draft.words_to_sign(&key(who))).unwrap();
        WebRoster::read(&draft.signed(&signature), &owner, ROOM)
    };
    let by_owner = |held: Option<&WebRoster>, named, grants: usize| {
        let draft = Draft::by_owner(&owner, ROOM, held, named, &Role::first(false));
        let words = draft.owner_words();
        assert_eq!(words.len(), 1 + grants);
        let signatures: Vec<_> = words.iter().map(|it| sign(&own(0), it).unwrap()).collect();
        whole(draft.granted(&signatures), 0).unwrap()
    };
    // Signing is the same each time, so this is the one that was recorded, to the letter.
    let first = by_owner(None, named, 2);
    assert_eq!(Json::Map(first.json.clone()).to_string(), str(&all("webs")[0], "json"));
    assert!(first.says(named) && !first.says(Named { removed: &none, ..named }) && !first.says(Named { admins: &none, ..named }));

    let away = set(&[3, 4]);
    let banned = whole(Draft::by_admin(&id(1), &first, &away).unwrap(), 1).unwrap();
    assert_eq!(Json::Map(banned.json.clone()).to_string(), str(&all("webs")[1], "json"));
    assert!(banned.replaces(Some(&first)) && !first.replaces(Some(&banned)));
    assert!(Draft::by_admin(&id(2), &first, &away).is_none() && Draft::by_admin(&id(1), &first, &set(&[1])).is_none());
    // An admin who was put out signs nothing more.
    assert!(!banned.manages(&id(3)) && whole(Draft::by_admin(&id(3), &first, &none).unwrap(), 3).is_some_and(|it| !it.replaces(Some(&banned))));

    // Whoever was an admin keeps the grant they have.
    let next = by_owner(Some(&banned), Named { admins: &set(&[1, 3]), moderators: &none, removed: &none }, 1);
    assert_eq!((next.epoch, next.version), (2, 3));
    assert!(next.replaces(Some(&banned)));
}

#[test]
fn packets_are_said_as_ever() {
    let mut seen = BTreeSet::new();
    for one in all("said") {
        let (text, from) = (str(one, "text"), str(one, "from"));
        let json = read(text);
        let packet = Packet::read(&json, from).unwrap();
        seen.insert(packet.what.kind().to_string());
        let room = str(&DART, "chat");
        let checks = packet.what.checks(&json, room, from, |a, b| a == b).unwrap();
        assert_eq!(checks.is_empty(), json.get("sl").is_none(), "{text}");
        assert!(hold(Some(checks)), "{text}");
        assert!(packet.what.checks(&json, "elsewhere", from, |a, b| a == b).is_none_or(|it| it.is_empty() || !hold(Some(it))));
        let mut out = packet.write();
        if let Some(signature) = json.get("sg") {
            // Said so that a page can check it.
            assert!(hold(Some(vec![seals::sdk_check(text, json.map().unwrap(), room, from).unwrap()])));
            let signature = crate::files::unhex(signature.str().unwrap()).unwrap();
            out = seals::sdk_packet("del", seals::sdk_fields(&out, &key(3)), &signature);
        }
        assert_eq!(Json::Map(out).to_string(), text);
    }
    assert_eq!(seen.len(), 19, "{seen:?}");
}

/// Each kind there is, with all it can have.
const PACKETS: [&str; 31] = [
    r#"{"t":"typing","on":true}"#,
    r##"{"t":"hi","to":"me","n":"Ann","u":"ann","a":true,"g":true,"pv":"s","q":true,"st":"here","ph":"ab","ga":{"n":"Go"},"cx":{"a":1.0},"cb":{"i":"g","n":"Garden","h":"rose"}}"##,
    r#"{"t":"pic?","to":"me"}"#,
    r#"{"t":"pic","to":"me","p":"aa","pp":"bb"}"#,
    r#"{"t":"sms?","to":"me","k":"key"}"#,
    r#"{"t":"sms#","to":"me","k":"key","s":[1,2]}"#,
    r#"{"t":"msg","id":"m","x":"Hello","at":5,"n":"Ann","im":{"k":1}}"#,
    r#"{"t":"vote","p":"m","c":[0,2],"at":5,"sl":"s"}"#,
    r#"{"t":"votes","to":"me","v":{"m":{"a":[[1],5]}},"vs":{}}"#,
    r#"{"t":"react","id":"m","e":"👍","on":false,"at":5,"sl":"s"}"#,
    r#"{"t":"reacts","to":"me","r":{"m":{"a":{"👍":[1,5]}}},"rs":{}}"#,
    r#"{"t":"tip","id":"m","tip":"abababababababababababababababab","n":25,"at":5}"#,
    r#"{"t":"edit","id":"m","x":"Hello @Ann","mn":[[6,4,"ann"]],"ed":6,"sl":"s"}"#,
    r#"{"t":"del","id":"m","sl":"s"}"#,
    r#"{"t":"dels","to":"me","d":[{"id":"m","by":"a","sl":"s"}]}"#,
    r#"{"t":"sync?","since":5,"from":1,"have":["a","b"],"v":1,"av":2,"pv":3,"amv":4,"ame":5,"e":6}"#,
    r#"{"t":"hist","to":"me","m":[{"id":"m","x":"Hello","at":5,"n":"Ann","f":"a","later":1.0,"pu":1,"mb":1}]}"#,
    r#"{"t":"roster","r":{"o":"","v":1}}"#,
    r#"{"t":"about","a":{"d":"For cats","v":1,"by":"a","k":"b","s":"c"}}"#,
    r#"{"t":"pin","p":{"m":"m","v":1,"by":"a","k":"b","s":"c"}}"#,
    r#"{"t":"mute","who":"a","on":true}"#,
    r#"{"t":"kick","to":"me"}"#,
    r#"{"t":"automod","a":{"v":1}}"#,
    r#"{"t":"amok","a":{"id":"m"}}"#,
    r#"{"t":"amoks","to":"me","a":[{"id":"m"}]}"#,
    r#"{"t":"agrev","r":{"a":"b"}}"#,
    r#"{"t":"agrevs","to":"me","r":[{"a":"b"}]}"#,
    r#"{"t":"blend","r":{"v":1}}"#,
    r#"{"t":"blend?","v":1}"#,
    r#"{"t":"blend-hi","i":"g","b":"h"}"#,
    r#"{"t":"blend-bye","i":"g","b":"h"}"#,
];

#[test]
fn every_kind_of_packet_is_read_and_written() {
    let mut kinds = BTreeSet::new();
    for text in PACKETS {
        let packet = Packet::read(&read(text), "a").unwrap_or_else(|| panic!("{text}"));
        kinds.insert(packet.what.kind().to_string());
        assert_eq!(Json::Map(packet.write()).to_string(), text);
    }
    assert_eq!(kinds.len(), 31);
    for none in [
        r#"{"t":"other"}"#,
        r#"{"t":5}"#,
        "{}",
        "[]",
        "5",
        r#"{"t":"msg"}"#,
        r#"{"t":"mute","on":true}"#,
        r#"{"t":"hist"}"#,
        r#"{"t":"dels","d":{}}"#,
    ] {
        assert_eq!(Packet::read(&read(none), "a"), None, "{none}");
    }
}

#[test]
fn packets_are_heard_as_ever() {
    let what = |text: &Json| Packet::read(&read(&text.text().unwrap()), &id(1)).map(|it| it.what);
    for one in all("heard") {
        let got = what(one.get("text").unwrap());
        let (kind, expected) = one.map().unwrap().0.iter().find(|it| it.0 != "text").unwrap();
        if let Some(What::Hi(hi)) = &got {
            let is = json!({
                "name": &*hi.name, "username": hi.username.as_deref().map_or(Json::Null, Into::into), "call": hi.in_call, "guest": hi.guest,
                "music": &*hi.music, "camera": hi.camera, "screen": hi.screen, "status": &*hi.status, "picture": &*hi.picture,
            });
            assert_eq!(is, mended(expected));
            continue;
        }
        let is = match &got {
            None => Json::Null,
            Some(What::Edit { text, mentions, at, .. }) => {
                json!({"text": &**text, "mentions": mentions.iter().map(Mention::write).collect::<Vec<_>>(), "at": *at})
            }
            Some(What::Vote { vote, .. }) => json!([vote.choices.clone(), vote.at]),
            Some(What::React { emoji, on, at, .. }) => Map(vec![(emoji.clone(), json!([i64::from(*on), *at]))]).into(),
            Some(What::Tip { tip, amount, .. }) => json!([&**tip, *amount]),
            _ => panic!("{kind}"),
        };
        assert_eq!(is, *expected, "{one}");
    }
}

#[test]
fn what_someone_lacks_is_found_as_ever() {
    let lacks = |ask: &Ask, name: &str, all: i64| -> Vec<_> {
        let lacks = ask.lacks();
        (0..all).filter(|i| lacks(&format!("{name}{i}"), i * 10)).collect()
    };
    for one in all("asks") {
        let Some(What::Ask(ask)) = Packet::read(&read(str(one, "text")), "a").map(|it| it.what) else { panic!() };
        assert_eq!(Json::from(lacks(&ask, "id", 8)), *one.get("short").unwrap(), "{one}");
        assert_eq!(lacks(&ask, "message-number-", 12).len() as i64, int(one, "long"), "{one}");
    }
    assert_eq!(Ask::mark("0123456789abcdef"), "0123456789ab");
}

#[test]
fn a_seal_holds_for_its_writer_its_room_and_its_words() {
    let same = |a: &str, b: &str| a == b;
    let mut message = message(r#"{"id":"m","x":"Hello @Ann","at":5,"n":"Mira","mn":[[6,4,"ann"]],"th":"p"}"#);
    let what = |it: &Message| What::Message(it.clone().into(), None);
    message.seal = Some(sealed(0, what(&message).words_to_sign(ROOM, &id(0))));
    let holds = |it: &Message, room| hold(it.checks(&it.write().into(), room, same));
    assert!(holds(&message, ROOM) && !holds(&message, "elsewhere"));
    assert!(!holds(&Message { text: "Hello @Bob".into(), ..message.clone() }, ROOM));
    assert!(!holds(&Message { at: 6, ..message.clone() }, ROOM) && !holds(&Message { thread: None, ..message.clone() }, ROOM));
    assert!(!holds(&Message { from: id(1), ..message.clone() }, ROOM));
    assert_eq!(message.unsealed().checks(&message.unsealed().write().into(), ROOM, same), Some(Vec::new()));
    // A seal that is there and is none is nobody's word.
    let mut said = message.write();
    said.set("sl", 5);
    assert_eq!(Message::read(&said.clone().into(), &id(0)).unwrap().checks(&said.into(), ROOM, same), None);

    // Edited, it has two: its writer's over what it said first, and the editor's over what it says now.
    let words = What::Edit { id: "m".into(), text: "Bye".into(), mentions: Vec::new(), at: 9, seal: None }.words_to_sign(ROOM, &id(0));
    let edited = message.edit("Bye", Vec::new(), 9, Some(sealed(0, words.clone())), None);
    assert!(edited.can_be_handed_on() && holds(&edited, ROOM));
    assert_eq!(Message::read_stored(&edited.stored().into()).as_ref(), Some(&edited));
    assert_eq!(What::Message(edited.clone().into(), None).words_to_sign(ROOM, &id(0)), None);
    assert!(!holds(&Message { text: "By".into(), ..edited.clone() }, ROOM) && !holds(&Message { edited: Some(10), ..edited.clone() }, ROOM));
    assert!(!holds(&Message { edited: None, ..edited.clone() }, ROOM) && !holds(&Message { sealed_words: None, ..edited.clone() }, ROOM));
    // By another of the writer's devices, and by nobody else's.
    let theirs = What::Edit { id: "m".into(), text: "Bye".into(), mentions: Vec::new(), at: 9, seal: None }.words_to_sign(ROOM, &id(1));
    let elsewhere = Message { edit_seal: Some(sealed(1, theirs)), ..edited.clone() };
    assert!(!holds(&elsewhere, ROOM) && hold(elsewhere.checks(&elsewhere.write().into(), ROOM, |_, _| true)));
    // Edited again, the first words are still those the writer sealed; with no seal there is nothing to keep of them.
    assert_eq!(edited.edit("Hi", Vec::new(), 12, None, None).sealed_words, edited.sealed_words);
    assert_eq!(message.unsealed().edit("Hi", Vec::new(), 12, None, None).sealed_words, None);
    assert_eq!(message.edit("Hi", Vec::new(), 12, None, Some("first".into())).sealed_words.as_deref(), Some("first"));
}

#[test]
fn a_message_changed_for_showing_is_not_handed_on() {
    let whole =
        message(r#"{"id":"m","x":"Hi","at":5,"n":"Mira","ed":6,"sl":"a","sh":"b","se":"c","rp":{"id":"q","x":"What?"},"pn":{"p":"x","k":"y"}}"#);
    assert!(whole.can_be_handed_on());
    let shown = whole.fit("Mirahew", None, None);
    assert_eq!((&shown.seal, &shown.sealed_words, &shown.edit_seal, shown.can_be_handed_on()), (&None, &None, &None, false));
    assert_eq!((&*shown.name, &shown.reply, &shown.note, &shown.text), ("Mirahew", &None, &None, &whole.text));
    assert_eq!(whole.unsealed(), Message { seal: None, sealed_words: None, edit_seal: None, ..whole.clone() });
}

#[test]
fn cards_are_read_as_the_sdk_reads_them() {
    let vectors = read(include_str!("../../vectors/embeds_v1.json"));
    for one in vectors.get("cases").unwrap().list().unwrap() {
        let got: Vec<_> = cards::read(one.get("em").unwrap()).iter().map(cards::Card::write).collect();
        assert_eq!(Json::from(got), *one.get("read").unwrap());
    }
    let link = |letters: usize| cards::read(&json!([json!({"u": "https://".to_string() + &"é".repeat(letters)})])).len();
    assert_eq!((link(0), link(1), link(1016), link(1017)), (0, 1, 1, 0));
    for one in vectors.get("messages").unwrap().list().unwrap() {
        let json = one.get("json").unwrap();
        let got = Message::read(json, &id(0)).unwrap();
        assert_eq!((&*got.text, Json::from(got.write()).to_string()), (str(one, "text"), json.to_string()));
    }
}

#[test]
fn a_field_that_does_not_hold_is_left_out() {
    let plain = Message { id: "m".into(), from: id(0), name: "Mira".into(), text: "Hi".into(), at: 5, ..Message::default() };
    let with = |key: &str, one: &str| {
        let mut said = plain.write();
        said.set(key, read(one));
        Message::read(&said.into(), &id(0))
    };
    for key in ["a", "st", "vo", "wf", "mn", "pl", "pw", "pn", "ed", "rp", "th", "cb", "pr", "em", "ag", "sl", "sh", "se", "later"] {
        for one in ["[[]]", "true", "0.5"] {
            assert_eq!(with(key, one).as_ref(), Some(&plain), "{key} {one}");
        }
    }
    for (key, one) in [("id", "5"), ("x", "5"), ("x", r#"" ""#), ("at", "5.0")] {
        assert_eq!(with(key, one), None, "{key}");
    }
    assert_eq!(with("th", r#""m""#).as_ref(), Some(&plain));
}

#[test]
fn a_file_that_does_not_hold_is_none() {
    let said = |changes: &[(&str, Json)]| {
        let mut said = json!({"id": "ab".repeat(16), "n": "a.PNG", "z": 9, "k": "A".repeat(43) + "=", "p": "AAAAAAAAAAA="});
        let Json::Map(all) = &mut said else { panic!() };
        changes.iter().for_each(|(key, one)| all.set(key, one.clone()));
        File::read(&said)
    };
    let good = said(&[]).unwrap();
    assert_eq!((&*good.mime, good.chunk, good.width, &good.thumb), ("image/png", 1 << 18, 0, &None));
    assert_eq!(File::read(&good.write()), Some(good));
    let none = [
        ("id", Json::from("AB".repeat(16))),
        ("n", Json::from(5)),
        ("z", Json::from(-1)),
        ("z", Json::from((1i64 << 40) + 1)),
        ("k", Json::from("AAAA")),
        ("p", Json::from("x")),
        ("c", Json::from(2048)),
        ("c", Json::from(5000)),
        ("c", Json::from(8 << 20)),
        ("h", Json::from("AA".repeat(32))),
        ("th", Json::from("not base64")),
        ("w", Json::from("wide")),
        ("at", Json::from("now")),
    ];
    for one in none {
        assert_eq!(said(std::slice::from_ref(&one)), None, "{one:?}");
    }
    let file = |key, one: Json| said(&[(key, one)]).unwrap();
    assert_eq!((file("z", Json::from(9.7)).size, file("c", Json::from(4096)).chunk, file("c", Json::from(4 << 20)).chunk), (9, 4096, 4 << 20));
    assert_eq!((file("w", Json::from(16384)).width, file("w", Json::from(16385)).width, file("ht", Json::from(-1)).height), (16384, 0, 0));
    let thumb = |bytes: usize| file("th", crate::text::base64::encode(&vec![0; bytes]).into()).thumb.map(|it| it.len());
    assert_eq!((thumb(18 * 1024), thumb(18 * 1024 + 1)), (Some(18 * 1024), None));
}

#[test]
fn a_roster_for_pages_has_to_be_right_and_not_only_signed() {
    let owner = hex(&key(0));
    let whole = read(str(&all("webs")[0], "json"));
    let said = |changes: &[(&str, Json)], who: usize| {
        let mut json = whole.map().unwrap().clone();
        json.remove("s");
        changes.iter().for_each(|(key, one)| json.set(key, one.clone()));
        json.set("by", id(who));
        json.set("k", hex(&key(who)));
        let signature = sign(&own(who), format!("ghost-hangout roster v2|{}", Json::Map(json.clone())).as_bytes()).unwrap();
        json.set("s", hex(&signature));
        WebRoster::read(&json.into(), &owner, ROOM)
    };
    let (assigned, two) = (|all: &[(usize, &str)]| Json::Map(Map(all.iter().map(|it| (id(it.0), it.1.into())).collect())), ("v", Json::Int(2)));
    let good = said(std::slice::from_ref(&two), 1).unwrap();
    assert!(said(std::slice::from_ref(&two), 0).is_some());
    assert!(said(std::slice::from_ref(&two), 2).is_none() && said(std::slice::from_ref(&two), 4).is_none());
    assert!(said(&[("a", assigned(&[(1, "admin"), (2, "admin")]))], 1).is_none());
    assert!(said(&[("b", json!([id(0)]))], 1).is_none() && said(&[("b", json!([id(1)]))], 1).is_none());
    assert!(said(&[("e", Json::from(2))], 1).is_none());
    // An admin who is one no more is not made one again by another's word, whatever the owner once signed.
    let less = said(&[two, ("a", assigned(&[(1, "admin")]))], 0).unwrap();
    let again = said(&[("v", Json::from(3))], 1).unwrap();
    assert!(again.replaces(Some(&good)) && !again.replaces(Some(&less)));
    assert!(said(&[("v", Json::from(3))], 0).unwrap().replaces(Some(&less)));
}

#[test]
fn a_lot_is_as_full_as_a_packet_takes() {
    let of = |bytes: usize| Message { id: "m".into(), from: id(0), text: "w".repeat(bytes), ..Message::default() };
    let sizes = |bytes: usize| {
        let lots = message::lots(&[of(26_000), of(bytes)]);
        let packet = |lot: &Vec<Json>| Packet { to: Some(id(1)), what: What::History(lot.clone()) }.write();
        lots.iter().map(|it| Json::Map(packet(it)).to_string().len()).collect::<Vec<_>>()
    };
    let all: Vec<_> = (26_700..27_200).map(sizes).collect();
    assert!(all.iter().flatten().all(|it| *it <= WIRE_MOST) && all[0].len() == 1 && all[499].len() == 2);
    assert!(all.iter().any(|it| it[0] > WIRE_MOST - 80));
}

/// Bytes that are the same at every run.
pub struct Dice(pub u64);
impl Dice {
    pub fn below(&mut self, most: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % most
    }
}

/// Puts something else somewhere in it, or takes something away.
pub fn spoil(j: &mut Json, dice: &mut Dice) {
    let deeper = dice.below(4) > 0;
    match j {
        Json::Map(all) if deeper && !all.0.is_empty() => {
            let at = dice.below(all.0.len());
            match dice.below(12) {
                0 => drop(all.0.remove(at)),
                _ => spoil(&mut all.0[at].1, dice),
            }
        }
        Json::List(all) if deeper && !all.is_empty() => {
            let at = dice.below(all.len());
            match dice.below(12) {
                0 => drop(all.remove(at)),
                1 => *all = vec![all[at].clone(); 200],
                _ => spoil(&mut all[at], dice),
            }
        }
        Json::Text(text) if deeper => {
            let at = text.char_indices().map(|it| it.0).nth(dice.below(text.chars().count().max(1))).unwrap_or_default();
            text.insert_str(at, ["\u{202e}", "😀", " ", "\0", "@", "\n", "a", "0"][dice.below(8)]);
        }
        _ => {
            let odd = [
                "null",
                "true",
                "1",
                "0",
                "-1",
                "0.5",
                "1.0",
                "1e300",
                "9223372036854775807",
                "-9223372036854775808",
                "[]",
                "{}",
                "[[]]",
                r#""""#,
                r#"" ""#,
                r#""\ud83d""#,
                r#""\u0000""#,
                r#""admin""#,
                r#"{"id":{}}"#,
            ];
            *j = read(odd[dice.below(odd.len())]);
        }
    }
}

/// Anything may come from a room: what is read of it is read the same again, and nothing brings the reader down.
#[test]
fn whatever_is_said_is_read_or_passed_over() {
    let mut dice = Dice(20_261_226);
    let messages = all("messages").iter().map(|it| str(it, "in").replacen('{', r#"{"t":"msg","#, 1));
    let rosters = ["rosters", "webs"].iter().flat_map(|key| all(key)).map(|it| it.get("in").or(it.get("json")).unwrap());
    let rosters = rosters.map(|it| format!(r#"{{"t":"roster","r":{}}}"#, it.str().unwrap()));
    let said: Vec<_> = messages.chain(rosters).chain(PACKETS.map(Into::into)).filter(|it| it.len() < 4000).map(|it| read(&it)).collect();
    let (mut whole, owner) = (0, hex(&key(0)));
    for _ in 0..ROUNDS {
        let mut json = said[dice.below(said.len())].clone();
        for _ in 0..=dice.below(3) {
            spoil(&mut json, &mut dice);
        }
        let Some(packet) = Packet::read(&json, &id(0)) else { continue };
        whole += 1;
        // Words that were cut short after a gap lose it as they are read again.
        let again = Packet::read(&packet.write().into(), &id(0)).unwrap();
        assert!(again == packet || matches!(&packet.what, What::Message(it, _) if it.text.ends_with(' ')), "{json}");
        packet.what.checks(&json, ROOM, &id(0), |_, _| true);
        packet.what.words_to_sign(ROOM, &id(0));
        match &packet.what {
            What::Message(it, _) => {
                assert!(!it.summary().is_empty());
                it.automod_text();
                assert!(Json::from(it.clone().fitted().write()).to_string().len() <= WIRE_MOST);
            }
            What::Roster(it) => {
                WebRoster::read(it, &owner, ROOM);
                if let Some(it) = Roster::read(it) {
                    it.trusted(&owner);
                    assert!(it.can(&id(0), Perm::Speak) || !it.is_owner(&id(0)));
                }
            }
            _ => {}
        }
    }
    assert!(whole > ROUNDS / 5, "{whole}");
}
const ROUNDS: usize = 3000;
