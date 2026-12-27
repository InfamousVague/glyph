//! The ways into an account: made on this device, or signed in to with its username and password or with its words. Each is
//! a short talk with the relay, a step at a time. Whoever runs one does what it says in the order it is said, gives it each
//! answer, and lets go of it where the person turns back.
//!
//! A device is of the account only once the account lists it. So its new number is kept first, then the relay lists it, and
//! only then is anything else kept here: a device that stops half way is as it was, or is listed and finds its words, and
//! goes on from there ([`Resuming`]).
use super::backup::{Backup, Carried, Line, PasswordKey, Stretch};
use super::devices::{add, hello, new_number};
use super::kept::{NOT_FOR, mine_key};
use super::words::{Keys, Words, bound};
use crate::crypto::{name_of, public_key, sha256};
use crate::files::hex;
use crate::json;
use crate::json::{Json, Map};
use crate::signed::tidy_username;
use crate::text::base64;
use crate::time::day;
use std::mem::take;
use zeroize::Zeroizing;

/// How long after a device could not be listed it is asked once more.
const AGAIN: i64 = 2000;

/// The names under which a device keeps that it is in an account: its address and this device's number in it, whether the
/// identity is the words' own, the password's copy of the backup, when it joined, and that nobody chose the password.
pub const ADDRESS: &str = "acct_address";
pub const DEVICE: &str = "acct_device";
pub const MODE: &str = "acct_mode";
pub const SEALED: &str = "acct_sealed";
pub const JOINED: &str = "acct_joined";
pub const NO_PASSWORD: &str = "acct_pw_auto";
/// Why the app had started with nothing, for the welcome to say until now.
const NOTE: &str = "acct_note";
/// The day the backup was last sealed again, and what was in it ([`Backup::holds`]).
pub const RENEWED: &str = "acct_refreshed";
pub const RENEWED_WITH: &str = "acct_sealed_for";
/// What a computer that just joined shows as it fills: the history of other devices, or only the account.
const FIRST_SYNC: &str = "desktop_initial_sync";

/// The names in the device's key store: the words, the password's key, the one key a browser has in their place, and the
/// identity a device had before it joined, whose places in circles become the account's.
pub const WORDS: &str = "account_words";
pub const PASSWORD: &str = "account_pwkey";
pub const MINE: &str = "account_mine";
pub const WAS: &str = "was_key";

/// The same restricted secret for a new browser session and an upgraded browser store.
pub(super) fn browser_key(keys: &Keys) -> Do {
    Do::Keep(MINE, hex(&Zeroizing::new(mine_key(keys.seed()))).into())
}

