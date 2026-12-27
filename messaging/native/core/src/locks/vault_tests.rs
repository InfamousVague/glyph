//! What the vault did when it was recorded, replayed (`vectors/vault_v1.json`), and each rule by itself.
use super::items::{Act, Grant, Handed, Item, Items, new_id, new_password, read_card};
use super::tests::{bytes, recorded, row};
use super::vault::*;
use crate::crypto::tests::fix;
use crate::crypto::{BOUND, derive, new_key, p256::conversation_key, public_key, seal, sha256, unseal};
use crate::files::hex;
use crate::json;
use crate::json::Json;
use crate::text::base64;
use std::collections::BTreeSet;
use std::sync::LazyLock;

static FILE: LazyLock<Json> = LazyLock::new(|| recorded(include_str!("../../vectors/vault_v1.json")));

const NOW: i64 = 1_797_000_000_000;
const ME: &str = "00112233445566778899aabbccddeeff";
const MAYA: &str = "ffeeddccbbaa99887766554433221100";
const BEN: &str = "0123456789abcdef0123456789abcdef";

fn rows(it: &Json, what: &str) -> Vec<Json> {
    row(it.get(what).unwrap()).to_vec()
}
fn word<'a>(it: &'a Json, key: &str) -> &'a str {
    it.get_str(key).unwrap_or_else(|| panic!("{key} of {it}"))
}
fn yes(it: &Json, key: &str) -> bool {
    it.get(key) == Some(&true.into())
}
fn number(it: &Json, key: &str) -> i64 {
    it.get(key).unwrap().int().unwrap()
}

fn item(id: &str, title: &str, collection: Option<&str>) -> Item {
    let text = |it: &str| it.to_owned();
    Item { id: text(id), title: text(title), kind: text("login"), user: text("maya"), value: text("hunter2"), collection: collection.map(text) }
}

/// A device: its key store and its two files, and what its vault sent and said since that was last asked.
#[derive(Default)]
struct Device {
    account: String,
    record: Option<String>,
    files: [Option<Vec<u8>>; 2],
    vault: Option<Vault>,
    sent: Vec<(String, Json)>,
    done: Vec<(u64, bool, Option<Grant>)>,
    shut: Option<Why>,
    shown: usize,
}

impl Device {
    fn new(account: &str, friends: &[&str]) -> Self {
        let mut it = Self { account: account.into(), ..Self::default() };
        assert!(it.open(NOW));
        it.speak_with(friends);
        it
    }
    fn open(&mut self, now: i64) -> bool {
        let slot = self.record.as_deref().map(|it| read_record(it).map_or(9, |(slot, _)| slot));
        let file = match slot {
            Some(slot) => self.files.get(usize::from(slot)).cloned().flatten(),
            None => self.files.iter().flatten().next().cloned(),
        };
        self.vault = Vault::open(&self.account, self.record.as_deref(), file.as_deref(), now);
        self.vault.is_some()
    }
    fn speak_with(&mut self, friends: &[&str]) {
        self.vault().speak_with(friends.iter().map(|it| (*it).into()).collect());
        self.work(NOW);
    }
    fn vault(&mut self) -> &mut Vault {
        self.vault.as_mut().unwrap()
    }
    fn work(&mut self, now: i64) {
        loop {
            let todo = self.vault().todo();
            if todo.is_empty() {
                return;
            }
            for one in todo {
                match one {
                    Do::Save { slot, sealed, record } => {
                        self.files[usize::from(slot)] = Some(sealed);
                        self.record = Some(record.to_string());
                        self.vault().saved(Saved { went: true, there: Some(Some(&record)) }, now);
                    }
                    other => self.note(other),
                }
            }
        }
    }
    fn note(&mut self, one: Do) {
        match one {
            Do::Save { .. } => panic!("not here"),
            Do::Delete(slot) => self.files[usize::from(slot)] = None,
            Do::Send { to, body } => self.sent.push((to, body)),
            Do::Done { number, went, made } => self.done.push((number, went, made)),
            Do::Shown => self.shown += 1,
            Do::Shut(why) => self.shut = Some(why),
        }
    }
    fn act(&mut self, act: Act, now: i64) -> (bool, Option<Grant>) {
        let number = self.vault().act(act, now);
        self.work(now);
        let (had, went, made) = self.done.pop().unwrap();
        assert_eq!(had, number);
        (went, made)
    }
    fn share(&mut self, target: &str, friend: &str, collection: bool, once: bool) -> Grant {
        let (friend, target) = (friend.into(), target.into());
        self.act(Act::Share { target, friend, lasts: 0, collection, once }, NOW).1.unwrap()
    }
    fn hear(&mut self, from: &str, packet: &Json, now: i64) -> Option<Json> {
        self.vault().heard(from, packet, now);
        self.work(now);
        self.sent.pop().map(|(to, body)| {
            assert_eq!(to, from);
            body
        })
    }
    fn text(&self) -> String {
        let (slot, key) = read_record(self.record.as_ref().unwrap()).unwrap();
        let file = self.files[usize::from(slot)].as_ref().unwrap();
        String::from_utf8(unseal(&derive(&key, &name(&self.account)), BOUND, file).unwrap()).unwrap()
    }
}

