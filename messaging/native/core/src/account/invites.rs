//! An invite to a space or circle for somebody who isn't on Uplink yet. The text that the inviter's phone sends has the link;
//! this is the copy that waits on the relay for whoever proves that number. It is kept by a hash of the number and sealed under
//! a slow key made of it, so reading what waits takes one slow guess for each number and copy. Anybody can leave one: it is a
//! friend's only where a friend's key signed it, whatever name it gives, and nobody is in anything before they press Join.
pub mod turns;
use super::profile::accounts::{handle_key, number};
use crate::circles::links::is_join_link;
use crate::crypto::{BOUND, derive, name_of, random, scrypt, seal, sha256, unseal, verify};
use crate::files::hex;
use crate::json;
use crate::json::Json;
use crate::text::base64;
use crate::text::units::trim;
use crate::time::HOUR;
use zeroize::Zeroizing;

/// How a copy is sealed, as its first byte says, with 16 random ones after it that make its key another each time.
const WAY: u8 = 2;
const SALT: usize = 16;
/// The key's cost, as a power of two: a tenth of a second of a phone.
const COST: u8 = 14;
/// No copy is longer on the relay; and how many it takes in one message, and has for one number.
const LONGEST: usize = 2048;
const AT_ONCE: usize = 25;
const MOST: usize = 20;
/// How often the relay is asked what waits.
const EVERY: i64 = HOUR;

#[derive(Clone, Debug, PartialEq)]
pub struct Invite {
    /// To a circle, or else to a space.
    pub is_circle: bool,
    pub link: String,
    /// What the place is called, and the inviter, both in the inviter's words.
    pub name: String,
    pub by: String,
}

impl Invite {
    /// None for what isn't one, or leads anywhere but into the app.
    pub fn read(said: &Json) -> Option<Self> {
        let text = |key: &str| said.get_text(key);
        let is_circle = match said.get_str("k")? {
            "circle" => true,
            "space" => false,
            _ => return None,
        };
        let it = Self { is_circle, link: text("l")?, name: text("n")?, by: text("by")? };
        (said.get("v").is_some_and(Json::is_one) && is_join_link(&it.link)).then_some(it)
    }
    pub fn to_json(&self) -> Json {
        json!({"v": 1, "k": self.kind(), "l": self.link.as_str(), "n": self.name.as_str(), "by": self.by.as_str()})
    }
    fn kind(&self) -> &str {
        if self.is_circle { "circle" } else { "space" }
    }

    /// What the inviter signs of it, for one number, so that a signature fits no other number and no other place.
    pub fn words_to_sign(&self, number: &str) -> String {
        format!("ghost-invite v2|{number}|{}|{}|{}|{}", self.kind(), self.link, self.name, self.by)
    }

    /// Seals it for a number, with the public key and signature of the inviter where they could sign. Slow, by design: aside.
    pub fn seal(&self, number: &str, signed: Option<(&[u8], &[u8])>) -> String {
        let mut said = self.to_json().into_map();
        if let Some((key, signature)) = signed {
            said.set("pk", base64::encode(key));
            said.set("sig", base64::encode(signature));
        }
        let salt = random::<SALT>();
        let sealed = seal(&key_of(number, &salt), BOUND, Json::from(said).to_string().as_bytes());
        base64::encode(&[&[WAY], &salt[..], &sealed].concat())
    }

    /// What asks the relay to keep the copies made for these numbers, one message after another.
    pub fn leave(&self, copies: &[(&str, String)]) -> Vec<Json> {
        let one = |(number, copy): &(&str, String)| json!({"h": handle_key("phone", number), "b": copy.as_str(), "t": self.tag(number)});
        copies.chunks(AT_ONCE).map(|some| json!({"dir": "invite", "list": some.iter().map(one).collect::<Vec<_>>()})).collect()
    }
    /// By which the relay knows the same invite again, so that a second takes the first one's place. It is noise to the relay.
    fn tag(&self, number: &str) -> String {
        let key = derive(&sha256(format!("ghost-invite v1|{number}").as_bytes()), "invite seal");
        hex(&derive(&key, &format!("invite tag {}", self.link)))
    }
}

/// The key that opens a copy: never the hash that the relay keeps it by.
fn key_of(number: &str, salt: &[u8]) -> Zeroizing<Vec<u8>> {
    let made = Zeroizing::new(scrypt(format!("ghost-invite v2|{number}").as_bytes(), salt, COST));
    Zeroizing::new(derive(&made, "invite seal").to_vec())
}

