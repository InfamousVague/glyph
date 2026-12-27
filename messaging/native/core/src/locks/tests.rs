//! What the app's lock did when it was recorded, replayed (`vectors/locks_v1.json`), and each rule by itself.
use super::code::{base32, code, link, read_base32, step_of};
use super::key::{Answer, attested, client_hash, count, is_signed, point};
use super::lock::{Do, Lock, Trouble, shows_words};
use super::record::{Record, wait_after};
use crate::crypto::tests::fix;
use crate::files::{hex, unhex};
use crate::json;
use crate::json::Json;
use crate::text::base64;
use std::sync::LazyLock;

/// What was recorded. A long text that is in it more than once is written once, and `<3>` stands for the fourth of them.
pub fn recorded(text: &str) -> Json {
    let said = Json::read(text).unwrap();
    let again: Vec<_> = said.get("again").unwrap().list().unwrap().iter().map(|it| it.str().unwrap()).collect();
    let mut parts = text.split('<');
    let mut whole = parts.next().unwrap().to_owned();
    for part in parts {
        match part.split_once('>').and_then(|(at, rest)| Some((again.get(at.parse::<usize>().ok()?)?, rest))) {
            Some((word, rest)) => whole.extend([word, rest]),
            None => whole.extend(["<", part]),
        }
    }
    Json::read(&whole).unwrap()
}

static FILE: LazyLock<Json> = LazyLock::new(|| recorded(include_str!("../../vectors/locks_v1.json")));

fn rows(what: &str) -> &'static [Json] {
    FILE.get(what).unwrap().list().unwrap()
}
pub fn row(it: &Json) -> &[Json] {
    it.list().unwrap()
}
pub fn bytes(it: &Json) -> Vec<u8> {
    unhex(it.str().unwrap()).unwrap()
}
fn int(it: &Json) -> i64 {
    it.int().unwrap()
}

#[test]
fn a_record_is_read_and_written_as_ever() {
    for one in rows("records") {
        let [text, said] = row(one) else { panic!() };
        let record = text.str().and_then(Record::read);
        assert_eq!(record.map(|it| it.text().to_string()).as_deref(), said.str(), "{text}");
    }
}

#[test]
fn a_pin_a_code_and_a_wait_are_what_they_were() {
    let [pin, salt, memory, passes, hash] = rows("hash") else { panic!() };
    fix(&bytes(salt));
    let mut lock = Lock::new(None, 0);
    let stretch = lock.set_pin(pin.str().unwrap()).unwrap();
    assert_eq!((i64::from(stretch.memory), i64::from(stretch.passes)), (int(memory), int(passes)));
    assert_eq!(*stretch.work(), bytes(hash));

    for one in rows("waits") {
        assert_eq!(wait_after(int(&row(one)[0])), int(&row(one)[1]));
    }
    for one in rows("base32") {
        assert_eq!(read_base32(row(one)[0].str().unwrap()).map(|it| hex(&it)).as_deref(), row(one)[1].str(), "{one}");
    }
    for one in rows("codes") {
        let [secret, at, typed, after, step] = row(one) else { panic!() };
        let bytes = read_base32(secret.str().unwrap()).unwrap();
        assert_eq!(base32(&bytes).as_str(), secret.str().unwrap());
        assert_eq!(step_of(&bytes, typed.str().unwrap(), int(at), int(after)), step.int(), "{one}");
    }
    for one in rows("links") {
        assert_eq!(link(&base32(b"12345678901234567890"), row(one)[0].str().unwrap()).as_str(), row(one)[1].str().unwrap());
    }
}