#[test]
fn it_is_kept_byte_for_byte() {
    for day in rows(&FILE, "days") {
        let mut me = Device::new(word(&day, "account"), &[]);
        for step in rows(&day, "steps") {
            let op = row(step.get("op").unwrap());
            let word = |at: usize| op[at].str().unwrap().to_owned();
            // Collection requests now reserve their ID when built, before they enter the queue.
            if let Some(random) = step.get("random") {
                fix(&bytes(random));
            }
            let act = match op[0].str().unwrap() {
                "again" => {
                    let now = me.vault().wake().unwrap();
                    assert!(me.open(now));
                    continue;
                }
                "ends" => {
                    let items: Vec<_> = me.vault().items().all().unwrap().iter().map(written).collect();
                    assert_eq!(Json::from(items), *step.get("items").unwrap());
                    let grants: Vec<_> = me.vault().items().grants().map(|it| it.id).collect();
                    assert_eq!(grants, rows(&step, "grants").iter().map(|it| it.get_str("id").unwrap().to_owned()).collect::<Vec<_>>());
                    continue;
                }
                "collect" => collect(word(1)),
                "save" => Act::Save(read(&op[1])),
                "delete" => Act::Delete(word(1)),
                "revoke" => Act::Revoke(word(1)),
                _ => Act::Share {
                    target: word(1),
                    friend: word(2),
                    lasts: op[3].int().unwrap(),
                    collection: op[4] == true.into(),
                    once: op[5] == true.into(),
                },
            };
            // Everyone of the shares is spoken with, to see who is told.
            let friends: BTreeSet<_> = me.vault().items().grants().map(|it| it.friend).collect();
            me.vault().speak_with(friends);
            let had = me.record.clone();
            let (went, _) = me.act(act, number(&step, "now"));
            assert_eq!(went, yes(&step, "went"), "{step}");
            if went {
                let (slot, _) = read_record(me.record.as_ref().unwrap()).unwrap();
                let file = me.files[usize::from(slot)].as_ref().unwrap();
                assert_eq!((i64::from(slot), hex(&sha256(file)).as_str()), (number(&step, "slot"), step.get_str("sha").unwrap()), "{step}");
            } else {
                assert_eq!(had, me.record);
            }
            let told: Vec<Json> = me.sent.drain(..).map(|(_, body)| body.get("grant").unwrap().clone()).collect();
            assert_eq!(told, step.get("tell").map_or(vec![], |it| row(it).to_vec()), "{step}");
        }
        assert_eq!((me.record.as_deref(), me.text().as_str()), (day.get_str("record"), word(&day, "text")));
    }
}

fn read(it: &Json) -> Item {
    let of = |key| it.get_str(key).unwrap().to_owned();
    Item {
        id: of("id"),
        title: of("title"),
        kind: of("kind"),
        user: of("user"),
        value: of("value"),
        collection: it.get_str("folder").map(Into::into),
    }
}
fn written(it: &Item) -> Json {
    json!({"id": &*it.id, "title": &*it.title, "kind": &*it.kind, "user": &*it.user, "value": &*it.value, "folder": it.collection.as_deref()})
}

#[test]
fn a_card_and_what_is_handed_are_read_as_ever() {
    for one in rows(&FILE, "cards") {
        let [text, said] = row(&one) else { panic!() };
        let card = read_card(text.str().unwrap()).map(|(id, once, expires)| json!([id, once, expires]));
        assert_eq!(card.unwrap_or(Json::Null), *said, "{text}");
    }
    for one in rows(&FILE, "handed") {
        let [text, said] = row(&one) else { panic!() };
        let handed = Json::read(text.str().unwrap()).and_then(|it| Handed::read(&it)).map(|it| it.text().to_string());
        assert_eq!(handed.as_deref(), said.str(), "{text}");
    }
}