/// What whoever runs this is to do.
pub enum Do {
    /// Ask the relay this, and give its answer to `heard`: none where it said nothing in time.
    Ask(Json),
    /// Make the password into a key, aside, and give that to `stretched`.
    Stretch(Stretch),
    /// Come back then, by `tick`.
    Wait(i64),
    /// Make this device's keys for others to write to it by anew, and its circles' inbox: whoever copied the device has them.
    WipeInbox,
    /// Keep this among the device's choices, or in its key store. An empty one is forgotten.
    Choose(&'static str, String),
    Keep(&'static str, Zeroizing<String>),
    /// This device's identity has this private key from here on.
    Become(Zeroizing<Vec<u8>>),
    /// Put this profile, these friends and circles in the place of those here.
    Take(Carried),
    /// The account at this address is signed in to: what the person made theirs here changes hands (`things::turn_to`), or
    /// goes on as theirs where it is the same person's under new keys (`things::moved`).
    Turn {
        to: String,
        moved: bool,
    },
    /// The account is open: to be joined ([`Joining::finish`]).
    Opened(Box<Opened>),
    /// It is done. The app is to start `again` where the device is somebody else than it was.
    Done {
        again: bool,
    },
    Not(Why),
}

/// Why it came to nothing.
#[derive(Clone, Debug, PartialEq)]
pub enum Why {
    /// The relay said nothing in time. What was asked may have been done.
    Unanswered,
    /// It refused, and said why in its own words.
    Refused(String),
    Nobody,
    /// A code is needed that is texted to the account's number: `sent` where the relay did so without being told the number,
    /// and `approves` where one of the account's devices could let this one in instead.
    NeedsCode {
        approves: bool,
        sent: bool,
    },
    /// One of the account's devices has to let this one in. Both show the `code`.
    NeedsApproval {
        request: String,
        code: String,
        /// How many of them were there to be asked, where the relay says.
        online: Option<i64>,
    },
    /// No device is there to let this one in, so the password does by itself from then on.
    MustWait(i64),
    WrongPassword,
    /// What the relay gave is no backup, or not this account's.
    Unreadable,
    /// The account was made, but this device could not be listed. It is signed in to as any account is.
    NotListed,
}

/// The account, opened on a device that is not in it yet.
#[derive(Clone)]
pub struct Opened {
    pub backup: Backup,
    /// The password's copy, to keep here. None where the relay has no backup, which then needs a password.
    pub sealed: Option<String>,
    /// Where it was the password that was typed.
    pub password: Option<PasswordKey>,
}

/// What is said of this device: what the relay knows its connection by, its name, what it runs on, and its name for what
/// comes to one device alone, if it has that yet.
#[derive(Clone, Default)]
pub struct Me {
    pub by: String,
    pub name: String,
    pub platform: String,
    pub hub: String,
}

pub(super) fn answered(answer: Option<&Json>) -> Result<&Json, Why> {
    match answer {
        None => Err(Why::Unanswered),
        Some(said) if said.get_str("dir") == Some("err") => Err(Why::Refused(said.get_text("err").unwrap_or_default())),
        Some(said) => Ok(said),
    }
}

fn is(said: &Json, key: &str) -> bool {
    said.get(key).and_then(Json::bool) == Some(true)
}

/// The six digits both devices show, by which a person tells this sign-in from any other: from the relay's name for it, and
/// the one for the connection that asked.
pub fn code_of(request: &str, by: &str) -> String {
    let hash = sha256(format!("ghost-account ask v1|{request}|{by}").as_bytes());
    let digits = format!("{:06}", u32::from_be_bytes([hash[0], hash[1], hash[2], hash[3]]) % 1_000_000);
    format!("{} {}", &digits[..3], &digits[3..])
}

// --- signing in

/// What the person gave besides the password.
#[derive(Clone, Default)]
pub struct Given {
    pub username: String,
    /// The code that was texted, and the number of theirs it went to where they had to type it.
    pub code: Option<String>,
    pub number: Option<String>,
    /// They asked that a device of the account let this one in, and no code be texted.
    pub approve: bool,
    /// The relay may text a code to the number it knows.
    pub text: bool,
}

/// Opens an account: with its password, which the relay sees only a proof of, or with its words.
pub struct SignIn {
    me: Me,
    given: Given,
    stage: Stage,
}

enum Stage {
    Finding,
    Stretching { approves: bool, texts: bool },
    Texting { approves: bool },
    Getting { approves: bool, key: PasswordKey },
    Reading(Words),
    Over,
}

impl SignIn {
    pub fn with_password(given: Given, me: Me) -> (Self, Do) {
        let given = Given { username: tidy_username(&given.username), ..given };
        let ask = json!({"dir": "acct-find", "name": given.username.as_str()});
        (Self { me, given, stage: Stage::Finding }, Do::Ask(ask))
    }

    /// The words are the account: no password, and no code.
    pub fn with_words(words: Words, me: Me, now: i64) -> (Self, Do) {
        let ask = kept_copy(&words.keys(), &me.by, now);
        (Self { me, given: Given::default(), stage: Stage::Reading(words) }, Do::Ask(ask))
    }

    pub fn heard(&mut self, answer: Option<&Json>, now: i64) -> Do {
        let next = answered(answer).and_then(|said| match std::mem::replace(&mut self.stage, Stage::Over) {
            Stage::Finding => self.found(said),
            Stage::Texting { approves } => Err(Why::NeedsCode { approves, sent: is(said, "requested") }),
            Stage::Getting { approves, key } => self.got(said, approves, key),
            Stage::Reading(words) => read(said, &words, now),
            Stage::Stretching { .. } | Stage::Over => Err(Why::Unreadable),
        });
        next.unwrap_or_else(Do::Not)
    }

    fn found(&mut self, said: &Json) -> Result<Do, Why> {
        if is(said, "none") {
            return Err(Why::Nobody);
        }
        let approves = is(said, "approve");
        let texts = is(said, "phone") && self.given.code.is_none() && !(self.given.approve && approves);
        if texts && (!self.given.text || !is(said, "autoText") || self.given.approve) {
            return Err(Why::NeedsCode { approves, sent: false });
        }
        let stretch = said.get("kdf").and_then(Stretch::read).ok_or(Why::Unreadable)?;
        self.stage = Stage::Stretching { approves, texts };
        Ok(Do::Stretch(stretch))
    }

    /// The password's key, made as [`Do::Stretch`] said.
    pub fn stretched(&mut self, key: PasswordKey) -> Do {
        let Stage::Stretching { approves, texts } = self.stage else { return Do::Not(Why::Unreadable) };
        let Given { username, code, number, text, .. } = &self.given;
        if texts {
            self.stage = Stage::Texting { approves };
            return Do::Ask(json!({"dir": "acct-text", "name": username.as_str(), "auto": true, "auth": key.proof()}));
        }
        let mut ask = json!({"dir": "acct-get", "name": username.as_str()}).into_map();
        for (key, said) in [("number", number), ("code", code)] {
            if let Some(said) = said {
                ask.set(key, said.as_str());
            }
        }
        if code.is_some() && number.is_none() && *text {
            ask.set("auto", true);
        }
        ask.set("auth", key.proof());
        if approves {
            ask.set("wait", true);
            ask.set("ask", json!({"n": self.me.name.as_str(), "p": self.me.platform.as_str()}));
        }
        self.stage = Stage::Getting { approves, key };
        Do::Ask(ask.into())
    }

    fn got(&self, said: &Json, approves: bool, key: PasswordKey) -> Result<Do, Why> {
        if let Some(copy) = said.get_str("blob") {
            let address = said.get_str("a").ok_or(Why::Unreadable)?;
            let backup = Backup::open_with_password(copy, &key, address).ok_or(Why::WrongPassword)?;
            return Ok(Do::Opened(Box::new(Opened { backup, sealed: Some(copy.into()), password: Some(key) })));
        }
        if is(said, "phone") {
            return Err(Why::NeedsCode { approves, sent: false });
        }
        let request = said.get_str("req").filter(|_| is(said, "wait")).ok_or(Why::Unreadable)?;
        Err(match said.get("until").and_then(Json::int) {
            Some(until) => Why::MustWait(until),
            None => {
                let online = said.get("online").and_then(Json::int);
                Why::NeedsApproval { request: request.into(), code: code_of(request, &self.me.by), online }
            }
        })
    }
}

/// What asks the relay for the copy of the backup that the words open.
fn kept_copy(keys: &Keys, by: &str, now: i64) -> Json {
    keys.ask("acct-seed", "seed", by, Map::default(), now)
}

fn read(said: &Json, words: &Words, now: i64) -> Result<Do, Why> {
    let keys = words.keys();
    let opened = if is(said, "none") {
        let nothing = Carried {
            username: String::new(),
            name: "".into(),
            bio: "".into(),
            lists_key: String::new().into(),
            friends: Json::List(vec![]).into(),
            circles: Json::List(vec![]).into(),
        };
        Opened { backup: Backup::new(words, &keys.identity(), nothing, now), sealed: None, password: None }
    } else {
        let backup = said.get_str("blob").and_then(|copy| Backup::open_with_words(copy, &keys)).ok_or(Why::Unreadable)?;
        Opened { backup, sealed: said.get_str("pw").map(Into::into), password: None }
    };
    Ok(Do::Opened(Box::new(opened)))
}

// --- the backup put on the relay

/// A backup on its way to the relay. Where no answer comes it is sent once more, signed anew since the relay takes the
/// same words only once.
struct Put {
    with: Map,
    /// The password's copy, to keep here too.
    sealed: String,
    again: bool,
}

impl Put {
    fn new(backup: &Backup, keys: &Keys, password: &PasswordKey) -> Self {
        let (identity, address) = (backup.identity(), keys.address());
        let (public, sealed) = (public_key(&identity).expect("a private key"), backup.for_password(password, address));
        let with = json!({
            "id": name_of(&public), "key": base64::encode(&public), "bind": bound(&identity, address), "pw": sealed.as_str(),
            "pwv": password.verifier(), "seed": backup.for_words(keys),
        });
        Self { with: with.into_map(), sealed, again: false }
    }

    fn ask(&self, keys: &Keys, by: &str, now: i64) -> Do {
        Do::Ask(keys.ask("acct-put", "put", by, self.with.clone(), now))
    }

    /// What is still to be done, where it isn't there: it is asked for once more where that isn't known.
    fn heard(&mut self, answer: Option<&Json>, keys: &Keys, by: &str, now: i64) -> Option<Do> {
        match answered(answer).err()? {
            Why::Unanswered if !self.again => {
                self.again = true;
                Some(self.ask(keys, by, now))
            }
            why => Some(Do::Not(why)),
        }
    }
}

// --- joining

/// What a device is, and does, besides what is said of it.
#[derive(Clone, Default)]
pub struct Here {
    pub me: Me,
    /// It keeps the words and the password's key where it keeps its keys. A browser, whose store any script in the page can
    /// read, keeps the one key it needs of them, and is given the password each time the words are wanted.
    pub keeps_words: bool,
    pub is_computer: bool,
    /// The private key of the identity it has, where that was the person's own and nobody's friend: not a paired computer's,
    /// which is its phone's.
    pub was: Option<Zeroizing<Vec<u8>>>,
    /// The account it was in until now is the one it joins, under the keys it had before.
    pub moved: bool,
}

/// How this device comes into the account.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    Made,
    SignedIn,
    /// The account goes on under new keys, on the device that made them.
    StartedOver,
}

/// Makes this device one of an account's.
pub struct Joining {
    way: Way,
    here: Here,
    words: Words,
    keys: Keys,
    backup: Backup,
    password: Option<PasswordKey>,
    /// This device's number in the account.
    number: String,
    put: Option<Put>,
    sealed: String,
    is_listing: bool,
    /// It was asked before, and is once more.
    again: bool,
    /// Whether it is somebody else from now on.
    becomes: bool,
    out: Vec<Do>,
}

impl Joining {
    fn new(way: Way, backup: Backup, password: Option<PasswordKey>, here: Here, number: String) -> Self {
        let words = backup.words();
        Self {
            way,
            here,
            keys: words.keys(),
            words,
            backup,
            password,
            number,
            put: None,
            sealed: String::new(),
            is_listing: false,
            again: false,
            becomes: way != Way::Made,
            out: vec![],
        }
    }

