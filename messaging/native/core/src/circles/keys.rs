//! The keys of a circle and of a blend, and the seals made with them.
//!
//! A circle starts out with the key its link gives everyone. Whenever someone is put out, and on a schedule, its owner or
//! an admin makes it a new one, an epoch: a header they sign says which it is, and the key itself goes to each member's
//! device in a box for its inbox ([`super::inboxes`]). From then on nothing is sealed under the keys before it, and what
//! still comes under them is taken for two minutes and no more. They are kept all the same, since what was sealed in their
//! day opens with nothing else.
//!
//! A blend's keys come with its host's own record. All of these are kept in the system's secret store by whoever runs the
//! core: the text is read from there and handed back whenever it changed.
pub(crate) mod updates;
use super::inboxes::{Inbox, SaidInbox};
use super::record::signed_by;
use crate::crypto::{BOUND, BoxTo, box_for, hkdf, hmac, kem_public, key_fits, name_of, new_key, public_key, random, seal, unbox, unseal, verify};
use crate::files::{hex, is_hex, unhex};
use crate::json;
use crate::json::{Json, Map};
use crate::text::base64;
use crate::time::{DAY, HOUR, MINUTE};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use zeroize::Zeroizing;

type Key = Zeroizing<[u8; 32]>;

/// How long after a device learned of a newer key it still takes what comes under those before it: what was on its way.
pub(super) const GRACE: i64 = 2 * MINUTE;
/// How often a device makes itself another inbox, and how long it keeps one put away for the boxes still to come to it.
const INBOX_EVERY: i64 = 7 * DAY;
const INBOX_KEPT: i64 = 38 * DAY;
/// How soon a device asks again for the same key.
const ASK_EVERY: i64 = 30_000;
/// The highest epoch there may be: a seal has 32 bits for it.
const LAST_EPOCH: i64 = 0xffff_0000;
/// The most headers kept of keys this device does not hold.
const MOST_UNHELD: usize = 100;
/// The most boxes in one message, and about the most bytes of them, so that it fits in what a relay passes on.
const MOST_BOXES: usize = 200;
const MOST_BOX_BYTES: usize = 50_000;
/// The most devices a key is boxed for with ML-KEM too: such a box is seven times as large, and the relay keeps them all.
const MOST_KEM_BOXES: usize = 2000;
/// The most boxes of one message that this device tries as its own.
const MOST_TRIED: usize = 8;
/// The most epochs of a blend whose keys are kept.
#[allow(dead_code)] // until the spaces ask it
const MOST_BLEND_EPOCHS: usize = 6;

/// What a seal is for. Each has a key apart, so that nothing said in one place can be passed off in another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Purpose {
    /// The circle's own room.
    Circle,
    Space,
    Files,
    /// What is told a page of the web by a member.
    WebMember,
    Call,
}

impl Purpose {
    fn name(self) -> &'static str {
        match self {
            Self::Circle => "circle",
            Self::Space => "space",
            Self::Files => "files",
            Self::WebMember => "web member",
            Self::Call => "call",
        }
    }
}

/// What a sealed packet opened to.
#[derive(Debug, Default, PartialEq)]
pub struct Opened {
    pub clear: Option<Vec<u8>>,
    /// It stayed shut, and names a key that is not held here: that one is to be asked for, and this tried again.
    pub unknown: bool,
    /// It opened under a key from before the newest, whose time is over: whoever was put out has that one too.
    pub stale: bool,
    /// It opened with the room's first key alone, which everyone who ever had the link has.
    pub plain: bool,
}

/// How packets are laid out: the mark, the epoch, the start of its key's commitment where the form has one, then the
/// seal, which is bound to all of those and to what it is for.
struct Form {
    mark: &'static [u8; 3],
    label: &'static str,
    tag: usize,
}
const CIRCLE: Form = Form { mark: b"GE1", label: "ghost-circle epoch v1", tag: 4 };
#[allow(dead_code)] // until the spaces ask it
const BLEND: Form = Form { mark: b"GB1", label: "ghost-blend v1", tag: 0 };

impl Form {
    fn seal(&self, base: &[u8], purpose: Purpose, epoch: u32, tag: &[u8], key: &Key, clear: &[u8]) -> Vec<u8> {
        let head = [self.mark, &epoch.to_be_bytes()[..], tag].concat();
        let sealed = seal(&self.key(base, purpose, epoch, key), &bound(&head, purpose), clear);
        [head, sealed].concat()
    }

    /// What `bytes` say and the epoch they were sealed in, 0 where that was with `base` alone. Of what stays shut, the
    /// epoch it names, where that one's key is not held.
    fn open<'a>(
        &self,
        base: &[u8],
        purpose: Purpose,
        bytes: &[u8],
        held: impl Fn(u32, &[u8]) -> Option<&'a Key>,
    ) -> Result<(u32, Vec<u8>), Option<u32>> {
        let mut lacked = None;
        // A nonce and a check beside at least one byte: anything shorter was not sealed so.
        if bytes.len() > 7 + self.tag + 28 && bytes.starts_with(self.mark) {
            let (head, sealed) = bytes.split_at(7 + self.tag);
            let epoch = u32::from_be_bytes([head[3], head[4], head[5], head[6]]);
            match held(epoch, &head[7..]) {
                Some(key) => {
                    if let Some(clear) = unseal(&self.key(base, purpose, epoch, key), &bound(head, purpose), sealed) {
                        return Ok((epoch, clear));
                    }
                }
                None => lacked = Some(epoch),
            }
        }
        // One seal in millions made with the base alone begins with the mark by chance.
        unseal(base, BOUND, bytes).map(|clear| (0, clear)).ok_or(lacked)
    }

    fn key(&self, base: &[u8], purpose: Purpose, epoch: u32, key: &Key) -> Zeroizing<Vec<u8>> {
        Zeroizing::new(hkdf(base, &key[..], format!("{}|{}|{epoch}", self.label, purpose.name()).as_bytes(), 32))
    }
}

