use super::super::connect::*;
use super::super::told::Why;
use super::*;
use crate::crypto::curve25519::shared_public;
use crate::crypto::tests::fix;
use crate::json;
use crate::time::{DAY, HOUR};

/// What whoever runs the connection hears of the line.
pub enum Back {
    Opened,
    NotOpened,
    Heard(String),
}

impl Back {
    pub fn tell(self, it: &mut Connect, now: i64) {
        match self {
            Self::Opened => it.opened(now),
            Self::NotOpened => it.not_opened(false, now),
            Self::Heard(text) => it.heard(&text, now),
        }
    }
}

/// A wallet, and the relay it is reached by.
pub struct Phone {
    pub is_up: bool,
    /// The relay takes what is said, and says nothing.
    pub is_dead: bool,
    /// The wallet says yes to being paired with, and to lasting longer.
    pub agrees: bool,
    own: [u8; 32],
    pair: Option<[u8; 32]>,
    pub key: Option<[u8; 32]>,
    pub accounts: Vec<String>,
    pub methods: Vec<&'static str>,
    /// How long the session is to last, in seconds.
    lasts: i64,
    /// What it says to a request: the member of its answer, and that.
    pub says: Option<(&'static str, Json)>,
    /// What the app said to the relay, and to the wallet.
    pub frames: Vec<Json>,
    pub letters: Vec<Json>,
    pub dialled: Vec<String>,
    /// What waits at the relay for when it is asked for.
    pub held: Vec<Json>,
}

impl Phone {
    pub fn new() -> Self {
        Self {
            is_up: true,
            is_dead: false,
            agrees: true,
            own: [7; 32],
            pair: None,
            key: None,
            accounts: [1, 143].iter().map(|chain| format!("eip155:{chain}:{WALLET}")).collect(),
            methods: vec![SEND, SIGN],
            lasts: 7 * 86_400,
            says: None,
            frames: Vec::new(),
            letters: Vec::new(),
            dialled: Vec::new(),
            held: Vec::new(),
        }
    }
    /// Points the wallet at the app's link.
    pub fn scan(&mut self, link: &str) {
        self.pair = Some(unhex(link.rsplit_once("symKey=").unwrap().1).unwrap().try_into().unwrap());
    }

