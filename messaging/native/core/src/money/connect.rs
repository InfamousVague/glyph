//! A wallet of someone else's making, connected over WalletConnect. The two leave sealed letters for each other at its
//! relay, under names (topics) that are the hashes of the keys the letters are sealed with, so the relay reads none of
//! them. [`Connect`] pairs with a wallet by a link that the person hands it, holds the session that comes of it, and
//! asks the wallet for what the app needs. It opens no socket: what is to be said stands in what it is asked for.
use super::told::Why;
use super::tx::{hexed, is_address};
use crate::crypto::curve25519::{shared_public, shared_secret, sign, signer_public};
use crate::crypto::seals::{chacha_seal, chacha_unseal};
use crate::crypto::{hkdf, random, sha256};
use crate::files::{hex, is_hex, unhex};
use crate::json;
use crate::json::Json;
use crate::relays::address::escaped;
use crate::text::{base64, is_gap, units};
use crate::time::HOUR;
use std::collections::VecDeque;

const RELAY: &str = "wss://relay.walletconnect.org";

/// Lengths of time in seconds, as WalletConnect counts them.
const FIVE_MINUTES: i64 = 300;
const DAY: i64 = 86_400;
const WEEK: i64 = 7 * DAY;

/// How long the relay has for an answer, in milliseconds as all that follow. One that takes longer is a dead line.
const ANSWER: i64 = 15_000;
/// How long the wallet has: as long as what it is asked is good for, and a little more.
const WALLET: i64 = (FIVE_MINUTES + 30) * 1000;
/// When what may have been held back is asked for, once a wallet said yes.
const SETTLE: i64 = 3_000;
/// How long the line stays with nobody looking.
const REST: i64 = 45_000;
/// How long it stays down before each next try.
const AGAIN: [i64; 6] = [1_000, 2_000, 5_000, 10_000, 20_000, 30_000];
/// How many letters are remembered, so that one given twice is read once.
const SEEN: usize = 400;
/// How often the relay may say that it holds more.
const ROUNDS: u32 = 8;

pub const SEND: &str = "eth_sendTransaction";
pub const SIGN: &str = "personal_sign";

/// What each letter is, as the relay is told; and its answer has the next number.
const PROPOSE: i64 = 1100;
const SETTLED: i64 = 1103;
const UPDATED: i64 = 1105;
const EXTEND: i64 = 1106;
const EXTENDED: i64 = 1107;
const REQUEST: i64 = 1108;
const NOTED: i64 = 1111;
const DELETE: i64 = 1112;
const DELETED: i64 = 1113;
const PINGED: i64 = 1115;

pub(super) fn valid_project(project: &str) -> bool {
    is_hex(project, 32)
}

// The seals.

pub fn topic_of(key: &[u8; 32]) -> String {
    hex(&sha256(key))
}

/// The key of a session, from this side's private key and the wallet's public one.
pub(super) fn session_key(own: &[u8; 32], theirs: &[u8; 32]) -> Option<[u8; 32]> {
    hkdf(&shared_secret(own, theirs)?, &[], &[], 32).try_into().ok()
}

/// A letter under a key that both have.
pub fn seal(key: &[u8; 32], words: &str) -> String {
    let nonce = random::<12>();
    base64::encode(&[&[0][..], &nonce, &chacha_seal(key, &nonce, &[], words.as_bytes())].concat())
}

/// What a letter says. One of the first kind is under `key`; one of the second names a public key, and is opened by what
/// that and `own` share. A letter that isn't sealed is not believed.
pub fn open(letter: &str, key: Option<&[u8; 32]>, own: Option<&[u8; 32]>) -> Option<String> {
    let plain = letter.trim_matches(is_gap).trim_end_matches('=').replace('-', "+").replace('_', "/");
    let all = base64::decode(&format!("{plain}{}", "=".repeat((4 - plain.len() % 4) % 4)))?;
    let (key, sealed) = match all.split_first()? {
        (0, rest) => (*key?, rest),
        (1, rest) => (session_key(own?, rest.first_chunk()?)?, &rest[32..]),
        _ => return None,
    };
    let (nonce, sealed) = sealed.split_at_checked(12)?;
    String::from_utf8(chacha_unseal(&key, nonce, &[], sealed)?).ok()
}

pub(crate) fn base58(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 58] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
    let mut digits: Vec<u32> = Vec::new();
    for byte in bytes {
        let mut carry = u32::from(*byte);
        for digit in &mut digits {
            carry += *digit << 8;
            (*digit, carry) = (carry % 58, carry / 58);
        }
        while carry > 0 {
            digits.push(carry % 58);
            carry /= 58;
        }
    }
    let empty = bytes.iter().take_while(|byte| **byte == 0).map(|_| 0);
    empty.chain(digits.into_iter().rev()).map(|digit| LETTERS[digit as usize] as char).collect()
}

