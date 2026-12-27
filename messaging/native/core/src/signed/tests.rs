//! The rules held to what the app's Dart answered to the same (`vectors/signed_v1.json`, and a larger recording where
//! SIGNED names one), to the vectors the relay is held to as well, and to what each rule is in words.
use super::add_link::{AddLink, add_link};
use super::file_card::{FileCard, picture_room, preview, seed_of_sent};
use super::home::HomeRecord;
use super::moves::Move;
use super::names::{is_username, split_username, tidy_username};
use super::safety::{Scanned, compare_safety, mark_compared, safety_code, safety_number, was_compared};
use super::vouches::{Vouch, Vouches};
use super::wallet::{WalletWord, newer_wallet, read_wallet};
use super::{DAY, MINUTE, bytes, name};
use crate::crypto::{public_key, sha256, sign};
use crate::files::{hex, unhex};
use crate::json;
use crate::json::{Json, Map};
use crate::relays::address::*;
use crate::text::{base64, units};

const NOW: i64 = 1_795_348_800_000;

/// Someone with a key: the one whose every byte is `n`.
#[derive(Clone)]
struct Person {
    own: [u8; 32],
    key: [u8; 33],
    name: String,
    /// The key in base64.
    said: String,
}

fn person(n: usize) -> Person {
    let own = [n as u8; 32];
    let key = public_key(&own).unwrap().try_into().unwrap();
    Person { own, key, name: name(&key), said: base64::encode(&key) }
}

impl Person {
    fn sign(&self, words: &[u8]) -> [u8; 64] {
        sign(&self.own, words).unwrap().try_into().unwrap()
    }
    /// Their word about someone, at `at`.
    fn vouch(&self, of: &Self, said: bool, at: i64) -> Vouch {
        let mut word = Vouch { by: self.name.clone(), of: of.name.clone(), said, at, signature: [0; 64] };
        word.signature = self.sign(&word.words_to_sign(&of.said));
        word
    }
}

fn recorded() -> Json {
    let file = std::env::var("SIGNED").unwrap_or(concat!(env!("CARGO_MANIFEST_DIR"), "/vectors/signed_v1.json").into());
    Json::read(&std::fs::read_to_string(file).unwrap()).unwrap()
}

/// The rows of a part of the recording.
fn rows<'a>(all: &'a Json, part: &str) -> impl Iterator<Item = &'a [Json]> {
    let rows = all.get(part).unwrap().list().unwrap();
    assert!(!rows.is_empty());
    rows.iter().map(|row| row.list().unwrap())
}

fn or_null(it: Option<impl Into<Json>>) -> Json {
    it.map_or(Json::Null, Into::into)
}

fn read(text: &Json) -> Json {
    Json::read(text.str().unwrap()).unwrap()
}

// --- held to the recording ---------------------------------------------------------------------------------------------

#[test]
fn records_and_words_are_believed_as_in_dart() {
    let all = recorded();
    for row in rows(&all, "homes") {
        let got = HomeRecord::check(&read(&row[0]), row[1].int().unwrap(), row[2].str(), row[3].str());
        assert_eq!(or_null(got.as_ref().map(|it| it.to_json().to_string())), row[4], "{row:?}");
        assert_eq!(or_null(got.map(|it| it.host().unwrap_or_default())), row[5], "{row:?}");
    }
    for row in rows(&all, "moves") {
        let got = Move::check(&read(&row[0]), row[1].int().unwrap(), row[2].str());
        assert_eq!(or_null(got.map(|it| it.to_json().to_string())), row[3], "{row:?}");
    }
    for row in rows(&all, "vouches") {
        let got = Vouch::read(&read(&row[0]), row[1].str());
        let got = got
            .map(|it| json!([it.whole().to_string(), it.is_good(row[4].int().unwrap()), it.is_from(row[2].str().unwrap(), row[3].str().unwrap())]));
        assert_eq!(or_null(got), row[5], "{row:?}");
    }
    for row in rows(&all, "wallets") {
        let got = WalletWord::read(&read(&row[0]));
        assert_eq!(
            or_null(got.map(|it| json!([it.to_json().to_string(), it.is_from(row[1].str().unwrap(), row[2].str().unwrap())]))),
            row[3],
            "{row:?}"
        );
    }
    for row in rows(&all, "tidied") {
        assert_eq!(or_null(read_wallet(row[0].str().unwrap())), row[1], "{row:?}");
    }
}

/// What this reader makes of an address is what Dart made of it, or nothing.
#[test]
fn an_address_is_read_as_in_dart_or_refused() {
    let all = recorded();
    let mut refused = 0;
    let mut same = |what: &str, address: &str, got: Json, was: Option<&Json>| {
        let was = was.filter(|was| was.str() != Some("")).unwrap_or(&Json::Null);
        assert!(got.is_null() || got == *was, "{what} of {address:?}: {got} for {was}");
        if got != *was {
            refused += 1;
            if std::env::var("SHOW").is_ok() {
                println!("{what} of {address:?}: {was}");
            }
        }
    };
    let yes = |it: bool| if it { true.into() } else { Json::Null };
    for row in rows(&all, "addresses") {
        let address = row[0].str().unwrap();
        same("hub", address, or_null(canonical(address)), row.get(1));
        // No home has gaps around it, which a pasted address may.
        if units::trim(address) == address {
            same("host", address, or_null(host_of_home(address)), row.get(2));
        }
        same("relay", address, or_null(Hosted::read(address).map(|it| it.to_string())), row.get(3));
        same("link", address, or_null(relay_from_link(address)), row.get(4));
        same("local", address, if is_local_hub(address) { 1.into() } else { Json::Null }, row.get(5));
    }
    for row in rows(&all, "hosts") {
        let host = row[0].str().unwrap();
        let (name, relay) = split_username(host);
        assert_eq!((&Json::from(name), &or_null(relay)), (&row[1], &row[2]), "{host:?}");
        same("relay's host", host, yes(is_relay_host(host)), Some(&yes(row[3].bool().unwrap())));
        same("host's hub", host, or_null(hub_of_host(host)), Some(&row[4]));
        same("may be asked", host, yes(may_ask(host)), row[5].bool().map(yes).as_ref());
    }
    for row in rows(&all, "links") {
        let text = row[0].str().unwrap();
        let link = AddLink::read(text);
        same("username", text, or_null(link.as_ref().map(|it| &*it.username)), Some(&row[1]));
        same("key", text, or_null(link.as_ref().and_then(|it| it.key.as_deref())), Some(&row[2]));
        same("relay", text, or_null(link.as_ref().and_then(|it| it.relay.as_deref())), Some(&row[3]));
        same("referral", text, or_null(link.as_ref().and_then(|it| it.referral.as_deref())), Some(&row[4]));
    }
    println!("{refused} refused that Dart mended");
    for row in rows(&all, "numbers") {
        let [a, b, c] = [0, 1, 2].map(|i| row[i].int().unwrap() as u8);
        assert_eq!(Json::Bool(is_public([a, b, c, 1].into())), row[3], "{row:?}");
    }
}