    /// What comes back of what the app does.
    pub fn hear(&mut self, what: &Do) -> Vec<Back> {
        match what {
            Do::Dial(at) => {
                self.dialled.push(at.clone());
                vec![if self.is_up { Back::Opened } else { Back::NotOpened }]
            }
            Do::Say(frame) => self.frame(&Json::read(frame).unwrap_or(Json::Null)),
            _ => Vec::new(),
        }
    }
    fn frame(&mut self, said: &Json) -> Vec<Back> {
        self.frames.push(said.clone());
        let (Some(method), Some(params), false) = (said.get_str("method"), said.get("params"), self.is_dead) else { return Vec::new() };
        let result = match method {
            "irn_batchSubscribe" => list(at(params, "topics")).iter().enumerate().map(|(at, _)| format!("sub-{at}")).collect::<Vec<_>>().into(),
            "irn_batchFetchMessages" => json!({"messages": std::mem::take(&mut self.held), "hasMore": false}),
            _ => true.into(),
        };
        let mut back = vec![Back::Heard(json!({"id": at(said, "id").clone(), "jsonrpc": "2.0", "result": result}).to_string())];
        let words = |key: [u8; 32]| open(params.get_str("message")?, Some(&key), None);
        if let Some(words) = [self.pair, self.key].into_iter().flatten().find_map(words) {
            let [tag, ttl, prompt] = ["tag", "ttl", "prompt"].map(|key| at(params, key).clone());
            self.letters.push(json!({"tag": tag, "ttl": ttl, "prompt": prompt, "words": &*words}));
            back.extend(self.letter(&Json::read(&words).unwrap()));
        }
        back
    }
    fn letter(&mut self, said: &Json) -> Vec<Back> {
        let id = at(said, "id").clone();
        match said.get_str("method") {
            Some("wc_sessionPropose") if self.agrees => {
                let theirs = key(at(at(at(said, "params"), "proposer"), "publicKey"));
                self.key = session_key(&self.own, &theirs);
                let yes = json!({"id": id, "jsonrpc": "2.0", "result": json!({"relay": json!({"protocol": "irn"}), "responderPublicKey": hex(&shared_public(&self.own))})});
                vec![self.write(&self.pair.unwrap(), &yes), self.settle()]
            }
            Some("wc_sessionRequest") => self.says.clone().map(|(key, one)| self.answer(id, key, one)).into_iter().collect(),
            Some("wc_sessionExtend") if self.agrees => vec![self.answer(id, "result", true.into())],
            _ => Vec::new(),
        }
    }
    fn settle(&self) -> Back {
        let peer = json!({
            "name": "Test Wallet", "description": "A wallet for tests", "url": "https://wallet.example",
            "icons": json!(["https://wallet.example/icon.png"]), "redirect": json!({"universal": "https://wallet.example/"}),
        });
        self.tell(
            "wc_sessionSettle",
            json!({"controller": json!({"metadata": peer}), "namespaces": self.shares(), "expiry": NOW / 1000 + self.lasts}),
        )
    }
    pub fn shares(&self) -> Json {
        json!({"eip155": json!({"accounts": self.accounts.clone(), "methods": self.methods.clone()})})
    }
    pub fn answer(&self, id: Json, key: &str, one: Json) -> Back {
        let words = json::Map(vec![("id".into(), id), ("jsonrpc".into(), "2.0".into()), (key.into(), one)]);
        self.write(&self.key.unwrap(), &Json::Map(words))
    }
    /// Something the wallet says by itself.
    pub fn tell(&self, method: &str, params: Json) -> Back {
        self.write(&self.key.unwrap(), &json!({"id": 1_764_000_000_000_111, "jsonrpc": "2.0", "method": method, "params": params}))
    }
    fn write(&self, key: &[u8; 32], words: &Json) -> Back {
        // The relay's own numbers are longer than any number here can be.
        let data = json!({"topic": topic_of(key), "message": seal(key, &words.to_string())});
        let said = json!({"jsonrpc": "2.0", "method": "irn_subscription", "params": json!({"id": "sub-0", "data": data})}).to_string();
        Back::Heard(format!("{{\"id\":9999999999999999901,{}", &said[1..]))
    }
}

pub const WALLET: &str = "0xfB6916095ca1df60bB79Ce92cE3Ea74c37c5d359";

struct Line {
    it: Connect,
    phone: Phone,
    now: i64,
    done: Vec<Do>,
}

impl Line {
    fn new() -> Self {
        Self::with(setup(), None)
    }
    fn with(setup: Setup, session: Option<Session>) -> Self {
        Self { it: Connect::new(setup, [3; 32], session), phone: Phone::new(), now: NOW, done: Vec::new() }
    }
    /// One that is connected.
    fn connected() -> Self {
        let mut line = Self::new();
        line.pair();
        assert_eq!(line.done(), [Do::Changed]);
        line
    }
    fn pair(&mut self) {
        self.it.start(vec!["eip155:143".into()], self.now);
        self.phone.scan(&self.it.link().unwrap());
        self.go();
    }
    fn go(&mut self) {
        loop {
            let all = self.it.take();
            if all.is_empty() {
                return;
            }
            for what in all {
                for back in self.phone.hear(&what) {
                    back.tell(&mut self.it, self.now);
                }
                if !matches!(what, Do::Dial(_) | Do::Say(_)) {
                    self.done.push(what);
                }
            }
        }
    }
    fn tell(&mut self, back: Back) {
        back.tell(&mut self.it, self.now);
        self.go();
    }
    fn wait(&mut self, until: i64) {
        while let Some(at) = self.it.next().filter(|at| *at <= until) {
            assert!(at > self.now || self.now == NOW, "it wakes again and again");
            self.now = at;
            self.it.tick(at);
            self.go();
        }
        self.now = until;
    }
    fn ask(&mut self) -> i64 {
        let id = self.it.next_id(self.now);
        self.it.request(id, "eip155:143", SIGN, sign_params("hello", WALLET), self.now);
        self.go();
        id
    }
    fn done(&mut self) -> Vec<Do> {
        std::mem::take(&mut self.done)
    }
    fn methods(&self) -> Vec<&str> {
        self.phone.frames.iter().filter_map(|it| it.get_str("method")).collect()
    }
}

#[test]
fn letters_are_sealed_and_opened_as_they_were() {
    for case in all("seals") {
        let [key, own, theirs] = ["key", "own", "theirs"].map(|name| super::key(at(case, name)));
        assert_eq!(topic_of(&key), text(at(case, "topic")));
        assert_eq!(hex(&session_key(&own, &theirs).unwrap()), text(at(case, "shared")));
        fix(&unhex(text(at(case, "nonce"))).unwrap());
        assert_eq!(seal(&key, text(at(case, "words"))), text(at(case, "sealed")));
        for odd in list(at(case, "odd")) {
            let [letter, words] = list(odd) else { panic!() };
            assert_eq!(Json::from(open(&letter.text().unwrap(), Some(&key), Some(&own))), *words, "{letter}");
        }
    }
    for case in all("base58") {
        let [bytes, words] = list(case) else { panic!() };
        assert_eq!(base58(&unhex(text(bytes)).unwrap()), text(words));
    }
}

#[test]
fn the_relay_is_shown_the_same_token() {
    for case in all("tokens") {
        let [seed, nonce] = ["seed", "nonce"].map(|name| key(at(case, name)));
        let now = number(at(case, "at"));
        assert_eq!(relay_token(&seed, now, &nonce), text(at(case, "token")));
        let app = at(case, "has_app").bool().unwrap().then(|| ("packageName".into(), "com.infamousvague.ghostmessaging".into()));
        let mut it = Connect::new(Setup { agent: "wc-2/uplink-dart-1.0.0/macos/macos".into(), app, ..setup() }, seed, None);
        // The first bytes are the pairing's key and its own, then a letter's, and then the token's.
        fix(&[&[1; 76][..], &nonce].concat());
        it.start(vec!["eip155:143".into()], now);
        assert_eq!(it.take(), [Do::Dial(text(at(case, "address")).into())]);
    }
}

#[test]
fn what_a_wallet_shares_and_refuses_is_read_as_it_was() {
    for case in all("namespaces") {
        let [said, accounts, methods] = list(case) else { panic!() };
        assert_eq!([accounts_of(Some(said)), methods_of(Some(said))].map(Json::from), [accounts.clone(), methods.clone()]);
    }
    for case in all("errors") {
        let [code, why] = list(case) else { panic!() };
        let why = match text(why) {
            "declined" => Why::Declined,
            "reconnect" => Why::Reconnect,
            _ => Why::Refused("no".into()),
        };
        assert_eq!(refusal(&json!({"code": code.clone(), "message": "no"})), why);
    }
}

#[test]
fn a_session_begins_with_a_link_and_ends_with_a_word() {
    let mut line = Line::connected();
    let session = line.it.session().unwrap().clone();
    assert_eq!((session.address_on(143), session.peer.name.as_str()), (Some(WALLET), "Test Wallet"));
    assert_eq!(line.it.link(), None);
    line.phone.says = Some(("result", "0xaa".into()));
    let id = line.ask();
    assert_eq!(line.it.wallet_link(Some(id)).unwrap(), format!("https://wallet.example/wc?requestId={id}&sessionTopic={}", session.topic));
    assert_eq!(line.done(), [Do::Answer(id, Ok("0xaa".into()))]);
    line.it.disconnect(line.now);
    line.go();
    assert_eq!((line.done(), line.it.session()), (vec![Do::Changed], None));
    assert_eq!(number(at(line.phone.letters.last().unwrap(), "tag")), 1112);
    // Nothing can be asked of it any more.
    let id = line.ask();
    assert_eq!(line.done(), [Do::Answer(id, Err(Why::Ended))]);
}

#[test]
fn nothing_is_dialled_without_a_project_or_a_reason() {
    let mut line = Line::with(Setup { project: String::new(), ..setup() }, None);
    line.it.start(vec!["eip155:143".into()], NOW);
    line.go();
    assert_eq!(line.done(), [Do::NotConnected(Why::TurnedAway)]);
    let mut line = Line::new();
    line.it.wake(NOW);
    line.wait(NOW + DAY);
    assert_eq!(line.phone.dialled.len(), 0);
}

#[test]
fn a_pairing_that_nobody_takes_ends_in_five_minutes() {
    let mut line = Line::new();
    line.phone.agrees = false;
    line.pair();
    line.wait(NOW + 299_000);
    assert_eq!(line.done(), []);
    line.wait(NOW + 300_000);
    assert_eq!((line.done(), line.it.link()), (vec![Do::NotConnected(Why::NoAnswer)], None));
    // One that the person gave up says nothing.
    line.pair();
    line.it.cancel(line.now);
    line.go();
    assert_eq!(line.done(), []);
}

#[test]
fn a_session_comes_of_a_yes_to_what_was_asked_and_of_what_is_shared() {
    let mut line = Line::new();
    line.phone.agrees = false;
    line.pair();
    let asked = Json::read(text(at(&line.phone.letters[0], "words"))).unwrap();
    let (id, theirs) = (at(&asked, "id").clone(), key(at(at(at(&asked, "params"), "proposer"), "publicKey")));
    line.phone.key = session_key(&line.phone.own, &theirs);
    for (id, params, is_there) in [(5.into(), json!({}), false), (id.clone(), 5.into(), false), (id, line.phone.shares(), true)] {
        let yes = json!({"id": id, "result": json!({"responderPublicKey": hex(&shared_public(&line.phone.own))})});
        line.tell(line.phone.write(&line.phone.pair.unwrap(), &yes));
        let params = if is_there { json!({"namespaces": params}) } else { params };
        line.tell(line.phone.tell("wc_sessionSettle", params));
        assert_eq!(line.it.session().is_some(), is_there);
        assert_eq!(line.it.link().is_some(), !is_there);
    }
}

#[test]
fn a_wallet_without_the_chain_is_not_connected() {
    let mut line = Line::new();
    line.phone.accounts = vec![format!("eip155:1:{WALLET}")];
    line.pair();
    assert_eq!((line.done(), line.it.session()), (vec![Do::NotConnected(Why::NoAccount)], None));
    assert_eq!(number(at(line.phone.letters.last().unwrap(), "tag")), 1112);
}

#[test]
fn a_letter_is_read_once_and_only_under_its_own_key() {
    let mut line = Line::connected();
    let id = line.ask();
    let yes = line.phone.answer(id.into(), "result", "0xaa".into());
    let Back::Heard(frame) = yes else { panic!() };
    line.tell(Back::Heard(frame.clone()));
    line.tell(Back::Heard(frame));
    assert_eq!(line.done(), [Do::Answer(id, Ok("0xaa".into()))]);
    // Someone who knows the topic and not the key says nothing that counts.
    let topic = line.it.session().unwrap().topic.clone();
    let words = json!({"id": 1, "jsonrpc": "2.0", "method": "wc_sessionDelete", "params": json!({})}).to_string();
    let data = json!({"topic": topic, "message": seal(&[9; 32], &words)});
    line.tell(Back::Heard(json!({"id": 5, "method": "irn_subscription", "params": json!({"data": data})}).to_string()));
    assert_eq!(line.done(), []);
    assert!(line.it.session().is_some());
    // The relay is told that it was heard, by its own number as it wrote it.
    assert!(line.phone.frames.iter().any(|it| it.get("result").is_some() && it.get("id") != Some(&Json::Int(5))));
}

#[test]
fn what_the_wallet_says_of_itself_changes_the_session() {
    let other = "0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed";
    let mut line = Line::connected();
    line.phone.accounts.push(format!("eip155:143:{other}"));
    line.tell(line.phone.tell("wc_sessionUpdate", json!({"namespaces": line.phone.shares()})));
    let event = |whom: &str| json!({"event": json!({"name": "accountsChanged", "data": json!([format!("eip155:143:{whom}")])})});
    line.tell(line.phone.tell("wc_sessionEvent", event(other)));
    assert_eq!((line.done(), line.it.session().unwrap().address_on(143)), (vec![Do::Changed, Do::Changed], Some(other)));
    // An account that it doesn't share is none it can turn to, and one with no accounts at all shares what it did.
    line.tell(line.phone.tell("wc_sessionEvent", event(MAYA.to_lowercase().replace('5', "6").as_str())));
    line.tell(line.phone.tell("wc_sessionUpdate", json!({"namespaces": json!({})})));
    assert_eq!((line.done(), line.it.session().unwrap().address_on(143)), (vec![], Some(other)));
    line.tell(line.phone.tell("wc_sessionDelete", json!({})));
    assert_eq!((line.done(), line.it.session()), (vec![Do::Changed], None));
}

#[test]
fn a_session_lasts_a_week_where_the_wallet_says_no_time_that_can_be() {
    for (lasts, days) in [(30 * 86_400, 30), (500 * 86_400, 7), (0, 7), (-5, 7)] {
        let mut line = Line::new();
        line.phone.lasts = lasts;
        line.pair();
        assert_eq!(line.it.session().unwrap().expiry, NOW / 1000 + days * 86_400);
    }
}

#[test]
fn a_session_is_made_longer_and_one_that_is_over_is_gone() {
    let mut line = Line::connected();
    let end = line.it.session().unwrap().expiry;
    // It isn't asked for before half of its week is gone, and then once an hour.
    line.now = NOW + 3 * DAY;
    line.it.wake(line.now);
    line.go();
    assert!(!line.phone.letters.iter().any(|it| number(at(it, "tag")) == 1106));
    line.now = NOW + 5 * DAY;
    line.it.wake(line.now);
    line.go();
    assert_eq!((line.done(), line.it.session().unwrap().expiry), (vec![Do::Changed], end + 5 * 86_400));
    line.phone.agrees = false;
    line.now += 5 * DAY;
    for (wait, times) in [(0, 2), (HOUR - 1, 2), (1, 3)] {
        line.now += wait;
        line.it.wake(line.now);
        line.go();
        assert_eq!(line.phone.letters.iter().filter(|it| number(at(it, "tag")) == 1106).count(), times);
    }
    line.now += 8 * DAY;
    line.it.wake(line.now);
    line.go();
    assert_eq!((line.done(), line.it.session()), (vec![Do::Changed], None));
}

#[test]
fn a_line_that_drops_is_dialled_again_a_little_later_each_time() {
    let mut line = Line::connected();
    let id = line.ask();
    line.phone.is_up = false;
    line.it.closed(None, line.now);
    let before = line.phone.dialled.len();
    let mut at = Vec::new();
    while at.len() < 7 {
        line.wait(line.it.next().unwrap());
        at.push((line.now - NOW) / 1000);
    }
    assert_eq!(at, [1, 3, 8, 18, 38, 68, 98]);
    assert_eq!(line.phone.dialled.len() - before, 7);
    // What had left the device may have arrived: it is still waited for, and what was said meanwhile is asked for.
    let Back::Heard(yes) = line.phone.answer(id.into(), "result", "0xaa".into()) else { panic!() };
    line.phone.held.push(at_path(&Json::read(&yes.replace("9999999999999999901", "1")).unwrap()));
    line.phone.is_up = true;
    line.wait(line.it.next().unwrap());
    assert_eq!(line.done(), [Do::Answer(id, Ok("0xaa".into()))]);
}
fn at_path(frame: &Json) -> Json {
    at(at(frame, "params"), "data").clone()
}

#[test]
fn what_never_left_the_device_is_not_waited_for() {
    let mut line = Line::connected();
    line.it.closed(None, line.now);
    line.phone.is_up = false;
    let id = line.ask();
    assert_eq!(line.done(), [Do::Answer(id, Err(Why::Silent))]);
    // Nobody waits, so nobody dials.
    line.wait(NOW + HOUR);
    assert_eq!(line.phone.dialled.len(), 2);
    // A relay that turns the app away says so.
    line.pair();
    assert_eq!(line.done(), [Do::NotConnected(Why::Silent)]);
    line.phone.is_up = true;
    line.phone.is_dead = true;
    line.pair();
    line.it.closed(Some(3000), line.now);
    line.go();
    assert_eq!(line.done(), [Do::NotConnected(Why::TurnedAway)]);
}

#[test]
fn a_relay_that_says_nothing_for_fifteen_seconds_is_hung_up_on() {
    let mut line = Line::connected();
    line.phone.is_dead = true;
    let id = line.ask();
    line.wait(NOW + 14_999);
    assert_eq!(line.done(), []);
    line.wait(NOW + 15_000);
    assert_eq!(line.done(), [Do::HangUp]);
    // The wallet has as long as the request is good for, and a yes may come later still.
    line.phone.is_dead = false;
    line.wait(NOW + 330_000);
    assert_eq!(line.done(), [Do::Answer(id, Err(Why::NoAnswer))]);
    line.tell(line.phone.answer(id.into(), "result", "0xaa".into()));
    assert_eq!(line.done(), [Do::Answer(id, Ok("0xaa".into()))]);
    // The person may tire of it first.
    let id = line.ask();
    line.it.stop_waiting(id);
    line.it.stop_waiting(id);
    line.go();
    assert_eq!(line.done(), [Do::Answer(id, Err(Why::NoAnswer))]);
}

#[test]
fn the_line_is_let_go_of_once_nobody_looks() {
    let mut line = Line::connected();
    line.it.hold();
    line.it.release(line.now);
    line.it.hold();
    line.wait(NOW + 45_000);
    assert_eq!(line.done(), []);
    line.it.release(line.now);
    line.wait(line.now + 45_000);
    assert_eq!((line.done(), line.it.next()), (vec![Do::HangUp], None));
}

#[test]
fn another_wallet_takes_the_place_of_the_first() {
    let mut line = Line::connected();
    let first = line.it.session().unwrap().topic.clone();
    line.pair();
    assert_eq!(line.done(), [Do::Changed]);
    assert_ne!(line.it.session().unwrap().topic, first);
    let left = line.phone.frames.iter().filter(|it| it.get_str("method") == Some("irn_unsubscribe"));
    assert!(left.map(|it| at(at(it, "params"), "topic")).any(|topic| topic.str() == Some(&first)));
    assert!(line.methods().iter().all(|it| it.starts_with("irn_")));
}