fn bound(head: &[u8], purpose: Purpose) -> Vec<u8> {
    [head, b"|", purpose.name().as_bytes()].concat()
}

/// The header of a circle's key, as the owner or an admin signed it.
#[derive(Clone, Debug, PartialEq)]
pub struct Epoch {
    pub seed: String,
    pub number: u32,
    /// What only the key itself comes to: whoever takes a key from a box holds it against this.
    commit: String,
    /// Who signed it, and their key in hex.
    pub by: String,
    by_key: String,
    pub at: i64,
    /// The generation of the circle's list of admins it was signed under.
    admins: i64,
    signature: String,
}

impl Epoch {
    pub fn read(said: &Json) -> Option<Self> {
        let text = |name| said.get_str(name).map(str::to_owned);
        let int = |name: &str| said.get(name).and_then(Json::int);
        Some(Self {
            seed: text("s")?,
            number: int("e").and_then(epoch)?,
            commit: text("c").filter(|it| is_hex(it, 64))?,
            by: text("by")?,
            by_key: text("k")?,
            at: int("at")?,
            admins: int("gv").unwrap_or(0),
            signature: text("sig").filter(|it| it.len() == 128)?,
        })
    }

    /// Only what is signed goes into it, and the signature: anything else in one that came is anyone's to have put there.
    pub fn json(&self) -> Json {
        json!({
            "s": &*self.seed, "e": i64::from(self.number), "c": &*self.commit, "by": &*self.by, "k": &*self.by_key,
            "at": self.at, "sig": &*self.signature, "gv": self.admins,
        })
    }

    fn words(&self) -> String {
        let Self { seed, number, commit, by, by_key, at, admins, .. } = self;
        format!("ghost-circle epoch v2|{seed}|{number}|{commit}|{by}|{by_key}|{at}|{admins}")
    }

    /// Whether whom it names signed it, and is one of `admins`.
    pub fn trusted(&self, admins: &[String]) -> bool {
        admins.contains(&self.by) && signed_by(&self.by, &self.by_key, &self.words(), &self.signature)
    }

    /// The start of the commitment, by which a seal says which of two keys of one epoch it was made with.
    fn tag(&self) -> &str {
        self.commit.get(..8).unwrap_or_default()
    }

    /// What puts one before another: the later, and of two with one number the lower commitment, on every device.
    fn rank(&self) -> (u32, Reverse<&str>) {
        (self.number, Reverse(&self.commit))
    }

    /// What its key is kept under.
    fn name(&self) -> String {
        format!("{}:{}", self.number, self.tag())
    }

    /// What tells someone with an older key that there is this one: the header with no key.
    pub fn said(&self) -> Json {
        message("kb", self, vec![])
    }
}

/// `number` where an epoch may have it.
fn epoch(number: i64) -> Option<u32> {
    (1..=LAST_EPOCH).contains(&number).then_some(number as u32)
}

fn commit(seed: &str, epoch: u32, key: &Key) -> String {
    hex(&hmac(&key[..], format!("ghost-circle commit v1|{seed}|{epoch}").as_bytes()))
}

fn message(kind: &str, epoch: &Epoch, boxes: Vec<Json>) -> Json {
    json!({"t": kind, "h": epoch.json(), "x": boxes})
}

/// An epoch and its key, to be handed to others.
#[derive(Clone)]
pub struct EpochKey {
    pub epoch: Epoch,
    key: Key,
}

impl EpochKey {
    /// The key in a box for one device. None where its inbox is no key.
    fn boxed(&self, circle: &[u8], to: &Inbox, kem: bool) -> Option<Json> {
        let about = about(&self.epoch, &to.id, &to.device);
        let made = box_for(circle, &self.key[..], BoxTo { key: &to.key, kem: to.kem.as_deref().filter(|_| kem), about: &about })?;
        let mut boxed = Map(vec![("i".into(), to.id.clone().into()), ("d".into(), to.device.clone().into()), ("o".into(), hex(&made.once).into())]);
        if let Some(sent) = made.sent {
            boxed.set("c", base64::encode(&sent));
        }
        boxed.set("s", base64::encode(&made.sealed));
        Some(boxed.into())
    }
}

/// What a box is bound to: the one key and the one device it is for.
fn about(epoch: &Epoch, id: &str, device: &str) -> String {
    format!("{}|{}|{}|{id}|{device}", epoch.seed, epoch.number, epoch.commit)
}

/// The messages that hand a new key to each of `to`, the relay to keep them; `circle` is the key of the circle's room. It
/// needs nothing but what it is given, and for hundreds of devices is to be done aside.
pub fn hand_out(circle: &[u8], new: &EpochKey, to: &[Inbox]) -> Vec<Json> {
    let kem = to.len() <= MOST_KEM_BOXES;
    messages(&new.epoch, to.iter().filter_map(|to| new.boxed(circle, to, kem)))
}

