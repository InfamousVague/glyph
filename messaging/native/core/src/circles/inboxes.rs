//! Inboxes: the keys each member's device has a circle's new key sealed to. A device makes its own, says it in the
//! circle's room signed by the person it is of, and makes another each week, so that a copy of the device is closed out.
use crate::crypto::{kem_fits, name_of, sha256, verify};
use crate::files::{hex, is_hex, unhex};
use crate::json;
use crate::json::Json;
use crate::text::base64;
use std::collections::BTreeMap;

/// The most inboxes kept of one person, and the most people whose are kept. Whoever is left out is handed a key as they
/// ask for it.
const MOST_OF_ONE: usize = 8;
const MOST_PEOPLE: usize = 20_000;

/// Where a member's device takes keys. There is no other way to one than [`SaidInbox::check`], so nothing is sealed to
/// an inbox that is not its owner's.
#[derive(Clone, Debug, PartialEq)]
pub struct Inbox {
    pub(super) id: String,
    pub(super) device: String,
    pub(super) key: Vec<u8>,
    /// Its ML-KEM key, where it said one.
    pub(super) kem: Option<Vec<u8>>,
}

/// An inbox as a device says it, its signatures not checked.
#[derive(Clone, Debug, PartialEq)]
pub struct SaidInbox {
    id: String,
    pub(super) device: String,
    /// Whose it is, by their key.
    by: Vec<u8>,
    key: Vec<u8>,
    signature: Vec<u8>,
    /// Its ML-KEM key, and their signature on that.
    kem: Option<(Vec<u8>, Vec<u8>)>,
}

impl SaidInbox {
    /// This device's own, of the person with the key `by`, still to be signed.
    pub(super) fn new(device: &str, by: &[u8], key: Vec<u8>, kem: Option<Vec<u8>>) -> Option<Self> {
        let kem = kem.map(|kem| (kem, vec![]));
        Some(Self { id: name_of(by)?, device: device.into(), by: by.into(), key, signature: vec![], kem })
    }

    /// What `from` said, as far as can be seen without its signatures. An ML-KEM key that is none is left out.
    pub fn read(from: &str, said: &Json) -> Option<Self> {
        let hex = |name: &str, length| said.get_str(name).filter(|it| is_hex(it, length));
        let by = unhex(hex("k", 66)?).filter(|by| name_of(by).as_deref() == Some(from))?;
        let kem = said.get_str("q").and_then(base64::decode).filter(|kem| kem_fits(kem)).zip(hex("sq", 128).and_then(unhex));
        let signature = unhex(said.get_str("sig").filter(|it| it.len() == 128)?)?;
        Some(Self { id: from.into(), device: hex("d", 32)?.into(), by, key: unhex(hex("b", 66)?)?, signature, kem })
    }

    /// What the person signs to say it is theirs: the inbox, and its ML-KEM key where it has one.
    pub fn words(&self, seed: &str) -> Vec<String> {
        let inbox = format!("{seed}|{}|{}", self.device, hex(&self.key));
        let kem = self.kem.as_ref().map(|(kem, _)| format!("ghost-circle inbox pq1|{inbox}|{}", hex(&sha256(kem))));
        [Some(format!("ghost-circle inbox v1|{inbox}")), kem].into_iter().flatten().collect()
    }

    /// With the signatures over [`words`](Self::words), as it is said.
    pub fn signed(mut self, signatures: Vec<Vec<u8>>) -> Json {
        let mut signatures = signatures.iter().map(|it| hex(it));
        let mut next = || signatures.next().unwrap_or_default();
        let mut said = json!({"t": "ik", "k": hex(&self.by), "d": self.device, "b": hex(&self.key), "sig": next()});
        if let (Some((kem, _)), Json::Map(said)) = (self.kem.take(), &mut said) {
            said.set("q", base64::encode(&kem));
            said.set("sq", next());
        }
        said
    }

    /// The inbox, where it is signed; without its ML-KEM key where that is not.
    pub fn check(&self, seed: &str) -> Option<Inbox> {
        let words = self.words(seed);
        let holds = |words: Option<&String>, signature: &[u8]| words.is_some_and(|words| verify(&self.by, words.as_bytes(), signature));
        let kem = || self.kem.as_ref().filter(|(_, signature)| holds(words.get(1), signature)).map(|(kem, _)| kem.clone());
        holds(words.first(), &self.signature).then(|| Inbox { id: self.id.clone(), device: self.device.clone(), key: self.key.clone(), kem: kem() })
    }
}