#[test]
fn a_security_key_is_believed_as_ever() {
    for one in rows("points") {
        assert_eq!(point(&bytes(&row(one)[0])).map(|it| hex(&it)).as_deref(), row(one)[1].str(), "{one}");
    }
    for one in rows("attested") {
        assert_eq!(attested(&bytes(&row(one)[0])).map(|it| hex(&it)).as_deref(), row(one)[1].str(), "{one}");
    }
    for one in rows("checks") {
        let [at, seen, signature, challenge, client, good, counted] = row(one) else { panic!() };
        let (at, seen) = (bytes(at).try_into().unwrap(), bytes(seen));
        let is_good = is_signed(&at, &seen, &bytes(signature), &bytes(challenge), client.str().map(str::as_bytes));
        assert_eq!((Json::from(is_good), count(&seen)), (good.clone(), int(counted)), "{one}");
    }
}

/// The app with its lock: what is kept, on a disk that may take nothing more, and what was done since the last step.
struct App {
    lock: Lock,
    kept: Option<String>,
    broken: bool,
    trouble: Option<Trouble>,
    wrote: Vec<Json>,
    said: Vec<Json>,
    /// A choice that could not be kept.
    refused: bool,
}

impl App {
    fn done(&mut self) {
        for one in self.lock.todo() {
            let text = match &one {
                Do::Say(how) => {
                    self.said.push(how.as_str().into());
                    continue;
                }
                Do::Keep(text) => text.to_string(),
                Do::Change(text) => text.as_ref().map(|it| it.to_string()).unwrap_or_default(),
            };
            self.wrote.push(text.as_str().into());
            if !self.broken {
                self.kept = Some(text);
            }
            if let Do::Change(_) = one {
                self.refused = self.broken;
                self.lock.changed(!self.broken);
                self.done();
            }
        }
    }

    fn step(&mut self, step: &Json) -> Json {
        let (now, op) = (int(step.get("now").unwrap()), row(step.get("op").unwrap()));
        let word = |at: usize| op[at].str().unwrap();
        let yes = |at: usize| op[at] == true.into();
        let hash = || bytes(step.get("hash").unwrap());
        if let Some(random) = step.get("random") {
            fix(&bytes(random));
        }
        let lock = &mut self.lock;
        match word(0) {
            "broken" => self.broken = true,
            "mended" => self.broken = false,
            "start" => {
                assert_eq!(op[1].str(), self.kept.as_deref());
                (*lock, self.trouble) = (Lock::new(self.kept.as_deref(), now), None);
                self.said.clear();
            }
            "set" => {
                let is_pin = lock.set_pin(word(1)).is_some_and(|_| lock.stretched(&hash(), now));
                self.refused = !is_pin;
            }
            "pin" => return (lock.try_pin(word(1), yes(2), now).is_some() && lock.stretched(&hash(), now)).into(),
            "finger" => {
                let asked = lock.ask_finger();
                lock.finger(asked && yes(1));
                return (asked && yes(1)).into();
            }
            "code" => return lock.code(word(1), now).into(),
            "key" => {
                if lock.ask_key(now).is_none() {
                    return false.into();
                }
                let came = lock.key(answer(step).as_ref(), now);
                self.trouble = came.err();
                return (came == Ok(true)).into();
            }
            "add" => {
                lock.ask_new_key().unwrap();
                let answer = answer(step);
                let came = lock.add_key(word(1), answer.as_ref());
                self.trouble = came.err();
                return (came == Ok(true)).then(|| answer.unwrap().id).into();
            }
            "after" => _ = lock.lock_after(int(&op[1])),
            "fingers" => _ = lock.take_finger(yes(1)),
            "turn on" => return lock.ask_for_code(word(1), word(2), now).into(),
            "turn off" => _ = lock.ask_for_no_code(),
            "rename" => _ = lock.rename_key(word(1), word(2)),
            "drop" => _ = lock.remove_key(word(1)),
            "lock" => lock.lock(),
            "remove" => _ = lock.remove(),
            "away" => lock.leave(yes(1), now),
            "back" => lock.come_back(now),
            "tick" => lock.tick(now),
            _ => panic!("{step}"),
        }
        Json::Null
    }

