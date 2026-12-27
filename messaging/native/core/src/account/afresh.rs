//! Starting over with new keys, for someone who fears that a device of theirs was copied. The account goes on under new words
//! and a new identity, by a statement that the old one signs and that everyone is told. Each step is kept before the next is
//! taken, so a run that was cut off goes on where it was; the old words and keys are kept until all are told, and then gone.
use super::backup::{Backup, Carried, PasswordKey};
use super::devices::{hello, new_number};
use super::entry::{self, Here, Joining, answered};
use super::kept::mine_key;
use super::moves::{say_in_circle, say_to_friend};
use super::words::Words;
use crate::circles::{owner_move_words, was_words};
use crate::crypto::{key_fits, public_key, sign};
use crate::files::{hex, unhex};
use crate::json;
use crate::json::{Json, Map};
use crate::signed::Move;
use crate::text::units::cut;
use crate::time::MINUTE;
use std::mem::take;
use zeroize::Zeroizing;

/// Under which name the steps are in the key store: the words and private keys of both accounts are among them.
pub const KEPT: &str = "recovery";
/// What a friend is told is sent as this kind of thing, unsealed: they can open nothing sealed by a key they don't know yet.
pub const KIND: &str = "moved";

/// How long after the start of the app a run goes on, and how often it is tried again.
pub(super) const FIRST_TURN: i64 = 15_000;
pub(super) const AGAIN: i64 = 2 * MINUTE;
/// How much is kept of what a relay said against it.
const MOST_PROBLEM: usize = 200;

pub enum Do {
    /// Keep this in the key store under [`KEPT`], before what comes after it is done. An empty one is forgotten.
    Keep(Zeroizing<String>),
    /// Ask the relay this, and give its answer to `heard`: none where it said nothing in time.
    Ask(Json),
    /// This device is to go over to the new keys: call [`Afresh::switch`] with what goes along.
    Switch,
    /// A step of that, as when one signs in. The last is that it is done, and that the app is to start again.
    Step(entry::Do),
    /// The identity this device had is nobody any more: for [`crate::net::moves::Moves`].
    Moved(Box<Move>),
    /// Once the friends and circles are there, tell those who weren't told, and say to [`Afresh::told`] who was. Paired
    /// computers are forgotten too, and the person's own files go over ([`Afresh::files`]).
    Tell,
}

/// Why a person can't start over from here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Not {
    /// The words this device keeps aren't those of the account it is in.
    Unreadable,
    /// The new words are the old ones.
    SameWords,
}

/// The account that is left: its words, its identity's private key, its address, and this device's number in it.
pub struct Left<'a> {
    pub words: &'a Words,
    pub identity: &'a [u8],
    pub address: &'a str,
    pub device: &'a str,
}

/// Who this device is now: the account it is in, or none, its number there, and its identity.
#[derive(Clone, Copy, Debug)]
pub struct Now<'a> {
    pub address: &'a str,
    pub device: &'a str,
    pub id: &'a str,
}

/// How the relay took it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Relay {
    Ok,
    /// Somebody else holds the old keys and moved them as well: now, or long enough before that theirs stands.
    Contested,
    Beaten,
}

/// How far it is, for the person.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress {
    pub at: i64,
    /// This device is under the new keys; and everyone was told.
    pub has_switched: bool,
    pub is_done: bool,
    pub relay: Option<Relay>,
    /// How many were told, of how many where that is known.
    pub friends: (usize, Option<i64>),
    pub circles: (usize, Option<i64>),
    pub computers: bool,
    pub files: (i64, Option<i64>),
    pub are_files_done: bool,
    /// What the relay said against it; `other` where this device was signed in to something else in between.
    pub problem: Option<String>,
}

/// Which question the relay has.
#[derive(Clone, Copy, PartialEq)]
enum Asked {
    /// Whether this device is still in the account that it leaves.
    Hello,
    Move,
    Account,
}

/// One run, from the first step to the last. A device has one at most.
#[derive(Default)]
pub struct Afresh {
    kept: Option<Zeroizing<Json>>,
    asked: Option<Asked>,
    joining: Option<Joining>,
    next: Option<i64>,
    out: Vec<Do>,
}