#[test]
fn names_links_numbers_and_cards_are_as_in_dart() {
    let all = recorded();
    for row in rows(&all, "names") {
        let typed = row[0].str().unwrap();
        assert_eq!((&Json::from(tidy_username(typed)), &Json::Bool(is_username(typed))), (&row[1], &row[2]), "{typed:?}");
    }
    for row in rows(&all, "made") {
        assert_eq!(Json::from(add_link("maya", row[0].str(), row[1].str(), row[2].str())), row[3], "{row:?}");
    }
    let safety = all.get("safety").unwrap();
    for row in rows(safety, "of") {
        let [a, a_key, b, b_key, digits] = [0, 1, 2, 3, 4].map(|i| row[i].str().unwrap());
        assert_eq!(safety_number(a, a_key, b, b_key).as_deref(), Some(digits));
    }
    let friend = person(3);
    for row in rows(safety, "keys") {
        let key = row[0].str().unwrap();
        let digits = safety_number(&friend.name, key, &friend.name, &friend.said);
        let same = row[1].str().map(|key| safety_number(&friend.name, key, &friend.name, &friend.said).unwrap());
        assert_eq!(digits, same, "{key:?}");
    }
    for row in rows(safety, "scans") {
        let said = match compare_safety(row[0].str().unwrap(), safety.get("digits").unwrap().str().unwrap()) {
            Scanned::Same => "same",
            Scanned::Other => "other",
            Scanned::NotOne => "notOne",
        };
        assert_eq!(Some(said), row[1].str());
    }
    for row in rows(safety, "marks") {
        let [kept, name, key, _, _, after] = [0, 1, 2, 3, 4, 5].map(|i| row[i].str().unwrap_or_default());
        assert_eq!(Json::Bool(was_compared(kept, name, key)), row[3]);
        assert_eq!(mark_compared(kept, name, row[4].bool().unwrap().then_some(key)), after);
    }
    for card in all.get("cards").unwrap().list().unwrap() {
        let [body, seed] = ["body", "seed"].map(|field| card.get(field).unwrap().str().unwrap());
        let files = card.get("files").unwrap().list().unwrap().to_vec();
        if let Some(words) = card.get("words").unwrap().str() {
            assert_eq!(FileCard { seed: seed.into(), files }.said().words, words);
        }
        assert_eq!(or_null(FileCard::read(body).map(|it| it.files.len() as i64)), *card.get("card").unwrap(), "{body:?}");
        assert_eq!(Some(preview(body)), card.get("preview").unwrap().str());
    }
    let card = all.get("card").unwrap();
    let [key, seed] = card.get("seed").unwrap().list().unwrap() else { panic!() };
    assert_eq!(Some(&*seed_of_sent(&unhex(key.str().unwrap()).unwrap())), seed.str());
    for row in rows(card, "most").skip(1) {
        assert_eq!(picture_room(row[0].int().unwrap() as usize) as i64, row[1].int().unwrap());
    }
}

/// One of the recorded histories of an account's vouches.
struct Replay {
    people: Vec<Person>,
    friends: Vec<usize>,
    now: i64,
    kept: String,
    book: Vouches,
}

impl Replay {
    fn new() -> Self {
        let people: Vec<_> = (1..=12).map(person).collect();
        let book = Vouches::read(&people[0].name, &people[0].said, "");
        Self { people, friends: Vec::new(), now: NOW, kept: String::new(), book }
    }

    fn open(&mut self) {
        self.book = Vouches::read(&self.people[0].name, &self.people[0].said, &self.kept);
    }

    /// A word as the recording says it: whose, about whom and which key, whether said, when, and who signed it.
    fn word(&self, said: &[Json], whole: bool) -> Json {
        let [by, of, key_of, said, at, signer] = [0, 1, 2, 3, 4, 5].map(|i| said[i].int().unwrap());
        let [by, of, key_of, signer] = [by, of, key_of, signer].map(|n| &self.people[n as usize]);
        let mut word = Vouch { by: by.name.clone(), of: of.name.clone(), said: said == 1, at: NOW + at, signature: [0; 64] };
        word.signature = signer.sign(&word.words_to_sign(&key_of.said));
        let mut word = word.whole();
        if let (Json::Map(word), false) = (&mut word, whole) {
            word.remove("f");
        }
        word
    }

    /// Some words, and crowds of them from nobody anyone here knows.
    fn words(&self, all: &Json, whole: bool) -> Json {
        let mut words = Vec::new();
        for one in all.list().unwrap() {
            let one = one.list().unwrap();
            if one[0].str() != Some("f") {
                words.push(self.word(one, whole));
                continue;
            }
            let [first, count, at, said] = [1, 2, 3, 4].map(|i| one[i].int().unwrap());
            for i in 0..count {
                let n = first + i;
                let mut word = json!({"b": hex(&sha256(&[n as u8, (n >> 8) as u8])[..16]), "t": NOW + at + i * 7, "s": base64::encode(&[(i % 251 + 1) as u8; 64])});
                if let (Json::Map(word), 0) = (&mut word, said) {
                    word.set("x", 1);
                }
                words.push(word);
            }
        }
        Json::List(words)
    }

