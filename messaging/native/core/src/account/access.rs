//! Signing in and starting over, from the first question to the last write. Each conversation has its own number.
//! The host runs a batch in order and returns the relay's words, a password key made aside, or a wake.
use super::afresh::{self, Afresh, Left, Now};
use super::backup::{Backup, Carried, Line, PasswordKey, Stretch};
use super::entry::{Do, Given, Here, Joining, Me, Opened, Renewal, Resuming, SignIn, Why};
use super::words::Words;
use crate::crypto::key_fits;
use crate::files::hex;
use crate::json::Json;
use crate::running::Core;
use crate::signed::MoveIs;
use crate::time::{MINUTE, day};
use crate::wire::{Book, In, Out, Put, Shape, Shaped, Take};
use crate::{calls, names, wire};
use zeroize::Zeroizing;

names! {
    pub enum RecoveryAction { TellFriends, TellCircles, ForgetComputers, CopyDrive }
    pub enum RecoverySave { Keep, Clear, Done }
    pub enum EntryAct {
        Ask, Stretch, Wait, Choose, Secret, Become, Take, Turn, Opened, Done, WipeInbox,
        SwitchKeys, Moved, Tell, Unanswered, Refused, Nobody, NeedsCode, NeedsApproval, MustWait,
        WrongPassword, Unreadable, NotListed, BadWords, NeedsPassword, SameWords, WrongAccount, SaveRecovery, PauseSharing, MoveOwner,
    }
}

/// Text that goes back to the device and is never printed.
#[derive(Clone, PartialEq, Default)]
pub struct Private(pub(super) Zeroizing<String>);

impl std::fmt::Debug for Private {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("…")
    }
}
impl Shaped for Private {
    fn shape(book: &mut Book) -> Shape {
        String::shape(book)
    }
}
impl Put for Private {
    fn put(&self, out: &mut Out) {
        self.0.put(out);
    }
}
impl<'a> Take<'a> for Private {
    fn take(from: &mut In<'a>) -> Option<Self> {
        Some(Self(String::take(from)?.into()))
    }
}

wire! {
    pub struct EntryDevice {
        pub by: String,
        pub name: String,
        pub platform: String,
        pub hub: String,
        pub computer: bool,
    }
    /// The phone verification or approval requested alongside a password.
    pub struct EntryVerification {
        pub code: Option<String>,
        pub number: Option<String>,
        pub approve: bool,
        pub text: bool,
    }
    /// The opened copy and its optional sealed form and password key.
    pub struct EntryBackup {
        pub backup: Private,
        pub sealed: Option<String>,
        pub key: Option<Private>,
    }
    /// What this install was doing before it joins the account.
    pub struct EntryPrevious {
        pub paired: bool,
        pub friends: bool,
        pub moved: bool,
    }
    pub struct EntryRenewal {
        pub password: bool,
        pub lists: bool,
    }
    /// The order in a batch matters. Ask, stretch and wait are answered before the next batch.
    pub struct EntryStep {
        pub act: EntryAct,
        pub name: String,
        pub value: Private,
        pub key: Option<Private>,
        pub sealed: Option<String>,
        pub number: Option<i64>,
        pub yes: bool,
    }
    pub struct RecoveryHere {
        pub address: String,
        pub device: String,
        pub id: String,
    }
    /// The host sees only the data needed for the remaining effects, never the recovery record as a map.
    pub struct RecoveryDelivery {
        pub statement: MoveIs,
        pub identity: Private,
        pub actions: Vec<RecoveryAction>,
        pub friends: Vec<String>,
        pub circles: Vec<String>,
        pub computers: bool,
        pub drive: Private,
    }
    pub struct RecoveryTold {
        pub names: Vec<String>,
        pub told: i64,
        pub total: i64,
    }
    pub struct AccountWords {
        pub words: Private,
        pub address: String,
    }
}

impl EntryDevice {
    pub(super) fn me(self) -> Me {
        Me { by: self.by, name: self.name, platform: self.platform, hub: self.hub }
    }
    fn here(self) -> Here {
        Here { keeps_words: self.platform != "web", is_computer: self.computer && self.platform != "web", me: self.me(), ..Here::default() }
    }
}
impl RecoveryHere {
    fn now(&self) -> Now<'_> {
        Now { address: &self.address, device: &self.device, id: &self.id }
    }
}