    fn stands(&self, now: i64) -> Json {
        let lock = &self.lock;
        let trouble = self.trouble.map(|it| match it {
            Trouble::Pin => "pin",
            Trouble::NoKey => "noKey",
            Trouble::OtherKey => "otherKey",
            Trouble::Bad => "bad",
        });
        let names: Vec<_> = lock.keys().map(|(_, name)| name).collect();
        json!([
            lock.is_set(),
            lock.locked(),
            lock.is_halfway(),
            lock.fails(),
            lock.wait(now),
            lock.after(),
            lock.takes_finger(),
            lock.has_code(),
            names,
            trouble,
        ])
    }
}

fn answer(step: &Json) -> Option<Answer> {
    let it = step.get("answer").filter(|it| !it.is_null())?;
    let of = |key| it.get_str(key).map(Into::into);
    let id = it.get_str("id").unwrap_or_default().into();
    Some(Answer { id, public: of("pub"), seen: of("authData"), signature: of("sig"), client: of("clientData"), error: of("error") })
}

#[test]
fn it_locks_and_opens_as_ever() {
    for day in rows("days") {
        let lock = Lock::new(None, 0);
        let mut app = App { lock, kept: None, broken: false, trouble: None, wrote: vec![], said: vec![], refused: false };
        for step in row(day.get("steps").unwrap()) {
            let mut gave = app.step(step);
            app.done();
            if std::mem::take(&mut app.refused) {
                gave = if step.get("answer").is_some() { Json::Null } else { "refused".into() };
            }
            let list = |key| step.get(key).cloned().unwrap_or(Json::List(vec![]));
            assert_eq!(gave, step.get("gave").cloned().unwrap_or(Json::Null), "{step}");
            assert_eq!(Json::List(std::mem::take(&mut app.wrote)), list("wrote"), "{step}");
            assert_eq!(Json::List(std::mem::take(&mut app.said)), list("said"), "{step}");
            assert_eq!(app.stands(int(step.get("now").unwrap())), *step.get("is").unwrap(), "{step}");
        }
    }
}

/// Made from the number before, the same each time.
pub struct Dice(pub u64);

impl Dice {
    pub fn below(&mut self, most: usize) -> usize {
        self.0 = self.0.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(0x1405_7b7e_f767_814f);
        (self.0 >> 33) as usize % most
    }
    pub fn one<T: Clone>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())].clone()
    }
    pub fn bytes(&mut self, most: usize) -> Vec<u8> {
        (0..self.below(most)).map(|_| self.below(256) as u8).collect()
    }
    /// A map with some of these keys, each with something that may or may not belong there.
    pub fn json(&mut self, keys: &[&str], deep: usize) -> Json {
        let count = self.below(keys.len() + 2);
        Json::Map(crate::json::Map((0..count).map(|_| (self.one(keys).into(), self.any(keys, deep))).collect()))
    }
    fn any(&mut self, keys: &[&str], deep: usize) -> Json {
        match self.below(10) {
            0 => Json::Null,
            1 => (self.below(2) == 1).into(),
            2 => self.one(&[0, 1, 2, -1, i64::MAX, i64::MIN, 1 << 40]).into(),
            3 => self.one(&[1.0, -0.5, 1e300]).into(),
            4 | 5 => self.one(&["", "one", "0123456789abcdef0123456789abcdef", "\u{202e}\u{1f600}", "AAAA"]).into(),
            6 => "x".repeat(self.below(3000)).into(),
            7 if deep > 0 => (0..self.below(4)).map(|_| self.any(keys, deep - 1)).collect::<Vec<_>>().into(),
            8 if deep > 0 => self.json(keys, deep - 1),
            _ => 1.into(),
        }
    }
}

const NOW: i64 = 1_797_000_000_000;
const PIN: &str = "2468";
const SECRET: &str = "JBSWY3DPEHPK3PXP";