    /// A millisecond on, one thing happens.
    fn step(&mut self, op: &[Json]) -> Json {
        self.now += 1;
        let n = |i: usize| op[i].int().unwrap();
        let (now, me) = (self.now, self.people[0].clone());
        let who = |i: usize| self.people[n(i) as usize].clone();
        let friends: Vec<_> = self.friends.iter().map(|&n| self.people[n].clone()).collect();
        let key_of = |name: &str| friends.iter().find(|one| one.name == name).map(|one| one.said.clone());
        match op[0].str().unwrap() {
            "at" => self.now = NOW + n(1),
            "kept" => {
                self.kept = match &op[1] {
                    Json::List(_) => {
                        let mut kept = Map(vec![("held".into(), self.words(&op[1], false))]);
                        kept.0.extend(op[2].map().unwrap().0.iter().cloned());
                        Json::Map(kept).to_string()
                    }
                    text => text.str().unwrap().into(),
                };
                self.open();
            }
            "open" => {
                self.kept = self.book.write(now);
                self.open();
            }
            "friend" => {
                self.friends.retain(|&one| one != n(1) as usize || n(2) == 1);
                if n(2) == 1 && !self.friends.contains(&(n(1) as usize)) {
                    self.friends.push(n(1) as usize);
                }
            }
            "give" => {
                let of = who(1);
                let mut word = self.book.word(&of.name, &of.said, n(2) == 1, now);
                word.signature = me.sign(&word.words_to_sign(&of.said));
                self.book.give(word.clone());
                return (word.at - NOW).into();
            }
            "heard" => {
                let (word, from) = (self.word(op[1].list().unwrap(), true), who(2));
                return i64::from(self.book.heard(&word, &from.name, &from.said, now)).into();
            }
            "said" => {
                let mut said = json!({"vo": self.words(&op[2], false), "vh": n(3)});
                if let (Json::Map(said), Some(dropped)) = (&mut said, op[4].map()) {
                    let dropped =
                        dropped.0.iter().map(|(i, at)| (self.people[i.parse::<usize>().unwrap()].name.clone(), (NOW + at.int().unwrap()).into()));
                    said.set("vd", Map(dropped.collect()));
                }
                let friend = who(1);
                self.book.heard_carried(&friend.name, &friend.said, &said, now, key_of);
            }
            "told" => self.book.told(&who(1).name, now),
            "mark" => self.book.owes(now).map_or((), |hash| self.book.told_all(hash)),
            "hide" => self.book.hide(n(1) == 1),
            "forget" => _ = self.book.forget(&who(1).name, now),
            "own" => {
                let said = self.words(&op[1], true);
                let took = self.book.heard_own(&said, now, key_of);
                return json!([i64::from(took), i64::from(self.book.knows_more(&said, now))]);
            }
            other => panic!("{other}"),
        }
        Json::Null
    }

    /// All that can be asked of the book, as the recording has it.
    fn answers(&self, quiet: bool) -> String {
        let (book, now, people) = (&self.book, self.now, &self.people[..9]);
        let friends = || self.friends.iter().map(|&n| (&*self.people[n].name, &*self.people[n].said));
        let place = |name: &&str| people.iter().position(|one| one.name == **name).unwrap() as i64;
        let by = |of: &Person| Json::from(Vec::from_iter(book.vouchers(&of.name, &of.said, friends(), now).iter().map(place)));
        let mut all = Map(vec![
            ("own".into(), book.own(now).into()),
            ("body".into(), Vec::from_iter(people[1..].iter().map(|one| book.to_tell(&one.name, now))).into()),
            ("by".into(), Vec::from_iter(people.iter().map(by)).into()),
            (
                "given".into(),
                Vec::from_iter(people[1..].iter().map(|one| or_null(book.given_to(&one.name, &one.said, now).map(|word| word.at)))).into(),
            ),
        ]);
        if !quiet {
            all.set("owes", book.owes(now).is_some());
        }
        Json::Map(all).to_string()
    }
}

/// The recording has only the start of a hash of what was kept and answered after each step.
fn mark(text: &str) -> String {
    hex(&sha256(text.as_bytes())[..6])
}

#[test]
fn a_book_of_vouches_goes_as_in_dart() {
    let all = recorded();
    let books = all.get("books").unwrap().list().unwrap();
    std::thread::scope(|scope| {
        for part in 0..8 {
            scope.spawn(move || books.iter().enumerate().filter(|(n, _)| n % 8 == part).for_each(|(n, book)| replay(n, book)));
        }
    });
}

fn replay(n: usize, recorded: &Json) {
    let quiet = recorded.get("quiet").unwrap().bool().unwrap();
    let mut it = Replay::new();
    for (i, step) in rows(recorded, "steps").enumerate() {
        let [op, said, kept, answers] = step else { panic!() };
        assert_eq!(it.step(op.list().unwrap()), *said, "book {n}, step {i}: {op}");
        if let Some(kept) = kept.str() {
            it.kept = it.book.write(it.now);
            assert_eq!(mark(&it.kept), kept, "book {n}, step {i}: {op}\n{}", it.kept);
        }
        let now = it.answers(quiet);
        assert_eq!(mark(&now), answers.str().unwrap(), "book {n}, step {i}: {op}\n{now}\n{}", it.kept);
    }
    assert_eq!(Some(&*it.kept), recorded.get("end").unwrap().str());
}

// --- held to the vectors the relay reads too -----------------------------------------------------------------------------

#[test]
fn the_home_records_the_relay_agrees_on() {
    let all = Json::read(include_str!("../../vectors/home_record_v1.json")).unwrap();
    let (now, list) = (all.get("now").unwrap().int().unwrap(), |part: &str| all.get(part).unwrap().list().unwrap().to_vec());
    let check = |json: &Json| HomeRecord::check(json, now, None, None);
    for one in list("bytes") {
        let homes = one.get("h").unwrap().list().unwrap().iter().map(|home| home.str().unwrap().into()).collect();
        let [count, at] = ["n", "t"].map(|field| one.get(field).unwrap().int().unwrap());
        let record = HomeRecord { name: one.get_str("a").unwrap().into(), key: [0; 33], homes, count: count as u32, at, signature: [0; 64] };
        assert_eq!(Some(&*hex(&record.words_to_sign())), one.get_str("hex"));
    }
    for one in list("good") {
        let json = one.get("rec").unwrap();
        assert_eq!(check(json).unwrap().to_json().sorted(), json.sorted(), "{one}");
    }
    for one in list("bad") {
        assert_eq!(check(one.get("rec").unwrap()), None, "{one}");
    }
    for one in list("order") {
        let [older, newer] = ["older", "newer"].map(|which| check(one.get(which).unwrap()).unwrap());
        assert!(newer.is_newer_than(&older) && !older.is_newer_than(&newer) && !newer.is_newer_than(&newer), "{one}");
    }
    for row in rows(&all, "hubs") {
        assert_eq!(or_null(canonical(row[0].str().unwrap())), row[1], "{row:?}");
    }
}

#[test]
fn the_moves_the_relay_agrees_on() {
    let all = Json::read(include_str!("../../vectors/move_v1.json")).unwrap();
    let now = all.get("now").unwrap().int().unwrap();
    for one in all.get("good").unwrap().list().unwrap() {
        let json = one.get("move").unwrap();
        assert_eq!(Move::check(json, now, None).unwrap().to_json(), *json, "{one}");
    }
    for one in all.get("bad").unwrap().list().unwrap() {
        assert_eq!(Move::check(one.get("move").unwrap(), now, None), None, "{one}");
    }
    let (signed, fields) = (all.get("signed").unwrap(), all.get("signed").unwrap().get("fields").unwrap());
    let it = Move::unsigned(
        bytes(fields, "ok").unwrap(),
        bytes(fields, "nk").unwrap(),
        fields.get_str("d").unwrap(),
        fields.get("t").unwrap().int().unwrap(),
    );
    assert_eq!(Some(&*hex(&it.unwrap().words_to_sign())), signed.get_str("hex"));
}

