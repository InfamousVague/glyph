//! The app's lock: when it is shut, and what opens it. A PIN of four to eight digits, or the device's own fingerprint or
//! face in its place; then, where the person asked for a second step, an authenticator's code or a security key.
//!
//! Whoever runs this draws the lock over everything while it is [`Lock::locked`], keeps its record where the device keeps
//! its secrets, and asks the system for a finger or a key. It is a door before the app's screens: what the app keeps is
//! sealed by other means.
use super::code::{base32, read_base32, step_of};
use super::key::{Answer, attested, count, is_signed, point};
use super::record::{AFTER, Key, Record, wait_after};
#[cfg(test)]
use crate::crypto::argon2id;
use crate::crypto::{random, same};
use crate::files::{hex, unhex};
use crate::text::{base64, units};
use zeroize::Zeroizing;

/// What the hash of a new PIN costs: 19 MiB of memory gone over twice, some tenths of a second on a phone.
const MEMORY: i64 = 19 * 1024;
const PASSES: i64 = 2;
/// The most a kept hash may ask for. One that asks for more is never right.
const MOST_MEMORY: i64 = 1 << 20;
const MOST_PASSES: i64 = 64;
/// How long a window that is only behind another isn't locked, whatever the person chose: the app's own file chooser
/// puts it there too.
const BEHIND: i64 = 10_000;

/// What whoever runs this is to do.
pub enum Do {
    /// Keep this as the lock's record. The lock goes by it already.
    Keep(Zeroizing<String>),
    /// Keep this as the record, or nothing at all, and say whether it went ([`Lock::changed`]): only then it counts.
    Change(Option<Zeroizing<String>>),
    /// Keep the lock state for notifications and widgets.
    Say(String),
}

/// A PIN to be made into its hash, which is slow on purpose: done aside, and then [`Lock::stretched`].
pub struct Stretch {
    #[cfg(test)]
    pub pin: Zeroizing<String>,
    pub salt: Vec<u8>,
    pub memory: u32,
    pub passes: u32,
}

#[cfg(test)]
impl Stretch {
    pub fn work(&self) -> Zeroizing<Vec<u8>> {
        Zeroizing::new(argon2id(self.pin.as_bytes(), &self.salt, self.memory, self.passes, 1))
    }
}

/// What a security key is asked to make itself known by.
pub struct NewKey {
    pub user: Vec<u8>,
    pub challenge: [u8; 32],
}

/// Why a security key came to nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trouble {
    /// It asks for a PIN of its own.
    Pin,
    NoKey,
    /// Not one that was added here.
    OtherKey,
    /// What it said doesn't hold.
    Bad,
}

/// What the hash that is being made is for.
enum Work {
    Set([u8; 16]),
    Try { opens: bool },
}

/// What of the system's is over the app. While it is, the app going behind is not the person leaving.
enum Prompt {
    Other,
    Finger,
    Key([u8; 32]),
    New(String),
}

#[derive(Clone, Copy)]
struct Left {
    at: i64,
    /// The window is only behind another.
    behind: bool,
}

#[derive(Default)]
pub struct Lock {
    record: Option<Record>,
    locked: bool,
    /// The PIN or the finger was given, and the second step is asked for.
    halfway: bool,
    left: Option<Left>,
    prompt: Option<Prompt>,
    work: Option<Work>,
    /// The record that is on its way to be kept, if there is to be one.
    change: Option<Option<Record>>,
    said: String,
    out: Vec<Do>,
}

impl Lock {
    /// As the app starts, with what is kept: where a PIN is set it starts locked. What can't be read is no lock, since no
    /// PIN could be checked against it.
    pub fn new(kept: Option<&str>, now: i64) -> Self {
        let record = kept.and_then(Record::read);
        let mut it = Self { locked: record.is_some(), record, ..Self::default() };
        it.has_to_wait(now);
        it.say();
        it
    }