/// The messages that hand each of `owed` ([`CircleKeys::owed`]) to a device that asked.
pub fn hand_on(circle: &[u8], owed: &[EpochKey], to: &Inbox) -> Vec<Json> {
    owed.iter().filter_map(|one| Some(message("kb", &one.epoch, vec![one.boxed(circle, to, true)?]))).collect()
}

/// The first of them says that the key changed, even where nobody is there to have it.
fn messages(epoch: &Epoch, boxes: impl Iterator<Item = Json>) -> Vec<Json> {
    let (mut all, mut some, mut bytes) = (vec![], vec![], 0);
    for one in boxes {
        let size = one.to_string().len() + 1;
        if !some.is_empty() && (some.len() >= MOST_BOXES || bytes + size > MOST_BOX_BYTES) {
            all.push(std::mem::take(&mut some));
            bytes = 0;
        }
        some.push(one);
        bytes += size;
    }
    all.push(some);
    all.into_iter().enumerate().map(|(i, boxes)| message(if i == 0 { "rk" } else { "kb" }, epoch, boxes)).collect()
}

/// How old a circle's key grows before the next, by how many devices have to be handed it.
pub fn renew_every(devices: usize) -> i64 {
    match devices {
        ..=1000 => 7 * DAY,
        1001..=10_000 => 14 * DAY,
        _ => 30 * DAY,
    }
}

/// How long this device leaves a key that is due to others: an hour for each of the owner and admins in the room (`here`)
/// who goes before `me`, and up to half an hour by its own name, so that one of them makes it and the rest hear of it.
pub fn turn(me: &str, device: &str, here: &[String]) -> i64 {
    let before = here.iter().filter(|id| id.as_str() < me).count() as i64;
    let mine = device.get(..4).and_then(|it| i64::from_str_radix(it, 16).ok()).unwrap_or(0);
    before * HOUR + mine % 30 * MINUTE
}

/// What has to be known of a circle to take or make a key of it.
pub struct Circle<'a> {
    pub seed: &'a str,
    /// The key its link gives, which its room is sealed with.
    pub key: &'a [u8],
    /// Its owner and its admins.
    pub admins: &'a [String],
    /// The generation of its list of admins.
    pub generation: i64,
}

/// Where a circle stands on this device.
#[derive(Default)]
struct Held {
    /// The headers that were believed as they came. They stay believed when who signed one is no admin any more: going
    /// back to the key before would be to one that someone put out has.
    epochs: Vec<Epoch>,
    keys: BTreeMap<String, Key>,
    /// The newest epoch the circle's own record names.
    hinted: u32,
    /// When a newer epoch was learned of than was known; not kept.
    learned: Option<i64>,
    /// When something was last said in it, and when that was last kept.
    said: Option<i64>,
    said_kept: i64,
    /// When this device's inbox was last said for the relay to keep.
    inbox_said: Option<i64>,
    /// When its newest key was last asked for, and which that was; not kept.
    asked: Option<(i64, u32)>,
    /// What a newer version of the app keeps of it.
    rest: Map,
}

impl Held {
    fn newest(&self) -> Option<&Epoch> {
        self.epochs.iter().max_by(|a, b| a.rank().cmp(&b.rank()))
    }
    fn current(&self) -> Option<(&Epoch, &Key)> {
        let held = self.epochs.iter().filter_map(|it| Some((it, self.keys.get(&it.name())?)));
        held.max_by(|(a, _), (b, _)| a.rank().cmp(&b.rank()))
    }
    fn known(&self) -> u32 {
        self.newest().map_or(0, |it| it.number).max(self.hinted)
    }
    fn split(&self) -> bool {
        self.newest().is_some_and(|new| self.epochs.iter().any(|it| it.number == new.number && it.commit != new.commit))
    }
    fn has(&self, epoch: &Epoch) -> bool {
        self.epochs.iter().any(|it| it.number == epoch.number && it.commit == epoch.commit)
    }

    /// Believes a header, and learns of it `now` where it is the newest. Whether it is one more: past the most there may
    /// be of those without a key, the one furthest behind is let go.
    fn add(&mut self, epoch: Epoch, now: i64) -> bool {
        if self.has(&epoch) {
            return false;
        }
        if epoch.number > self.known() {
            self.learned = Some(now);
        }
        self.epochs.push(epoch);
        let unheld = || self.epochs.iter().enumerate().filter(|(_, it)| !self.keys.contains_key(&it.name()));
        if unheld().count() > MOST_UNHELD
            && let Some((at, _)) = unheld().min_by(|(_, a), (_, b)| a.rank().cmp(&b.rank()))
        {
            let last = at + 1 == self.epochs.len();
            self.epochs.remove(at);
            return !last;
        }
        true
    }

    fn read(kept: &Map) -> Self {
        let mut rest = kept.clone();
        let (epochs, keys) = (rest.remove("h"), rest.remove("k"));
        let epochs = epochs.as_ref().and_then(Json::list).unwrap_or_default().iter().filter_map(Epoch::read).collect();
        let keys = keys.iter().flat_map(Json::members).filter_map(|(name, key)| Some((name.clone(), secret(key)?))).collect();
        Self { epochs, keys, rest, ..Self::default() }
    }
    fn json(&self) -> Json {
        let keys = self.keys.iter().map(|(name, key)| (name.clone(), hex(&key[..]).into())).collect();
        let mut kept = Map(vec![("h".into(), self.epochs.iter().map(Epoch::json).collect::<Vec<_>>().into()), ("k".into(), Map(keys).into())]);
        kept.0.extend(self.rest.0.iter().cloned());
        kept.into()
    }
}