// --- what each rule is ---------------------------------------------------------------------------------------------------

#[test]
fn a_home_record_is_good_for_its_account_and_a_month() {
    let (maya, sam) = (person(1), person(2));
    let make = |homes: &[&str], count| HomeRecord::unsigned(maya.key, homes.iter().map(|&home| home.into()).collect(), count, NOW);
    let mut record = make(&["wss://Relay.example.com:443/hub/", "ghost-relay://x"], 1).unwrap();
    record.signature = maya.sign(&record.words_to_sign());
    let json = record.to_json();
    assert_eq!(HomeRecord::check(&json, NOW, Some(&maya.name), Some(&maya.said)).as_ref(), Some(&record));
    assert_eq!(HomeRecord::check(&json, NOW, Some(&sam.name), None), None, "another's name");
    assert_eq!(HomeRecord::check(&json, NOW, None, Some(&sam.said)), None, "another's key");
    for (now, good) in [
        (NOW - 5 * MINUTE, true),
        (NOW - 5 * MINUTE - 1, false),
        (NOW + 30 * DAY - 1, true),
        (NOW + 30 * DAY, false),
        (i64::MAX, false),
        (i64::MIN, false),
    ] {
        assert_eq!(HomeRecord::check(&json, now, None, None).is_some(), good, "{now}");
    }
    assert!(
        record.is_at("wss://relay.example.com/hub") && record.is_at("wss://Relay.example.com:443/hub/") && !record.is_at("wss://example.com/hub")
    );
    assert_eq!(record.host().as_deref(), Some("relay.example.com"));
    let long = format!("wss://{}", "a".repeat(195));
    for (homes, count) in [(&[][..], 1), (&["a"; 4], 1), (&["a b"], 1), (&["é"], 1), (&[""], 1), (&[&long], 1), (&["a"], 0)] {
        assert_eq!(make(homes, count), None, "{homes:?} {count}");
    }
}

#[test]
fn a_move_is_signed_by_both_keys_and_never_runs_out() {
    let (old, new, other) = (person(1), person(2), person(3));
    let sign = |mut it: Move| {
        it.old_signature = old.sign(&it.words_to_sign());
        it.new_signature = new.sign(&it.words_to_countersign());
        it
    };
    let it = sign(Move::unsigned(old.key, new.key, &"ab".repeat(16), NOW).unwrap());
    assert_eq!(Move::check(&it.to_json(), i64::MAX, Some(&old.name)).as_ref(), Some(&it));
    assert_eq!(Move::check(&it.to_json(), NOW, Some(&new.name)), None, "from another account");
    assert!(Move::check(&it.to_json(), NOW - 10 * MINUTE, None).is_some() && Move::check(&it.to_json(), NOW - 10 * MINUTE - 1, None).is_none());
    for wrong in [
        Move { new_signature: new.sign(&it.words_to_sign()), ..it.clone() },
        Move { old_signature: other.sign(&it.words_to_sign()), ..it.clone() },
        // Another's name over the key that did sign.
        sign(Move { old: other.name.clone(), ..it.clone() }),
        sign(Move { new: other.name.clone(), ..it.clone() }),
    ] {
        assert_eq!(Move::check(&wrong.to_json(), NOW, None), None);
    }
    assert_eq!(Move::unsigned(old.key, old.key, "", NOW), None, "to itself");
    assert_eq!(Move::unsigned(old.key, new.key, "my phone", NOW), None, "no device's name");
}

