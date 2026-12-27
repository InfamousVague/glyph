//! A person's vault on this device while it is open: what is done to it, how it is kept, and what friends ask of it and it
//! of theirs.
//!
//! It is kept in two files that take turns, each sealed under a key made for that one time, and in the system's key store
//! stands which of the two holds and its key. So a device that stops in the middle has the vault as it was or as it is
//! now, and what was once in it opens with nothing that is left. Whoever runs this holds the vault's lock file while it is
//! open, so that no other window opens it too.
//!
//! What is shared stays on the owner's device. A friend whose safety number the person compared asks for it each time,
//! while both have their vaults open, and it goes to them sealed for that asking alone. Nothing is said to anyone who may
//! not have it, nor why.
use super::items::{Act, Did, Grant, Handed, Items, is_id, is_on, new_id};
use crate::crypto::{BOUND, derive, new_key, p256::conversation_key, public_key, random, seal, unseal};
use crate::json;
use crate::json::Json;
use crate::text::base64;
use crate::time::MINUTE;
use std::collections::{BTreeSet, VecDeque};
use zeroize::Zeroizing;

/// The most bytes a vault's file has.
pub const MOST: usize = 8 << 20;
/// How much longer what is sealed is than what is in it.
const SEAL: usize = 28;
/// The kind of packet friends' vaults speak in.
pub const KIND: &str = "vault.v1";
/// How long an open vault that nobody touches stays open.
const IDLE: i64 = MINUTE;
/// How long a friend's device is waited for, and the furthest off a friend's own wait may end.
const PATIENCE: i64 = 15_000;
const MOST_PATIENCE: i64 = 30_000;
/// How often what a friend shares is asked for again while it is looked at.
const AGAIN: i64 = 10_000;
/// The most letters an answer is sealed in.
const MOST_SEALED: usize = 150_000;

/// What whoever runs this is to do.
pub enum Do {
    /// Write the file of a slot, whole or not at all, then keep the record under the vault's name in the key store, read it
    /// back, and say what came of it ([`Vault::saved`]). It is finished even where the vault is shut meanwhile.
    Save {
        slot: u8,
        sealed: Vec<u8>,
        record: Zeroizing<String>,
    },
    /// Delete the file of a slot.
    Delete(u8),
    Send {
        to: String,
        body: Json,
    },
    /// What came of an act, by the number it was given; the share it made is to be told to the friend now, and taken back
    /// where that fails.
    Done {
        number: u64,
        went: bool,
        made: Option<Grant>,
    },
    /// What a friend shares has come, or changed, or is being asked for again ([`Vault::shown`]).
    Shown,
    Shut(Why),
}

/// Why a vault was shut.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Why {
    /// The person did, or left it alone, or what they looked at ended.
    Left,
    /// What was changed could not be kept.
    NotKept,
    /// The friend didn't answer, or answered nothing that holds.
    NoAnswer,
    /// The friend changed the share while it was asked for.
    Changed,
}

/// What came of [`Do::Save`].
#[derive(Clone, Copy)]
pub struct Saved<'a> {
    /// Whether the file and the record were both taken.
    pub went: bool,
    /// What the key store has under the vault's name now; none at all where it can't be read.
    pub there: Option<Option<&'a str>>,
}

enum Job {
    Act(u64, Act),
    Give(Asking),
}

/// A friend who asks for a share.
struct Asking {
    friend: String,
    grant: String,
    number: String,
    key: Vec<u8>,
    until: i64,
}

struct Saving {
    slot: u8,
    record: Zeroizing<String>,
    /// What it was for; nothing any more where the vault was shut meanwhile.
    then: Option<Then>,
}

enum Then {
    Done(u64, Did),
    Give(Asking, Handed),
}

/// A friend's share that the person looks at.
struct Shown {
    friend: String,
    grant: String,
    handed: Option<Handed>,
    at: i64,
    /// The number of the asking that is out, the key made for its answer, and how long it is waited for.
    asked: Option<(String, Zeroizing<Vec<u8>>, i64)>,
}

pub struct Vault {
    account: String,
    items: Items,
    kept: Items,
    slot: u8,
    /// Nothing of it was ever kept.
    is_new: bool,
    shut: bool,
    /// The friends whose safety number the person compared, and who can be reached.
    friends: BTreeSet<String>,
    touched: i64,
    count: u64,
    jobs: VecDeque<Job>,
    saving: Option<Saving>,
    shown: Option<Shown>,
    out: Vec<Do>,
}