/// A 32-byte key kept as hex.
fn secret(kept: &Json) -> Option<Key> {
    Some(Key::new(unhex(kept.str().filter(|it| is_hex(it, 64))?)?.try_into().ok()?))
}

/// An inbox of this device's own.
struct Own {
    key: Zeroizing<Vec<u8>>,
    /// The seed of the ML-KEM pair made with it.
    kem: Option<Zeroizing<Vec<u8>>>,
    /// When it was made; of one put away, when that was.
    at: i64,
}

impl Own {
    fn new(at: i64) -> Self {
        Self { key: new_key().into(), kem: Some(new_kem()), at }
    }
    fn read(key: Option<&Json>, kem: Option<&Json>, at: i64) -> Option<Self> {
        let bytes = |kept: Option<&Json>| kept.and_then(Json::str).and_then(unhex).map(Zeroizing::new);
        Some(Self { key: bytes(key).filter(|key| key_fits(key))?, kem: bytes(kem).filter(|kem| kem.len() == 64), at })
    }
    fn is_over(&self, now: i64) -> bool {
        now.saturating_sub(self.at) >= INBOX_KEPT
    }
}

fn new_kem() -> Zeroizing<Vec<u8>> {
    random::<64>().to_vec().into()
}

/// What came of a message with a key.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Taken {
    /// Something is known or held that was not: what waited for a key is to be tried again.
    pub news: bool,
    /// The key was in it.
    pub key: bool,
}

/// A new key of a circle that nobody has signed yet.
pub struct Draft(EpochKey);

impl Draft {
    /// What its maker signs.
    pub fn words(&self) -> String {
        self.0.epoch.words()
    }
}

/// The keys of the circles this device is in, and its own inboxes.
pub struct CircleKeys {
    /// The name of this device among those of its person.
    device: String,
    inbox: Own,
    old: Vec<Own>,
    circles: BTreeMap<String, Held>,
    /// The commitments of the keys made here, and those epochs this device changed the key again for; not kept.
    made: BTreeSet<String>,
    again: BTreeSet<(String, u32)>,
    /// What a newer version of the app keeps beside these.
    rest: Map,
    changed: bool,
}

impl CircleKeys {
    /// From the text they were kept as; empty for a first run, when this device goes by the name `device`. None where the
    /// text can't be read: whatever it is, it is not to be written over.
    pub fn read(kept: &str, device: &str, now: i64) -> Option<Self> {
        let mut kept = if kept.is_empty() { Map(vec![]) } else { Json::read(kept)?.map()?.clone() };
        let [name, key, kem, made, old, circles, inboxes, hints, said] =
            ["d", "i", "iq", "im", "io", "c", "ik", "kh", "ss"].map(|name| kept.remove(name));
        let inbox = Own::read(key.as_ref(), kem.as_ref(), made.as_ref().and_then(Json::int).unwrap_or(now));
        let mut keys = Self {
            device: name.as_ref().and_then(Json::str).filter(|it| is_hex(it, 32)).unwrap_or(device).into(),
            changed: inbox.is_none(),
            inbox: inbox.unwrap_or_else(|| Own::new(now)),
            old: vec![],
            circles: BTreeMap::new(),
            made: BTreeSet::new(),
            again: BTreeSet::new(),
            rest: kept,
        };
        if keys.inbox.kem.is_none() {
            keys.inbox.kem = Some(new_kem());
            keys.changed = true;
        }
        let old = old.as_ref().and_then(Json::list).unwrap_or_default().iter();
        keys.old = old.filter_map(|one| Own::read(one.get("s"), one.get("q"), one.get("r")?.int()?)).collect();
        keys.drop_old(now);
        for (seed, kept) in circles.iter().flat_map(Json::members) {
            if let Some(kept) = kept.map() {
                keys.circles.insert(seed.clone(), Held::read(kept));
            }
        }
        let ints = |of: Option<Json>| of.map(Json::into_map).unwrap_or_default().0.into_iter().filter_map(|(seed, it)| Some((seed, it.int()?)));
        for (seed, at) in ints(inboxes) {
            keys.held(&seed).inbox_said = Some(at);
        }
        for (seed, at) in ints(said) {
            let held = keys.held(&seed);
            (held.said, held.said_kept) = (Some(at), at);
        }
        for (seed, number) in ints(hints) {
            keys.held(&seed).hinted = epoch(number).unwrap_or(0);
        }
        Some(keys)
    }