#[test]
fn addresses_people_have_are_read_and_those_that_say_two_things_are_not() {
    for (address, is) in [
        ("wss://gogho.st/hub", "wss://gogho.st/hub"),
        ("WSS://Relay.Example.com:443/hub/", "wss://relay.example.com/hub"),
        ("ws://10.0.0.5:8787/hub", "ws://10.0.0.5:8787/hub"),
        ("ws://maya-mac.local:80", "ws://maya-mac.local"),
        ("wss://[2001:DB8::1]:8443/a/hub", "wss://[2001:db8::1]:8443/a/hub"),
        ("wss://my_nas.home/~maya/hub", "wss://my_nas.home/~maya/hub"),
    ] {
        assert_eq!(canonical(address).as_deref(), Some(is));
        assert_eq!(canonical(is).as_deref(), Some(is), "as it is kept");
    }
    for address in [
        "https://gogho.st/hub",
        "wss:/gogho.st/hub",
        "wss://",
        "wss:///hub",
        "wss://a b/hub",
        "wss://maya@gogho.st/hub",
        "wss://@gogho.st/hub",
        "wss://gogho.st/hub?",
        "wss://gogho.st/hub#x",
        "wss://gogho.st\\@evil.example/hub",
        "wss://gogho.st/a/../hub",
        "wss://gogho.st/%68ub",
        "wss://gogho%2est/hub",
        "wss://gogho.st:/hub",
        "wss://gogho.st:0/hub",
        "wss://gogho.st:0443/hub",
        "wss://gogho.st:+443/hub",
        "wss://gogho.st:65536/hub",
        "wss://gogho..st/hub",
        "wss://gogho.st./hub",
        "wss://010.0.0.1/hub",
        "wss://10.1/hub",
        "wss://167772161/hub",
        "wss://127.0.0.0x1/hub",
        "wss://1.2.3.256/hub",
        "wss://[::1/hub",
        "wss://::1/hub",
        "wss://[fe80::1%25en0]/hub",
        "wss://münchen.de/hub",
        " wss://gogho.st/hub",
        "wss://gogho.st/hub\n",
    ] {
        assert_eq!(canonical(address), None, "{address}");
    }
    assert!(
        canonical(&format!("wss://gogho.st/{}", "a".repeat(185))).is_some() && canonical(&format!("wss://gogho.st/{}", "a".repeat(186))).is_none()
    );

    let part = |n: usize| "a".repeat(n);
    for (host, fits) in [
        (format!("{}.com", part(63)), true),
        (format!("{}.com", part(64)), false),
        (format!("{}.{}", part(60), part(59)), true),
        (format!("{}.{}", part(60), part(60)), false),
        ("maya".into(), false),
        ("-a.com".into(), false),
        ("a-.com".into(), false),
        ("Relay.example.com".into(), false),
        ("[::1]".into(), false),
    ] {
        assert_eq!((is_relay_host(&host), hub_of_host(&host).is_some()), (fits, fits), "{host}");
    }

    // A relay's name may be digits alone, which a host's may not.
    let (relay, node) = ("1".repeat(32), "cd".repeat(32));
    let hosted = Hosted { relay: relay.clone(), node: Some(node.clone()), via: Some("wss://gogho.st/hub".into()) };
    assert_eq!(hosted.to_string(), format!("ghost-relay://{relay}?n={node}&via=wss%3A%2F%2Fgogho.st%2Fhub"));
    assert_eq!(Hosted::read(&hosted.to_string()), Some(hosted.clone()));
    assert_eq!((hosted.signed(), Hosted { node: None, ..hosted.clone() }.signed()), (&*node, &*relay));
    assert_eq!(host_of_home(&hosted.to_string()).as_deref(), Some("gogho.st"));
    assert_eq!(relay_from_link(&relay_link(&hosted.to_string())), Some(hosted.to_string()));
    assert!(is_ghost_relay(" GHOST-RELAY://x") && !is_ghost_relay("ghost-relay:x") && !is_ghost_relay("wss://gogho.st/hub"));
    let long = |units: usize| format!("ghost-relay://{relay}?x={}", part(units - 49));
    assert!(Hosted::read(&long(400)).is_some());
    for wrong in [
        long(401),
        format!("ghost-relay://{relay}?n={node}&n={node}"),
        format!("ghost-relay://{relay}?n=cd"),
        format!("ghost-relay://{relay}?via=wss://gogho.st"),
        format!("ghost-relay://{relay}:80"),
        format!("ghost-relay://{relay}#x"),
    ] {
        assert_eq!(Hosted::read(&wrong), None, "{wrong}");
    }

    // Without TLS only on the network one is on.
    assert_eq!((&*local_hub("10.0.0.5", 7787), &*local_hub("fd00::5", 7787)), ("ws://10.0.0.5:7787/hub", "ws://[fd00::5]:7787/hub"));
    for (address, local) in [
        ("ws://10.9.9.9/hub", true),
        ("ws://172.32.0.1/hub", false),
        ("ws://[fd00::5]/hub", true),
        ("ws://[fd::5]/hub", false),
        ("ws://x.local/hub", true),
        ("ws://local/hub", false),
        ("wss://10.9.9.9/hub", false),
    ] {
        assert_eq!((is_local_hub(address), relay_from_link(&relay_link(address)).is_some()), (local, local), "{address}");
    }
    assert_eq!(relay_from_link(&relay_link("ws://10.9.9.9/")), None, "no hub");
}

#[test]
fn a_link_adds_the_one_who_made_it() {
    let maya = person(1);
    let link = add_link("maya", Some(&maya.name), Some(" Relay.Example.com:8443 "), Some("K7PQ2MXR"));
    let read = AddLink::read(&link).unwrap();
    assert_eq!((&*read.username, read.key.as_ref()), ("maya", Some(&maya.name)));
    assert_eq!((read.relay.as_deref(), read.referral.as_deref()), (Some("relay.example.com:8443"), Some("K7PQ2MXR")));
    assert_eq!(add_link("maya", None, Some("relay.example.com"), None), "https://uplinkmessenger.com/add/maya", "a relay only with a key");
    // An invitation is only taken of a link that is whole, short and was opened with TLS.
    let long = |units: usize| link.replace('?', &format!("?{}&", "a".repeat(units - 1 - link.len())));
    for (link, invites) in [
        (long(512), true),
        (long(513), false),
        (link.replace("https", "http"), false),
        (link.replace("ref=", "ref=K7PQ2MXR&ref="), false),
        (link.replace("K7", "L7"), false),
    ] {
        let read = AddLink::read(&link).unwrap();
        assert_eq!((read.key.is_some(), read.referral.is_some()), (true, invites), "{link}");
    }
    assert_eq!(AddLink::read("https://satellite.im/add/maya?\nhttps://satellite.im/add/sam"), None, "two lines");
}

#[test]
fn a_friends_newest_wallet_stands() {
    let (maya, sam) = (person(1), person(2));
    let address = "0x70997970C51812dc3A010C7d01b50e0d17dc79C8";
    let word = |by: &Person, before: Option<&WalletWord>, now| {
        let mut word = WalletWord::unsigned(143, &address.to_lowercase(), before, now).unwrap();
        word.signature = by.sign(&word.words_to_sign(&maya.name));
        word
    };
    let first = word(&maya, None, NOW);
    let next = word(&maya, Some(&first), NOW - DAY);
    assert_eq!((&*first.address, first.at, next.at), (address, NOW, NOW + 1), "later than the one before, whatever the clock says");
    let believed = |held: Option<&WalletWord>, said: &WalletWord, now| newer_wallet(held, &said.to_json(), &maya.name, &maya.said, now);
    assert_eq!(believed(None, &first, NOW).as_ref(), Some(&first));
    assert_eq!(believed(Some(&first), &next, NOW).as_ref(), Some(&next));
    assert_eq!((believed(Some(&first), &first, NOW), believed(Some(&next), &first, NOW)), (None, None), "an old one said again");
    assert_eq!(believed(None, &word(&sam, None, NOW), NOW), None, "signed by someone else");
    assert_eq!(believed(Some(&word(&sam, None, NOW + 9)), &first, NOW).as_ref(), Some(&first), "what is held is not theirs");
    assert!(believed(None, &first, NOW - DAY).is_some() && believed(None, &first, NOW - DAY - 1).is_none());
    assert_eq!(WalletWord::unsigned(143, "maya", None, NOW), None);
    assert_eq!(WalletWord::read(&word(&maya, None, 0).to_json()), None, "from no time");
}

#[test]
fn both_sides_see_the_same_safety_number() {
    let (maya, sam) = (person(1), person(2));
    let digits = safety_number(&maya.name, &maya.said, &sam.name, &sam.said).unwrap();
    assert_eq!(safety_number(&sam.name, &hex(&sam.key), &maya.name, &maya.said).as_ref(), Some(&digits));
    assert_eq!(compare_safety(&safety_code(&digits), &digits), Scanned::Same);
    let (name, key) = ("a".repeat(32), format!("02{}", "11".repeat(32)));
    assert_eq!(safety_number(&name, &key, &name, &key).as_deref(), Some("717964001434049741277818269396717964001434049741277818269396"));
}