/// A lock whose PIN is [`PIN`], and whose hash is told by [`hash`] instead of being made.
fn set() -> Lock {
    let mut lock = Lock::new(None, NOW);
    assert!(lock.set_pin(PIN).is_some() && lock.stretched(&hash(PIN), NOW));
    lock.changed(true);
    lock
}
fn hash(pin: &str) -> Vec<u8> {
    crate::crypto::sha256(pin.as_bytes())
}
fn try_pin(lock: &mut Lock, pin: &str, now: i64) -> bool {
    lock.try_pin(pin, true, now).is_some_and(|it| lock.stretched(&hash(&it.pin), now))
}
/// What of it is kept by now.
fn kept(lock: &mut Lock) -> Option<String> {
    let text = |one: Do| match one {
        Do::Keep(it) | Do::Change(Some(it)) => Some(it.to_string()),
        _ => None,
    };
    lock.todo().into_iter().filter_map(text).next_back()
}
fn code_of(now: i64) -> String {
    code(&read_base32(SECRET).unwrap(), now / 30_000)
}

#[test]
fn a_pin_is_four_to_eight_digits() {
    for (pin, is_one) in
        [("1234", true), ("12345678", true), ("123", false), ("123456789", false), ("12a4", false), ("١٢٣٤", false), ("", false), (" 1234", false)]
    {
        assert_eq!(Lock::new(None, NOW).set_pin(pin).is_some(), is_one, "{pin}");
        // One that can't be the PIN is a wrong try all the same.
        let mut lock = set();
        lock.lock();
        assert_eq!((try_pin(&mut lock, pin, NOW), lock.fails()), (false, 1), "{pin}");
    }
}