    /// All of it as text, where it changed since this was last asked.
    pub fn changed(&mut self) -> Option<String> {
        if !std::mem::take(&mut self.changed) {
            return None;
        }
        let kem = |own: &Own| own.kem.as_ref().map(|kem| hex(kem)).unwrap_or_default();
        let old = |own: &Own| {
            let mut kept = Map(vec![("s".into(), hex(&own.key).into()), ("r".into(), own.at.into())]);
            if own.kem.is_some() {
                kept.set("q", kem(own));
            }
            kept
        };
        let each = |of: &dyn Fn(&Held) -> Option<Json>| Map(self.circles.iter().filter_map(|(seed, held)| Some((seed.clone(), of(held)?))).collect());
        let mut kept = json!({
            "d": &*self.device, "i": hex(&self.inbox.key), "iq": kem(&self.inbox), "im": self.inbox.at,
            "io": self.old.iter().map(old).collect::<Vec<_>>(),
            "c": each(&|held| (!held.epochs.is_empty() || !held.keys.is_empty() || !held.rest.0.is_empty()).then(|| held.json())),
            "ik": each(&|held| held.inbox_said.map(Json::Int)),
            "kh": each(&|held| (held.hinted > 0).then_some(Json::Int(held.hinted.into()))),
            "ss": each(&|held| held.said.map(Json::Int)),
        });
        if let Json::Map(kept) = &mut kept {
            kept.0.extend(self.rest.0.iter().cloned());
        }
        Some(kept.to_string())
    }

    pub fn device(&self) -> &str {
        &self.device
    }

    fn held(&mut self, seed: &str) -> &mut Held {
        self.circles.entry(seed.into()).or_default()
    }

    /// The newest epoch whose key is held; none before a circle's first, when everything goes by its link's own key.
    pub fn current(&self, seed: &str) -> Option<&Epoch> {
        Some(self.circles.get(seed)?.current()?.0)
    }

    /// The newest epoch heard of, its key held or not.
    pub fn newest(&self, seed: &str) -> Option<&Epoch> {
        self.circles.get(seed)?.newest()
    }

    /// The number of the newest epoch there is, as far as this device knows, by a header or by the circle's record.
    pub fn known(&self, seed: &str) -> u32 {
        self.circles.get(seed).map_or(0, Held::known)
    }

    /// Whether there is a newer key than this device holds. It is to ask for it, and seals nothing until it has it.
    pub fn lacking(&self, seed: &str) -> bool {
        self.known(seed) > self.current(seed).map_or(0, |it| it.number)
    }

    /// The circle's record says that its newest epoch is `number`. Whether that is news.
    pub fn hint(&mut self, seed: &str, number: i64, now: i64) -> bool {
        let known = self.known(seed);
        let Some(number) = epoch(number).filter(|it| *it > self.circles.get(seed).map_or(0, |held| held.hinted)) else { return false };
        let held = self.held(seed);
        held.hinted = number;
        if number > known {
            held.learned = Some(now);
        }
        self.changed = true;
        number > known
    }

    /// Whether this device is to change the key again. Two were made at once, and the one it made is not the one that
    /// stands: the devices it was handed to may lack the other. Once for each epoch, and never by the other's maker.
    pub fn should_change_again(&self, seed: &str) -> bool {
        let Some((held, new)) = self.circles.get(seed).and_then(|held| Some((held, held.newest()?))) else { return false };
        let lost = |it: &Epoch| it.number == new.number && it.commit != new.commit && self.made.contains(&it.commit);
        held.epochs.iter().any(lost) && !self.again.contains(&(seed.into(), new.number))
    }

    pub fn changing_again(&mut self, seed: &str) {
        if let Some(number) = self.newest(seed).map(|it| it.number) {
            self.again.insert((seed.into(), number));
        }
    }

    /// From when on the circle is due another key, `devices` being how many would be handed it and `wait` this device's
    /// [`turn`]. None while two keys are being settled, and where nothing was said under the newest one.
    pub fn renew_at(&self, seed: &str, devices: usize, wait: i64) -> Option<i64> {
        let held = self.circles.get(seed).filter(|held| !held.split())?;
        let said = held.said?;
        match held.newest() {
            None => Some(said.saturating_add(wait)),
            Some(new) => (said > new.at).then(|| new.at.saturating_add(renew_every(devices)).saturating_add(wait)),
        }
    }

    /// Something was said in one of the circle's spaces, from here or by someone else, just `now`. Kept once an hour.
    pub fn note_said(&mut self, seed: &str, now: i64) {
        let held = self.held(seed);
        held.said = Some(now);
        if now.saturating_sub(held.said_kept) > HOUR {
            held.said_kept = now;
            self.changed = true;
        }
    }

    /// A new key for a circle, once its words are signed by the person with the public key `by`. None where they may not
    /// change it.
    pub fn new_key(&self, circle: &Circle, by: &[u8], now: i64) -> Option<Draft> {
        let me = name_of(by).filter(|me| circle.admins.contains(me))?;
        let number = epoch(i64::from(self.known(circle.seed)) + 1)?;
        let key = Key::new(random());
        let epoch = Epoch {
            seed: circle.seed.into(),
            number,
            commit: commit(circle.seed, number, &key),
            by: me,
            by_key: hex(by),
            at: now,
            admins: circle.generation,
            signature: String::new(),
        };
        Some(Draft(EpochKey { epoch, key }))
    }

    /// Holds a new key that was signed, for it to be handed out ([`hand_out`]). None where the signature is not over its
    /// words.
    pub fn made(&mut self, draft: Draft, signature: &[u8], now: i64) -> Option<EpochKey> {
        let Draft(mut new) = draft;
        verify(&unhex(&new.epoch.by_key)?, new.epoch.words().as_bytes(), signature).then_some(())?;
        new.epoch.signature = hex(signature);
        let held = self.held(&new.epoch.seed);
        held.keys.insert(new.epoch.name(), new.key.clone());
        held.add(new.epoch.clone(), now);
        held.learned = Some(now);
        self.made.insert(new.epoch.commit.clone());
        self.changed = true;
        Some(new)
    }