/// What this install shows the relay to be let in, for a day: signed by a key of its own that says nothing of the person.
pub fn relay_token(seed: &[u8; 32], now: i64, once: &[u8; 32]) -> String {
    let from = now / 1000 - 60;
    let name = format!("did:key:z{}", base58(&[&[0xed, 1][..], &signer_public(seed)].concat()));
    let head = json!({"alg": "EdDSA", "typ": "JWT"}).to_string();
    let body = json!({"iss": name, "sub": hex(once), "aud": RELAY, "iat": from, "exp": from + DAY}).to_string();
    let signed = format!("{}.{}", base64::for_link(head.as_bytes()), base64::for_link(body.as_bytes()));
    format!("{signed}.{}", base64::for_link(&sign(seed, signed.as_bytes())))
}

// Who is on the other side.

/// What a wallet says of itself. It is shown, and trusted no further.
#[derive(Clone, Debug, PartialEq)]
pub struct Peer {
    pub name: String,
    pub url: String,
    pub about: String,
    pub icon: String,
    /// The link that brings the wallet's app to the front.
    pub link: String,
}

/// Its words on one line, without marks that aren't seen or turn text round.
fn plain_words(said: Option<&Json>, most: usize) -> String {
    let hidden = |c: char| matches!(c, '\u{0}'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}');
    let said = said.and_then(Json::text).unwrap_or_default();
    let words: Vec<_> = said.split(|c| hidden(c) || is_gap(c)).filter(|word| !word.is_empty()).collect();
    units::trim(&units::start(&words.join(" "), most)).into()
}

/// A link to a page on the web; empty for any other.
fn web_link(said: Option<&Json>) -> String {
    let link = said.and_then(Json::str).filter(|it| units::length(it) <= 300).map(units::trim).unwrap_or_default();
    let rest = link.split_at_checked(8).filter(|it| it.0.eq_ignore_ascii_case("https://")).map(|it| it.1);
    let host = rest.and_then(|rest| rest.split(['/', '?', '#']).next()).unwrap_or_default();
    let named = host.contains('.') && host.bytes().all(|c| c.is_ascii_alphanumeric() || b".-:".contains(&c));
    if named && link.bytes().all(|c| c.is_ascii_graphic()) { link.into() } else { String::new() }
}

impl Peer {
    fn new(name: String) -> Self {
        let name = if name.is_empty() { "Wallet".into() } else { name };
        Self { name, url: String::new(), about: String::new(), icon: String::new(), link: String::new() }
    }
    pub fn of_metadata(said: Option<&Json>) -> Self {
        let get = |key| said?.get(key);
        Self {
            url: web_link(get("url")),
            about: plain_words(get("description"), 200),
            icon: web_link(get("icons").and_then(|icons| icons.list()?.first())),
            link: web_link(get("redirect").and_then(|redirect| redirect.get("universal"))),
            ..Self::new(plain_words(get("name"), 60))
        }
    }
    pub(super) fn read(kept: Option<&Json>) -> Self {
        let get = |key| kept?.get(key);
        Self {
            url: plain_words(get("u"), 200),
            about: plain_words(get("d"), 200),
            icon: plain_words(get("i"), 300),
            link: web_link(get("l")),
            ..Self::new(plain_words(get("n"), 60))
        }
    }
    pub(super) fn write(&self) -> Json {
        let [n, u, d, i, l] = [&self.name, &self.url, &self.about, &self.icon, &self.link].map(String::as_str);
        json!({"n": n, "u": u, "d": d, "i": i, "l": l})
    }
}

/// The chain and the address of an account as a wallet names it, such as `eip155:143:0x…`.
fn read_account(said: &str) -> Option<(i64, &str)> {
    let (chain, address) = said.strip_prefix("eip155:")?.split_once(':')?;
    let good = (1..=9).contains(&chain.len()) && !chain.starts_with('0') && chain.bytes().all(|c| c.is_ascii_digit());
    (good && is_address(address)).then_some(())?;
    Some((chain.parse().ok()?, address))
}

/// What a wallet shares under `key` for each kind of chain, each once.
fn shared<'a>(namespaces: Option<&'a Json>, key: &str, most: usize, good: impl Fn(&str) -> bool) -> Vec<String> {
    let lists = namespaces.map(Json::members).unwrap_or_default().iter().filter_map(|(_, one)| one.get(key)?.list());
    let mut all: Vec<String> = Vec::new();
    for one in lists.flat_map(|list: &'a [Json]| list.iter().take(most)).filter_map(Json::str) {
        if good(one) && !all.iter().any(|had| had == one) {
            all.push(one.into());
        }
    }
    all
}
pub(super) fn accounts_of(namespaces: Option<&Json>) -> Vec<String> {
    shared(namespaces, "accounts", 200, |it| read_account(it).is_some())
}
pub(super) fn methods_of(namespaces: Option<&Json>) -> Vec<String> {
    shared(namespaces, "methods", 100, |it| units::length(it) <= 80)
}