    pub fn is_set(&self) -> bool {
        self.record.is_some()
    }
    /// Nothing of the app is shown while it is, nor said by it anywhere else.
    pub fn locked(&self) -> bool {
        self.locked
    }
    /// Whether it is the second step that is asked for now.
    pub fn is_halfway(&self) -> bool {
        self.locked && self.halfway
    }
    /// How long the app may be left before it locks, in seconds, and whether a finger does in the PIN's place.
    pub fn after(&self) -> i64 {
        self.record.as_ref().map_or(60, |it| it.after)
    }
    pub fn takes_finger(&self) -> bool {
        self.record.as_ref().is_some_and(|it| it.finger)
    }
    pub fn has_code(&self) -> bool {
        self.record.as_ref().is_some_and(|it| it.code.is_some())
    }
    /// The security keys that were added, by their ids and names.
    pub fn keys(&self) -> impl Iterator<Item = (&str, &str)> {
        self.record.iter().flat_map(|it| &it.keys).map(|key| (&*key.id, &*key.name))
    }
    pub fn fails(&self) -> i64 {
        self.record.as_ref().map_or(0, |it| it.fails)
    }
    /// How long until a try is looked at again, in milliseconds.
    pub fn wait(&self, now: i64) -> i64 {
        self.record.as_ref().map_or(0, |it| it.until.saturating_sub(now).clamp(0, wait_after(it.fails)))
    }

    pub fn until(&self) -> i64 {
        self.record.as_ref().map_or(0, |it| it.until)
    }
    pub fn todo(&mut self) -> Vec<Do> {
        std::mem::take(&mut self.out)
    }

    /// When to come back ([`Self::tick`]): when it is to lock itself.
    pub fn wake(&self) -> Option<i64> {
        self.left.map(|left| left.at + self.limit(left))
    }

    pub fn tick(&mut self, now: i64) {
        self.has_to_wait(now);
        // A clock that was set back says nothing of how long the app was left.
        if self.left.is_some_and(|left| now < left.at || now - left.at >= self.limit(left)) {
            self.lock();
        }
    }

    /// The app went out of sight, or on a computer only `behind` another window.
    pub fn leave(&mut self, behind: bool, now: i64) {
        if !self.is_set() || self.locked || self.prompt.is_some() {
            return;
        }
        let was = self.left.unwrap_or(Left { at: now, behind });
        let left = Left { behind: was.behind && behind, ..was };
        self.left = Some(left);
        if now - left.at >= self.limit(left) { self.lock() } else { self.say() }
    }

    pub fn come_back(&mut self, now: i64) {
        self.tick(now);
        self.left = None;
        self.say();
    }

    pub fn lock(&mut self) {
        if self.is_set() && !self.locked {
            (self.locked, self.halfway, self.left) = (true, false, None);
            self.say();
        }
    }

    fn open(&mut self) {
        (self.locked, self.halfway, self.left) = (false, false, None);
        self.say();
    }

    fn limit(&self, left: Left) -> i64 {
        (self.after() * 1000).max(if left.behind { BEHIND } else { 0 })
    }

    /// A new PIN, in the place of the one there is. None for what is none.
    pub fn set_pin(&mut self, pin: &str) -> Option<Stretch> {
        let salt = is_pin(pin).then(random::<16>)?;
        self.work = Some(Work::Set(salt));
        Some(Stretch {
            #[cfg(test)]
            pin: pin.to_owned().into(),
            salt: salt.into(),
            memory: MEMORY as u32,
            passes: PASSES as u32,
        })
    }

    /// Whether this is the PIN is known once it is stretched; it `opens` the app, or only lets the person at its settings.
    /// None while the person has to wait, and for what can't be the PIN, which counts as a wrong try.
    pub fn try_pin(&mut self, pin: &str, opens: bool, now: i64) -> Option<Stretch> {
        if self.has_to_wait(now) {
            return None;
        }
        let record = self.record.as_ref()?;
        let salt = unhex(&record.salt).filter(|salt| salt.len() >= 8 && is_pin(pin) && record.memory <= MOST_MEMORY && record.passes <= MOST_PASSES);
        let Some(salt) = salt else {
            self.wrong(now);
            return None;
        };
        let stretch = Stretch {
            #[cfg(test)]
            pin: pin.to_owned().into(),
            salt,
            memory: record.memory as u32,
            passes: record.passes as u32,
        };
        self.work = Some(Work::Try { opens });
        Some(stretch)
    }