    /// Makes the account of `words`. Where nobody knows this device yet it takes on the identity the words make; with
    /// `identity`, its own private key, it stays who it is.
    pub fn make(words: &Words, identity: Option<&[u8]>, with: Carried, password: PasswordKey, here: Here, now: i64) -> Self {
        let own = words.keys().identity();
        let backup = Backup::new(words, identity.unwrap_or(&own), with, now);
        let mut it = Self::new(Way::Made, backup, Some(password), here, new_number());
        it.becomes = identity.is_none();
        it.put(now);
        it
    }

    /// Joins the account that was opened. None where nothing is backed up and there is no `password` to begin a backup with.
    pub fn finish(opened: Opened, password: Option<PasswordKey>, here: Here, now: i64) -> Option<Self> {
        let Opened { backup, sealed, password: typed } = opened;
        let mut it = Self::new(Way::SignedIn, backup, typed.or(password), here, new_number());
        match sealed {
            Some(sealed) => {
                it.sealed = sealed;
                it.list(now);
            }
            None => {
                it.password.as_ref()?;
                it.put(now);
            }
        }
        Some(it)
    }

    /// Goes on as the account whose new keys are in `backup`, under a `number` that was kept before ([`super::afresh`]).
    pub(super) fn over(backup: Backup, password: PasswordKey, number: String, here: Here, now: i64) -> Self {
        let mut it = Self::new(Way::StartedOver, backup, Some(password), here, number);
        it.put(now);
        it
    }