/// A wallet that is connected.
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub topic: String,
    key: [u8; 32],
    pub peer: Peer,
    accounts: Vec<String>,
    /// In seconds.
    pub expiry: i64,
    /// The account in use there, where it said.
    active: String,
    methods: Vec<String>,
}

impl Session {
    pub fn read(kept: &Json) -> Option<Self> {
        let key = unhex(kept.get_str("k")?)?.try_into().ok()?;
        let texts = |key| kept.get(key).and_then(Json::list).unwrap_or_default().iter().filter_map(|it| Some(it.str()?.to_owned()));
        let accounts: Vec<_> = texts("a").filter(|it| read_account(it).is_some()).collect();
        let topic = kept.get_str("t").filter(|topic| topic_of(&key) == *topic && !accounts.is_empty())?.into();
        Some(Self {
            topic,
            key,
            peer: Peer::read(kept.get("p")),
            accounts,
            expiry: kept.get("e")?.int()?,
            active: kept.get_str("c").unwrap_or_default().into(),
            methods: texts("m").collect(),
        })
    }
    pub fn write(&self) -> Json {
        let mut all = json!({
            "t": self.topic.as_str(), "k": hex(&self.key), "p": self.peer.write(), "a": self.accounts.clone(), "e": self.expiry,
        })
        .into_map();
        if !self.active.is_empty() {
            all.set("c", self.active.as_str());
        }
        if !self.methods.is_empty() {
            all.set("m", self.methods.clone());
        }
        all.into()
    }
    pub fn allows(&self, method: &str) -> bool {
        self.methods.iter().any(|one| one == method)
    }
    /// Its address on a chain: the one in use, where it shares more than one.
    pub fn address_on(&self, chain: i64) -> Option<&str> {
        let mut there = self.accounts.iter().filter_map(|it| read_account(it)).filter(|it| it.0 == chain).map(|it| it.1);
        there.clone().find(|it| it.eq_ignore_ascii_case(&self.active)).or_else(|| there.next())
    }
    pub fn is_over(&self, now: i64) -> bool {
        now / 1000 >= self.expiry
    }
}

/// What the wallet's refusal comes to.
pub(super) fn refusal(error: &Json) -> Why {
    match error.get("code").and_then(Json::int).unwrap_or(0) {
        4001 | 5000..=5003 => Why::Declined,
        -32601 | 10001 | 5101 => Why::Reconnect,
        _ => Why::Refused(plain_words(error.get("message"), 200)),
    }
}

// The line and what goes over it.

pub struct Setup {
    /// The app's number at WalletConnect; with none, no wallet can be connected.
    pub project: String,
    pub agent: String,
    /// What the relay knows a phone's app by, such as `packageName`, and what that is.
    pub app: Option<(String, String)>,
}

/// What whoever runs this is to do, in this order.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    Dial(String),
    Say(String),
    HangUp,
    /// The session began, ended or is otherwise than it was: to be kept.
    Changed,
    /// Nothing came of the pairing.
    NotConnected(Why),
    /// What the wallet said to a request, or that it won't. A yes may still come after [`Why::NoAnswer`].
    Answer(i64, Result<Json, Why>),
}

#[derive(PartialEq)]
enum Line {
    Down,
    Dialling,
    Up,
}

/// Whether the relay hands over what is left under a topic.
#[derive(PartialEq)]
enum Hears {
    Not,
    Asked,
    /// By this name of the relay's.
    As(String),
}

/// Whose letter it is.
#[derive(Clone, Copy, PartialEq)]
enum By {
    Nobody,
    Pairing,
    Request(i64),
}

struct Letter {
    topic: String,
    sealed: String,
    tag: i64,
    seconds: i64,
    /// The relay is asked to wake the wallet.
    wakes: bool,
    by: By,
}

/// What the relay was asked.
enum Call {
    Hear(Vec<String>),
    Take(By),
    Fetch(u32),
}

struct Pairing {
    key: [u8; 32],
    topic: String,
    /// In seconds.
    expiry: i64,
    own: [u8; 32],
    id: i64,
    chains: Vec<String>,
    /// Once the wallet said yes: the session's topic and key.
    session: Option<(String, [u8; 32])>,
}

pub struct Connect {
    setup: Setup,
    seed: [u8; 32],
    session: Option<Session>,
    pairing: Option<Pairing>,
    line: Line,
    topics: Vec<(String, Hears)>,
    letters: Vec<Letter>,
    calls: Vec<(i64, Call, i64)>,
    /// Requests that the wallet has, and until when each is waited for.
    waiting: Vec<(i64, i64)>,
    /// Requests to last longer, and when the last was made.
    longer: Vec<i64>,
    asked_longer: i64,
    /// What waits at the relay is to be asked for, or will be then.
    fetch: bool,
    fetch_at: Option<i64>,
    seen: VecDeque<String>,
    last: i64,
    /// Those looking at a page for which the line is kept, and when it goes with none.
    holders: u32,
    rest: Option<i64>,
    tries: usize,
    again: Option<i64>,
    out: Vec<Do>,
}