    /// The keys someone is owed who holds those up to epoch `since`, oldest first, for them to read all that was said while
    /// they were away. Someone put out who came back is owed only those made `after` they did.
    pub fn owed(&self, seed: &str, since: i64, after: i64) -> Vec<EpochKey> {
        let Some(held) = self.circles.get(seed) else { return vec![] };
        let key = |epoch: &Epoch| Some(EpochKey { epoch: epoch.clone(), key: held.keys.get(&epoch.name())?.clone() });
        let mut owed: Vec<_> = held.epochs.iter().filter(|it| i64::from(it.number) > since && it.at > after).filter_map(key).collect();
        owed.sort_by_key(|it| it.epoch.number);
        owed
    }

    /// Takes a message that hands out a key (`rk`, `kb`), `me` being whom this device is of: the header where the owner or
    /// an admin signed it, and the key where there is a box for this device with the one that the header names.
    pub fn take(&mut self, circle: &Circle, me: &str, said: &Json, now: i64) -> Taken {
        let Some(epoch) = said.get("h").and_then(Epoch::read).filter(|it| it.seed == circle.seed) else { return Taken::default() };
        let name = epoch.name();
        let held = self.circles.get(circle.seed);
        let holds = held.is_some_and(|held| held.keys.contains_key(&name));
        let known = holds && held.is_some_and(|held| held.has(&epoch));
        if known || !epoch.trusted(circle.admins) {
            return Taken::default();
        }
        let key = if holds { None } else { self.unboxed(circle, me, &epoch, said, now) };
        let held = self.held(circle.seed);
        let mut taken = Taken { news: key.is_some(), key: key.is_some() };
        if let Some(key) = key {
            held.keys.insert(name, key);
        }
        taken.news |= held.add(epoch, now);
        self.changed |= taken.news;
        taken
    }

    /// The key in this device's box, sealed to the inbox it has or to one it had: whoever sealed it may not have heard of
    /// the new one.
    fn unboxed(&self, circle: &Circle, me: &str, epoch: &Epoch, said: &Json, now: i64) -> Option<Key> {
        let about = about(epoch, me, &self.device);
        let mine = |one: &&Json| one.get_str("i") == Some(me) && one.get_str("d") == Some(&self.device);
        said.get("x")?.list()?.iter().filter(mine).take(MOST_TRIED).find_map(|one| {
            let (once, sealed) = (unhex(one.get_str("o")?)?, base64::decode(one.get_str("s")?)?);
            let sent = match one.get_str("c") {
                Some(sent) => Some(base64::decode(sent)?),
                None => None,
            };
            let old = self.old.iter().rev().filter(|old| !old.is_over(now));
            std::iter::once(&self.inbox).chain(old).find_map(|own| {
                let kem = own.kem.as_ref().map(|kem| &kem[..]);
                let key = Zeroizing::new(unbox(circle.key, &about, &own.key, kem, &once, sent.as_deref(), &sealed)?);
                let key = Key::new(key[..].try_into().ok()?);
                (commit(circle.seed, epoch.number, &key) == epoch.commit).then_some(key)
            })
        })
    }

    /// Whether to ask for the circle's key `now`: not again within half a minute, unless a newer one is known of. It is
    /// taken that it is then asked.
    pub fn may_ask(&mut self, seed: &str, now: i64) -> bool {
        let known = self.known(seed);
        let asked = &mut self.held(seed).asked;
        if asked.is_some_and(|(at, then)| known <= then && (0..ASK_EVERY).contains(&now.saturating_sub(at))) {
            return false;
        }
        *asked = Some((now, known));
        true
    }

    /// Lets the key be asked for at once, as when the person has just paid for the circle.
    pub fn ask_again(&mut self, seed: &str) {
        self.held(seed).asked = None;
    }

    /// What asks the room for the key, with this device's `inbox` as it is said.
    pub fn asking(&self, seed: &str, inbox: Json) -> Json {
        json!({"t": "k?", "ke": i64::from(self.current(seed).map_or(0, |it| it.number)), "ik": inbox})
    }

    /// This device's inbox to be said in a circle's room by the person with the public key `by`, once its words are
    /// signed. `kem`: with its ML-KEM key, so that what is boxed for it is safe from a quantum computer too.
    pub fn inbox(&self, by: &[u8], kem: bool) -> Option<SaidInbox> {
        let kem = self.inbox.kem.as_ref().filter(|_| kem).map(|seed| kem_public(seed));
        SaidInbox::new(&self.device, by, public_key(&self.inbox.key)?, kem)
    }

    /// Whether the relay is to keep this device's inbox as it is said next: once a day, and when it is another.
    pub fn keep_inbox_now(&self, seed: &str, now: i64) -> bool {
        let said = self.circles.get(seed).and_then(|held| held.inbox_said);
        said.is_none_or(|at| at < self.inbox.at || now.saturating_sub(at) > DAY)
    }

    pub fn kept_inbox(&mut self, seed: &str, now: i64) {
        self.held(seed).inbox_said = Some(now);
        self.changed = true;
    }

    /// From when on this device is due another inbox.
    pub fn inbox_at(&self) -> i64 {
        self.inbox.at.saturating_add(INBOX_EVERY)
    }