#[test]
fn a_save_that_fails_shuts_it_and_never_loses_what_was_kept() {
    for one in rows(&FILE, "saves") {
        let [fresh, how, went, shut, files] = row(&one) else { panic!() };
        let (mut me, how) = (Device::new(ME, &[]), how.str().unwrap());
        if *fresh != true.into() {
            assert!(me.act(collect("one".into()), NOW).0);
        }
        let had = me.record.clone();
        me.vault().act(collect("two".into()), NOW);
        let [Do::Save { slot, sealed, record }] = &me.vault().todo()[..] else { panic!() };
        me.files[usize::from(*slot)] = Some(sealed.clone());
        let there = match how {
            "ok" | "late" => Some(Some(record.as_str())),
            "unread" => None,
            _ => Some(had.as_deref()),
        };
        me.vault().saved(Saved { went: !matches!(how, "throws" | "late"), there }, NOW);
        me.work(NOW);
        let there: Vec<_> = me.files.iter().map(Option::is_some).collect();
        assert_eq!(
            (me.done.pop().unwrap().1.into(), me.vault().is_shut().into(), Json::from(there)),
            (went.clone(), shut.clone(), files.clone()),
            "{one}"
        );
        assert_eq!(me.shut, (how != "ok").then_some(Why::NotKept));
        // Whichever of the two the key store has by then is a whole vault. Where it took the first key and has none, there is
        // a file that nothing opens, and it is not taken for an empty vault.
        me.record = if matches!(how, "ok" | "late" | "unread") { Some(record.to_string()) } else { had };
        assert_eq!(me.open(NOW), !(how == "lost" && *fresh == true.into()));
    }
}

#[test]
fn it_opens_with_its_own_key_alone() {
    for one in rows(&FILE, "loads") {
        let [account, record, file, said] = row(&one) else { panic!() };
        let file = file.str().map(|it| base64::decode(it).unwrap());
        let vault = Vault::open(account.str().unwrap(), record.str(), file.as_deref(), NOW);
        let names = vault.map(|it| it.items().collections().map(|(_, name)| name.to_owned()).collect::<Vec<_>>().join(","));
        assert_eq!(names.as_deref(), said.str(), "{one}");
    }
}

/// A friend's device that asks as the recorded one did, with the same number and key.
fn asker(from: &str, owner: &str, grant: &str, it: &Json, now: i64) -> Device {
    let mut friend = Device::new(from, &[owner]);
    fix(&[bytes(it.get("packet").unwrap().get("request").unwrap()), bytes(it.get("own").unwrap())].concat());
    friend.vault().touch(now);
    assert!(friend.vault().look(owner, grant, now));
    friend.work(now);
    friend
}

#[test]
fn a_friend_is_answered_as_ever() {
    let asked = FILE.get("asked").unwrap();
    let account = word(asked, "account");
    let mut me = Device { account: account.into(), record: asked.get_str("record").map(Into::into), ..Device::default() };
    let (slot, _) = read_record(me.record.as_ref().unwrap()).unwrap();
    me.files[usize::from(slot)] = Some(base64::decode(word(asked, "file")).unwrap());
    assert!(me.open(NOW));
    let all = rows(asked, "rows");
    for (at, it) in all.iter().enumerate() {
        let (now, from, packet) = (number(it, "now"), word(it, "from"), it.get("packet").unwrap());
        let friends = rows(it, "friends");
        me.vault().speak_with(friends.iter().map(|it| it.str().unwrap().into()).collect());
        if at + 1 == all.len() {
            me.vault().shut(Why::Left);
        }
        if let Some(random) = it.get("random") {
            fix(&bytes(random));
        }
        let reply = me.hear(from, packet, now);
        assert_eq!(reply.is_some(), it.get("reply").is_some(), "{packet}");
        if let Some(sha) = it.get_str("sha") {
            let (slot, _) = read_record(me.record.as_ref().unwrap()).unwrap();
            assert_eq!(hex(&sha256(me.files[usize::from(slot)].as_ref().unwrap())), sha);
        }
        let Some((reply, was)) = reply.zip(it.get("reply")) else { continue };
        let keys = |it: &Json| it.members().iter().map(|(key, _)| key.clone()).collect::<Vec<_>>();
        assert_eq!(keys(&reply), keys(was));
        let grant = word(packet, "grant");
        for reply in [&reply, was] {
            let mut friend = asker(from, account, grant, it, now);
            let (_, body) = friend.sent.pop().unwrap();
            if packet.members().len() == 5 && number(packet, "until") == now + 15_000 {
                assert_eq!(body, *packet);
            }
            friend.hear(account, reply, now);
            assert_eq!((friend.shown, friend.vault().shown().unwrap().text().as_str()), (1, word(it, "clear")));
        }
    }
}