impl EntryStep {
    fn new(act: EntryAct) -> Self {
        Self { act, name: String::new(), value: Private::default(), key: None, sealed: None, number: None, yes: false }
    }
    fn with(act: EntryAct, value: impl Into<Zeroizing<String>>) -> Self {
        Self { value: Private(value.into()), ..Self::new(act) }
    }
    fn only(act: EntryAct) -> Vec<Self> {
        vec![Self::new(act)]
    }
    fn opened(opened: Opened) -> Self {
        Self {
            name: opened.backup.words().keys().address().to_owned(),
            key: opened.password.map(|key| Private(key.text())),
            sealed: opened.sealed,
            ..Self::with(EntryAct::Opened, opened.backup.json().secret())
        }
    }
    fn no(why: Why) -> Self {
        use EntryAct::*;
        match why {
            Why::Unanswered => Self::new(Unanswered),
            Why::Refused(words) => Self::with(Refused, words),
            Why::Nobody => Self::new(Nobody),
            Why::NeedsCode { approves, sent } => Self { yes: approves, number: Some(i64::from(sent)), ..Self::new(NeedsCode) },
            Why::NeedsApproval { request, code, online } => Self { name: request, number: online, ..Self::with(NeedsApproval, code) },
            Why::MustWait(until) => Self { number: Some(until), ..Self::new(MustWait) },
            Why::WrongPassword => Self::new(WrongPassword),
            Why::Unreadable => Self::new(Unreadable),
            Why::NotListed => Self::new(NotListed),
        }
    }
    fn steps(batch: Vec<Do>, now: i64) -> Vec<Self> {
        let mut steps = Vec::with_capacity(batch.len());
        for step in batch {
            if matches!(&step, Do::Take(_) | Do::Turn { moved: true, .. }) {
                steps.push(Self::new(EntryAct::PauseSharing));
            }
            steps.push(Self::step(step, now));
        }
        steps
    }
    fn step(step: Do, now: i64) -> Self {
        use EntryAct::*;
        match step {
            Do::Ask(ask) => Self::with(Ask, ask.secret()),
            Do::Stretch(key) => Self::with(Stretch, key.settings_text()),
            Do::Wait(at) => Self { number: Some(at.saturating_sub(now)), ..Self::new(Wait) },
            Do::WipeInbox => Self::new(WipeInbox),
            Do::Choose(name, value) => Self { name: name.into(), ..Self::with(Choose, value) },
            Do::Keep(afresh::KEPT, value) => Self::with(SaveRecovery, value),
            Do::Keep(name, value) => Self { name: name.into(), ..Self::with(Secret, value) },
            Do::Become(identity) => Self::with(Become, hex(&identity)),
            Do::Take(_) => Self::new(Take),
            Do::Turn { to, moved } => Self { name: to, ..Self::new(if moved { MoveOwner } else { Turn }) },
            Do::Opened(it) => Self::opened(*it),
            Do::Done { again } => Self { yes: again, ..Self::new(Done) },
            Do::Not(why) => Self::no(why),
        }
    }
}

pub(super) enum Entry {
    Sign(SignIn),
    Join(Joining),
    Resume(Resuming),
    Renew(Renewal, bool),
    Over(Afresh, RecoveryHere),
}

fn give(core: &mut Core, work: u32, entry: Entry, steps: Vec<Do>) -> Vec<EntryStep> {
    if steps.iter().any(|it| matches!(it, Do::Ask(_) | Do::Wait(_) | Do::Stretch(_))) {
        core.account.entries.insert(work, entry);
    }
    EntryStep::steps(steps, core.now)
}

fn join(core: &mut Core, work: u32, mut joining: Joining) -> Vec<EntryStep> {
    let steps = joining.todo();
    give(core, work, Entry::Join(joining), steps)
}