#[test]
fn a_card_holds_one_to_five_files() {
    let card =
        |n: usize| json!({"s": "ab".repeat(32), "a": vec![json!({"id": "1", "n": "a.jpg", "z": 1_250_000, "u": "Maya", "at": NOW, "new": 1}); n]});
    let read = |n| FileCard::from_json(&card(n));
    assert!(read(0).is_none() && read(5).is_some() && read(6).is_none());
    assert_eq!(
        read(1).unwrap().said().words,
        format!("📎 a.jpg (1.3 MB)\nGhost file: {{\"s\":\"{}\",\"a\":[{{\"id\":\"1\",\"n\":\"a.jpg\",\"z\":1250000,\"new\":1}}]}}", "ab".repeat(32))
    );
    for files in [json!([1]), json!([]), json!({"a": 1})] {
        assert_eq!(FileCard::from_json(&json!({"s": "ab".repeat(32), "a": files})), None);
    }
}

// --- vouches ----------------------------------------------------------------------------------------------------------------

fn book_of(one: &Person) -> Vouches {
    Vouches::read(&one.name, &one.said, "")
}

/// What a friend is told of vouches: the names under `field`.
fn told(book: &Vouches, friend: &Person, field: &str) -> Vec<String> {
    match book.to_tell(&friend.name, NOW).get(field) {
        Some(Json::List(words)) => words.iter().map(|word| word.get_str("b").unwrap().into()).collect(),
        Some(Json::Map(names)) => names.0.iter().map(|(name, _)| name.clone()).collect(),
        _ => Vec::new(),
    }
}

#[test]
fn a_vouch_counts_for_those_who_know_who_gave_it() {
    let (maya, sam, ann) = (person(1), person(2), person(3));
    let mut mayas = book_of(&maya);
    let word = sam.vouch(&maya, true, NOW - 5);
    assert!(!mayas.heard(&word.whole(), &ann.name, &ann.said, NOW), "someone else's word");
    assert!(!mayas.heard(&ann.vouch(&sam, true, NOW).whole(), &ann.name, &ann.said, NOW), "about someone else");
    assert!(!mayas.heard(&ann.vouch(&maya, true, NOW).whole(), &sam.name, &ann.said, NOW), "said by one and sent by another");
    let two = Person { name: sam.name.clone(), ..ann.clone() };
    assert!(!ann.vouch(&two, true, NOW).is_from(&ann.said, &two.said), "about one's name and another's key");
    assert!(mayas.heard(&word.whole(), &sam.name, &sam.said, NOW) && !mayas.heard(&word.whole(), &sam.name, &sam.said, NOW));
    let friends = [(&*sam.name, &*sam.said)];
    assert_eq!(mayas.vouchers(&maya.name, &maya.said, friends.into_iter(), NOW), [&*sam.name]);

    // Ann hears of it from Maya's profile, and counts it once Sam is her friend too.
    let mut anns = book_of(&ann);
    let profile = Json::Map(mayas.to_tell(&ann.name, NOW));
    anns.heard_carried(&maya.name, &maya.said, &profile, NOW, |_| None);
    assert!(anns.vouchers(&maya.name, &maya.said, [].into_iter(), NOW).is_empty());
    assert_eq!(anns.vouchers(&maya.name, &maya.said, friends.into_iter(), NOW), [&*sam.name]);
    assert!(anns.vouchers(&maya.name, &maya.said, friends.into_iter(), NOW + 365 * DAY).is_empty(), "a year on");
    assert!(anns.vouchers(&maya.name, &sam.said, friends.into_iter(), NOW).is_empty(), "about another key");

    // Sam takes it back: the old one sent again does not bring it back.
    assert!(mayas.heard(&sam.vouch(&maya, false, NOW).whole(), &sam.name, &sam.said, NOW));
    assert!(!mayas.heard(&word.whole(), &sam.name, &sam.said, NOW));
    anns.heard_carried(&maya.name, &maya.said, &Json::Map(mayas.to_tell(&ann.name, NOW)), NOW, |_| None);
    anns.heard_carried(&maya.name, &maya.said, &json!({"vo": Json::List(Vec::new())}), NOW, |_| None);
    assert!(anns.vouchers(&maya.name, &maya.said, friends.into_iter(), NOW).is_empty());
}

#[test]
fn only_those_who_were_told_of_a_vouch_are_told_it_is_gone() {
    let (maya, sam, ann, bob) = (person(1), person(2), person(3), person(4));
    let mut book = book_of(&maya);
    assert_eq!(book.owes(NOW), None, "nothing to tell of");
    book.heard(&sam.vouch(&maya, true, NOW - 1).whole(), &sam.name, &sam.said, NOW);
    let hash = book.owes(NOW).unwrap();
    book.told(&ann.name, NOW);
    book.told_all(hash);
    assert_eq!((book.owes(NOW), told(&book, &ann, "vo")), (None, vec![sam.name.clone()]));
    book.forget(&sam.name, NOW);
    assert!(book.owes(NOW).is_some());
    assert_eq!((told(&book, &ann, "vd"), told(&book, &bob, "vd")), (vec![sam.name.clone()], vec![]));
    assert!(book.to_tell(&ann.name, NOW + 365 * DAY).get("vd").is_none(), "for a year");

    // One that had run out is gone already, and nobody counts it.
    let mut book = book_of(&maya);
    book.heard(&sam.vouch(&maya, true, NOW - 1).whole(), &sam.name, &sam.said, NOW);
    book.told(&ann.name, NOW);
    book.forget(&sam.name, NOW + 365 * DAY);
    assert!(book.to_tell(&ann.name, NOW + 365 * DAY).get("vd").is_none());

    // One who hides them tells of none, now or when they are gone.
    let mut book = book_of(&maya);
    book.heard(&sam.vouch(&maya, true, NOW - 1).whole(), &sam.name, &sam.said, NOW);
    book.hide(true);
    book.told(&ann.name, NOW);
    let all = book.to_tell(&ann.name, NOW);
    assert_eq!(Json::Map(all).to_string(), "{\"vo\":[],\"vh\":1}");
    book.forget(&sam.name, NOW);
    assert!(told(&book, &ann, "vd").is_empty());
}