#[test]
fn an_answer_is_believed_as_ever() {
    for one in rows(&FILE, "answers") {
        let [clear, spoilt, late, said] = row(&one) else { panic!() };
        let (mut me, grant, spoilt) = (Device::new(ME, &[MAYA, BEN]), new_id(), spoilt.str().unwrap());
        assert!(me.vault().look(MAYA, &grant, NOW));
        me.work(NOW);
        let asked = me.sent.pop().unwrap().1;
        let now = NOW + late.int().unwrap();
        let mut reply = answer(&asked, clear.str().unwrap(), [MAYA, ME, &grant, if spoilt == "words" { BEN } else { word(&asked, "request") }]);
        let Json::Map(said_by) = &mut reply else { panic!() };
        match spoilt {
            "request" | "grant" => said_by.set(spoilt, BEN),
            "key" => said_by.set("key", "AAAA"),
            "box" => said_by.set("box", "A".repeat(200)),
            "long" => said_by.set("box", format!("{}{}", said_by.get("box").unwrap().str().unwrap(), "A".repeat(150_000))),
            "nothing" => _ = said_by.remove("box"),
            _ => {}
        }
        me.hear(if spoilt == "from" { BEN } else { MAYA }, &reply, now);
        let got = me.vault().shown().map(|it| it.text().to_string());
        assert_eq!(got.as_deref().or(me.shut.is_none().then_some("waits")), said.str(), "{one}");
    }
}

#[test]
fn only_the_one_who_was_asked_answers() {
    let (mut me, grant) = (Device::new(ME, &[MAYA, BEN]), new_id());
    assert!(me.vault().look(MAYA, &grant, NOW));
    me.work(NOW);
    let asked = me.sent.pop().unwrap().1;
    let clear = Handed { items: vec![item(&new_id(), "Bank", None)], expires: 0, once: false }.text();
    let request = word(&asked, "request");
    // Both know how an answer is sealed, and even this asking's number.
    for (from, about) in [(BEN, &*grant), (MAYA, &*new_id())] {
        me.vault().heard(from, &answer(&asked, &clear, [from, ME, about, request]), NOW);
        assert!(me.vault().shown().is_none());
    }
    me.vault().heard(MAYA, &answer(&asked, &clear, [MAYA, ME, &grant, request]), NOW);
    assert!(me.vault().shown().is_some());
}

/// An answer as the owner's device makes it.
fn answer(asked: &Json, clear: &str, about: [&str; 4]) -> Json {
    let own = new_key();
    let shared = conversation_key(&own, &base64::decode(word(asked, "key")).unwrap()).unwrap();
    let sealed = seal(&derive(&shared, &format!("vault-v1/{}", about.join("/"))), BOUND, clear.as_bytes());
    let (key, sealed) = (base64::encode(&public_key(&own).unwrap()), base64::encode(&sealed));
    json!({"op": "reply", "request": word(asked, "request"), "grant": about[2], "key": key, "box": sealed})
}

/// Two friends, an item of the first's shared with the second, who looks at it.
fn two(once: bool) -> (Device, Device, Grant) {
    let (mut me, mut maya) = (Device::new(ME, &[MAYA]), Device::new(MAYA, &[ME]));
    let id = new_id();
    assert!(me.act(Act::Save(item(&id, "Bank", None)), NOW).0);
    let grant = me.share(&id, MAYA, false, once);
    let card = grant.card();
    let (told, is_once, _) = read_card(&card).unwrap();
    assert_eq!((told, is_once), (&*grant.id, once));
    assert!(maya.vault().look(ME, told, NOW));
    maya.work(NOW);
    (me, maya, grant)
}

/// Carries what each has sent to the other, until neither says more.
fn carry(me: &mut Device, maya: &mut Device, now: i64) {
    while !(me.sent.is_empty() && maya.sent.is_empty()) {
        for (to, packet) in std::mem::take(&mut me.sent) {
            assert_eq!(to, MAYA);
            maya.vault().heard(ME, &packet, now);
            maya.work(now);
        }
        for (to, packet) in std::mem::take(&mut maya.sent) {
            assert_eq!(to, ME);
            me.vault().heard(MAYA, &packet, now);
            me.work(now);
        }
    }
}

#[test]
fn a_friend_sees_what_changes_as_long_as_they_may() {
    let (mut me, mut maya, grant) = two(false);
    carry(&mut me, &mut maya, NOW);
    assert_eq!(maya.vault().shown().unwrap().items[0].title, "Bank");
    // It was changed there, and is read again here.
    assert!(me.act(Act::Save(item(&grant.target, "Bank, new", None)), NOW).0);
    carry(&mut me, &mut maya, NOW + 5);
    assert_eq!(maya.vault().shown().unwrap().items[0].title, "Bank, new");
    // It is read again every ten seconds, while the person is there.
    maya.vault().tick(NOW + 10_004);
    maya.work(NOW + 10_004);
    assert!(maya.sent.is_empty());
    maya.vault().tick(NOW + 10_005);
    maya.work(NOW + 10_005);
    assert_eq!((maya.sent.len(), maya.vault().shown().is_some()), (1, true));
    carry(&mut me, &mut maya, NOW + 10_005);
    // Taken back, it is gone there at once, and what is asked for again isn't answered.
    assert!(me.act(Act::Revoke(grant.id), NOW + 10_006).0);
    carry(&mut me, &mut maya, NOW + 10_006);
    assert!(maya.vault().shown().is_none());
    maya.vault().tick(NOW + 25_005);
    assert!(!maya.vault().is_shut());
    maya.vault().tick(NOW + 25_006);
    maya.work(NOW + 25_006);
    assert_eq!(maya.shut, Some(Why::NoAnswer));
}