/// The number a device had in the account it leaves, where a run stopped before it was in the new one.
pub fn number_before(kept: &str, address: &str) -> Option<String> {
    let kept = Zeroizing::new(Json::read(kept)?);
    let is_it = kept.get_str("step") == Some("made") && kept.get_str("oa") == Some(address);
    kept.get_text("od").filter(|_| is_it)
}

impl Afresh {
    /// What was kept, as the app starts. One that this device can't go on with, as it was taken off the account before the new
    /// one was its own, is let go.
    pub fn open(kept: &str, here: Now, now: i64) -> Self {
        let kept = Json::read(kept).filter(|it| it.map().is_some()).map(Zeroizing::new);
        let mut it = Self { kept, ..Self::default() };
        if it.text("step") == "made" && here.address.is_empty() && here.device == it.text("od") {
            it.forget();
        }
        it.next = it.is_underway().then_some(now + FIRST_TURN);
        it
    }

    /// Begins, for a person who saw their `new` words and chose a password. Nothing is changed before all of it is kept.
    pub fn begin(from: Left, new: &Words, password: &PasswordKey, now: i64) -> Result<Self, Not> {
        let old = from.words.keys();
        if !old.address().eq_ignore_ascii_case(from.address) {
            return Err(Not::Unreadable);
        }
        if from.words.text() == new.text() {
            return Err(Not::SameWords);
        }
        let (keys, identity) = (new.keys(), new.keys().identity());
        let made = made(from.identity, &identity, from.device, now).ok_or(Not::Unreadable)?;
        let kept = json!({
            "v": 1, "step": "made", "at": now, "ow": from.words.text(), "oa": from.address, "oi": hex(from.identity), "od": from.device,
            "nw": new.text(), "na": keys.address(), "ni": hex(&identity), "pk": password.text().as_str(), "mv": made.to_json(),
            "friends": Json::List(vec![]), "circles": Json::List(vec![]), "drive": Map::default(),
        });
        let mut it = Self { kept: Some(Zeroizing::new(kept)), next: Some(now + AGAIN), ..Self::default() };
        it.keep();
        it.out.push(Do::Switch);
        Ok(it)
    }

    pub fn todo(&mut self) -> Vec<Do> {
        take(&mut self.out)
    }

    // --- what is kept

    fn get(&self, key: &str) -> Option<&Json> {
        self.kept.as_ref()?.get(key).filter(|it| !it.is_null())
    }
    fn text(&self, key: &str) -> &str {
        self.get(key).and_then(Json::str).unwrap_or_default()
    }
    fn list(&self, key: &str) -> Vec<String> {
        self.get(key).and_then(Json::list).unwrap_or_default().iter().filter_map(Json::str).map(Into::into).collect()
    }
    fn is(&self, key: &str) -> bool {
        self.get(key).and_then(Json::bool) == Some(true)
    }
    fn words(&self, key: &str) -> Option<Words> {
        Words::read(self.text(key))
    }
    fn secret(&self, key: &str) -> Option<Zeroizing<Vec<u8>>> {
        unhex(self.text(key)).map(Zeroizing::new).filter(|it| key_fits(it))
    }
    /// The statement, which never runs out.
    fn made(&self) -> Option<Move> {
        Move::check(self.get("mv")?, i64::MAX, None)
    }

    fn set(&mut self, key: &str, value: impl Into<Json>) {
        if let Some(Json::Map(all)) = self.kept.as_deref_mut() {
            all.set(key, value);
        }
    }
    fn keep(&mut self) {
        self.out.push(Do::Keep(self.kept.as_ref().map(|it| it.secret()).unwrap_or_default()));
    }

    /// Lets go of all of it, and of what was still to be done: the account was left, or the person saw that all is done.
    pub fn forget(&mut self) {
        *self = Self::default();
        self.keep();
    }

    pub fn is_underway(&self) -> bool {
        self.kept.is_some() && self.text("step") != "done"
    }

    pub fn progress(&self) -> Option<Progress> {
        self.kept.as_ref()?;
        let drive = |key: &str| self.get("drive").and_then(|it| it.get(key));
        let number = |key: &str| self.get(key).and_then(Json::int);
        Some(Progress {
            at: number("at").unwrap_or(0),
            has_switched: self.text("step") != "made",
            is_done: self.text("step") == "done",
            relay: self.get("relay").map(|it| match it.str() {
                Some("contested") => Relay::Contested,
                Some("beaten") => Relay::Beaten,
                _ => Relay::Ok,
            }),
            friends: (self.list("friends").len(), number("friendsOf")),
            circles: (self.list("circles").len(), number("circlesOf")),
            computers: self.is("computers"),
            files: (drive("copied").and_then(Json::int).unwrap_or(0), drive("of").and_then(Json::int)),
            are_files_done: drive("done").and_then(Json::bool) == Some(true),
            problem: self.get("problem").and_then(Json::text).map(Into::into),
        })
    }