/// The numbers to leave a copy for, each once, of those that were texted as contacts have them. One that was saved without
/// its country is only taken where the inviter's `own` is North American and it can be too: anywhere else it might be read as
/// somebody else's, who would find the way in.
pub fn whom_for(texted: &[&str], own: Option<&str>) -> Vec<String> {
    let is_american = own.and_then(number).is_some_and(|own| own.starts_with("+1"));
    let mut all: Vec<String> = vec![];
    for number in texted.iter().filter(|it| is_american || trim(it).starts_with('+')).filter_map(|it| number(it)) {
        if !all.contains(&number) {
            all.push(number);
        }
    }
    all
}

// --- for whom it waited

/// One that waited, open.
#[derive(Clone, Debug, PartialEq)]
pub struct Waited {
    pub id: String,
    pub invite: Invite,
    /// When the relay was given it, as it says.
    pub at: Option<i64>,
    /// The identity that signed it. Show it as a friend's only where this is a friend, by the name they have there.
    pub signer: Option<String>,
}

/// A copy as the relay gave it, for the number it was asked by.
pub struct Copy {
    number: String,
    id: String,
    copy: String,
    at: Option<i64>,
}

impl Copy {
    /// Opens it, or not. Slow, by design: aside.
    pub fn open(self) -> Result<Waited, NotOpen> {
        let is_short = self.copy.len() <= LONGEST;
        let opened = is_short.then(|| open(&self.number, &self.copy)).flatten();
        let Some((invite, signer)) = opened else { return Err(NotOpen(self.id)) };
        Ok(Waited { id: self.id, invite, at: self.at, signer })
    }
}

/// What wasn't sealed for this number, by its name on the relay.
pub struct NotOpen(String);

fn open(number: &str, copy: &str) -> Option<(Invite, Option<String>)> {
    let copy = base64::decode(copy)?;
    let (salt, sealed) = copy.strip_prefix(&[WAY])?.split_at_checked(SALT)?;
    let said = Json::read(std::str::from_utf8(&unseal(&key_of(number, salt), BOUND, sealed)?).ok()?)?;
    let invite = Invite::read(&said)?;
    let bytes = |key: &str| base64::decode(said.get_str(key)?);
    let signer = bytes("pk").zip(bytes("sig")).filter(|(key, signature)| verify(key, invite.words_to_sign(number).as_bytes(), signature));
    Some((invite, signer.and_then(|(key, _)| name_of(&key))))
}

pub enum Do {
    /// Ask the relay this, and give its answer to `heard`: none where it said nothing in time.
    Ask(Json),
    /// Open these aside, one after another, and give what came of it to `opened`.
    Open(Vec<Copy>),
    /// Offer these: a circle among the invites, a space on the ring. Then say to `held` which of them are kept here, or were
    /// joined already.
    Offer(Vec<Waited>),
}

/// Takes what waits for the number this device proved. On a paired computer the phone does.
#[derive(Default)]
pub struct Taking {
    /// Which number was asked for last, and when.
    asked: Option<(String, i64)>,
    is_asking: bool,
    /// Relay order and whether each copy must be dropped even without an offer.
    copies: Vec<(String, bool)>,
    out: Vec<Do>,
}

impl Taking {
    pub fn todo(&mut self) -> Vec<Do> {
        std::mem::take(&mut self.out)
    }
    /// When it asks again.
    pub fn wake(&self) -> Option<i64> {
        self.asked.as_ref().map(|(_, at)| at.saturating_add(EVERY))
    }

    /// To be called once the circles and spaces are read, when the relay is met, when a number is proved, and as time passes.
    pub fn tick(&mut self, proved: Option<&str>, now: i64) {
        let Some(proved) = proved.and_then(number) else { return };
        // The phone clock can move back. Keep the original deadline, as the app's elapsed-time check did.
        if self.asked.as_ref().is_some_and(|(was, at)| *was == proved && now.saturating_sub(*at) < EVERY) {
            return;
        }
        self.out.push(Do::Ask(json!({"dir": "invites", "h": handle_key("phone", &proved)})));
        (self.is_asking, self.copies) = (true, vec![]);
        self.asked = Some((proved, now));
    }

    pub fn heard(&mut self, answer: Option<&Json>) {
        if !std::mem::take(&mut self.is_asking) {
            return;
        }
        let Some((answer, (number, _))) = answer.zip(self.asked.as_ref()) else { return };
        let copy =
            |it: &Json| Some(Copy { number: number.clone(), id: it.get_text("i")?, copy: it.get_text("b")?, at: it.get("at").and_then(Json::int) });
        let all: Vec<_> = answer.get("list").and_then(Json::list).unwrap_or_default().iter().filter_map(copy).take(MOST).collect();
        if !all.is_empty() {
            self.out.push(Do::Open(all));
        }
    }