    /// What the last PIN came to. True for the right one, and for a new one that is on its way to be kept.
    pub fn stretched(&mut self, hash: &[u8], now: i64) -> bool {
        match (self.work.take(), &self.record) {
            (Some(Work::Set(salt)), had) => {
                let new = Record::new(&salt, hash, MEMORY, PASSES);
                self.change(Some(match had.clone() {
                    // The choices and the second step stay.
                    Some(had) => Record { salt: new.salt, hash: new.hash, memory: MEMORY, passes: PASSES, fails: 0, until: 0, ..had },
                    None => new,
                }))
            }
            (Some(Work::Try { opens }), Some(record)) if same(record.hash.as_bytes(), hex(hash).as_bytes()) => {
                // Where a second step is still to come, the right PIN gives no fresh tries at it.
                if !(self.locked && record.has_second()) {
                    self.forgive();
                }
                if opens {
                    self.first_step();
                }
                true
            }
            (Some(Work::Try { .. }), Some(_)) => {
                self.wrong(now);
                false
            }
            _ => false,
        }
    }

    fn first_step(&mut self) {
        if self.record.as_ref().is_some_and(Record::has_second) { self.halfway = true } else { self.open() }
    }

    /// Something of the system's comes over the app. False where something is there already.
    pub fn begin_prompt(&mut self) -> bool {
        let free = self.prompt.is_none();
        if free {
            self.prompt = Some(Prompt::Other);
        }
        free
    }
    pub fn end_prompt(&mut self) {
        self.prompt = None;
    }

    /// Whether the system is to ask for a fingerprint or a face now. What it says goes to [`Self::finger`].
    pub fn ask_finger(&mut self) -> bool {
        if self.locked && self.takes_finger() && self.prompt.is_none() {
            self.prompt = Some(Prompt::Finger);
            return true;
        }
        false
    }
    pub fn finger(&mut self, given: bool) -> bool {
        if !matches!(self.prompt, Some(Prompt::Finger)) {
            return false;
        }
        self.end_prompt();
        let took = given && self.locked && self.takes_finger();
        if took {
            self.first_step();
        }
        took
    }

    /// An authenticator's code, as the second step.
    pub fn code(&mut self, typed: &str, now: i64) -> bool {
        if !self.is_halfway() || self.has_to_wait(now) {
            return false;
        }
        let Some((record, code)) = self.record.as_mut().and_then(|it| it.code.clone().map(|code| (it, code))) else { return false };
        let Some(step) = read_base32(&code).and_then(|secret| step_of(&secret, typed, now, record.step)) else {
            self.wrong(now);
            return false;
        };
        (record.step, record.fails, record.until) = (step, 0, 0);
        self.keep();
        self.open();
        true
    }

    /// What a security key is to sign now, as the second step. What came of it goes to [`Self::key`].
    pub fn ask_key(&mut self, now: i64) -> Option<[u8; 32]> {
        let may = self.is_halfway() && self.keys().next().is_some() && self.prompt.is_none() && !self.has_to_wait(now);
        let challenge = may.then(random::<32>)?;
        self.prompt = Some(Prompt::Key(challenge));
        Some(challenge)
    }