    /// Makes another inbox where that is due, or where the one it has was made in what this device now takes for the
    /// future. Whether it did: the new one is then to be said in every circle's room.
    pub fn renew_inbox(&mut self, now: i64) -> bool {
        self.drop_old(now);
        if now < self.inbox_at() && self.inbox.at <= now.saturating_add(DAY) {
            return false;
        }
        let old = std::mem::replace(&mut self.inbox, Own::new(now));
        self.old.push(Own { at: now, ..old });
        self.changed = true;
        true
    }

    fn drop_old(&mut self, now: i64) {
        let had = self.old.len();
        self.old.retain(|old| !old.is_over(now));
        self.changed |= self.old.len() < had;
    }

    /// Forgets a circle the person left.
    pub fn forget(&mut self, seed: &str) {
        self.changed |= self.circles.remove(seed).is_some();
    }

    /// Forgets every circle, and has another inbox: the person signed out.
    pub fn wipe(&mut self, now: i64) {
        self.circles.clear();
        self.old.clear();
        self.inbox = Own::new(now);
        self.changed = true;
    }

    /// What the words of a circle are sealed and opened with.
    pub fn ring(&self, seed: &str) -> Ring {
        let Some(held) = self.circles.get(seed) else { return Ring::default() };
        let mut keys: Vec<_> = held.keys.iter().filter_map(|(name, key)| Some((Ring::name(name)?, key.clone()))).collect();
        // What is sealed goes under the first of them.
        let newest = held.current().and_then(|(epoch, _)| Ring::name(&epoch.name()));
        keys.sort_by_key(|(name, _)| Some(*name) != newest);
        Ring { known: held.known(), lacking: self.lacking(seed), learned: held.learned, keys }
    }
    pub fn seal(&self, seed: &str, base: &[u8], purpose: Purpose, clear: &[u8]) -> Option<Vec<u8>> {
        self.ring(seed).seal(base, purpose, clear)
    }
    pub fn open(&self, seed: &str, base: &[u8], purpose: Purpose, bytes: &[u8], now: i64) -> Opened {
        self.ring(seed).open(base, purpose, bytes, now)
    }
}

/// The keys of one circle, apart from all else that is known of them: whoever has them seals and opens what is said there.
#[derive(Default)]
pub struct Ring {
    known: u32,
    /// A newer one is known of than is held.
    lacking: bool,
    /// When a newer epoch was learned of than was known, where that was in this run.
    learned: Option<i64>,
    /// By their epoch and the start of its commitment, the one to seal with first.
    keys: Vec<((u32, [u8; 4]), Key)>,
}

impl Ring {
    fn name(kept: &str) -> Option<(u32, [u8; 4])> {
        let (number, tag) = kept.split_once(':')?;
        Some((number.parse().ok()?, unhex(tag)?.try_into().ok()?))
    }

    /// As bytes, for it to be handed to where it is used.
    pub fn write(&self) -> Vec<u8> {
        let mut all = [&self.known.to_be_bytes()[..], &[u8::from(self.lacking)], &self.learned.unwrap_or(i64::MIN).to_be_bytes()].concat();
        for ((number, tag), key) in &self.keys {
            all.extend([&number.to_be_bytes()[..], tag, &key[..]].concat());
        }
        all
    }
    pub fn read(all: &[u8]) -> Option<Self> {
        let (known, rest) = all.split_first_chunk::<4>()?;
        let (lacking, rest) = rest.split_first()?;
        let (learned, rest) = rest.split_first_chunk::<8>()?;
        let key = |one: &[u8]| {
            let (number, rest) = one.split_first_chunk::<4>()?;
            let (tag, key) = rest.split_first_chunk::<4>()?;
            Some(((u32::from_be_bytes(*number), *tag), Key::new(key.try_into().ok()?)))
        };
        Some(Self {
            known: u32::from_be_bytes(*known),
            lacking: *lacking == 1,
            learned: Some(i64::from_be_bytes(*learned)).filter(|at| *at != i64::MIN),
            keys: rest.chunks(40).map(key).collect::<Option<_>>()?,
        })
    }

    /// Whether what was sealed in an epoch, 0 for before the first, comes too late to be taken. After a restart there is
    /// no grace.
    pub fn stale(&self, epoch: u32, now: i64) -> bool {
        epoch < self.known && self.learned.is_none_or(|at| now.saturating_sub(at) > GRACE)
    }

    /// `clear` sealed under the newest key, from `base`, the key the circle's link gives for that room; with that alone
    /// before the circle's first. None while a newer one is known than is held: what is said waits for it, rather than be
    /// sealed under one that someone put out may have.
    pub fn seal(&self, base: &[u8], purpose: Purpose, clear: &[u8]) -> Option<Vec<u8>> {
        if self.lacking {
            return None;
        }
        Some(match self.keys.first() {
            Some(((number, tag), key)) => CIRCLE.seal(base, purpose, *number, tag, key, clear),
            None => seal(base, BOUND, clear),
        })
    }

    pub fn open(&self, base: &[u8], purpose: Purpose, bytes: &[u8], now: i64) -> Opened {
        let held = |epoch, tag: &[u8]| self.keys.iter().find(|(name, _)| name.0 == epoch && name.1 == tag).map(|(_, key)| key);
        match CIRCLE.open(base, purpose, bytes, held) {
            Ok((epoch, clear)) => Opened { clear: Some(clear), unknown: false, stale: self.stale(epoch, now), plain: epoch == 0 },
            Err(lacked) => Opened { unknown: lacked.is_some(), ..Opened::default() },
        }
    }
}