    pub fn opened(&mut self, all: Vec<Result<Waited, NotOpen>>) {
        let mut offered = vec![];
        for one in all {
            match one {
                Ok(it) => {
                    self.copies.push((it.id.clone(), false));
                    offered.push(it);
                }
                Err(NotOpen(id)) => self.copies.push((id, true)),
            }
        }
        match offered.is_empty() {
            true => self.held(&[]),
            false => self.out.push(Do::Offer(offered)),
        }
    }

    /// Those need not wait on the relay any more.
    pub fn held(&mut self, ids: &[&str]) {
        let done = std::mem::take(&mut self.copies)
            .into_iter()
            .filter_map(|(id, unreadable)| (unreadable || ids.contains(&id.as_str())).then_some(id))
            .collect();
        self.acknowledge(done);
    }

    fn acknowledge(&mut self, done: Vec<String>) {
        if let Some((number, _)) = self.asked.as_ref().filter(|_| !done.is_empty()) {
            let ids = Json::List(done.into_iter().map(Into::into).collect());
            self.out.push(Do::Ask(json!({"dir": "invites-drop", "h": handle_key("phone", number), "ids": ids})));
        }
    }
}

crate::wire! {
    pub struct InviteTo {
        pub number: String,
        pub key: Option<Vec<u8>>,
        pub signature: Option<Vec<u8>>,
    }
    pub struct InviteOffered {
        pub id: String, pub invite: String, pub at: Option<i64>, pub signer: Option<String>,
    }
    pub struct InviteOffers {
        pub offer: Vec<InviteOffered>, pub drop: Vec<String>,
    }
}

crate::calls! {
    now {
        pub fn invite_number(raw: &str) -> Option<String> { number(raw) }
        pub fn invite_hash(proved: &str) -> String { handle_key("phone", proved) }
        pub fn invite_read(text: &str) -> Option<String> {
            Some(Invite::read(&Json::read(text)?)?.to_json().to_string())
        }
        pub fn invite_numbers(texted: Vec<&str>, own: Option<&str>) -> Vec<String> {
            whom_for(&texted, own)
        }
        pub fn invite_words(number: &str, invite: &str) -> Option<Vec<u8>> {
            Some(Invite::read(&Json::read(invite)?)?.words_to_sign(number).into_bytes())
        }
        /// Whether it is time to check this number again. A direct request has no previous number.
        pub fn invites_ask(proved: &str, last: Option<&str>, at: i64, now: i64) -> Option<String> {
            let mut it = Taking { asked: last.and_then(number).map(|it| (it, at)), ..Taking::default() };
            it.tick(Some(proved), now);
            let Do::Ask(ask) = it.todo().pop()? else { return None };
            Some(ask.to_string())
        }
        pub fn invites_held(proved: &str, ids: Vec<&str>) -> Option<String> {
            let mut it = Taking { asked: Some((number(proved)?, 0)), ..Taking::default() };
            it.acknowledge(ids.into_iter().map(str::to_owned).collect());
            let Do::Ask(ask) = it.todo().pop()? else { return None };
            Some(ask.to_string())
        }
    }
    aside {
        pub fn invite_key(proved: &str, salt: &[u8]) -> Vec<u8> { key_of(proved, salt).to_vec() }
        pub fn invite_seal(invite: &str, to: InviteTo) -> Option<String> {
            let invite = Invite::read(&Json::read(invite)?)?;
            Some(invite.seal(&to.number, to.key.as_deref().zip(to.signature.as_deref())))
        }
        /// One request per batch, signed where this device has a key.
        pub fn invites_leave(invite: &str, to: Vec<InviteTo>) -> Vec<String> {
            let Some(invite) = Json::read(invite).as_ref().and_then(Invite::read) else { return vec![] };
            let copies = to.iter().map(|one| {
                let signed = one.key.as_deref().zip(one.signature.as_deref());
                (&*one.number, invite.seal(&one.number, signed))
            }).collect::<Vec<_>>();
            invite.leave(&copies).into_iter().map(|it| it.to_string()).collect()
        }
        /// Opens no more than one number can have waiting.
        pub fn invites_open(proved: &str, answer: &str) -> InviteOffers {
            let mut it = Taking::default();
            it.tick(Some(proved), 0);
            it.todo();
            it.heard(Json::read(answer).as_ref());
            let mut result = InviteOffers { offer: vec![], drop: vec![] };
            if let Some(Do::Open(copies)) = it.todo().pop() {
                for copy in copies {
                    match copy.open() {
                        Ok(Waited { id, invite, at, signer }) => result.offer.push(InviteOffered { id, invite: invite.to_json().to_string(), at, signer }),
                        Err(NotOpen(id)) => result.drop.push(id),
                    }
                }
            }
            result
        }
    }
}