/// What a vault's record is kept under in the key store, and what its files are called, with `.0`, `.1` and `.lock` after
/// it.
pub fn name(account: &str) -> String {
    format!("vault1-{account}")
}

pub(super) fn outgoing_request(body: &Json) -> Option<&str> {
    if body.get_str("op")? != "get" {
        return None;
    }
    body.get_str("request")
}

/// Which of the two files a record says holds, and its key.
pub fn read_record(record: &str) -> Option<(u8, Zeroizing<Vec<u8>>)> {
    let (slot, key) = record.split_once('.')?;
    let slot = matches!(slot, "0" | "1").then(|| slot.parse().ok())??;
    Some((slot, Zeroizing::new(base64::decode(key)?))).filter(|(_, key)| key.len() == 32)
}

impl Vault {
    /// Opens it, once the person has shown it is them: with its record, and the file that names. Where there is no record
    /// there can be no file either, and `file` is then either of the two that is there all the same: a vault whose key is
    /// gone is not taken for an empty one.
    pub fn open(account: &str, record: Option<&str>, file: Option<&[u8]>, now: i64) -> Option<Self> {
        let (slot, items) = match record {
            Some(record) => {
                let (slot, key) = read_record(record)?;
                let sealed = file.filter(|it| it.len() <= MOST)?;
                (slot, Items::read(&Zeroizing::new(unseal(&derive(&key, &name(account)), BOUND, sealed)?))?)
            }
            None => (1, file.is_none().then(Items::none)?),
        };
        is_id(account).then(|| Self {
            account: account.into(),
            kept: items.clone(),
            items,
            slot,
            is_new: record.is_none(),
            shut: false,
            friends: BTreeSet::new(),
            touched: now,
            count: 0,
            jobs: VecDeque::new(),
            saving: None,
            shown: None,
            out: Vec::new(),
        })
    }

    pub fn todo(&mut self) -> Vec<Do> {
        std::mem::take(&mut self.out)
    }
    pub fn is_shut(&self) -> bool {
        self.shut
    }

    pub fn saving(&self) -> bool {
        self.saving.is_some()
    }

    pub fn kept(&self) -> &Items {
        &self.kept
    }
    pub fn items(&self) -> &Items {
        &self.items
    }
    /// What a friend shares, once it is here.
    pub fn shown(&self) -> Option<&Handed> {
        self.shown.as_ref()?.handed.as_ref()
    }

    /// Shuts it: the app was locked or left, or the person signed out.
    pub fn shut(&mut self, why: Why) {
        if self.shut {
            return;
        }
        self.kept = Items::none();
        (self.shut, self.items, self.shown) = (true, Items::none(), None);
        let under_way = self.saving.as_mut().and_then(|it| it.then.take());
        let under_way = under_way.and_then(|then| if let Then::Done(number, _) = then { Some(number) } else { None });
        let waiting = self.jobs.drain(..).filter_map(|job| if let Job::Act(number, _) = job { Some(number) } else { None });
        self.out.extend(under_way.into_iter().chain(waiting).map(|number| Do::Done { number, went: false, made: None }));
        self.out.push(Do::Shut(why));
    }

    pub fn touch(&mut self, now: i64) {
        self.touched = now;
    }

    /// Whom it speaks with from here on.
    pub fn speak_with(&mut self, friends: BTreeSet<String>) {
        self.friends = friends;
        if self.shown.as_ref().is_some_and(|it| !self.may(&it.friend)) {
            self.shut(Why::Left);
        }
    }

    fn may(&self, friend: &str) -> bool {
        !self.shut && friend != self.account && self.friends.contains(friend)
    }

    /// When to come back ([`Self::tick`]).
    pub fn wake(&self) -> Option<i64> {
        let shown = self.shown.as_ref();
        let asked = shown.and_then(|it| it.asked.as_ref()).map(|(.., until)| *until);
        let handed = shown.and_then(|it| Some((it, it.handed.as_ref()?)));
        let ends = handed.map(|(_, handed)| handed.expires).filter(|it| *it != 0);
        let again = handed.filter(|(it, handed)| !handed.once && it.asked.is_none()).map(|(it, _)| it.at + AGAIN);
        [Some(self.touched + IDLE), asked, ends, again].into_iter().flatten().min().filter(|_| !self.shut)
    }