    pub fn todo(&mut self) -> Vec<Do> {
        take(&mut self.out)
    }

    fn put(&mut self, now: i64) {
        if let Some(password) = &self.password {
            let put = Put::new(&self.backup, &self.keys, password);
            self.out.push(put.ask(&self.keys, &self.here.me.by, now));
            self.put = Some(put);
        }
    }

    fn list(&mut self, now: i64) {
        if !self.is_listing && self.way != Way::StartedOver {
            self.out.push(Do::Choose(DEVICE, self.number.clone()));
        }
        self.is_listing = true;
        self.out.push(Do::Ask(add(&self.keys, &self.here.me, &self.number, now)));
    }

    pub fn tick(&mut self, now: i64) {
        if self.is_listing && self.again {
            self.list(now);
        }
    }

    pub fn heard(&mut self, answer: Option<&Json>, now: i64) {
        if let Some(put) = &mut self.put {
            match put.heard(answer, &self.keys, &self.here.me.by, now) {
                None => {
                    self.sealed = take(&mut put.sealed);
                    self.put = None;
                    self.list(now);
                }
                Some(next) => self.out.push(next),
            }
        } else if take(&mut self.is_listing) {
            match (answered(answer), self.way) {
                (Ok(said), _) => self.keep(said, now),
                (Err(_), Way::Made) if !self.again => {
                    (self.again, self.is_listing) = (true, true);
                    self.out.push(Do::Wait(now + AGAIN));
                }
                (Err(_), Way::Made) => self.out.push(Do::Not(Why::NotListed)),
                (Err(why), _) => self.out.push(Do::Not(why)),
            }
        }
    }