    // --- a turn

    /// When it goes on.
    pub fn wake(&self) -> Option<i64> {
        self.next.filter(|_| self.is_underway())
    }

    /// Goes on by whatever comes next, unless an answer is still awaited.
    pub fn tick(&mut self, here: Now, now: i64) {
        self.next = Some(now + AGAIN);
        if !self.is_underway() || self.asked.is_some() || self.joining.is_some() {
            return;
        }
        if self.text("step") == "made" {
            let is_in = |address: &str| !address.is_empty() && here.address == address;
            if is_in(self.text("na")) || is_in(self.text("oa")) && here.device == self.text("od") {
                return self.out.push(Do::Switch);
            }
            if !here.address.is_empty() && !is_in(self.text("oa")) {
                return self.forget();
            }
            // Its number is another already, or it took itself for removed: only the relay knows whether it was.
            let ask = hello(self.text("oa"), self.text("od"), "");
            return self.ask(Asked::Hello, ask);
        }
        // Signed in to something else since: what was begun is let go.
        let Some(made) = self.made().filter(|it| it.new == here.id) else {
            self.set("problem", "other");
            return self.finish(now);
        };
        self.go_on(&made, here.id, now);
    }

    fn ask(&mut self, what: Asked, ask: Json) {
        self.asked = Some(what);
        self.out.push(Do::Ask(ask));
    }

    /// The new keys are this device's: the relay is told first, then the old account, and then everyone.
    fn go_on(&mut self, made: &Move, by: &str, now: i64) {
        if self.get("relay").is_none() {
            return self.ask(Asked::Move, json!({"dir": "move", "move": made.to_json()}));
        }
        if self.get("acct").is_none() && self.text("relay") == "beaten" {
            self.set("acct", "skipped");
            self.keep();
        }
        if self.get("acct").is_none() {
            let Some((old, new)) = self.words("ow").zip(self.words("nw")).map(|(old, new)| (old.keys(), new.keys())) else { return };
            let body = json!({"op": "move", "a": old.address(), "to": new.address(), "by": by, "at": now, "move": made.to_json()}).to_string();
            let (signature, countersigned) = (old.sign(&body), new.sign(&body));
            return self.ask(Asked::Account, json!({"dir": "acct-move", "body": body, "sig": signature, "sig2": countersigned}));
        }
        self.out.extend([Do::Moved(made.clone().into()), Do::Tell]);
    }

    /// The relay's answer to what was asked last.
    pub fn heard(&mut self, answer: Option<&Json>, here: Now, now: i64) {
        if let Some(joining) = &mut self.joining {
            joining.heard(answer, now);
            return self.join(now);
        }
        let (Some(asked), Ok(said)) = (self.asked.take(), answered(answer)) else { return };
        let is = |key: &str| said.get(key).and_then(Json::bool) == Some(true);
        match asked {
            Asked::Hello => {
                let has_moved = said.get("moved").is_some_and(|it| it.map().is_some());
                if is("known") || has_moved && !here.address.is_empty() {
                    self.out.push(Do::Switch);
                } else if has_moved || is("account") || said.get("account").is_none() {
                    // It was taken off, and that account is not to go on from here.
                    self.forget();
                }
                // Otherwise the relay doesn't hold the account, and can't say.
            }
            Asked::Move => {
                match said.get_str("err") {
                    _ if is("ok") => {
                        self.set("relay", if is("contested") { "contested" } else { "ok" });
                        self.set("listed", is("listed"));
                    }
                    Some("late" | "taken") => self.set("relay", "beaten"),
                    why => {
                        self.set("problem", cut(why.unwrap_or("null"), MOST_PROBLEM).to_owned());
                        return self.keep();
                    }
                }
                self.keep();
                self.tick(here, now);
            }
            Asked::Account => {
                self.set("acct", "ok");
                self.keep();
                self.tick(here, now);
            }
        }
    }

    // --- over to the new keys