    pub fn tick(&mut self, now: i64) {
        // A clock that was set back says nothing of how long it was left alone.
        let left = now < self.touched || now - self.touched >= IDLE;
        let Some(it) = self.shown.as_ref().filter(|_| !left && !self.shut) else {
            if left {
                self.shut(Why::Left);
            }
            return;
        };
        if it.handed.as_ref().is_some_and(|handed| !is_on(handed.expires, now)) {
            self.shut(Why::Left);
        } else if it.asked.as_ref().is_some_and(|(.., until)| *until <= now) {
            self.shut(Why::NoAnswer);
        } else if it.asked.is_none() && it.handed.as_ref().is_some_and(|handed| !handed.once && now - it.at >= AGAIN) {
            self.ask(now);
        }
    }

    /// Does this once what was begun before is kept, and says what came of it ([`Do::Done`]) under the number it gives.
    pub fn act(&mut self, act: Act, now: i64) -> u64 {
        self.count += 1;
        self.jobs.push_back(Job::Act(self.count, act));
        self.work(now);
        self.count
    }

    fn work(&mut self, now: i64) {
        while self.saving.is_none()
            && let Some(job) = self.jobs.pop_front()
        {
            match job {
                Job::Act(number, act) => {
                    let did = if self.shut { None } else { self.items.act(act, &self.account, now) };
                    match did {
                        Some(did) => self.save(Then::Done(number, did)),
                        None => self.out.push(Do::Done { number, went: false, made: None }),
                    }
                }
                Job::Give(asking) => _ = self.give(asking, now),
            }
        }
    }

    /// Has all of it kept in the slot that doesn't hold now, under a new key. What can't be shuts the vault, so that nothing
    /// is ever shown or handed out that isn't kept.
    fn save(&mut self, then: Then) {
        let (slot, key, text) = (1 - self.slot, Zeroizing::new(random::<32>()), self.items.text());
        let record = Zeroizing::new(format!("{slot}.{}", base64::encode(&key[..])));
        self.saving = Some(Saving { slot, record: record.clone(), then: Some(then) });
        if text.len() + SEAL > MOST {
            self.shut(Why::NotKept);
            self.saving = None;
            return;
        }
        let sealed = seal(&derive(&key[..], &name(&self.account)), BOUND, text.as_bytes());
        self.out.push(Do::Save { slot, sealed, record });
    }

    pub fn saved(&mut self, came: Saved, now: i64) {
        let Some(it) = &self.saving else { return };
        if !came.went || came.there != Some(Some(&it.record)) {
            // A first file whose key was not taken would be a vault that never opens. One whose key may be there stays.
            if self.is_new && !came.went && came.there == Some(None) {
                self.out.push(Do::Delete(it.slot));
            }
            self.shut(Why::NotKept);
            self.saving = None;
            return;
        }
        (self.slot, self.is_new) = (it.slot, false);
        let Some(then) = self.saving.take().and_then(|it| it.then) else { return };
        self.kept = self.items.clone();
        match then {
            Then::Done(number, Did { made, tell }) => {
                self.out.push(Do::Done { number, went: true, made });
                for it in tell.into_iter().filter(|it| self.may(&it.friend)).collect::<Vec<_>>() {
                    self.out.push(Do::Send { to: it.friend, body: json!({"op": "changed", "grant": it.id}) });
                }
            }
            Then::Give(asking, handed) => _ = self.hand(&asking, &handed, now),
        }
        self.work(now);
    }

    /// Looks at what a friend shares by the message they sent.
    pub fn look(&mut self, friend: &str, grant: &str, now: i64) -> bool {
        let may = self.may(friend) && is_id(grant) && self.shown.is_none();
        if may {
            self.shown = Some(Shown { friend: friend.into(), grant: grant.into(), handed: None, at: now, asked: None });
            self.ask(now);
        }
        may
    }

    fn ask(&mut self, now: i64) {
        let Some(it) = &mut self.shown else { return };
        let (number, own, until) = (new_id(), Zeroizing::new(new_key()), now + PATIENCE);
        let key = base64::encode(&public_key(&own).expect("a key's own"));
        let body = json!({"op": "get", "grant": &*it.grant, "request": &*number, "key": key, "until": until});
        self.out.push(Do::Send { to: it.friend.clone(), body });
        it.asked = Some((number, own, until));
    }

    /// Only the outstanding request can fail this wait. A send callback may
    /// arrive after a reply and a subsequent refresh for the same friend.
    pub fn unsent(&mut self, to: &str, request: &str) {
        if self.shown.as_ref().is_some_and(|it| it.friend == to && it.asked.as_ref().is_some_and(|(number, _, _)| number == request)) {
            self.shut(Why::NoAnswer);
        }
    }