impl Connect {
    /// `seed`: this install's own key for the relay.
    pub fn new(setup: Setup, seed: [u8; 32], session: Option<Session>) -> Self {
        Self {
            setup,
            seed,
            session,
            pairing: None,
            line: Line::Down,
            topics: Vec::new(),
            letters: Vec::new(),
            calls: Vec::new(),
            waiting: Vec::new(),
            longer: Vec::new(),
            asked_longer: i64::MIN / 2,
            fetch: false,
            fetch_at: None,
            seen: VecDeque::new(),
            last: 0,
            holders: 0,
            rest: None,
            tries: 0,
            again: None,
            out: Vec::new(),
        }
    }
    pub fn is_set_up(&self) -> bool {
        valid_project(&self.setup.project)
    }
    pub fn seed(&self) -> &[u8; 32] {
        &self.seed
    }
    pub fn session(&self) -> Option<&Session> {
        self.session.as_ref()
    }
    pub fn take(&mut self) -> Vec<Do> {
        std::mem::take(&mut self.out)
    }

    /// The link that a wallet connects by, for five minutes: it holds the key that the two first speak under.
    pub fn link(&self) -> Option<String> {
        let it = self.pairing.as_ref()?;
        Some(format!("wc:{}@2?expiryTimestamp={}&relay-protocol=irn&symKey={}", it.topic, it.expiry, hex(&it.key)))
    }
    /// What brings the connected wallet's app to the front, with the request it is asked.
    pub fn wallet_link(&self, request: Option<i64>) -> Option<String> {
        let session = self.session.as_ref().filter(|it| !it.peer.link.is_empty())?;
        let app = session.peer.link.strip_suffix('/').unwrap_or(&session.peer.link);
        Some(request.map_or(app.into(), |id| format!("{app}/wc?requestId={id}&sessionTopic={}", session.topic)))
    }

    /// A number for a request, each greater than the last.
    pub fn next_id(&mut self, now: i64) -> i64 {
        self.last = now.saturating_mul(1000).max(self.last.saturating_add(1));
        self.last
    }

    // What the person does.

    /// Offers this device to a wallet, for those chains. The link for it is there at once.
    pub fn start(&mut self, chains: Vec<String>, now: i64) {
        self.end_pairing(None);
        if !self.is_set_up() {
            return self.out.push(Do::NotConnected(Why::TurnedAway));
        }
        let (key, own, id) = (random::<32>(), random::<32>(), self.next_id(now));
        let (topic, expiry) = (topic_of(&key), now / 1000 + FIVE_MINUTES);
        let wants = json!({"eip155": json!({
            "chains": chains.clone(), "methods": json!([SEND, SIGN]), "events": json!(["chainChanged", "accountsChanged"]),
        })});
        let asked = json!({
            "requiredNamespaces": json!({}), "optionalNamespaces": wants, "relays": json!([json!({"protocol": "irn"})]),
            "proposer": json!({"publicKey": hex(&shared_public(&own)), "metadata": metadata()}),
            "expiryTimestamp": expiry, "pairingTopic": topic.as_str(),
        });
        self.hear_topic(&topic);
        let sealed = seal(&key, &rpc(id, "wc_sessionPropose", asked));
        self.letters.push(Letter { topic: topic.clone(), sealed, tag: PROPOSE, seconds: FIVE_MINUTES, wakes: true, by: By::Pairing });
        self.pairing = Some(Pairing { key, topic, expiry, own, id, chains, session: None });
        self.go(now);
    }
    pub fn cancel(&mut self, now: i64) {
        self.end_pairing(None);
        self.go(now);
    }
    pub fn disconnect(&mut self, now: i64) {
        self.write_session("wc_sessionDelete", goodbye(), DELETE, now);
        self.end();
        self.go(now);
    }
    /// Asks the connected wallet for something. What it says comes as [`Do::Answer`] under the same number.
    pub fn request(&mut self, id: i64, chain: &str, method: &str, params: Json, now: i64) {
        if self.session.as_ref().is_some_and(|it| it.is_over(now)) {
            self.end();
        }
        let Some(session) = &self.session else { return self.out.push(Do::Answer(id, Err(Why::Ended))) };
        let asked = json!({"method": method, "params": params, "expiryTimestamp": now / 1000 + FIVE_MINUTES});
        let sealed = seal(&session.key, &rpc(id, "wc_sessionRequest", json!({"request": asked, "chainId": chain})));
        let topic = session.topic.clone();
        self.hear_topic(&topic);
        self.letters.push(Letter { topic, sealed, tag: REQUEST, seconds: FIVE_MINUTES, wakes: true, by: By::Request(id) });
        self.waiting.push((id, now.saturating_add(WALLET)));
        self.go(now);
    }
    /// The last of what the wallet is asked and is waited for.
    pub fn asking(&self) -> Option<i64> {
        self.waiting.last().map(|it| it.0)
    }
    pub fn stop_waiting(&mut self, id: i64) {
        self.answer(id, Err(Why::NoAnswer));
    }