    /// Whether it opened the app. None was given where the person put the question away, and that is no wrong try, as
    /// what the system refuses is none.
    pub fn key(&mut self, answer: Option<&Answer>, now: i64) -> Result<bool, Trouble> {
        let Some(Prompt::Key(challenge)) = self.prompt.take() else { return Ok(false) };
        let Some(answer) = answer.filter(|_| self.is_halfway()) else { return Ok(false) };
        refused(answer)?;
        let Some(record) = &mut self.record else { return Ok(false) };
        let Some((at, count)) = signer(&record.keys, answer, &challenge) else {
            self.wrong(now);
            return Err(Trouble::Bad);
        };
        record.keys[at].count = count;
        (record.fails, record.until) = (0, 0);
        self.keep();
        self.open();
        Ok(true)
    }

    /// What a security key that is to be added is asked. What came of it goes to [`Self::add_key`].
    pub fn ask_new_key(&mut self) -> Option<NewKey> {
        let had = self.record.as_ref().filter(|_| self.prompt.is_none())?.user.clone();
        let user = had.unwrap_or_else(|| hex(&random::<16>()));
        let new = NewKey { user: unhex(&user)?, challenge: random() };
        self.prompt = Some(Prompt::New(user));
        Some(new)
    }

    /// Whether the key is on its way to be kept. Who made it isn't asked: the lock only wants the same key again.
    pub fn add_key(&mut self, name: &str, answer: Option<&Answer>) -> Result<bool, Trouble> {
        let Some(Prompt::New(user)) = self.prompt.take() else { return Ok(false) };
        let Some(answer) = answer else { return Ok(false) };
        refused(answer)?;
        let Some(key) = read_new(units::trim(name), answer) else { return Ok(false) };
        Ok(self.set(|record| {
            record.user = Some(user);
            record.keys.retain(|had| had.id != key.id);
            record.keys.push(key);
        }))
    }

    pub fn rename_key(&mut self, id: &str, name: &str) -> bool {
        let name = units::trim(name);
        let is_there = self.keys().any(|(had, _)| had == id);
        is_there && !name.is_empty() && self.set(|record| record.keys.iter_mut().filter(|key| key.id == id).for_each(|key| key.name = name.into()))
    }
    pub fn remove_key(&mut self, id: &str) -> bool {
        self.keys().any(|(had, _)| had == id) && self.set(|record| record.keys.retain(|key| key.id != id))
    }

    /// Asks for an authenticator's code from now on, where the one typed shows that the app has this secret as the lock does.
    pub fn ask_for_code(&mut self, secret: &str, typed: &str, now: i64) -> bool {
        let found = read_base32(secret).and_then(|secret| Some((step_of(&secret, typed, now, 0)?, base32(&secret))));
        found.is_some_and(|(step, secret)| self.set(|record| (record.code, record.step) = (Some(secret), step)))
    }
    pub fn ask_for_no_code(&mut self) -> bool {
        self.has_code() && self.set(|record| (record.code, record.step) = (None, 0))
    }
    pub fn lock_after(&mut self, seconds: i64) -> bool {
        AFTER.contains(&seconds) && self.after() != seconds && self.set(|record| record.after = seconds)
    }
    pub fn take_finger(&mut self, on: bool) -> bool {
        self.takes_finger() != on && self.set(|record| record.finger = on)
    }
    /// No lock from here on.
    pub fn remove(&mut self) -> bool {
        self.change(None)
    }

    /// A choice of the person's. False where no PIN is set, or another choice is still on its way.
    fn set(&mut self, choice: impl FnOnce(&mut Record)) -> bool {
        let Some(mut next) = self.record.clone() else { return false };
        choice(&mut next);
        self.change(Some(next))
    }

    fn change(&mut self, next: Option<Record>) -> bool {
        let free = self.change.is_none();
        if free {
            self.out.push(Do::Change(next.as_ref().map(Record::text)));
            (self.change, self.work) = (Some(next), None);
        }
        free
    }

    /// Whether what was to be kept last ([`Do::Change`]) is.
    pub fn changed(&mut self, went: bool) {
        let Some(next) = self.change.take().filter(|_| went) else { return };
        self.record = next;
        self.prompt = None;
        if self.is_set() { self.say() } else { self.open() }
    }