#[test]
fn a_devices_own_word_is_later_than_any_other_devices() {
    let (maya, sam) = (person(1), person(2));
    let mut book = book_of(&maya);
    let ahead = maya.vouch(&sam, true, NOW + 9);
    book.heard_carried(
        &sam.name,
        &sam.said,
        &json!({"vo": vec![json!({"b": maya.name.as_str(), "t": ahead.at, "s": base64::encode(&ahead.signature)})]}),
        NOW,
        |_| None,
    );
    assert_eq!(book.given_to(&sam.name, &sam.said, NOW), Some(&ahead));
    let mut word = book.word(&sam.name, &sam.said, false, NOW);
    assert_eq!((word.at, word.said), (NOW + 10, false));
    word.signature = maya.sign(&word.words_to_sign(&sam.said));
    book.give(word);
    assert_eq!(book.given_to(&sam.name, &sam.said, NOW), None);

    // Another's word is not taken for its own, and its other devices are told the newest of many.
    let anns = Json::List(vec![person(3).vouch(&sam, true, NOW + 20).whole()]);
    assert!(!book.heard_own(&anns, NOW, |_| Some(sam.said.clone())));
    let mut many = book_of(&maya);
    (0..200).for_each(|n| many.give(Vouch { of: format!("{n:032x}"), at: NOW - n, ..maya.vouch(&sam, true, NOW) }));
    let own = many.own(NOW);
    assert_eq!((own.len(), own[0].get("t").unwrap().int(), own[127].get("t").unwrap().int()), (128, Some(NOW), Some(NOW - 127)));

    // Its other device hears it, and has nothing to add.
    let mut other = book_of(&maya);
    let own = Json::List(book.own(NOW));
    let key_of = |name: &str| (name == sam.name).then(|| sam.said.clone());
    assert!(book.knows_more(&Json::Null, NOW) && !other.knows_more(&own, NOW));
    assert!(!other.heard_own(&own, NOW, |_| None), "about no friend here");
    assert!(other.heard_own(&own, NOW, key_of) && !other.heard_own(&own, NOW, key_of) && !book.knows_more(&Json::List(other.own(NOW)), NOW));
}

#[test]
fn a_book_keeps_the_newest_and_what_it_does_not_know() {
    let (maya, sam) = (person(1), person(2));
    let nobody = |n: i64| format!("{n:032x}");
    let words =
        |from: i64, to: i64| Json::List((from..to).map(|n| json!({"b": nobody(n), "t": NOW - 1000 + n, "s": base64::encode(&[1; 64])})).collect());
    let count = |book: &mut Vouches, part: &str| {
        let kept = Json::read(&book.write(NOW)).unwrap();
        kept.get(part).and_then(|part| part.get(&sam.name)).map_or(0, |all| all.list().map_or_else(|| all.map().unwrap().0.len(), <[_]>::len))
    };
    let mut book = book_of(&maya);
    book.heard_carried(&sam.name, &sam.said, &json!({"vo": words(1, 64)}), NOW, |_| None);
    assert_eq!(count(&mut book, "carried"), 63);
    book.heard_carried(&sam.name, &sam.said, &json!({"vo": words(100, 400)}), NOW, |_| None);
    assert_eq!(count(&mut book, "carried"), 64);
    let kept = Json::read(&book.write(NOW)).unwrap();
    let oldest = kept.get("carried").unwrap().get(&sam.name).unwrap().list().unwrap().iter().map(|word| word.get("t").unwrap().int().unwrap()).min();
    assert_eq!(oldest, Some(NOW - 1000 + 164), "of the first hundred and twenty-eight said, the newest");

    // Those a friend says they dropped: names only, at a time that can be, and no more than are carried.
    let ahead = json!({"vo": words(0, 0), "vd": Map(vec![(nobody(1), (NOW + DAY + 1).into()), (nobody(2), (NOW - 365 * DAY).into())])});
    book.heard_carried(&sam.name, &sam.said, &ahead, NOW, |_| None);
    assert_eq!(count(&mut book, "fl"), 0);
    for part in 0..3 {
        let gone = |n: i64| (if n % 2 == 0 { nobody(n) } else { format!("nobody {n}") }, Json::from(NOW - n));
        book.heard_carried(
            &sam.name,
            &sam.said,
            &json!({"vo": words(0, 0), "vd": Map((part * 128..(part + 1) * 128).map(gone).collect())}),
            NOW,
            |_| None,
        );
        assert_eq!(count(&mut book, "fl"), [64, 128, 128][part as usize]);
    }

    // A vouch from before its voucher was dropped is not counted, however it came to be kept.
    let short = json!({"b": sam.name.as_str(), "t": NOW - 5, "s": base64::encode(&sam.vouch(&person(3), true, NOW - 5).signature)});
    for (dropped, counted) in [(NOW - 5, 1), (NOW - 4, 0)] {
        let ann = person(3);
        let mut kept = Map::default();
        kept.set("carried", Map(vec![(ann.name.clone(), vec![short.clone()].into())]));
        kept.set("fl", Map(vec![(ann.name.clone(), Map(vec![(sam.name.clone(), dropped.into())]).into())]));
        let book = Vouches::read(&maya.name, &maya.said, &Json::Map(kept).to_string());
        assert_eq!(book.vouchers(&ann.name, &ann.said, [(&*sam.name, &*sam.said)].into_iter(), NOW).len(), counted);
    }

    // A part that is no such thing leaves the others as they were, and one of a newer version is kept.
    let kept = format!(r#"{{"given":7,"held":[1,{}],"newer":{{"b":[1.0]}},"hide":true,"dr":[]}}"#, sam.vouch(&maya, true, NOW).whole());
    let mut book = Vouches::read(&maya.name, &maya.said, &kept);
    assert_eq!(book.vouchers(&maya.name, &maya.said, [(&*sam.name, &*sam.said)].into_iter(), NOW), [&*sam.name]);
    assert!(book.write(NOW).ends_with(r#"}],"carried":{},"hide":true,"newer":{"b":[1.0]}}"#));
}

// --- whatever anyone sends ------------------------------------------------------------------------------------------------------

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides as u64) as usize
    }
    /// A text with some of its letters left out, doubled or made others.
    fn spoil(&mut self, text: &str) -> String {
        const ODD: [&str; 22] =
            ["%", "\\", "@", "#", "?", "/", ":", "[", "]", " ", "..", "é", "🚀", "\n", "\0", "%ff", "&", "=", "-", "9", "\"", "{}"];
        let mut letters: Vec<String> = text.chars().map(String::from).collect();
        for _ in 0..=self.roll(3) {
            let at = self.roll(letters.len() + 1);
            match self.roll(4) {
                0 => letters.truncate(at),
                1 => drop(letters.splice(at..(at + self.roll(9)).min(letters.len()), [])),
                2 => letters.insert(at, ODD[self.roll(ODD.len())].into()),
                _ => letters[at..].iter_mut().take(1).for_each(|letter| *letter = ODD[self.roll(ODD.len())].into()),
            }
        }
        letters.concat()
    }
    /// Anything, `deep` deep at most.
    fn any(&mut self, deep: usize) -> Json {
        match self.roll(if deep > 0 { 11 } else { 8 }) {
            0 => Json::Null,
            1 => (self.roll(2) == 0).into(),
            2 => [0, 1, -1, NOW, 1 << 53, i64::MAX, i64::MIN][self.roll(7)].into(),
            3 => [1.0, 0.5, -1.0, 1e300][self.roll(4)].into(),
            4 => "".into(),
            5 => person(self.roll(3) + 1).name.into(),
            6 => person(self.roll(3) + 1).said.into(),
            7 => Json::Halves(vec![0xd800, 0x61]),
            8 => Json::List((0..self.roll(4)).map(|_| self.any(deep - 1)).collect()),
            9 => Json::List(vec![self.any(0); 300]),
            _ => Json::Map(Map((0..self.roll(4)).map(|_| (["b", "f", "t", "s", "x", "vo"][self.roll(6)].into(), self.any(deep - 1))).collect())),
        }
    }
    /// The same with a part of it, however deep, made anything.
    fn change(&mut self, json: &mut Json) {
        let inside: Vec<&mut Json> = match json {
            Json::List(all) if self.roll(8) > 0 => all.iter_mut().collect(),
            Json::Map(all) if self.roll(8) > 0 => all.0.iter_mut().map(|(_, one)| one).collect(),
            _ => Vec::new(),
        };
        let count = inside.len();
        match inside.into_iter().nth(self.roll(count.max(1))) {
            Some(one) => self.change(one),
            None => *json = self.any(3),
        }
    }
}