    /// Goes over. `with`: the profile, friends and circles as they are. `device`: this device's number now.
    pub fn switch(&mut self, with: Carried, here: Here, device: &str, now: i64) {
        if self.text("step") != "made" || self.joining.is_some() {
            return;
        }
        let parts = self.words("nw").zip(self.secret("ni")).zip(PasswordKey::read(self.text("pk")));
        let Some(((words, identity), password)) = parts else { return self.forget() };
        // The list of the old account may have been read by whoever has the copy, so this device has another number in the new
        // one. It is kept before it is listed, and the same is listed however often that is tried.
        if self.get("nd").is_none() {
            let number = if device == self.text("od") { new_number() } else { device.into() };
            self.set("nd", number);
            self.keep();
        }
        let backup = Backup::new(&words, &identity, with, now);
        self.joining = Some(Joining::over(backup, password, self.text("nd").into(), here, now));
        self.join(now);
    }

    fn join(&mut self, now: i64) {
        let steps = self.joining.as_mut().map(Joining::todo).unwrap_or_default();
        for step in steps {
            match step {
                entry::Do::Ask(ask) => self.out.push(Do::Ask(ask)),
                entry::Do::Done { .. } => {
                    self.joining = None;
                    self.set("step", "switched");
                    self.keep();
                    self.next = Some(now + FIRST_TURN);
                    self.out.push(Do::Step(step));
                }
                entry::Do::Not(_) => {
                    self.joining = None;
                    self.next = Some(now + AGAIN);
                    self.out.push(Do::Step(step));
                }
                _ => self.out.push(Do::Step(step)),
            }
        }
    }

    // --- everyone is told

    /// Only a move already accepted by the relay enters the delivery round. A saved name appears once
    /// in the same position where it was first heard, as with the ordered sets in the released app.
    pub(super) fn delivery(&self, id: &str) -> Option<super::access::RecoveryDelivery> {
        use super::access::{Private, RecoveryAction::*, RecoveryDelivery};
        if self.text("step") != "switched" || self.get("acct").is_none() {
            return None;
        }
        let made = self.made().filter(|it| it.new == id)?;
        let key = self.secret("oi")?;
        if public_key(&key)?.as_slice() != made.old_key.as_slice() {
            return None;
        }
        let done = |key| {
            let mut seen = std::collections::BTreeSet::new();
            let mut names = vec![];
            for one in self.get(key)?.list()? {
                let name = one.str()?;
                if seen.insert(name) {
                    names.push(name.to_owned());
                }
            }
            Some(names)
        };
        let computers = self.is("computers");
        let mut actions = vec![TellFriends, TellCircles];
        if !computers {
            actions.push(ForgetComputers);
        }
        actions.push(CopyDrive);
        let drive = self.get("drive")?;
        drive.map()?;
        Some(RecoveryDelivery {
            statement: made.into(),
            identity: Private(hex(&key).into()),
            actions,
            friends: done("friends")?,
            circles: done("circles")?,
            computers,
            drive: Private(drive.secret()),
        })
    }

    /// What a friend is told, as [`KIND`].
    pub fn to_friend(&self) -> Option<Json> {
        Some(say_to_friend(&self.made()?))
    }
    /// What is said in a circle, by its seed.
    pub fn to_circle(&self, seed: &str) -> Option<Json> {
        let made = self.made()?;
        let signature = sign(&self.secret("oi")?, &was_words(seed, &made.new))?;
        Some(say_in_circle(&made, &signature))
    }
    /// The old key's word that a circle it owns is the new one's, for `Circle::hand_over`, which goes before the circle is told.
    pub fn hand_over(&self, seed: &str) -> Option<(Json, Vec<u8>)> {
        let made = self.made()?;
        let word = sign(&self.secret("oi")?, &owner_move_words(seed, &made.new_key))?;
        Some((made.to_json(), word))
    }
    /// The keys of the person's files, old and new, and how far they are (`my_files::Going`).
    pub fn files(&self) -> Option<[Zeroizing<Vec<u8>>; 2]> {
        let key = |words: Words| Zeroizing::new(mine_key(words.keys().seed()));
        Some([key(self.words("ow")?), key(self.words("nw")?)])
    }
    pub fn files_kept(&self) -> Json {
        self.get("drive").cloned().unwrap_or_else(|| Map::default().into())
    }
    pub fn has_told_friend(&self, id: &str) -> bool {
        self.list("friends").iter().any(|it| it == id)
    }
    pub fn has_told_circle(&self, seed: &str) -> bool {
        self.list("circles").iter().any(|it| it == seed)
    }