#[test]
fn a_share_for_once_is_spent_before_it_is_answered() {
    let (mut me, mut maya, grant) = two(true);
    let (_, get) = maya.sent.pop().unwrap();
    me.vault().heard(MAYA, &get, NOW);
    let todo = me.vault().todo();
    assert!(matches!(&todo[..], [Do::Save { .. }]), "nothing is sent yet");
    // Asked again meanwhile, it answers no second time.
    me.vault().heard(MAYA, &get, NOW);
    let Do::Save { record, .. } = &todo[0] else { panic!() };
    me.vault().saved(Saved { went: true, there: Some(Some(record)) }, NOW);
    me.work(NOW);
    assert_eq!((me.sent.len(), me.vault().items().grants().count()), (1, 0));
    carry(&mut me, &mut maya, NOW);
    assert_eq!(maya.vault().shown().unwrap().items.len(), 1);
    // It isn't asked for again, and the owner can tell nobody of it.
    maya.vault().tick(NOW + 30_000);
    maya.work(NOW + 30_000);
    assert!(maya.sent.is_empty() && !maya.vault().is_shut());
    assert!(me.act(Act::Save(item(&grant.target, "x", None)), NOW).0);
    assert!(me.sent.is_empty());

    // Where the spending can't be kept, nothing is answered.
    let (mut me, mut maya, _) = two(true);
    me.vault().heard(MAYA, &maya.sent.pop().unwrap().1, NOW);
    me.vault().todo();
    me.vault().saved(Saved { went: false, there: None }, NOW);
    me.work(NOW);
    assert_eq!((me.sent.len(), me.shut), (0, Some(Why::NotKept)));
}

#[test]
fn a_friend_who_asks_over_and_over_waits_once() {
    let (mut me, mut maya, _) = two(false);
    let get = maya.sent.pop().unwrap().1;
    me.vault().act(collect("home".into()), NOW);
    (0..50).for_each(|_| me.vault().heard(MAYA, &get, NOW));
    assert!(me.sent.is_empty(), "what was begun is kept first");
    me.work(NOW);
    assert_eq!(me.sent.len(), 1);
}

#[test]
fn whoever_shares_the_collection_an_item_leaves_is_told() {
    let mut me = Device::new(ME, &[MAYA, BEN]);
    for name in ["home", "work"] {
        assert!(me.act(collect(name.into()), NOW).0);
    }
    let of: Vec<_> = me.vault().items().collections().map(|(id, _)| id.to_owned()).collect();
    let (id, other) = (new_id(), new_id());
    for (id, to) in [(&id, &of[0]), (&other, &of[1])] {
        assert!(me.act(Act::Save(item(id, "Bank", Some(to))), NOW).0);
    }
    let shares = [me.share(&of[0], MAYA, true, false), me.share(&of[1], BEN, true, false)];
    me.sent.clear();
    let told =
        |me: &mut Device| std::mem::take(&mut me.sent).iter().map(|(to, body)| (to.clone(), word(body, "grant").to_owned())).collect::<Vec<_>>();
    let both = shares.map(|it| (it.friend, it.id));
    assert!(me.act(Act::Save(item(&id, "Bank", Some(&of[1]))), NOW).0);
    assert_eq!(told(&mut me), both);
    assert!(me.act(Act::Delete(id), NOW).0);
    assert_eq!(told(&mut me), both[1..]);
}

#[test]
fn a_change_while_it_is_asked_for_shuts_it() {
    let (mut me, mut maya, grant) = two(false);
    let changed = |id: &str| json!({"op": "changed", "grant": id});
    maya.vault().heard(ME, &changed(&new_id()), NOW);
    assert!(!maya.vault().is_shut(), "it was another share");
    maya.vault().heard(ME, &changed(&grant.id), NOW);
    maya.work(NOW);
    assert_eq!(maya.shut, Some(Why::Changed));
    carry(&mut me, &mut maya, NOW);
    assert!(maya.vault().shown().is_none(), "the answer comes too late");
}