    /// Whether no try is looked at yet. Where the clock was set back, the wait runs anew from what it says now, and not
    /// until it has caught up.
    fn has_to_wait(&mut self, now: i64) -> bool {
        if self.change.is_some() {
            return true;
        }
        let Some(record) = &mut self.record else { return false };
        let most = wait_after(record.fails);
        if most > 0 && record.until.saturating_sub(now) > most {
            record.until = now + most;
            self.keep();
        }
        self.wait(now) > 0
    }

    fn wrong(&mut self, now: i64) {
        let Some(record) = &mut self.record else { return };
        record.fails = record.fails.saturating_add(1);
        let wait = wait_after(record.fails);
        record.until = if wait > 0 { now + wait } else { 0 };
        self.keep();
    }

    fn forgive(&mut self) {
        if let Some(record) = self.record.as_mut().filter(|it| it.fails != 0 || it.until != 0) {
            (record.fails, record.until) = (0, 0);
            self.keep();
        }
    }

    fn keep(&mut self) {
        self.out.extend(self.record.as_ref().map(|it| Do::Keep(it.text())));
    }

    /// Nothing where no PIN is set, `on` while it is locked, `open` while it is not, and when it will be where the app was
    /// left.
    fn say(&mut self) {
        let now = match self.wake() {
            _ if !self.is_set() => String::new(),
            _ if self.locked => "on".into(),
            None => "open".into(),
            Some(at) => at.to_string(),
        };
        if now != self.said {
            self.out.push(Do::Say(now.clone()));
            self.said = now;
        }
    }
}

/// Whether a notification may show a message's words, or a widget, going by how the lock was last [said](Do::Say) to
/// stand. `here`: by this run of the app, since one that was closed may have left it open. A widget is drawn once and
/// stays, so it shows none as soon as the app is left.
#[cfg(test)]
pub fn shows_words(said: &str, here: bool, widget: bool, now: i64) -> bool {
    match said {
        "" => true,
        "open" => here,
        _ => !widget && said.parse().is_ok_and(|locks_at: i64| now < locks_at),
    }
}

pub fn is_pin(pin: &str) -> bool {
    (4..=8).contains(&pin.len()) && pin.bytes().all(|c| c.is_ascii_digit())
}

fn refused(answer: &Answer) -> Result<(), Trouble> {
    match answer.error.as_deref() {
        None => Ok(()),
        Some("pin") => Err(Trouble::Pin),
        Some("otherKey") => Err(Trouble::OtherKey),
        Some(_) => Err(Trouble::NoKey),
    }
}

/// Which key signed, and how often it has by now. One that counts has to have counted on: if not, the signature was made
/// before, or by a copy of it.
fn signer(keys: &[Key], answer: &Answer, challenge: &[u8]) -> Option<(usize, i64)> {
    let at = keys.iter().position(|key| key.id == answer.id)?;
    let seen = base64::from_link(answer.seen.as_deref()?)?;
    let signature = base64::from_link(answer.signature.as_deref()?)?;
    let client = answer.client.as_deref().map(base64::from_link);
    let holds = !matches!(client, Some(None));
    let point = unhex(&keys[at].point)?.try_into().ok()?;
    let (was, is) = (keys[at].count, count(&seen));
    (holds && (is > was || (is, was) == (0, 0)) && is_signed(&point, &seen, &signature, challenge, client.flatten().as_deref())).then_some((at, is))
}

fn read_new(name: &str, answer: &Answer) -> Option<Key> {
    let bytes = |text: &Option<String>| text.as_deref().map(|it| base64::from_link(it).ok_or(())).transpose().ok();
    let (public, seen) = (bytes(&answer.public)?, bytes(&answer.seen)?);
    let point = match &public {
        Some(public) => point(public),
        None => attested(seen.as_deref()?),
    };
    Some(Key::new(Some(&*answer.id).filter(|id| !id.is_empty())?, &point?, name, seen.as_deref().map_or(0, count)))
}