#[test]
fn wrong_tries_and_the_wait_last_across_starts() {
    let mut lock = set();
    let mut now = NOW;
    lock.lock();
    for (fails, wait) in [(1, 0), (2, 0), (3, 0), (4, 0), (5, 30_000), (6, 60_000), (7, 300_000), (8, 900_000), (9, 3_600_000), (10, 3_600_000)] {
        assert!(!try_pin(&mut lock, "1111", now));
        assert_eq!((lock.fails(), lock.wait(now)), (fails, wait));
        lock = Lock::new(kept(&mut lock).as_deref(), now);
        assert_eq!((lock.fails(), lock.wait(now), lock.locked()), (fails, wait, true));
        if wait > 0 {
            // Not even the right one is looked at, and none is counted.
            assert!(!try_pin(&mut lock, PIN, now + wait - 1));
            assert_eq!((lock.fails(), kept(&mut lock)), (fails, None));
        }
        now += wait;
    }
    assert!(try_pin(&mut lock, PIN, now));
    assert_eq!((lock.fails(), lock.locked()), (0, false));
    assert!(kept(&mut lock).unwrap().contains(r#""fails":0,"until":0"#));
}

#[test]
fn a_clock_set_back_ends_no_wait_and_makes_none_longer() {
    let mut lock = set();
    lock.lock();
    (0..5).for_each(|_| assert!(!try_pin(&mut lock, "1111", NOW)));
    let text = kept(&mut lock);
    let then = NOW - 90 * crate::time::DAY;
    let mut lock = Lock::new(text.as_deref(), then);
    assert_eq!(lock.wait(then), 30_000);
    assert!(kept(&mut lock).unwrap().contains(&format!(r#""until":{}"#, then + 30_000)));
    assert!(!try_pin(&mut lock, PIN, then + 29_999));
    assert!(try_pin(&mut lock, PIN, then + 30_000));
}

#[test]
fn a_right_pin_gives_no_new_tries_at_the_second_step() {
    let mut lock = set();
    assert!(!lock.ask_for_code(SECRET, "x", NOW) && !lock.ask_for_code("not base 32!", &code_of(NOW), NOW));
    assert!(lock.ask_for_code(SECRET, &code_of(NOW), NOW));
    lock.changed(true);
    lock.lock();
    assert!(!lock.code(&code_of(NOW + 60_000), NOW + 60_000), "the PIN comes first");
    for fails in 1..5 {
        assert!(try_pin(&mut lock, PIN, NOW));
        assert!(lock.is_halfway() && lock.locked());
        assert_eq!((lock.code("000000", NOW), lock.fails()), (false, fails));
    }
    // The one it was turned on with is used, and so is each that opened it.
    assert!(!lock.code(&code_of(NOW), NOW));
    let now = NOW + 60_000;
    assert_eq!((lock.fails(), lock.code(&code_of(now), NOW + 29_999), lock.fails()), (5, false, 5));
    assert!(lock.code(&code_of(now), now));
    assert_eq!((lock.locked(), lock.fails()), (false, 0));
    lock.lock();
    assert!(try_pin(&mut lock, PIN, now) && !lock.code(&code_of(now), now));
    // Without it, the PIN is enough again.
    lock = Lock::new(kept(&mut lock).as_deref(), now);
    assert!(lock.has_code() && lock.ask_for_no_code());
    lock.changed(true);
    assert!(try_pin(&mut lock, PIN, now) && !lock.locked());
}

#[test]
fn a_choice_counts_once_it_is_kept() {
    let mut lock = set();
    assert!(lock.lock_after(300));
    assert_eq!(lock.after(), 60);
    assert!(!lock.take_finger(true), "one is on its way");
    assert!(lock.try_pin(PIN, true, NOW).is_none(), "and no PIN is looked at");
    lock.changed(false);
    assert_eq!((lock.after(), lock.fails()), (60, 0));
    assert!(!lock.lock_after(300 + 1) && !lock.lock_after(60), "what is none, and what it is already");
    assert!(lock.lock_after(300));
    lock.changed(true);
    assert!(lock.remove() && lock.is_set());
    lock.changed(false);
    assert!(lock.is_set());
    // Whoever forgot their PIN signs out, and the lock goes with the account.
    lock.lock();
    assert!(lock.remove());
    lock.changed(true);
    assert!(!lock.is_set() && !lock.locked());
    // A new PIN keeps the choices.
    let mut lock = set();
    lock.take_finger(true);
    lock.changed(true);
    assert!(!lock.ask_finger(), "it is open");
    assert!(lock.set_pin("9876").is_some() && lock.stretched(&hash("9876"), NOW));
    lock.changed(true);
    lock.lock();
    assert!(lock.takes_finger() && !try_pin(&mut lock, PIN, NOW) && try_pin(&mut lock, "9876", NOW));
}

#[test]
fn it_locks_when_it_was_left_as_long_as_the_person_said() {
    let mut lock = set();
    lock.todo();
    let said = |lock: &mut Lock| lock.todo().into_iter().filter_map(|it| if let Do::Say(it) = it { Some(it) } else { None }).next_back();
    lock.leave(false, NOW);
    assert_eq!((said(&mut lock), lock.wake()), (Some((NOW + 60_000).to_string()), Some(NOW + 60_000)));
    lock.come_back(NOW + 59_999);
    assert_eq!((lock.locked(), said(&mut lock).as_deref(), lock.wake()), (false, Some("open"), None));
    lock.leave(false, NOW);
    lock.come_back(NOW + 60_000);
    assert_eq!((lock.locked(), said(&mut lock).as_deref()), (true, Some("on")));
    // A clock that went back says nothing of how long it was.
    let mut lock = set();
    lock.leave(false, NOW);
    lock.come_back(NOW - 1);
    assert!(lock.locked());

    // At once: but a window that is only behind another has ten seconds, for as long as it is only that.
    let at_once = || {
        let mut lock = set();
        lock.lock_after(0);
        lock.changed(true);
        lock
    };
    let mut lock = at_once();
    lock.leave(false, NOW);
    assert!(lock.locked());
    let mut lock = at_once();
    lock.leave(true, NOW);
    lock.tick(NOW + 9_999);
    assert!(!lock.locked());
    lock.leave(false, NOW + 1);
    assert!(lock.locked());

    // What the system asks is over the app then, and the person didn't leave.
    let mut lock = at_once();
    assert!(lock.begin_prompt() && !lock.begin_prompt());
    lock.leave(false, NOW);
    assert!(!lock.locked());
    lock.end_prompt();
    lock.leave(false, NOW);
    assert!(lock.locked());
}

/// A security key, as the system hands on what it says.
struct Token(Vec<u8>);

impl Token {
    fn seen(&self, count: u32, more: &[u8]) -> Vec<u8> {
        [&crate::crypto::sha256(b"satellite.im")[..], &[if more.is_empty() { 1 } else { 0x41 }], &count.to_be_bytes(), more].concat()
    }
    fn made(&self) -> Answer {
        use p256::elliptic_curve::sec1::ToSec1Point;
        let public = p256::PublicKey::from_sec1_bytes(&crate::crypto::public_key(&self.0).unwrap()).unwrap().to_sec1_point(false);
        let point = public.as_bytes();
        let cose = [&[0xa5, 1, 2, 3, 0x26, 0x20, 1, 0x21, 0x58, 32], &point[1..33], &[0x22, 0x58, 32], &point[33..]].concat();
        Answer { id: "key".into(), public: Some(base64::for_link(&cose)), ..Answer::default() }
    }
    fn signs(&self, challenge: &[u8], count: u32) -> Answer {
        let seen = self.seen(count, &[]);
        let signature = crate::crypto::sign(&self.0, &[&seen[..], &client_hash(challenge)].concat()).unwrap();
        let of = |half: &[u8]| [&[2, 33, 0], half].concat();
        let der = [&[0x30, 70][..], &of(&signature[..32]), &of(&signature[32..])].concat();
        Answer { id: "key".into(), seen: Some(base64::for_link(&seen)), signature: Some(base64::for_link(&der)), ..Answer::default() }
    }
}

#[test]
fn a_security_key_opens_it_for_this_asking_alone() {
    let token = Token(crate::crypto::new_key().to_vec());
    let mut lock = set();
    assert!(lock.ask_new_key().is_some() && lock.ask_new_key().is_none());
    assert_eq!(lock.add_key("  ", Some(&token.made())), Ok(true));
    lock.changed(true);
    assert_eq!(lock.keys().collect::<Vec<_>>(), [("key", "Security key")]);
    lock.lock();
    assert!(lock.ask_key(NOW).is_none(), "the PIN comes first");
    assert!(try_pin(&mut lock, PIN, NOW));
    let challenge = lock.ask_key(NOW).unwrap();
    assert!(lock.ask_key(NOW).is_none());
    // What the person puts away, or the system refuses, is no wrong try.
    assert_eq!(lock.key(None, NOW), Ok(false));
    assert_eq!(lock.key(Some(&token.signs(&challenge, 5)), NOW), Ok(false), "nothing is asked");
    for (word, trouble) in [("pin", Trouble::Pin), ("noKey", Trouble::NoKey), ("otherKey", Trouble::OtherKey), ("else", Trouble::NoKey)] {
        lock.ask_key(NOW).unwrap();
        assert_eq!(lock.key(Some(&Answer { error: Some(word.into()), ..Answer::default() }), NOW), Err(trouble));
    }
    assert_eq!(lock.fails(), 0);
    lock.ask_key(NOW).unwrap();
    assert_eq!((lock.key(Some(&token.signs(&challenge, 5)), NOW), lock.fails()), (Err(Trouble::Bad), 1), "it signed another asking");
    let challenge = lock.ask_key(NOW).unwrap();
    assert_eq!((lock.key(Some(&token.signs(&challenge, 5)), NOW), lock.locked(), lock.fails()), (Ok(true), false, 0));
    // A key that counts has to count on.
    lock.lock();
    assert!(try_pin(&mut lock, PIN, NOW));
    for (count, opens) in [(5, false), (0, false), (6, true)] {
        let challenge = lock.ask_key(NOW).unwrap();
        assert_eq!(lock.key(Some(&token.signs(&challenge, count)), NOW).is_ok(), opens);
    }
    assert!(lock.rename_key("key", " Green ") && !lock.locked());
    lock.changed(true);
    assert!(!lock.rename_key("key", " ") && !lock.rename_key("none", "x") && !lock.remove_key("none"));
    assert_eq!(lock.keys().next(), Some(("key", "Green")));
    assert!(lock.remove_key("key"));
    lock.changed(true);
    lock.lock();
    assert!(try_pin(&mut lock, PIN, NOW) && !lock.locked());
}

#[test]
fn a_hash_that_asks_for_too_much_is_never_right() {
    let text = kept(&mut {
        let mut lock = set();
        lock.lock_after(300);
        lock
    })
    .unwrap();
    for (was, is) in [("\"m\":19456", "\"m\":9000000000000"), ("\"t\":2", "\"t\":4000000000"), ("\"m\":19456", "\"m\":1048577")] {
        let mut lock = Lock::new(Some(&text.replace(was, is)), NOW);
        assert!(lock.locked());
        assert_eq!((try_pin(&mut lock, PIN, NOW), lock.fails()), (false, 1), "{is}");
    }
    let mut short = Record::read(&text).unwrap();
    short.salt = "00".repeat(7);
    let mut lock = Lock::new(Some(&short.text()), NOW);
    assert!(lock.try_pin(PIN, true, NOW).is_none() && lock.fails() == 1);
    // A lower cost, as an older version may have made it, is taken as it is; and what a later one keeps besides stays.
    let later = text.replace("\"m\":19456", "\"m\":8").replace("\"v\":2", "\"v\":3,\"later\":[\"ü\"]");
    let mut lock = Lock::new(Some(&later), NOW);
    assert_eq!(lock.try_pin(PIN, true, NOW).map(|it| it.work().len()), Some(32));
    assert!(!lock.stretched(&hash("1111"), NOW));
    assert!(kept(&mut lock).unwrap().ends_with(r#""fails":1,"until":0,"later":["ü"]}"#));
}

#[test]
fn words_are_shown_outside_it_only_while_it_is_open_here() {
    for (said, here, widget, shows) in [
        ("", false, true, true),
        ("on", true, false, false),
        ("open", true, true, true),
        ("open", false, false, false),
        ("1797000000001", false, false, true),
        ("1797000000001", true, true, false),
        ("1797000000000", true, false, false),
        ("soon", true, false, false),
    ] {
        assert_eq!(shows_words(said, here, widget, NOW), shows, "{said}");
    }
}

/// Whatever is kept, typed or said by a key, nothing falls over, and nothing but the PIN opens it.
#[test]
fn nothing_opens_it_but_what_was_set() {
    let mut dice = Dice(3);
    let good = kept(&mut {
        let mut lock = set();
        lock.ask_for_code(SECRET, &code_of(NOW), NOW);
        lock
    })
    .unwrap();
    let token = Token(crate::crypto::new_key().to_vec());
    let mut lock = Lock::new(Some(&good), NOW);
    let mut now = NOW;
    for _ in 0..20_000 {
        now += dice.one(&[0, 1, 40_000, 4_000_000, -9, -1 << 40, 1 << 40]);
        now = now.clamp(0, 1 << 50);
        match dice.below(12) {
            0 => {
                let keys =
                    ["v", "kdf", "salt", "hash", "m", "t", "after", "bio", "fails", "until", "code", "codeStep", "keyUser", "keys", "id", "xy", "n"];
                let mut it = Json::read(&good).unwrap();
                if let (Json::Map(it), Json::Map(odd)) = (&mut it, dice.json(&keys, 2)) {
                    odd.0.into_iter().for_each(|(key, one)| it.set(&key, one));
                }
                _ = Record::read(&it.to_string()).map(|it| it.text());
            }
            1 => _ = try_pin(&mut lock, dice.one(&["1111", "", "24680", "2468 ", "9".repeat(5000).as_str()]), now),
            2 => _ = lock.code(dice.one(&["000000", "", "12345", "١٢٣٤٥٦"]), now),
            3 => lock.leave(dice.below(2) == 0, now),
            4 => lock.come_back(now),
            5 => lock.tick(now),
            6 => _ = lock.finger(false),
            7 => _ = (lock.ask_finger(), lock.stretched(&dice.bytes(40), now)),
            8 => {
                let mut part = || Some(base64::for_link(&dice.bytes(90)));
                let answer = Answer { id: "key".into(), public: part(), seen: part(), signature: part(), client: part(), error: None };
                _ = (
                    lock.ask_key(now),
                    lock.key(Some(&answer), now),
                    lock.add_key("x", Some(&answer)),
                    lock.key(Some(&token.signs(&[0; 32], 9)), now),
                );
            }
            9 => _ = lock.try_pin(PIN, true, now),
            10 => lock = Lock::new(kept(&mut lock).as_deref().or(Some(&good)), now),
            _ => _ = (point(&dice.bytes(80)), attested(&dice.bytes(200)), lock.wake(), lock.wait(now)),
        }
        assert!(lock.locked());
    }
    assert_eq!(point(&[0x81; 5000]), None);
    assert_eq!(point(&[0xbb, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 1, 1]), None);
}

#[test]
fn settings_wait_for_the_store_and_the_timer_covers_the_app() {
    use super::{lock_after, lock_begin, lock_changed, lock_leave, lock_pin, lock_state, lock_stretched};
    use crate::running::tests::Device;
    let mut device = Device::new([]);
    device.turn(|core| lock_begin(core, None));
    let task = device.turn(|core| lock_pin(core, "1234", true, false)).unwrap();
    assert!(device.turn(|core| lock_stretched(core, task.number, &[1; 32])));
    assert!(!lock_state(&device.core).is_set);
    device.turn(|core| lock_changed(core, true));
    assert!(lock_state(&device.core).is_set);
    device.turn(|core| lock_after(core, 0));
    device.turn(|core| lock_changed(core, false));
    assert_eq!(lock_state(&device.core).after, 60);
    device.turn(|core| lock_leave(core, false));
    device.wait(59_999, |_| {});
    assert!(!lock_state(&device.core).locked);
    device.wait(1, |_| {});
    assert!(lock_state(&device.core).locked);
}

#[test]
fn a_fingerprint_answers_only_the_prompt_in_this_run() {
    use super::{lock_begin, lock_biometric, lock_changed, lock_finger, lock_finger_given, lock_now, lock_pin, lock_state, lock_stretched};
    use crate::running::tests::Device;
    let mut device = Device::new([]);
    device.turn(|core| lock_begin(core, None));
    let task = device.turn(|core| lock_pin(core, PIN, true, false)).unwrap();
    assert!(device.turn(|core| lock_stretched(core, task.number, &[1; 32])));
    device.turn(|core| lock_changed(core, true));
    device.turn(|core| lock_biometric(core, true));
    device.turn(|core| lock_changed(core, true));
    device.turn(lock_now);
    assert!(!device.turn(|core| lock_finger_given(core, true, true)));
    assert!(lock_state(&device.core).locked);
    assert!(device.turn(|core| lock_finger(core, true)));
    assert!(device.turn(|core| lock_finger_given(core, true, true)));
    assert!(!lock_state(&device.core).locked);
    device.turn(lock_now);
    assert!(!device.turn(|core| lock_finger_given(core, true, true)));
    assert!(lock_state(&device.core).locked);
}