#[test]
fn nothing_anyone_sends_breaks_a_rule() {
    let mut dice = Dice(0x5eed);
    let (maya, sam) = (person(1), person(2));
    let mut home = HomeRecord::unsigned(maya.key, vec!["wss://gogho.st/hub".into()], 7, NOW).unwrap();
    home.signature = maya.sign(&home.words_to_sign());
    let mut moved = Move::unsigned(maya.key, sam.key, "", NOW).unwrap();
    moved.old_signature = maya.sign(&moved.words_to_sign());
    moved.new_signature = sam.sign(&moved.words_to_countersign());
    let wallet = WalletWord::unsigned(143, "0x70997970c51812dc3a010c7d01b50e0d17dc79c8", None, NOW).unwrap();
    let card = json!({"s": "ab".repeat(32), "a": vec![json!({"n": "a.jpg", "z": 5})]});
    let vouch = sam.vouch(&maya, true, NOW).whole();
    let profile = json!({"vo": vec![vouch.clone()], "vh": 0, "vd": json!({"abababababababababababababababab": NOW})});
    let times = json!({"abababababababababababababababab": NOW});
    let kept = json!({
        "given": vec![maya.vouch(&sam, true, NOW).whole()], "held": vec![vouch.clone()], "carried": json!({"abababababababababababababababab": vec![vouch.clone()]}),
        "cu": times.clone(), "dr": times.clone(), "st": json!({"b": vec!["c"]}), "dt": json!({"b": vec!["c"]}), "lc": "x", "fl": json!({"b": times}),
    });
    for json in [home.to_json(), moved.to_json(), wallet.to_json(), card, vouch, profile, kept] {
        for _ in 0..1500 {
            let mut json = json.clone();
            dice.change(&mut json);
            let now = if dice.roll(9) == 0 { [i64::MIN, i64::MAX, 0][dice.roll(3)] } else { NOW };
            // A record that was changed is only believed where nothing that is signed was.
            assert!(HomeRecord::check(&json, now, None, None).is_none_or(|it| it == home));
            assert!(Move::check(&json, now, None).is_none_or(|it| it == moved));
            newer_wallet(None, &json, &maya.name, &maya.said, now);
            FileCard::from_json(&json).map(|card| card.said());
            let mut book = Vouches::read(&maya.name, &maya.said, &json.to_string());
            book.heard(&json, &sam.name, &sam.said, now);
            book.heard_carried(&sam.name, &sam.said, &json, now, |_| Some(sam.said.clone()));
            book.heard_own(&json, now, |_| Some(sam.said.clone()));
            let _ = (book.knows_more(&json, now), book.owes(now), book.word(&sam.name, &sam.said, true, now));
            let kept = book.write(now);
            assert_eq!(Vouches::read(&maya.name, &maya.said, &kept).write(now), kept, "read as it was written");
        }
    }
    let relay = format!("ghost-relay://{}?n={}&via=wss%3A%2F%2Fgogho.st%2Fhub", "ab".repeat(16), "cd".repeat(32));
    let link = add_link("maya", Some(&maya.name), Some("relay.example.com:8443"), Some("K7PQ2MXR"));
    for text in [
        "wss://relay.example.com:8443/hub",
        "ws://[fd00::5]:7787/hub",
        "maya@relay.example.com",
        &relay,
        &relay_link(&relay),
        &link,
        &link.replace("add/", "add/@"),
    ] {
        for _ in 0..3000 {
            let text = dice.spoil(text);
            assert!(canonical(&text).is_none_or(|it| canonical(&it) == Some(it.clone())));
            assert!(Hosted::read(&text).is_none_or(|it| Hosted::read(&it.to_string()) == Some(it.clone())));
            assert!(relay_from_link(&text).is_none_or(|it| relay_from_link(&relay_link(&it)) == Some(it.clone())));
            assert!(AddLink::read(&text).is_none_or(|it| is_username(&it.username) && it.relay.is_none_or(|relay| hub_of_host(&relay).is_some())));
            assert!(!may_ask(&text) || is_relay_host(&text));
            let _ = (
                host_of_home(&text),
                split_username(&text),
                is_local_hub(&text),
                compare_safety(&text, &text),
                read_wallet(&text),
                FileCard::read(&text),
            );
            assert!(body_is_part(&text));
        }
    }
}

/// A list shows of a message no more than is in it.
fn body_is_part(body: &str) -> bool {
    body.contains(preview(body))
}

/// Plain display strings recorded from SafetyNumber.groups in v0.16.6.
#[test]
fn a_safety_number_is_read_in_whole_groups() {
    assert_eq!(super::safety_kept_name(), "safety_verified");
    assert!(super::safety_groups("").is_empty());
    assert!(super::safety_groups("123").is_empty());
    assert_eq!(super::safety_groups("123456"), ["12345"]);
    assert_eq!(super::safety_groups("00000012340999"), ["00000", "01234"]);
}