    /// A page that shows the wallet opened, or closed.
    pub fn hold(&mut self) {
        self.holders += 1;
        self.rest = None;
    }
    pub fn release(&mut self, now: i64) {
        self.holders = self.holders.saturating_sub(1);
        if self.holders == 0 {
            self.rest = Some(now.saturating_add(REST));
        }
    }
    /// The app is in front again, or was only now opened: what was said meanwhile is asked for.
    pub fn wake(&mut self, now: i64) {
        if self.session.as_ref().is_some_and(|it| it.is_over(now)) {
            self.end();
        }
        if let Some(topic) = self.session.as_ref().map(|it| it.topic.clone()) {
            self.hear_topic(&topic);
        }
        self.fetch = self.is_set_up() && !self.topics.is_empty();
        self.go(now);
    }

    // What becomes of the line.

    pub fn opened(&mut self, now: i64) {
        (self.line, self.tries, self.again) = (Line::Up, 0, None);
        self.go(now);
    }
    /// It couldn't be opened. `turned_away`: the relay was reached, and wouldn't have it.
    pub fn not_opened(&mut self, turned_away: bool, now: i64) {
        self.down(if turned_away { Why::TurnedAway } else { Why::Silent }, now);
    }
    pub fn closed(&mut self, code: Option<u16>, now: i64) {
        self.down(if matches!(code, Some(3000 | 4001 | 4003 | 4010)) { Why::TurnedAway } else { Why::Silent }, now);
    }
    /// What was still to be said is given up: nothing of it left the device. What was said may have arrived.
    fn down(&mut self, why: Why, now: i64) {
        self.line = Line::Down;
        self.fetch = false;
        self.calls.clear();
        self.topics.iter_mut().for_each(|it| it.1 = Hears::Not);
        for letter in std::mem::take(&mut self.letters) {
            self.not_taken(letter.by, why.clone());
        }
        if self.holders > 0 || !self.waiting.is_empty() || self.pairing.is_some() {
            self.again = Some(now.saturating_add(AGAIN[self.tries.min(AGAIN.len() - 1)]));
            self.tries += 1;
        }
    }
    fn hang_up(&mut self, why: Why, now: i64) {
        self.out.push(Do::HangUp);
        self.down(why, now);
    }

    pub fn tick(&mut self, now: i64) {
        let due = |at: &Option<i64>| at.is_some_and(|at| at <= now);
        if self.calls.iter().any(|call| call.2 <= now) {
            self.hang_up(Why::Silent, now);
        }
        for id in self.waiting.iter().filter(|it| it.1 <= now).map(|it| it.0).collect::<Vec<_>>() {
            self.answer(id, Err(Why::NoAnswer));
        }
        if self.pairing.as_ref().is_some_and(|it| it.expiry <= now / 1000) {
            self.end_pairing(Some(Why::NoAnswer));
        }
        if self.fetch_at.take_if(|at| *at <= now).is_some() {
            self.fetch = self.pairing.is_some();
        }
        if due(&self.again) {
            self.again = None;
            self.wake(now);
        }
        if due(&self.rest) {
            self.rest = None;
            if self.waiting.is_empty() && self.pairing.is_none() {
                self.again = None;
                if self.line != Line::Down {
                    self.hang_up(Why::Silent, now);
                }
            }
        }
        self.go(now);
    }
    /// When [`Self::tick`] is due.
    pub fn next(&self) -> Option<i64> {
        let calls = self.calls.iter().map(|it| it.2);
        let pairing = self.pairing.as_ref().map(|it| it.expiry.saturating_mul(1000));
        calls.chain(self.waiting.iter().map(|it| it.1)).chain(pairing).chain(self.fetch_at).chain(self.again).chain(self.rest).min()
    }

    // What is said to the relay.