/// `check` for many, which is to be done aside where they are hundreds.
pub fn check_all(seed: &str, said: &[SaidInbox]) -> Vec<Option<Inbox>> {
    said.iter().map(|it| it.check(seed)).collect()
}

/// The inboxes heard in a circle's room, by person, the newest last. Only the owner and the admins seal to them, so on a
/// device of someone else they wait with their signatures unchecked, until it is made an admin's.
#[derive(Default)]
pub struct Inboxes {
    checked: BTreeMap<String, Vec<Inbox>>,
    waiting: BTreeMap<String, Vec<SaidInbox>>,
}

impl Inboxes {
    /// Takes one that was said. `changes`: this device may change the circle's key.
    pub fn heard(&mut self, seed: &str, said: SaidInbox, changes: bool) {
        if changes {
            return self.keep(said.check(seed));
        }
        if self.waiting.len() >= MOST_PEOPLE && !self.waiting.contains_key(&said.id) {
            return;
        }
        let theirs = self.waiting.entry(said.id.clone()).or_default();
        match theirs.iter().position(|it| it.device == said.device) {
            // Nobody knows yet which of the two is that device's own, so this one is not to take the other's place unchecked.
            Some(at) if theirs[at] != said => self.keep(said.check(seed)),
            Some(at) => theirs[at..].rotate_left(1),
            None => {
                let id = said.id.clone();
                theirs.push(said);
                if theirs.len() > MOST_OF_ONE {
                    self.check(seed, Some(&id));
                }
            }
        }
    }

    /// Keeps one that was checked, in the place of what that device said before.
    pub fn keep(&mut self, inbox: Option<Inbox>) {
        let Some(inbox) = inbox else { return };
        if let Some(theirs) = self.waiting.get_mut(&inbox.id) {
            theirs.retain(|it| it.device != inbox.device);
        }
        if self.checked.len() >= MOST_PEOPLE && !self.checked.contains_key(&inbox.id) {
            return;
        }
        let theirs = self.checked.entry(inbox.id.clone()).or_default();
        theirs.retain(|it| it.device != inbox.device);
        theirs.push(inbox);
        theirs.drain(..theirs.len().saturating_sub(MOST_OF_ONE));
    }

    /// Those that wait to be checked, of one person or of all.
    pub fn waiting(&self, id: Option<&str>) -> Vec<SaidInbox> {
        self.waiting.iter().filter(|(whose, _)| id.is_none_or(|id| id == *whose)).flat_map(|(_, theirs)| theirs).cloned().collect()
    }

    /// What [`check_all`] found of them. Where a device has said another meanwhile, that one stands.
    pub fn found(&mut self, said: &[SaidInbox], found: Vec<Option<Inbox>>) {
        for (said, found) in said.iter().zip(found) {
            let Some(theirs) = self.waiting.get_mut(&said.id) else { continue };
            if let Some(at) = theirs.iter().position(|it| it == said) {
                theirs.remove(at);
                self.keep(found);
            }
        }
        self.waiting.retain(|_, theirs| !theirs.is_empty());
    }

    /// Checks those that wait, here and now: before a new key is sealed, which is not to leave anyone out.
    pub fn check(&mut self, seed: &str, id: Option<&str>) {
        let said = self.waiting(id);
        self.found(&said, check_all(seed, &said));
    }

    /// How many devices' there are.
    pub fn count(&self) -> usize {
        self.checked.values().map(Vec::len).sum()
    }

    /// Whose they are.
    pub fn people(&self) -> Vec<String> {
        self.checked.keys().cloned().collect()
    }

    /// Those a new key made on this `device` of `me` is sealed to: of whom may have it, and not its own.
    pub fn for_key(&self, me: &str, device: &str, may_have: impl Fn(&str) -> bool) -> Vec<Inbox> {
        let theirs = self.checked.iter().filter(|(id, _)| may_have(id)).flat_map(|(_, theirs)| theirs);
        theirs.filter(|it| it.id != me || it.device != device).cloned().collect()
    }
}

#[cfg(test)]
pub(super) mod tests;