fn carried(text: &str) -> Option<Carried> {
    let it = Zeroizing::new(Json::read(text)?);
    let one = |key| it.get(key).cloned().unwrap_or_else(|| Json::List(vec![])).into();
    Some(Carried {
        username: it.get_text("u").unwrap_or_default(),
        name: it.get_text("n").unwrap_or_default().into(),
        bio: it.get_text("b").unwrap_or_default().into(),
        lists_key: it.get_text("k").unwrap_or_default().into(),
        friends: one("f"),
        circles: one("c"),
    })
}

fn over(core: &mut Core, work: u32, mut it: Afresh, here: RecoveryHere) -> Vec<EntryStep> {
    let mut out = vec![];
    for step in it.todo() {
        match step {
            afresh::Do::Keep(value) => out.push(Do::Keep(afresh::KEPT, value)),
            afresh::Do::Ask(ask) => out.push(Do::Ask(ask)),
            afresh::Do::Step(step) => out.push(step),
            afresh::Do::Switch => {
                let mut steps: Vec<_> = EntryStep::steps(out, core.now);
                steps.push(EntryStep::new(EntryAct::SwitchKeys));
                core.account.entries.insert(work, Entry::Over(it, here));
                return steps;
            }
            afresh::Do::Moved(moved) => {
                let mut steps: Vec<_> = EntryStep::steps(out, core.now);
                steps.push(EntryStep::with(EntryAct::Moved, moved.to_json().to_string()));
                if let Some([old, new]) = it.files() {
                    steps.push(EntryStep { key: Some(Private(hex(&new).into())), ..EntryStep::with(EntryAct::Tell, hex(&old)) });
                    core.account.entries.insert(work, Entry::Over(it, here));
                }
                return steps;
            }
            afresh::Do::Tell => {}
        }
    }
    give(core, work, Entry::Over(it, here), out)
}