#[test]
fn it_speaks_with_those_it_may_alone() {
    let (mut me, mut maya, grant) = two(false);
    carry(&mut me, &mut maya, NOW);
    // Whose number is no longer compared: what they shared is shut away, and they are told and handed nothing.
    maya.speak_with(&[BEN]);
    assert_eq!(maya.shut, Some(Why::Left));
    me.speak_with(&[]);
    assert!(me.act(Act::Save(item(&grant.target, "x", None)), NOW).0);
    assert!(me.sent.is_empty());
    assert!(!me.vault().look(MAYA, &grant.id, NOW));
    me.speak_with(&[MAYA]);
    assert!(!me.vault().look(MAYA, "not an id", NOW));
    // Nobody but the one it is shared with, nor the owner with themselves.
    let (friend, target) = (ME.to_owned(), grant.target.clone());
    assert!(!me.act(Act::Share { target, friend, lasts: 0, collection: false, once: false }, NOW).0);
    // A packet that did not go is not waited for.
    assert!(me.vault().look(MAYA, &grant.id, NOW));
    let sent = me.vault().todo();
    let [Do::Send { body, .. }] = &sent[..] else { panic!() };
    let request = outgoing_request(body).unwrap();
    me.vault().unsent(BEN, request);
    assert!(!me.vault().is_shut());
    me.vault().unsent(MAYA, "earlier");
    assert!(!me.vault().is_shut());
    me.vault().unsent(MAYA, request);
    assert!(me.vault().is_shut());
}

#[test]
fn it_shuts_when_nobody_touches_it() {
    for (now, shuts) in [(NOW + 59_999, false), (NOW + 60_000, true), (NOW - 1, true)] {
        let mut me = Device::new(ME, &[]);
        assert_eq!(me.vault().wake(), Some(NOW + 60_000));
        me.vault().tick(now);
        me.work(now);
        assert_eq!((me.shut, me.vault().wake()), if shuts { (Some(Why::Left), None) } else { (None, Some(NOW + 60_000)) });
    }
    let (mut me, mut maya, _) = two(false);
    carry(&mut me, &mut maya, NOW);
    // What a friend shares for some time is gone with it.
    let (_, ends) = (maya.vault().touch(NOW + 1), NOW + 10_000);
    maya.vault().tick(ends);
    maya.work(ends);
    let asked = maya.sent.pop().unwrap().1;
    let clear = json!({"items": vec![json!({"id": BEN, "title": "a", "kind": "pin", "user": "", "value": "1"})], "expires": ends + 9, "once": false});
    let grant = word(&asked, "grant").to_owned();
    maya.hear(ME, &answer(&asked, &clear.to_string(), [ME, MAYA, &grant, word(&asked, "request")]), ends);
    assert_eq!((maya.shown, maya.vault().wake()), (2, Some(ends + 9)));
    maya.vault().tick(ends + 9);
    assert!(maya.vault().is_shut());
}

#[test]
fn what_waits_is_done_in_its_turn_or_not_at_all() {
    let mut me = Device::new(ME, &[]);
    let first = me.vault().act(collect("one".into()), NOW);
    let second = me.vault().act(collect("one".into()), NOW);
    let third = me.vault().act(collect("two".into()), NOW);
    assert_eq!(me.vault().todo().len(), 1, "one is written at a time");
    me.vault().shut(Why::Left);
    me.work(NOW);
    assert_eq!(me.done, [(first, false, None), (second, false, None), (third, false, None)]);
    // What was being written is finished, and nothing goes on from it; a first one whose key was not taken is cleared away.
    me.vault().saved(Saved { went: false, there: Some(None) }, NOW);
    assert!(matches!(me.vault().todo()[..], [Do::Delete(0)]));
    let after = me.vault().act(collect("three".into()), NOW);
    me.done.clear();
    me.work(NOW);
    assert_eq!(me.done, [(after, false, None)]);
}