    /// What came of a round of telling: all circles there are, and all friends, also those of whom two claim to be them, and
    /// whether each was told now; whether paired computers are forgotten; how far the files are, and whether that is all.
    pub fn told(&mut self, friends: &[(&str, bool)], circles: &[(&str, bool)], computers: bool, files: (Map, bool), now: i64) {
        if self.text("step") != "switched" || self.get("acct").is_none() {
            return;
        }
        let mut is_all = files.1;
        for (key, of, all) in [("friends", "friendsOf", friends), ("circles", "circlesOf", circles)] {
            let mut told = self.list(key);
            for (one, _) in all.iter().filter(|it| it.1) {
                if !told.iter().any(|it| it == one) {
                    told.push((*one).into());
                }
            }
            is_all &= all.iter().all(|(one, _)| told.iter().any(|it| it == one));
            self.set(key, Json::List(told.into_iter().map(Into::into).collect()));
            self.set(of, all.len() as i64);
        }
        self.complete(computers, files, is_all, now);
    }

    /// A host that counts all the recipients but only gives back the names it reached.
    pub(super) fn report(
        &mut self,
        friends: (Vec<String>, i64, i64),
        circles: (Vec<String>, i64, i64),
        computers: bool,
        files: (Map, bool),
        now: i64,
    ) {
        if self.text("step") != "switched" || self.get("acct").is_none() {
            return;
        }
        let mut is_all = files.1;
        for (key, of, (all, count, total)) in [("friends", "friendsOf", friends), ("circles", "circlesOf", circles)] {
            is_all &= count >= total;
            self.set(key, Json::List(all.into_iter().map(Into::into).collect()));
            self.set(of, total);
        }
        self.complete(computers, files, is_all, now);
    }

    fn complete(&mut self, computers: bool, files: (Map, bool), is_all: bool, now: i64) {
        if computers {
            self.set("computers", true);
        }
        self.set("drive", files.0);
        self.keep();
        if is_all && self.is("computers") {
            self.finish(now);
        }
    }

    /// Nothing is needed of the old account any more, nor of the new one's keys, which are where they belong.
    fn finish(&mut self, now: i64) {
        if let Some(Json::Map(all)) = self.kept.as_deref_mut() {
            for key in ["ow", "oi", "nw", "ni", "pk"] {
                drop(all.remove(key).map(Zeroizing::new));
            }
        }
        self.set("step", "done");
        self.set("done", now);
        self.next = None;
        self.keep();
    }
}

/// The statement that `old` goes on as `new`, signed by both. Both private keys are here, and stay with the steps.
fn made(old: &[u8], new: &[u8], device: &str, now: i64) -> Option<Move> {
    let key = |secret: &[u8]| public_key(secret)?.try_into().ok();
    let mut it = Move::unsigned(key(old)?, key(new)?, device, now)?;
    it.old_signature = sign(old, &it.words_to_sign())?.try_into().ok()?;
    it.new_signature = sign(new, &it.words_to_countersign())?.try_into().ok()?;
    Some(it)
}

/// A screen can inspect a recovery without starting a turn, including after it finished.
/// Parse the same data as open, without applying the account switch a second time.
pub(super) fn status(text: &str) -> Option<super::install::RecoveryStatus> {
    use super::install::RecoveryStatus;
    let kept = Json::read(text).filter(|v| v.map().is_some()).map(Zeroizing::new);
    let it = Afresh { kept, ..Afresh::default() };
    let p = it.progress()?;
    Some(RecoveryStatus {
        previous: it.get("oa").and_then(Json::str).map(Into::into),
        at: p.at,
        done: p.is_done,
        switched: p.has_switched,
        relay: it.get("relay").and_then(Json::str).map(Into::into),
        contested: matches!(p.relay, Some(Relay::Contested | Relay::Beaten)),
        friends_told: p.friends.0 as i64,
        friends_of: p.friends.1,
        circles_told: p.circles.0 as i64,
        circles_of: p.circles.1,
        computers: p.computers,
        files_copied: p.files.0,
        files_of: p.files.1,
        drive_done: p.are_files_done,
        problem: p.problem,
    })
}