    /// Says what can be said now, and dials where there is something and no line.
    fn go(&mut self, now: i64) {
        if self.line == Line::Down && (self.fetch || !self.letters.is_empty()) {
            self.line = Line::Dialling;
            let Setup { project, agent, app } = &self.setup;
            let token = relay_token(&self.seed, now, &random());
            let app = app.iter().map(|(name, id)| format!("&{name}={}", escaped(id))).collect::<String>();
            self.out.push(Do::Dial(format!("{RELAY}/?auth={}&projectId={}&ua={}{app}", escaped(&token), escaped(project), escaped(agent))));
        }
        if self.line != Line::Up {
            return;
        }
        let new: Vec<_> = self.topics.iter_mut().filter(|it| it.1 == Hears::Not).map(|it| (it.1 = Hears::Asked, it.0.clone()).1).collect();
        if !new.is_empty() {
            self.call("irn_batchSubscribe", json!({"topics": new.clone()}), Call::Hear(new), now);
        }
        // Until the relay hands over what is said under a topic, nothing is said there that wants an answer.
        if self.topics.iter().any(|it| it.1 == Hears::Asked) {
            return;
        }
        for it in std::mem::take(&mut self.letters) {
            let said = json!({"topic": it.topic, "message": it.sealed, "ttl": it.seconds, "prompt": it.wakes, "tag": it.tag});
            self.call("irn_publish", said, Call::Take(it.by), now);
        }
        if std::mem::take(&mut self.fetch) {
            self.fetch_round(1, now);
        }
    }
    fn fetch_round(&mut self, round: u32, now: i64) {
        let topics: Vec<_> = self.topics.iter().map(|it| it.0.clone()).collect();
        self.call("irn_batchFetchMessages", json!({"topics": topics}), Call::Fetch(round), now);
    }
    fn call(&mut self, method: &str, params: Json, call: Call, now: i64) {
        let id = self.next_id(now);
        self.out.push(Do::Say(rpc(id, method, params)));
        self.calls.push((id, call, now.saturating_add(ANSWER)));
    }
    fn hear_topic(&mut self, topic: &str) {
        if !self.topics.iter().any(|it| it.0 == topic) {
            self.topics.push((topic.into(), Hears::Not));
        }
    }
    fn leave_topic(&mut self, topic: &str) {
        let Some(at) = self.topics.iter().position(|it| it.0 == topic) else { return };
        if let (topic, Hears::As(name)) = self.topics.remove(at) {
            let id = self.next_id(0);
            self.out.push(Do::Say(rpc(id, "irn_unsubscribe", json!({"topic": topic, "id": name}))));
        }
    }
    /// A letter to the wallet that is connected.
    fn write_session(&mut self, method: &str, params: Json, tag: i64, now: i64) -> Option<i64> {
        let id = self.next_id(now);
        let session = self.session.as_ref()?;
        let (topic, sealed) = (session.topic.clone(), seal(&session.key, &rpc(id, method, params)));
        self.letters.push(Letter { topic, sealed, tag, seconds: DAY, wakes: false, by: By::Nobody });
        Some(id)
    }
    /// That what the wallet said under `id` was heard.
    fn reply(&mut self, topic: &str, key: &[u8; 32], id: Option<&Json>, tag: i64, seconds: i64) {
        if let Some(id @ (Json::Int(_) | Json::Text(_))) = id {
            let sealed = seal(key, &json!({"id": id.clone(), "jsonrpc": "2.0", "result": true}).to_string());
            self.letters.push(Letter { topic: topic.into(), sealed, tag, seconds, wakes: false, by: By::Nobody });
        }
    }

    // What the relay says.

    pub fn heard(&mut self, text: &str, now: i64) {
        let Some(said) = Json::read(text).filter(|it| self.line == Line::Up && it.map().is_some()) else { return };
        if let Some(method) = said.get_str("method") {
            // Its own number is said back as it was written, though it may be longer than a number can be here.
            let id = match said.get("id") {
                Some(id @ (Json::Text(_) | Json::Int(_))) => id.to_string(),
                _ => long_id(text).unwrap_or("null").into(),
            };
            self.out.push(Do::Say(format!("{{\"id\":{id},\"jsonrpc\":\"2.0\",\"result\":true}}")));
            if let Some(letter) = said.get("params").and_then(|it| it.get("data")).filter(|_| method == "irn_subscription") {
                self.deliver(letter, now);
            }
        } else {
            let id = said.get("id").and_then(|id| id.int().or_else(|| id.str()?.parse().ok()));
            if let Some(at) = self.calls.iter().position(|call| Some(call.0) == id) {
                let (_, call, _) = self.calls.remove(at);
                self.answered(call, &said, now);
            }
        }
        self.go(now);
    }