    /// Everything that is kept here once the account lists this device. The new identity comes before what hangs on it, and
    /// that before the account's address, by which the device is in it.
    fn keep(&mut self, said: &Json, now: i64) {
        let (identity, address) = (self.backup.identity(), self.keys.address().to_owned());
        let mut out = vec![];
        if self.way == Way::StartedOver {
            out.push(Do::WipeInbox);
        }
        if self.here.keeps_words {
            out.push(Do::Keep(WORDS, self.words.text().to_owned().into()));
            out.extend(self.password.as_ref().map(|key| Do::Keep(PASSWORD, key.text())));
        } else {
            out.push(browser_key(&self.keys));
        }
        let was = self.here.was.take().filter(|was| self.way == Way::SignedIn && self.here.keeps_words && *was != identity);
        out.extend(was.map(|was| Do::Keep(WAS, hex(&was).into())));
        if self.becomes {
            out.push(Do::Become(identity));
        }
        match self.way {
            Way::SignedIn => out.push(Do::Take(self.backup.carried())),
            Way::StartedOver => out.extend([Do::Choose(NO_PASSWORD, String::new()), Do::Choose(DEVICE, self.number.clone())]),
            Way::Made => {}
        }
        out.push(Do::Turn { to: address.clone(), moved: self.here.moved || self.way == Way::StartedOver });
        out.extend(keep_here(address, self.backup.mode(), take(&mut self.sealed), now));
        if self.way == Way::SignedIn && self.here.is_computer {
            let others = said.get("list").and_then(Json::list).is_some_and(|all| all.iter().any(|one| one.get_str("d") != Some(&*self.number)));
            out.push(Do::Choose(FIRST_SYNC, if others { "history" } else { "account" }.into()));
        }
        out.push(Do::Done { again: self.becomes });
        self.out.extend(out);
    }
}

/// What is kept of being in an account, the address first.
fn keep_here(address: String, mode: &str, sealed: String, now: i64) -> impl Iterator<Item = Do> {
    let kept =
        [(ADDRESS, address), (MODE, mode.into()), (SEALED, sealed), (JOINED, now.to_string()), (NOT_FOR, String::new()), (NOTE, String::new())];
    kept.into_iter().map(|(name, value)| Do::Choose(name, value))
}

// --- going on where it was cut short

/// A sign-in that was cut short once the account had listed this device: its words are kept and its address isn't. Tried
/// once a day at the most, since where somebody else is here now it can't be taken up.
pub struct Resuming {
    keys: Keys,
    /// The private key of who this device is.
    identity: Zeroizing<Vec<u8>>,
    by: String,
    is_known: bool,
}

impl Resuming {
    /// `number`: this device's own in the account.
    pub fn new(words: &Words, number: &str, identity: Zeroizing<Vec<u8>>, by: &str) -> (Self, Do) {
        let keys = words.keys();
        let ask = hello(keys.address(), number, "");
        (Self { keys, identity, by: by.into(), is_known: false }, Do::Ask(ask))
    }