#[allow(dead_code)] // until the spaces ask it, as the next two
#[derive(Default)]
struct Blend {
    keys: BTreeMap<u32, Key>,
    /// When the newest of them came; not kept.
    newest_at: i64,
    /// Its key was replaced, and what this device said under the one before is still to be said again.
    settled: bool,
}

/// The keys of the blends: spaces that two circles share. The host makes them, and hands them on in its circle's record
/// and in a list it signs, never in a box.
#[allow(dead_code)]
#[derive(Default)]
pub struct BlendKeys(BTreeMap<String, Blend>);

#[allow(dead_code)]
impl BlendKeys {
    pub(super) fn newest_at(&self, seed: &str) -> i64 {
        self.0.get(seed).map_or(0, |b| b.newest_at)
    }
    pub(super) fn learned(&mut self, seed: &str, at: i64) {
        if let Some(b) = self.0.get_mut(seed) {
            b.newest_at = at;
        }
    }
    pub(crate) fn seeds(&self) -> impl Iterator<Item = &String> {
        self.0.keys()
    }
    /// From what was kept, whatever can't be read left out.
    pub fn read(kept: &Json) -> Self {
        let mut blends = Self::default();
        for (name, kept) in kept.members().iter().filter(|(name, _)| is_hex(name, 64)) {
            let keys = kept.members().iter().filter_map(|(epoch, key)| Some((epoch.parse().ok().filter(|it| *it > 0)?, secret(key)?))).collect();
            blends.0.insert(name.clone(), Blend { keys, ..Blend::default() });
        }
        for name in kept.get("settled").and_then(Json::list).unwrap_or_default().iter().filter_map(Json::str).filter(|it| is_hex(it, 64)) {
            blends.0.entry(name.into()).or_default().settled = true;
        }
        blends
    }

    pub fn json(&self) -> Json {
        let keys = |blend: &Blend| Map(blend.keys.iter().map(|(epoch, key)| (epoch.to_string(), hex(&key[..]).into())).collect());
        let mut kept =
            Map(self.0.iter().filter(|(_, blend)| !blend.keys.is_empty()).map(|(seed, blend)| (seed.clone(), keys(blend).into())).collect());
        let settled: Vec<&str> = self.0.iter().filter(|(_, blend)| blend.settled).map(|(seed, _)| seed.as_str()).collect();
        if !settled.is_empty() {
            kept.set("settled", settled);
        }
        kept.into()
    }

    /// The newest epoch held; 0 for none.
    pub fn newest(&self, seed: &str) -> u32 {
        self.0.get(seed).and_then(|blend| blend.keys.last_key_value()).map_or(0, |(epoch, _)| *epoch)
    }

    /// Takes a key. Whether it changed anything, and all is to be kept. A key that is held is replaced only where the host's
    /// own record has another (`settle`): two devices of the host made one at once, and that record says which stands.
    pub fn take(&mut self, seed: &str, epoch: i64, key: &[u8], settle: bool, now: i64) -> bool {
        let (Some(epoch), Ok(key)) = (u32::try_from(epoch).ok().filter(|it| *it > 0), key.try_into().map(Key::new)) else { return false };
        let newest = self.newest(seed);
        let blend = self.0.entry(seed.into()).or_default();
        if let Some(held) = blend.keys.get_mut(&epoch) {
            let other = settle && *held != key;
            if other {
                *held = key;
                blend.settled = true;
            }
            return other;
        }
        blend.keys.insert(epoch, key);
        if epoch > newest {
            blend.newest_at = now;
        }
        while blend.keys.len() > MOST_BLEND_EPOCHS {
            blend.keys.pop_first();
        }
        true
    }

    /// Whether a key was replaced since this was last asked, so that the blend's chat has to say again what it said under
    /// the one before; all is then to be kept.
    pub fn settled(&mut self, seed: &str) -> bool {
        self.0.get_mut(seed).is_some_and(|blend| std::mem::take(&mut blend.settled))
    }

    pub fn forget(&mut self, seed: &str) {
        self.0.remove(seed);
    }

    pub fn stale(&self, seed: &str, epoch: u32, now: i64) -> bool {
        epoch < self.newest(seed) && self.0.get(seed).is_some_and(|blend| now.saturating_sub(blend.newest_at) > GRACE)
    }

    /// `clear` sealed under the blend's newest key, from `base`, the space's own for that room. None before the first came.
    pub fn seal(&self, seed: &str, base: &[u8], purpose: Purpose, clear: &[u8]) -> Option<Vec<u8>> {
        let (epoch, key) = self.0.get(seed)?.keys.last_key_value()?;
        Some(BLEND.seal(base, purpose, *epoch, &[], key, clear))
    }

    /// Only what the blend says of itself is to be taken where it is `plain`: its list, and who comes and goes.
    pub fn open(&self, seed: &str, base: &[u8], purpose: Purpose, bytes: &[u8], now: i64) -> Opened {
        match BLEND.open(base, purpose, bytes, |epoch, _| self.0.get(seed)?.keys.get(&epoch)) {
            Ok((0, clear)) => Opened { clear: Some(clear), plain: true, ..Opened::default() },
            Ok((epoch, clear)) => Opened { clear: Some(clear), stale: self.stale(seed, epoch, now), ..Opened::default() },
            Err(lacked) => Opened { unknown: lacked.is_some_and(|epoch| epoch > self.newest(seed)), ..Opened::default() },
        }
    }
}

#[cfg(test)]
mod tests;