    /// A packet of [`KIND`], from the one who sealed it. What doesn't hold is passed over in silence.
    pub fn heard(&mut self, from: &str, packet: &Json, now: i64) {
        if self.may(from) {
            self.hear(from, packet, now);
            self.work(now);
        }
    }

    fn hear(&mut self, from: &str, packet: &Json, now: i64) -> Option<()> {
        let id = |key| packet.get_str(key).filter(|it| is_id(it));
        let (op, grant) = (packet.get_str("op")?, id("grant")?);
        if op == "changed" {
            let it = self.shown.as_mut().filter(|it| it.friend == from && it.grant == grant)?;
            if it.asked.is_some() {
                self.shut(Why::Changed);
            } else {
                it.handed = None;
                self.out.push(Do::Shown);
                self.ask(now);
            }
            return None;
        }
        let number = id("request")?;
        let key = base64::decode(packet.get_str("key").filter(|it| it.len() == 44)?)?;
        match op {
            "reply" => {
                let it = self.shown.as_mut().filter(|it| it.friend == from && it.grant == grant)?;
                let (_, own, _) = it.asked.as_ref().filter(|(mine, _, until)| mine == number && *until > now)?;
                let sealed = base64::decode(packet.get_str("box").filter(|it| it.len() <= MOST_SEALED)?)?;
                let clear = Zeroizing::new(unseal(&shared(own, &key, [from, &self.account, grant, number])?, BOUND, &sealed)?);
                let handed = Handed::read(&Zeroizing::new(Json::read(std::str::from_utf8(&clear).ok()?)?))?;
                if !is_on(handed.expires, now) {
                    self.shut(Why::NoAnswer);
                    return None;
                }
                (it.handed, it.at, it.asked) = (Some(handed), now, None);
                self.out.push(Do::Shown);
            }
            "get" => {
                let until = packet.get("until")?.int()?;
                let asking = Asking { friend: from.into(), grant: grant.into(), number: number.into(), key, until };
                let is_answered = |it: &Asking| it.friend == from;
                let busy = self.jobs.iter().any(|it| matches!(it, Job::Give(it) if is_answered(it)))
                    || matches!(&self.saving, Some(Saving { then: Some(Then::Give(it, _)), .. }) if is_answered(it));
                let fits = until > now && until <= now + MOST_PATIENCE && self.granted(&asking, now).is_some();
                (fits && !busy).then(|| self.jobs.push_back(Job::Give(asking)))?;
            }
            _ => {}
        }
        None
    }

    fn granted(&self, asking: &Asking, now: i64) -> Option<Grant> {
        self.items.grants().find(|it| it.id == asking.grant && it.friend == asking.friend && it.holds(now))
    }

    /// A share for one time is taken back, and that kept, before anything of it leaves the device.
    fn give(&mut self, asking: Asking, now: i64) -> Option<()> {
        let grant = self.granted(&asking, now).filter(|_| self.may(&asking.friend) && asking.until > now)?;
        let handed = self.items.handed(&grant)?;
        if grant.once {
            self.items.act(Act::Revoke(grant.id), &self.account, now)?;
            self.save(Then::Give(asking, handed));
            return None;
        }
        self.hand(&asking, &handed, now)
    }

    fn hand(&mut self, asking: &Asking, handed: &Handed, now: i64) -> Option<()> {
        let still = self.may(&asking.friend) && asking.until > now && is_on(handed.expires, now);
        let own = still.then(|| Zeroizing::new(new_key()))?;
        let (grant, number) = (&*asking.grant, &*asking.number);
        let key = shared(&own, &asking.key, [&self.account, &asking.friend, grant, number])?;
        let sealed = base64::encode(&seal(&key, BOUND, handed.text().as_bytes()));
        let public = base64::encode(&public_key(&own)?);
        let body = json!({"op": "reply", "request": number, "grant": grant, "key": public, "box": sealed});
        self.out.push(Do::Send { to: asking.friend.clone(), body });
        None
    }
}

/// The key of one answer: from the two keys made for it, for the owner, the friend, the share and the asking's number.
fn shared(own: &[u8], theirs: &[u8], about: [&str; 4]) -> Option<Zeroizing<Vec<u8>>> {
    Some(derive(&Zeroizing::new(conversation_key(own, theirs)?), &format!("vault-v1/{}", about.join("/"))))
}