    /// What is to be done with an answer; nothing where it isn't to be taken up.
    pub fn heard(&mut self, answer: Option<&Json>, now: i64) -> Vec<Do> {
        let Some(said) = answered(answer).ok() else { return vec![] };
        if !self.is_known {
            self.is_known = is(said, "known");
            return if self.is_known { vec![Do::Ask(kept_copy(&self.keys, &self.by, now))] } else { vec![] };
        }
        let backup = said.get_str("blob").and_then(|copy| Backup::open_with_words(copy, &self.keys));
        let Some(backup) = backup.filter(|it| it.identity() == self.identity) else { return vec![] };
        let sealed = said.get_str("pw").unwrap_or_default().into();
        let kept = keep_here(self.keys.address().into(), backup.mode(), sealed, now);
        kept.chain([Do::Done { again: false }]).collect()
    }
}

// --- the backup sealed again

/// Seals the backup of the account this device is in again, both ways: as its friends and circles change, or under a new
/// password. Whoever runs it lets go of it as soon as the device leaves the account, or is about to: it would put an
/// account that was just deleted on the relay again.
pub struct Renewal {
    own: Backup,
    keys: Keys,
    password: PasswordKey,
    by: String,
    /// What is still to be tried, the fullest last. None until what the relay keeps was read.
    tries: Option<Vec<Backup>>,
    put: Option<Put>,
    is_new_password: bool,
    keeps_words: bool,
}

impl Renewal {
    /// `own`: this device's backup as it would be now. It is put together with the one the relay keeps, which has what the
    /// account's other devices added, so that is asked for first.
    pub fn again(own: Backup, password: PasswordKey, by: &str, now: i64) -> (Self, Do) {
        let keys = own.words().keys();
        let ask = kept_copy(&keys, by, now);
        let it = Self { own, keys, password, by: by.into(), tries: None, put: None, is_new_password: false, keeps_words: true };
        (it, Do::Ask(ask))
    }

    pub fn with_password(own: Backup, password: PasswordKey, by: &str, keeps_words: bool, now: i64) -> (Self, Do) {
        let (keys, tries) = (own.words().keys(), Some(vec![own.clone()]));
        let mut it = Self { own, keys, password, by: by.into(), tries, put: None, is_new_password: true, keeps_words };
        let ask = it.next(now).unwrap_or(Do::Not(Why::Unreadable));
        (it, ask)
    }

    fn next(&mut self, now: i64) -> Option<Do> {
        let put = Put::new(&self.tries.as_mut()?.pop()?, &self.keys, &self.password);
        let ask = put.ask(&self.keys, &self.by, now);
        self.put = Some(put);
        Some(ask)
    }

    /// `lists_key`: whether the key of the lists this device has is known to open them. `stays`: whether something of the
    /// kept copy may come back ([`Backup::joined`]).
    pub fn heard(&mut self, answer: Option<&Json>, lists_key: bool, stays: impl Fn(Line, &Json) -> bool, now: i64) -> Vec<Do> {
        let Some(put) = &mut self.put else {
            return vec![match answered(answer).and_then(|said| self.tries_with(said, lists_key, stays, now)) {
                Ok(tries) => {
                    self.tries = Some(tries);
                    self.next(now).unwrap_or(Do::Not(Why::Unreadable))
                }
                // Not over a copy that could not be read: it may have more than this device does.
                Err(why) => Do::Not(why),
            }];
        };
        match put.heard(answer, &self.keys, &self.by, now) {
            None => {
                let sealed = take(&mut put.sealed);
                self.done(sealed, now)
            }
            Some(Do::Not(Why::Refused(words))) if words.contains("too big") => vec![self.next(now).unwrap_or(Do::Not(Why::Refused(words)))],
            Some(next) => vec![next],
        }
    }

    /// The relay keeps a backup only so big. Friends' pictures are the first to go, and then what other devices added.
    fn tries_with(&self, said: &Json, lists_key: bool, stays: impl Fn(Line, &Json) -> bool, now: i64) -> Result<Vec<Backup>, Why> {
        let mut own = self.own.clone();
        let Some(copy) = said.get_str("blob") else { return Ok(vec![own.lighter(), own]) };
        let kept = Backup::open_with_words(copy, &self.keys).ok_or(Why::Unreadable)?;
        if !lists_key {
            own = own.with_lists_key_of(&kept);
        }
        let whole = own.joined(&kept, stays, now);
        Ok(vec![own.lighter(), own, whole.lighter(), whole])
    }

    fn done(&self, sealed: String, now: i64) -> Vec<Do> {
        let mut out = vec![Do::Choose(SEALED, sealed)];
        if self.is_new_password {
            out.push(Do::Choose(NO_PASSWORD, String::new()));
            out.extend(self.keeps_words.then(|| Do::Keep(PASSWORD, self.password.text())));
        } else {
            out.extend([Do::Choose(RENEWED, day(now)), Do::Choose(RENEWED_WITH, self.own.holds())]);
        }
        out.push(Do::Done { again: false });
        out
    }
}