#[test]
fn a_collection_holds_twelve_and_a_vault_eight_mebibytes() {
    let mut me = Device::new(ME, &[]);
    assert!(me.act(collect("home".into()), NOW).0);
    let home = me.vault().items().collections().next().unwrap().0.to_owned();
    let ids: Vec<_> = (0..13).map(|_| new_id()).collect();
    for (at, id) in ids.iter().enumerate() {
        assert_eq!(me.act(Act::Save(item(id, " spaced ", Some(&home))), NOW).0, at < 12);
    }
    assert!(me.act(Act::Save(item(&ids[3], "one that is there", Some(&home))), NOW).0);
    assert_eq!(me.vault().items().item(&ids[0]).unwrap().title, "spaced");
    let shared = me.share(&home, MAYA, true, false);
    assert_eq!(me.vault().items().handed(&shared).unwrap().items.len(), 12);

    // A new collection's id, its name and what stands around them are 45 bytes.
    let (slot, key) = read_record(me.record.as_ref().unwrap()).unwrap();
    for (long, opens, fits) in [(MOST + 1, false, false), (MOST - 45, true, true), (MOST - 44, true, false)] {
        let mut me = Device { record: me.record.clone(), account: ME.into(), ..Device::default() };
        let text = format!(r#"{{"items":{{}},"folders":{{}},"grants":{{}},"later":"{}"}}"#, "x".repeat(long - 28 - 48));
        let file = seal(&derive(&key, &name(ME)), BOUND, text.as_bytes());
        assert_eq!(file.len(), long);
        me.files[usize::from(slot)] = Some(file);
        assert_eq!(me.open(NOW), opens);
        if opens {
            assert_eq!(me.act(collect("one more".into()), NOW).0, fits);
            assert_eq!(me.shut, (!fits).then_some(Why::NotKept));
        }
    }
}

#[test]
fn what_a_later_version_keeps_stays() {
    let text = r#"{"items":{},"later":[1,"ü"],"folders":{"a":"b"},"grants":{"g":{"id":"g","later":true}}}"#;
    let mut items = Items::read(text.as_bytes()).unwrap();
    assert_eq!(items.text().as_str(), text);
    assert!(items.act(collect("c".into()), ME, NOW).is_some());
    assert!(items.text().contains(r#""later":[1,"ü"]"#) && items.text().contains(r#""later":true"#));
    for text in ["", "[]", "{}", r#"{"items":{},"folders":{}}"#, r#"{"items":[],"folders":{},"grants":{}}"#] {
        assert!(Items::read(text.as_bytes()).is_none(), "{text}");
    }
}

#[test]
fn a_secret_stays_shown_only_while_it_is_the_one_that_was_chosen() {
    let of = |all: &[(&str, &str)]| {
        let one = |(id, value): &(&str, &str)| {
            let mut it = item(id, "t", None);
            it.value = (*value).into();
            it
        };
        Handed { items: all.iter().map(one).collect(), expires: 0, once: false }
    };
    for (before, now, chosen, open, stays) in [
        (Some(of(&[("a", "1"), ("b", "2")])), of(&[("a", "1"), ("b", "2")]), Some("a"), Some("a"), true),
        (Some(of(&[("a", "1"), ("b", "2")])), of(&[("a", "9"), ("b", "2")]), Some("a"), Some("a"), false),
        (Some(of(&[("a", "1"), ("b", "2")])), of(&[("b", "2")]), Some("a"), Some("b"), false),
        (Some(of(&[("a", "1"), ("b", "2")])), of(&[("b", "2"), ("c", "3")]), Some("a"), None, false),
        (Some(of(&[("a", "1")])), of(&[("a", "1")]), None, Some("a"), false),
        (None, of(&[("a", "1")]), Some("a"), Some("a"), false),
        (None, of(&[("a", "1"), ("b", "2")]), None, None, false),
    ] {
        let (is, shown) = now.open(before.as_ref(), chosen);
        assert_eq!((is.map(|it| &*it.id), shown), (open, stays));
    }
}

#[test]
fn a_password_is_of_its_letters_and_evenly() {
    assert!(new_password(5, false).is_none() && new_password(129, true).is_none());
    assert_eq!((new_password(6, true).unwrap().len(), new_password(128, false).unwrap().len()), (6, 128));
    let mut seen = std::collections::BTreeMap::new();
    for _ in 0..400 {
        new_password(128, false).unwrap().chars().for_each(|c| *seen.entry(c).or_insert(0) += 1);
        assert!(new_password(24, true).unwrap().bytes().all(|c| c.is_ascii_digit()));
    }
    let letters: BTreeSet<_> = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789!@#%*-_=+?".chars().collect();
    assert_eq!(seen.keys().copied().collect::<BTreeSet<_>>(), letters);
    assert!(seen.values().all(|count| (500..950).contains(count)), "{seen:?}");
    // The bytes that would favour the first letters are passed over.
    fix(&[250, 255, 249, 0, 1, 2, 3, 4]);
    assert_eq!(new_password(6, true).unwrap().as_str(), "901234");
}

/// Whatever a friend sends, nothing falls over, nothing piles up, and a share is never handed to another.
#[test]
fn nothing_a_friend_sends_breaks_it() {
    let mut dice = super::tests::Dice(7);
    let (mut me, mut maya, grant) = two(false);
    let good = maya.sent.pop().unwrap().1;
    let ids = [grant.id.clone(), word(&good, "request").into(), word(&good, "key").into(), "get".into(), "reply".into(), "changed".into()];
    for _ in 0..4000 {
        let mut packet = if dice.below(3) == 0 { good.clone() } else { dice.json(&["op", "grant", "request", "key", "until", "box"], 2) };
        if let Json::Map(it) = &mut packet {
            for key in ["op", "grant", "request", "key"] {
                if dice.below(3) == 0 {
                    it.set(key, &*dice.one(&ids));
                }
            }
        }
        let is_good = packet == good;
        me.vault().touch(NOW);
        assert!(me.hear(BEN, &packet, NOW).is_none());
        assert!(!is_good || me.hear(MAYA, &packet, NOW).is_some());
        me.hear(MAYA, &packet, NOW);
        maya.vault().heard(ME, &packet, NOW);
        maya.sent.clear();
        if maya.vault().is_shut() {
            maya = Device::new(MAYA, &[ME]);
            assert!(maya.vault().look(ME, &grant.id, NOW));
        }
        maya.vault().todo();
    }
    assert!(!me.vault().is_shut());
}

#[test]
fn the_list_shows_only_items_whose_slot_and_record_were_kept() {
    use super::outside::{vault_items, vault_open, vault_save, vault_saved};
    use crate::running::QUESTIONS;
    use crate::wire::{In, Take};
    let mut device = crate::running::tests::Device::new([]);
    device.now = NOW;
    assert!(device.turn(|core| vault_open(core, ME, None, None)));
    device.turn(|core| vault_save(core, MAYA, "A", "note", "", "one", None));
    device.turn(|core| vault_save(core, BEN, "B", "note", "", "two", None));
    let count = |d: &crate::running::tests::Device| {
        let shown = vault_items(&d.core, true).unwrap();
        Json::read(&shown).unwrap().get("items").unwrap().list().unwrap().len()
    };
    assert_eq!(count(&device), 0);
    let write = device.asked.iter().find(|q| QUESTIONS[q.question as usize].name == "vault_write").unwrap();
    let mut data = In::new(&write.given);
    assert_eq!(u8::take(&mut data), Some(0));
    let _sealed = <&[u8]>::take(&mut data).unwrap();
    let record = String::take(&mut data).unwrap();
    device.turn(|core| vault_saved(core, true, true, Some(&record)));
    assert_eq!(count(&device), 1);
    device.turn(|core| vault_saved(core, false, false, None));
    assert!(vault_items(&device.core, true).unwrap().is_empty());
    assert!(device.kept.is_empty());
}

fn collect(name: String) -> Act {
    Act::Collect { id: super::items::new_id(), name }
}

#[test]
fn queued_collections_use_their_own_reserved_id() {
    use super::outside::{vault_available, vault_collect, vault_items, vault_open, vault_saved};
    use crate::running::QUESTIONS;
    use crate::wire::{In, Take};

    assert!(!vault_available(ME, true));
    assert!(!vault_available("broken", false));
    let mut device = crate::running::tests::Device::new([]);
    device.now = NOW;
    assert!(device.turn(|core| vault_open(core, ME, None, None)));
    let first = device.turn(|core| vault_collect(core, "one"));
    let second = device.turn(|core| vault_collect(core, "two"));
    assert_ne!(first.number, second.number);
    assert_ne!(first.id, second.id);
    for (folder, name) in [(first, "one"), (second, "two")] {
        let write = device.asked.iter().rev().find(|q| QUESTIONS[q.question as usize].name == "vault_write").unwrap();
        let mut data = In::new(&write.given);
        u8::take(&mut data).unwrap();
        <&[u8]>::take(&mut data).unwrap();
        let record = String::take(&mut data).unwrap();
        device.turn(|core| vault_saved(core, true, true, Some(&record)));
        let view = Json::read(&vault_items(&device.core, true).unwrap()).unwrap();
        assert_eq!(view.get("folders").unwrap().get_str(&folder.id), Some(name));
    }
}

#[test]
fn vault_transport_requires_the_native_network_a_protected_packet_and_a_verified_peer() {
    use super::outside::{vault_device, vault_packet, vault_peer};
    let trace = Json::read(include_str!("../../vectors/host_gates_v1.json")).unwrap();
    for case in row(trace.get("devices").unwrap()) {
        let [web, network, answer] = row(case) else { panic!() };
        assert_eq!(Some(vault_device(web.bool().unwrap(), network.bool().unwrap())), answer.bool(), "{case}");
    }
    for case in row(trace.get("packets").unwrap()) {
        let [kind, sealed, key, verified, answer] = row(case) else { panic!() };
        let accept = vault_packet(kind.str().unwrap(), sealed.bool().unwrap(), key.bool().unwrap()) && verified.bool().unwrap();
        assert_eq!(Some(accept), answer.bool(), "{case}");
    }
    for case in row(trace.get("peers").unwrap()) {
        let [active, trusted, key, answer] = row(case) else { panic!() };
        let accept = vault_peer(active.bool().unwrap(), trusted.bool().unwrap(), key.bool().unwrap());
        assert_eq!(Some(accept), answer.bool(), "{case}");
    }
}

#[test]
fn vault_activity_focus_and_clipboard_delays_match_the_screen() {
    let timers = super::outside::vault_timings();
    assert_eq!((timers.activity, timers.focus, timers.clipboard), (1_000, 5_000, 30_000));
}