    fn answered(&mut self, call: Call, said: &Json, now: i64) {
        let result = said.get("result").filter(|_| said.get("error").is_none_or(Json::is_null));
        match call {
            Call::Hear(topics) => {
                let names = result.and_then(Json::list).unwrap_or_default();
                for (at, topic) in topics.iter().enumerate() {
                    if let Some(it) = self.topics.iter_mut().find(|it| it.0 == *topic) {
                        it.1 = Hears::As(names.get(at).and_then(Json::str).unwrap_or_default().into());
                    }
                }
                if result.is_none() {
                    self.hang_up(Why::Silent, now);
                }
            }
            Call::Take(by) if result != Some(&Json::Bool(true)) => self.not_taken(by, Why::Silent),
            Call::Take(_) => {}
            Call::Fetch(round) => {
                for letter in result.and_then(|it| it.get("messages")?.list()).unwrap_or_default() {
                    self.deliver(letter, now);
                }
                if round < ROUNDS && result.and_then(|it| it.get("hasMore")?.bool()) == Some(true) {
                    return self.fetch_round(round + 1, now);
                }
                self.ask_longer(now);
            }
        }
    }
    /// A letter that the relay didn't take, or that never left.
    fn not_taken(&mut self, by: By, why: Why) {
        match by {
            By::Nobody => {}
            By::Pairing => self.end_pairing(Some(why)),
            By::Request(id) => self.answer(id, Err(why)),
        }
    }
    /// With less than half its week left, the session is asked to last another: once an hour, as the wallet answers when
    /// it is next open.
    fn ask_longer(&mut self, now: i64) {
        let short = self.session.as_ref().is_some_and(|it| it.expiry.saturating_sub(now / 1000) < WEEK / 2);
        if short && now.saturating_sub(self.asked_longer) >= HOUR {
            self.asked_longer = now;
            let id = self.write_session("wc_sessionExtend", json!({}), EXTEND, now);
            self.longer.extend(id);
        }
    }

    // What the wallet says.

    fn deliver(&mut self, letter: &Json, now: i64) {
        let (Some(topic), Some(sealed)) = (letter.get_str("topic"), letter.get_str("message")) else { return };
        let mark = format!("{topic}:{}", hex(&sha256(sealed.as_bytes())[..12]));
        if !self.topics.iter().any(|it| it.0 == topic) || self.seen.contains(&mark) {
            return;
        }
        self.seen.push_back(mark);
        self.seen.drain(..self.seen.len().saturating_sub(SEEN));
        let read = |key, own| Json::read(&open(sealed, Some(key), own)?).filter(|it| it.map().is_some());
        if let Some(pairing) = &self.pairing {
            if pairing.topic == topic {
                return read(&pairing.key, Some(&pairing.own)).map_or((), |said| self.agreed(&said, now));
            }
            if let Some((_, key)) = pairing.session.as_ref().filter(|it| it.0 == topic) {
                let said = read(key, None).filter(|it| it.get_str("method") == Some("wc_sessionSettle"));
                return said.map_or((), |said| self.settled(&said, now));
            }
        }
        if let Some(session) = self.session.as_ref().filter(|it| it.topic == topic)
            && let Some(said) = read(&session.key, None)
        {
            self.told(&said, now);
        }
    }

    /// The wallet's word on being paired with. With its yes comes the key that makes the session's.
    fn agreed(&mut self, said: &Json, now: i64) {
        let Some(it) = self.pairing.as_mut().filter(|it| it.session.is_none() && said.get("id").and_then(Json::int) == Some(it.id)) else { return };
        if let Some(error) = said.get("error").filter(|error| !error.is_null()) {
            let why = refusal(error);
            return self.end_pairing(Some(why));
        }
        let theirs = || unhex(said.get("result")?.get_str("responderPublicKey")?)?.try_into().ok();
        let Some(key) = theirs().and_then(|theirs| session_key(&it.own, &theirs)) else { return };
        let topic = topic_of(&key);
        it.session = Some((topic.clone(), key));
        // What the wallet shares was left there as it said yes. It is asked for once more in a moment, as the relay may
        // hold it back.
        self.hear_topic(&topic);
        self.fetch_at = Some(now.saturating_add(SETTLE));
    }

    /// What the wallet shares, and with that the session.
    fn settled(&mut self, said: &Json, now: i64) {
        let Some(it) = self.pairing.take() else { return };
        let Some((topic, key)) = it.session.clone().filter(|_| said.get("params").is_some_and(|it| it.map().is_some())) else {
            self.pairing = Some(it);
            return;
        };
        let get = |key| said.get("params")?.get(key);
        let accounts = accounts_of(get("namespaces"));
        let seconds = now / 1000;
        let far = |end: &i64| *end > seconds && *end < seconds + 400 * DAY;
        let expiry = get("expiry").and_then(Json::int).filter(far).unwrap_or(seconds + WEEK);
        self.reply(&topic, &key, said.get("id"), SETTLED, FIVE_MINUTES);
        self.leave_topic(&it.topic);
        let shares = |chain: &String| accounts.iter().any(|one| one.strip_prefix(chain.as_str()).is_some_and(|rest| rest.starts_with(':')));
        if !it.chains.iter().any(shares) {
            let id = self.next_id(now);
            let sealed = seal(&key, &rpc(id, "wc_sessionDelete", goodbye()));
            self.letters.push(Letter { topic: topic.clone(), sealed, tag: DELETE, seconds: DAY, wakes: false, by: By::Nobody });
            self.leave_topic(&topic);
            return self.out.push(Do::NotConnected(Why::NoAccount));
        }
        if let Some(old) = self.session.take() {
            self.leave_topic(&old.topic);
        }
        let peer = Peer::of_metadata(get("controller").and_then(|it| it.get("metadata")));
        let methods = methods_of(get("namespaces"));
        self.session = Some(Session { topic, key, peer, accounts, expiry, active: String::new(), methods });
        self.out.push(Do::Changed);
    }