calls! {
    now {
        /// Check again when a key store write finishes. Signing out in the meantime must erase its result.
        pub fn recovery_save(since: u32, left: u32, empty: bool, written: bool) -> RecoverySave {
            if written && (empty || since == left) {
                RecoverySave::Done
            } else if since != left || empty {
                RecoverySave::Clear
            } else {
                RecoverySave::Keep
            }
        }

        /// Twelve new words to confirm, and the address they make.
        pub fn account_draft() -> AccountWords {
            let words = Words::new();
            AccountWords { words: Private(words.text().to_owned().into()), address: words.keys().address().to_owned() }
        }
        /// A page upgraded from a build that stored recovery words. Save the one replacement key first.
        pub fn account_browser_upgrade(kept: Option<&str>, password_key: bool) -> Vec<EntryStep> {
            use super::entry::{PASSWORD, WORDS, browser_key};
            let mut steps = vec![];
            if let Some(words) = kept.and_then(super::install::stored_words) {
                steps.push(EntryStep::step(browser_key(&words.keys()), 0));
            } else if !password_key {
                return steps;
            }
            steps.extend([WORDS, PASSWORD].map(|name| EntryStep::step(Do::Keep(name, Zeroizing::default()), 0)));
            steps
        }
        pub fn account_address(words: &str) -> Option<String> {
            Some(Words::read(words)?.keys().address().to_owned())
        }
        pub fn account_holds(profile: &str) -> String {
            carried(profile).map(|it| it.holds()).unwrap_or_default()
        }
        pub fn account_take_due(last: i64, now: i64) -> bool {
            now.saturating_sub(last) >= 10 * MINUTE
        }
        pub fn account_renew_due(last: &str, now: i64) -> bool {
            day(now) != last
        }
    }
    aside {
        /// A password key, for a new copy or with the settings the sign-in asked for.
        pub fn account_stretch(password: &str, settings: Option<&str>) -> Option<Private> {
            let stretch = match settings {
                Some(text) => Stretch::read(&Json::read(text)?)?,
                None => Stretch::new(),
            };
            Some(Private(stretch.work(password).text()))
        }
        /// Opens the locally kept copy, for example to show the words.
        pub fn account_unlock(password: &str, copy: &str, address: &str) -> Option<EntryStep> {
            let key = Stretch::read(&Json::read(copy)?)?.work(password);
            let backup = Backup::open_with_password(copy, &key, address)?;
            Some(EntryStep::opened(Opened { backup, sealed: None, password: Some(key) }))
        }
        pub fn account_relay_copy(words: &str, address: &str, reply: &str) -> Option<Private> {
            account_kept_copy(words, address, Json::read(reply)?.get_str("blob")?)
        }
        pub fn account_kept_copy(words: &str, address: &str, copy: &str) -> Option<Private> {
            let keys = Words::read(words)?.keys();
            if keys.address() != address { return None; }
            Some(Private(Backup::open_with_words(copy, &keys)?.json().secret()))
        }
    }
    turn {
        pub fn account_make(core: &mut Core, work: u32, device: EntryDevice, words: &str, identity: Option<&[u8]>, profile: &str, key: &str) -> Vec<EntryStep> {
            let Some(words) = Words::read(words) else { return EntryStep::only(EntryAct::BadWords) };
            let Some((with, key)) = carried(profile).zip(PasswordKey::read(key)) else { return EntryStep::only(EntryAct::Unreadable) };
            if identity.is_some_and(|it| !key_fits(it)) { return EntryStep::only(EntryAct::Unreadable); }
            join(core, work, Joining::make(&words, identity, with, key, device.here(), core.now))
        }

        pub fn account_password(core: &mut Core, work: u32, device: EntryDevice, username: &str, verification: EntryVerification) -> Vec<EntryStep> {
            let EntryVerification { code, number, approve, text } = verification;
            let given = Given { username: username.into(), code, number, approve, text };
            let (it, step) = SignIn::with_password(given, device.me());
            give(core, work, Entry::Sign(it), vec![step])
        }
        pub fn account_words(core: &mut Core, work: u32, device: EntryDevice, words: &str) -> Vec<EntryStep> {
            let Some(words) = Words::read(words) else { return EntryStep::only(EntryAct::BadWords) };
            let (it, step) = SignIn::with_words(words, device.me(), core.now);
            give(core, work, Entry::Sign(it), vec![step])
        }
        pub fn account_join(core: &mut Core, work: u32, device: EntryDevice, copy: EntryBackup, was: Option<&[u8]>, previous: EntryPrevious) -> Vec<EntryStep> {
            let EntryBackup { backup, sealed, key } = copy;
            let EntryPrevious { paired, friends, moved } = previous;
            let Some(backup) = Backup::read(&backup.0) else { return EntryStep::only(EntryAct::Unreadable) };
            let was = was.filter(|it| !paired && !friends && key_fits(it)).map(|it| it.to_vec().into());
            let here = Here { was, moved, ..device.here() };
            let opened = Opened { backup, sealed, password: key.and_then(|k| PasswordKey::read(&k.0)) };
            let Some(it) = Joining::finish(opened, None, here, core.now) else { return EntryStep::only(EntryAct::NeedsPassword) };
            join(core, work, it)
        }
        pub fn account_resume(core: &mut Core, work: u32, words: &str, device: &str, identity: &[u8], by: &str) -> Vec<EntryStep> {
            let Some(words) = Words::read(words) else { return vec![] };
            let (it, step) = Resuming::new(&words, device, identity.to_vec().into(), by);
            give(core, work, Entry::Resume(it), vec![step])
        }
        /// Seals this device's profile under a new password, or joins it with the relay's copy.
        pub fn account_renew(core: &mut Core, work: u32, device: EntryDevice, address: &str, backup: &str, key: &str, renewal: EntryRenewal) -> Vec<EntryStep> {
            let EntryRenewal { password, lists } = renewal;
            let Some((backup, key)) = Backup::read(backup).zip(PasswordKey::read(key)) else { return EntryStep::only(EntryAct::Unreadable) };
            if backup.words().keys().address() != address { return EntryStep::only(EntryAct::WrongAccount); }
            let (it, step) = if password { Renewal::with_password(backup, key, &device.by, device.platform != "web", core.now) }
                else { Renewal::again(backup, key, &device.by, core.now) };
            give(core, work, Entry::Renew(it, lists), vec![step])
        }
        /// The reply to a relay question. No answer is different from a refusal.
        pub fn entry_heard(core: &mut Core, work: u32, answer: Option<&str>) -> Vec<EntryStep> {
            let answer = answer.and_then(Json::read);
            let Some(mut it) = core.account.entries.remove(&work) else { return EntryStep::only(EntryAct::Unreadable) };
            let now = core.now;
            let steps = match &mut it {
                Entry::Sign(sign) => vec![sign.heard(answer.as_ref(), now)],
                Entry::Join(joining) => { joining.heard(answer.as_ref(), now); joining.todo() }
                Entry::Resume(resume) => resume.heard(answer.as_ref(), now),
                Entry::Renew(renew, lists) => renew.heard(answer.as_ref(), *lists, |line, value| match line {
                    Line::Friend => core.people.takes_back(value),
                    Line::Circle => value.get_str("s").is_some_and(|seed| !core.circles.left_since(seed, 0)),
                }, now),
                Entry::Over(_, _) => {
                    let Entry::Over(mut it, here) = it else { unreachable!() };
                    it.heard(answer.as_ref(), here.now(), now);
                    return over(core, work, it, here);
                }
            };
            give(core, work, it, steps)
        }
        pub fn entry_stretched(core: &mut Core, work: u32, key: &str) -> Vec<EntryStep> {
            let Some((Entry::Sign(mut it), key)) = core.account.entries.remove(&work).zip(PasswordKey::read(key)) else { return EntryStep::only(EntryAct::Unreadable) };
            let step = it.stretched(key);
            give(core, work, Entry::Sign(it), vec![step])
        }
        pub fn entry_awake(core: &mut Core, work: u32) -> Vec<EntryStep> {
            let Some(Entry::Join(mut it)) = core.account.entries.remove(&work) else { return EntryStep::only(EntryAct::Unreadable) };
            it.tick(core.now);
            join(core, work, it)
        }
        /// Abandons an unfinished operation, including its keys.
        pub fn entry_cancel(core: &mut Core, work: u32) { core.account.entries.remove(&work); }

        pub fn recovery_make(core: &mut Core, work: u32, here: RecoveryHere, identity: &[u8], words: &str, next: &str, key: &str) -> Vec<EntryStep> {
            let Some(((words, next), key)) = Words::read(words).zip(Words::read(next)).zip(PasswordKey::read(key)) else { return EntryStep::only(EntryAct::Unreadable) };
            let from = Left { words: &words, identity, address: &here.address, device: &here.device };
            match Afresh::begin(from, &next, &key, core.now) {
                Ok(it) => over(core, work, it, here),
                Err(afresh::Not::SameWords) => EntryStep::only(EntryAct::SameWords),
                Err(afresh::Not::Unreadable) => EntryStep::only(EntryAct::Unreadable),
            }
        }
        pub fn recovery_continue(core: &mut Core, work: u32, here: RecoveryHere, kept: &str, start: bool) -> Vec<EntryStep> {
            let mut it = Afresh::open(kept, here.now(), core.now);
            if !start { it.tick(here.now(), core.now); }
            over(core, work, it, here)
        }
        pub fn recovery_switch(core: &mut Core, work: u32, device: EntryDevice, profile: &str) -> Vec<EntryStep> {
            let Some((Entry::Over(mut it, here), with)) = core.account.entries.remove(&work).zip(carried(profile)) else { return EntryStep::only(EntryAct::Unreadable) };
            it.switch(with, device.here(), &here.device, core.now);
            over(core, work, it, here)
        }
        /// A turn that cannot reach friends and circles yet waits for the next run of the account.
        pub fn recovery_delivery(core: &mut Core, work: u32, ready: bool) -> Option<RecoveryDelivery> {
            let Entry::Over(it, here) = core.account.entries.get(&work)? else { return None };
            let plan = if ready { it.delivery(&here.id) } else { None };
            if plan.is_none() {
                core.account.entries.remove(&work);
            }
            plan
        }

        pub fn recovery_told(core: &mut Core, work: u32, friends: RecoveryTold, circles: RecoveryTold, computers: bool, files: &str, copied: bool) -> Vec<EntryStep> {
            let Some(Entry::Over(mut it, here)) = core.account.entries.remove(&work) else { return EntryStep::only(EntryAct::Unreadable) };
            let counts = |t: RecoveryTold| (t.names, t.told, t.total);
            it.report(counts(friends), counts(circles), computers, (super::outside::object(files), copied), core.now);
            over(core, work, it, here)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::running::tests::Device;

    fn device() -> EntryDevice {
        EntryDevice { by: "phone".into(), platform: "ios".into(), name: "Phone".into(), hub: String::new(), computer: false }
    }

    // Captured from Recovery._read, _save and _tell with controlled platform effects before the switch.
    fn recovery_recording() -> Json {
        Json::read(include_str!("../../vectors/recovery_host_v1.json")).unwrap()
    }

    #[test]
    fn secure_recovery_reads_and_interrupted_writes_match_the_dart_host() {
        use crate::account::testing::{list, text};
        let rows = recovery_recording();
        for row in list(rows.get("reads").unwrap()) {
            let [kept, accepted, previous] = list(row) else { panic!() };
            let status = afresh::status(kept.str().unwrap_or_default());
            assert_eq!(Some(status.is_some()), accepted.bool());
            assert_eq!(status.and_then(|it| it.previous).as_deref(), previous.str());
        }
        for row in list(rows.get("writes").unwrap()) {
            let [requested, interrupted, writes, after] = list(row) else { panic!() };
            let mut left = u32::from(text(interrupted) == "before");
            let mut value = text(requested);
            let mut sent = vec![];
            loop {
                match recovery_save(0, left, value.is_empty(), !sent.is_empty()) {
                    RecoverySave::Keep => {}
                    RecoverySave::Clear => value = "",
                    RecoverySave::Done => break,
                }
                sent.push(value);
                assert!(sent.len() <= 2);
                if text(interrupted) == "during" {
                    left += 1;
                }
            }
            assert_eq!(Json::from(sent), *writes);
            assert_eq!(Json::read(value).unwrap_or(Json::Null), *after);
        }
    }

    #[test]
    fn recovery_round_replays_exactly_what_the_host_was_asked_to_do() {
        use crate::account::testing::{list, read};
        use crate::json;
        let afresh = read(include_str!("../../vectors/account_afresh_v1.json"));
        let made = read(list(afresh.get("runs").unwrap())[0].get_str("made").unwrap());
        for row in list(recovery_recording().get("tells").unwrap()) {
            let [ready, extra, expected] = list(row) else { panic!() };
            let mut kept = made.clone().into_map();
            kept.set("step", "switched");
            kept.set("acct", "ok");
            for (name, value) in extra.members() {
                kept.set(name, value.clone());
            }
            let here = RecoveryHere {
                address: made.get_str("na").unwrap().into(),
                device: "device".into(),
                id: made.get("mv").unwrap().get_str("n").unwrap().into(),
            };
            let it = Afresh::open(&Json::from(kept).to_string(), here.now(), 0);
            let mut core = Core::default();
            core.account.entries.insert(2, Entry::Over(it, here));
            let mut events = vec![Json::from("ready")];
            if let Some(plan) = recovery_delivery(&mut core, 2, ready.bool().unwrap()) {
                assert_eq!(Some(plan.statement.to.as_str()), made.get("mv").unwrap().get_str("n"));
                assert!(plan.identity.0.as_str() == made.get_str("oi").unwrap());
                let (mut friends, mut circles, mut computers) = (plan.friends, plan.circles, plan.computers);
                let mut drive = read(&plan.drive.0).into_map();
                for action in plan.actions {
                    match action {
                        RecoveryAction::TellFriends => {
                            events.push(json!(["friends", friends.clone()]));
                            friends.push("Maya".into());
                        }
                        RecoveryAction::TellCircles => {
                            events.push(json!(["circles", circles.clone()]));
                            if !circles.iter().any(|s| s == "c") {
                                circles.push("c".into());
                            }
                        }
                        RecoveryAction::ForgetComputers => {
                            events.push(Json::from("computers"));
                            computers = true;
                        }
                        RecoveryAction::CopyDrive => {
                            events.push(json!(["drive", Json::from(drive.clone()).to_string()]));
                            drive.set("copied", 3i64);
                        }
                    }
                }
                let files = Json::from(drive).to_string();
                let (a, b) = (friends.len() as i64, circles.len() as i64);
                events.push(json!(["report", friends.clone(), a, 4i64, circles.clone(), b, 3i64, computers, files.as_str(), true]));
                let friends = RecoveryTold { names: friends, told: a, total: 4 };
                let circles = RecoveryTold { names: circles, told: b, total: 3 };
                let steps = recovery_told(&mut core, 2, friends, circles, computers, &files, true);
                assert_eq!(steps[0].act, EntryAct::SaveRecovery);
                let saved = read(&steps[0].value.0);
                assert_eq!(saved.get("drive"), Some(&read(&files)));
                assert_eq!(saved.get("friendsOf").and_then(Json::int), Some(4));
            } else {
                events.push(Json::from("cancel"));
            }
            assert!(!core.account.entries.contains_key(&2));
            assert_eq!(Json::from(events), *expected);
        }
    }

    #[test]
    fn sharing_pauses_before_a_move_but_not_before_an_ordinary_turn() {
        let batch = vec![Do::Turn { to: "one".into(), moved: false }, Do::Turn { to: "two".into(), moved: true }];
        let acts: Vec<_> = EntryStep::steps(batch, 0).into_iter().map(|s| s.act).collect();
        assert_eq!(acts, [EntryAct::Turn, EntryAct::PauseSharing, EntryAct::MoveOwner]);
    }

    #[test]
    fn only_the_number_is_written_before_listing() {
        let mut runner = Device::new([]);
        let words = Words::new();
        let key = Stretch::new().work_quickly().text();
        let steps = runner.turn(|core| account_make(core, 1, device(), words.text(), None, "{}", &key));
        assert_eq!(steps[0].act, EntryAct::Ask);
        let steps = runner.turn(|core| entry_heard(core, 1, Some("{}")));
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].name, super::super::entry::DEVICE);
        assert_eq!(steps[1].act, EntryAct::Ask);
        let steps = runner.turn(|core| entry_heard(core, 1, None));
        assert_eq!(steps[0].act, EntryAct::Wait);
        let steps = runner.turn(|core| entry_awake(core, 1));
        assert_eq!(steps[0].act, EntryAct::Ask);
        let steps = runner.turn(|core| entry_heard(core, 1, Some("{}")));
        assert_eq!(steps[0].name, super::super::entry::WORDS);
        assert_eq!(steps.last().unwrap().act, EntryAct::Done);
        assert!(runner.core.account.entries.is_empty());
    }

    #[test]
    fn the_backup_record_reads_the_previous_three_fields_in_order() {
        for key in [None, Some("private-key")] {
            let mut fields = Out::default();
            "private-backup".put(&mut fields);
            Some("sealed").put(&mut fields);
            key.put(&mut fields);
            let mut input = In::new(&fields.0);
            let copy = EntryBackup::take(&mut input).unwrap();
            assert!(input.finished());
            assert_eq!(copy.backup.0.as_str(), "private-backup");
            assert_eq!(copy.sealed.as_deref(), Some("sealed"));
            assert_eq!(copy.key.as_ref().map(|k| k.0.as_str()), key);
            assert!(!format!("{copy:?}").contains("private-"));
        }
    }

    #[test]
    fn replies_are_for_one_sign_in_only() {
        let mut runner = Device::new([]);
        for work in [1, 2] {
            let verification = EntryVerification { code: None, number: None, approve: false, text: false };
            runner.turn(|core| account_password(core, work, device(), "maya", verification));
        }
        runner.turn(|core| entry_cancel(core, 1));
        let answer = Some(r#"{"phone":true,"approve":true}"#);
        let first = runner.turn(|core| entry_heard(core, 1, answer));
        let second = runner.turn(|core| entry_heard(core, 2, answer));
        assert_eq!(first[0].act, EntryAct::Unreadable);
        assert_eq!(second[0].act, EntryAct::NeedsCode);
        assert!(second[0].yes);
        assert!(runner.core.account.entries.is_empty());
    }
}