    /// Whatever comes under the session's topic: answers, and what the wallet itself has to say.
    fn told(&mut self, said: &Json, now: i64) {
        let Some(session) = &mut self.session else { return };
        let (topic, key, id) = (session.topic.clone(), session.key, said.get("id"));
        let week = now / 1000 + WEEK;
        let Some(method) = said.get_str("method") else {
            let Some(id) = id.and_then(Json::int) else { return };
            let result = match said.get("error").filter(|error| !error.is_null()) {
                Some(error) => Err(refusal(error)),
                None => Ok(said.get("result").cloned().unwrap_or(Json::Null)),
            };
            if let Some(at) = self.longer.iter().position(|one| *one == id) {
                self.longer.remove(at);
                if result.is_ok() {
                    session.expiry = week;
                    self.out.push(Do::Changed);
                }
                return;
            }
            self.waiting.retain(|it| it.0 != id);
            return self.out.push(Do::Answer(id, result));
        };
        let get = |key| said.get("params")?.get(key);
        let mut changed = false;
        let (tag, seconds) = match method {
            "wc_sessionDelete" => (DELETED, DAY),
            "wc_sessionUpdate" => {
                let accounts = accounts_of(get("namespaces"));
                let methods = methods_of(get("namespaces"));
                if !accounts.is_empty() {
                    changed = true;
                    session.accounts = accounts;
                    if !methods.is_empty() {
                        session.methods = methods;
                    }
                }
                (UPDATED, DAY)
            }
            "wc_sessionExtend" => {
                changed = true;
                session.expiry = week;
                (EXTENDED, DAY)
            }
            "wc_sessionPing" => (PINGED, 30),
            "wc_sessionEvent" => {
                let event = get("event").filter(|it| it.get_str("name") == Some("accountsChanged"));
                let first = event.and_then(|it| it.get("data")?.list()?.first()?.str()?.rsplit(':').next());
                let shared = |it: &&str| session.accounts.iter().any(|one| read_account(one).is_some_and(|one| one.1.eq_ignore_ascii_case(it)));
                if let Some(first) = first.filter(shared).filter(|it| !it.eq_ignore_ascii_case(&session.active)) {
                    changed = true;
                    session.active = first.into();
                }
                (NOTED, FIVE_MINUTES)
            }
            _ => return,
        };
        self.reply(&topic, &key, id, tag, seconds);
        if method == "wc_sessionDelete" {
            self.end();
        } else if changed {
            self.out.push(Do::Changed);
        }
    }

    // How things end.

    fn answer(&mut self, id: i64, result: Result<Json, Why>) {
        if let Some(at) = self.waiting.iter().position(|it| it.0 == id) {
            self.waiting.remove(at);
            self.out.push(Do::Answer(id, result));
        }
    }
    /// `why`: none where the person ended it.
    fn end_pairing(&mut self, why: Option<Why>) {
        let Some(it) = self.pairing.take() else { return };
        self.letters.retain(|letter| letter.by != By::Pairing);
        self.fetch_at = None;
        self.leave_topic(&it.topic);
        if let Some((topic, _)) = it.session {
            self.leave_topic(&topic);
        }
        self.out.extend(why.map(Do::NotConnected));
    }
    fn end(&mut self) {
        let Some(session) = self.session.take() else { return };
        for (id, _) in std::mem::take(&mut self.waiting) {
            self.out.push(Do::Answer(id, Err(Why::Ended)));
        }
        self.longer.clear();
        self.leave_topic(&session.topic);
        self.out.push(Do::Changed);
    }
}

fn rpc(id: i64, method: &str, params: Json) -> String {
    json!({"id": id, "jsonrpc": "2.0", "method": method, "params": params}).to_string()
}

fn goodbye() -> Json {
    json!({"code": 6000_i64, "message": "User disconnected."})
}

/// What a wallet shows of the app that asks.
fn metadata() -> Json {
    json!({
        "name": "Uplink", "description": "Private messages and calls. Sends coins to a friend from your own wallet.",
        "url": "https://uplinkmessenger.com", "icons": json!(["https://uplinkmessenger.com/icon.png"]),
    })
}

/// The digits of a number too long to be read as one, as they stand after `"id":`.
fn long_id(text: &str) -> Option<&str> {
    text.match_indices("\"id\"").find_map(|(at, name)| {
        let rest = text[at + name.len()..].trim_start_matches(is_gap).strip_prefix(':')?.trim_start_matches(is_gap);
        let digits = &rest[..rest.bytes().take_while(u8::is_ascii_digit).count()];
        (digits.len() >= 16).then_some(digits)
    })
}

/// What a wallet is asked for a text to be signed: its bytes, and by whom.
pub fn sign_params(text: &str, address: &str) -> Json {
    json!([hexed(text.as_bytes()), address])
}
