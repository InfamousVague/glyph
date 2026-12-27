//! Who is a friend, and what two people say to one another to become friends and to stop.
//!
//! Someone encryption is on with can be one. It is said in envelopes of kind `friend`: `ask`, then `yes` or `no`; `end` when
//! one of them stops. Two who ask each other are friends at once.
use super::outside::{FriendRecord, FriendRecords, Stands, envelope, says, to_friend};
use super::{CHANGED, FriendNow, FriendsNow, SECOND, all_that_waits, heard_typing, resend_after, texts};
use crate::json;
use crate::packets::envelope::Envelope;
use crate::running::{Core, friend_offer_keys, friend_records, friend_set, friend_sound, friends_did, relay_answers};
use crate::text::units;
use crate::time::MINUTE;
use std::collections::{BTreeMap, HashMap, HashSet};

/// Kept once a relay has answered this device.
pub(super) const SEEN: &str = "friends_seen";
/// How often the records are read again for someone none of them names, the relay is looked for, and someone who is no
/// friend is told so.
const READ_AGAIN: i64 = 15 * SECOND;
const LOOK_AGAIN: i64 = 10 * MINUTE;
const TOLD_AGAIN: i64 = 10 * MINUTE;
/// The most envelopes that wait for the records to be read once more.
const UNKNOWN: usize = 100;

#[derive(Default)]
pub struct People {
    /// Everyone there is a record for, by the number or username it is for ([`digits`]).
    all: BTreeMap<String, Person>,
    /// Whose each install is, by the same.
    by_id: HashMap<String, String>,
    listed: HashSet<String>,
    blocked: HashSet<String>,
    gone: Vec<String>,
    /// Whether a relay has answered.
    pub answered: bool,
    offered_before: bool,
    /// Whether the records were ever read, and whether they were in this turn.
    pub known: bool,
    read: bool,
    /// Whether the askings of before this began are still to be said again.
    first: bool,
    /// Whether the records are being read, are to be read once more after that, and what waits is to go then.
    reading: bool,
    stale: bool,
    then_go: bool,
    /// How often in a row they could not be read.
    failed: i64,
    unknown: Vec<(String, Envelope)>,
    read_for_unknown: Option<i64>,
    looked: Option<i64>,
    /// When each who is no friend was last told so.
    told: HashMap<String, i64>,
}

struct Person {
    position: usize,
    record: FriendRecord,
    installs: Vec<String>,
    news: bool,
}

/// A number as two phones agree on it, however each wrote it: its last ten digits. A username is never read as a number,
/// whatever digits it has.
pub fn digits(address: &str) -> String {
    let address = units::trim(address);
    if is_placeholder(address) {
        return address.into();
    }
    let digits: String = address.chars().filter(char::is_ascii_digit).collect();
    if address.starts_with('@') || digits.len() < 7 { address.to_lowercase() } else { digits[digits.len().saturating_sub(10)..].into() }
}

/// Whether it stands for a conversation of Google Messages whose number the phone does not know.
pub fn is_placeholder(address: &str) -> bool {
    units::trim(address).to_lowercase().ends_with("@rcs.google.com")
}

impl FriendRecord {
    /// Whether it is on and names this install.
    fn names(&self, id: &str) -> bool {
        self.on && self.lists(id)
    }
    fn lists(&self, id: &str) -> bool {
        self.installs().any(|it| it == id)
    }
    fn installs(&self) -> impl Iterator<Item = &String> {
        self.id.iter().chain(&self.others)
    }
    /// Which of two records for one install says whose it is: the one encryption is on with, then the one further with being
    /// friends, then a number's.
    fn rank(&self) -> (bool, u8, bool) {
        let far = match self.stands {
            Stands::Yes => 3,
            Stands::Asked | Stands::Invited => 2,
            Stands::Want => 1,
            Stands::Nothing => 0,
        };
        (self.on, if self.on { far } else { 0 }, !self.address.starts_with('@'))
    }
}

/// Whose each install is. Where two records name one, the better stands, and of two alike the lower address: never nobody,
/// or every word of someone with two numbers would be lost.
fn who_is<'a>(records: impl Iterator<Item = &'a FriendRecord>) -> HashMap<String, String> {
    let mut best: HashMap<&str, &FriendRecord> = HashMap::new();
    for one in records {
        for id in one.installs() {
            let better = |had: &&FriendRecord| one.rank().cmp(&had.rank()).then_with(|| digits(&had.address).cmp(&digits(&one.address))).is_gt();
            if best.get(id.as_str()).is_none_or(better) {
                best.insert(id, one);
            }
        }
    }
    best.into_iter().map(|(id, one)| (id.into(), digits(&one.address))).collect()
}

impl People {
    fn of(&self, address: &str) -> Option<&FriendRecord> {
        self.all.get(&digits(address)).map(|it| &it.record)
    }
    fn stands(&self, address: &str) -> Stands {
        self.of(address).map_or(Stands::Nothing, |it| it.stands)
    }
    /// The install someone is written to.
    pub fn id_of(&self, address: &str) -> Option<String> {
        self.of(address).filter(|it| it.on)?.id.clone()
    }
    /// The same of a friend.
    pub fn friend(&self, address: &str) -> Option<String> {
        self.id_of(address).filter(|_| self.stands(address) == Stands::Yes)
    }
    /// The record that names an install.
    fn whose(&self, id: &str) -> Option<&FriendRecord> {
        self.all.get(self.by_id.get(id)?).map(|it| &it.record).filter(|it| it.names(id))
    }
    pub fn address_of(&self, id: &str) -> Option<&str> {
        self.whose(id).map(|it| it.address.as_str())
    }
    pub fn is_friend(&self, id: &str) -> bool {
        self.whose(id).is_some_and(|it| it.stands == Stands::Yes)
    }
    /// Whether the record for an address names an install.
    pub fn names(&self, address: &str, id: &str) -> bool {
        self.of(address).is_some_and(|it| it.names(id))
    }
    /// Whether what went to an install can't be read by whom that address stands for now.
    pub fn is_another(&self, address: &str, id: &str) -> bool {
        self.of(address).is_some_and(|it| it.id.is_some() && !it.lists(id))
    }
    pub fn is_blocked(&self, address: &str) -> bool {
        self.blocked.contains(&address.to_lowercase())
    }

    /// Takes the records as they are now. `phone`: numbers count too.
    pub fn take(&mut self, records: FriendRecords, phone: bool) {
        self.by_id = who_is(records.all.iter().filter(|it| acts_on(phone, it)));
        self.listed = records.listed.into_iter().collect();
        self.blocked = records.blocked.iter().map(|it| it.to_lowercase()).collect();
        let mut had = std::mem::take(&mut self.all);
        for (position, record) in records.all.into_iter().enumerate() {
            let key = digits(&record.address);
            let position = self.all.get(&key).map_or(position, |previous| previous.position);
            let installs: Vec<_> = record.installs().filter(|id| record.on && self.by_id.get(*id) == Some(&key)).cloned().collect();
            let news = had
                .remove(&key)
                .is_none_or(|had| had.news || (&had.record.address, had.record.stands, &had.installs) != (&record.address, record.stands, &installs));
            self.all.insert(key, Person { position, record, installs, news });
        }
        self.gone.extend(had.into_values().map(|it| it.record.address));
        (self.known, self.read) = (true, true);
    }

    pub fn directory(&self, first: bool, offered: bool) -> Option<super::FriendsDirectory> {
        if !self.known || !(first || self.read || !self.gone.is_empty() || offered != self.offered_before || self.all.values().any(|it| it.news)) {
            return None;
        }
        let mut all = self.all.iter().collect::<Vec<_>>();
        all.sort_unstable_by_key(|(_, it)| it.position);
        let records = all
            .into_iter()
            .map(|(key, person)| super::FriendListing {
                key: key.clone(),
                state: super::friend_standing_name(person.record.stands),
                id: person.record.id.clone().filter(|_| person.record.on),
                installs: person.installs.clone(),
                friend: person.record.on && person.record.stands == Stands::Yes,
            })
            .collect();
        Some(super::FriendsDirectory { offered, records })
    }

    pub fn news(&self, first: bool, offered: bool) -> Option<FriendsNow> {
        if !self.known {
            return None;
        }
        let now = |it: &Person| FriendNow { address: it.record.address.clone(), stands: it.record.stands, installs: it.installs.clone() };
        let people: Vec<_> = self.all.values().filter(|it| first || it.news).map(now).collect();
        let gone = if first { Vec::new() } else { self.gone.clone() };
        let any = first || self.read || !people.is_empty() || !gone.is_empty() || offered != self.offered_before;
        any.then_some(FriendsNow { whole: first, offered, people, gone })
    }
    pub fn settle(&mut self, offered: bool) {
        self.offered_before = offered;
        self.read = false;
        self.gone.clear();
        self.all.values_mut().for_each(|it| it.news = false);
    }
}

fn acts_on(phone: bool, record: &FriendRecord) -> bool {
    phone || record.address.starts_with('@')
}

pub fn load(core: &mut Core) {
    core.friends.people.answered = core.kept(SEEN) == "on";
    core.friends.people.first = true;
    refresh(core, true);
}

/// Reads where everyone stands again. `then_go`: and sends what waits.
pub fn refresh(core: &mut Core, then_go: bool) {
    let people = &mut core.friends.people;
    people.then_go |= then_go;
    if std::mem::replace(&mut people.reading, true) {
        people.stale = true;
        return;
    }
    friend_records(core, |core, records| {
        if !core.friends.begun {
            return;
        }
        let phone = core.friends.phone;
        let people = &mut core.friends.people;
        people.reading = false;
        let stale = std::mem::take(&mut people.stale);
        let Some(records) = records else {
            // Nobody is told anything by records that are not known. The app may have slept as it read them.
            people.failed += 1;
            if !core.is_later(CHANGED) {
                core.later(CHANGED, resend_after(core.friends.people.failed), |core| refresh(core, false));
            }
            return;
        };
        people.failed = 0;
        people.take(records, phone);
        read_again(core);
        for (from, envelope) in std::mem::take(&mut core.friends.people.unknown) {
            if !heard_from(core, &from, &envelope) {
                no_friend(core, &from, &envelope);
            }
        }
        if std::mem::take(&mut core.friends.people.then_go) {
            all_that_waits(core);
        }
        if stale {
            refresh(core, false);
        }
    });
}

/// What follows from the records: what was sealed for a key that is nobody's here any more has failed, and those who were to
/// be asked once their key is here are asked.
fn read_again(core: &mut Core) {
    texts::fail_for_others(core);
    let phone = core.friends.phone;
    let again = std::mem::take(&mut core.friends.people.first);
    let all = core.friends.people.all.values().map(|it| &it.record).filter(|it| it.on && acts_on(phone, it));
    let some: Vec<_> = all.filter(|it| it.stands == Stands::Want || it.stands == Stands::Asked).map(|it| (it.address.clone(), it.stands)).collect();
    for (address, stands) in some {
        if stands == Stands::Want {
            ask(core, &address, false);
        } else if again {
            say(core, &address, "ask", false);
        }
    }
    if core.friends.routes.up && !core.friends.people.answered {
        found(core);
    }
}

fn found(core: &mut Core) {
    core.friends.people.answered = true;
    core.keep(SEEN, "on".into());
}

pub fn look(core: &mut Core) {
    let (now, friends) = (core.now, &mut *core.friends);
    if !friends.begun || friends.offered() || friends.people.looked.is_some_and(|at| now - at < LOOK_AGAIN) {
        return;
    }
    friends.people.looked = Some(now);
    relay_answers(core, |core, yes| {
        if core.friends.begun && yes == Some(true) {
            found(core);
        }
    });
}

pub fn add(core: &mut Core, ticket: u32, address: &str) {
    let on = core.friends.people.of(address).filter(|it| it.on).map(|it| it.stands);
    match on {
        Some(Stands::Invited) => accept(core, address),
        Some(_) => ask(core, address, true),
        None => {
            let address = address.to_owned();
            return friend_offer_keys(core, &address.clone(), move |core, went| {
                let went = went == Some(true);
                if went {
                    set(core, &address, Stands::Want);
                    refresh(core, false);
                }
                friends_did(core, ticket, went, None);
            });
        }
    }
    friends_did(core, ticket, true, None);
}

fn ask(core: &mut Core, address: &str, metered: bool) {
    set(core, address, Stands::Asked);
    say(core, address, "ask", metered);
}

pub fn accept(core: &mut Core, address: &str) {
    set(core, address, Stands::Yes);
    say(core, address, "yes", true);
}

pub fn set(core: &mut Core, address: &str, stands: Stands) {
    friend_set(core, address, stands);
    let people = &mut core.friends.people;
    // Records that are being read now may be from before this.
    people.stale |= people.reading;
    if let Some(one) = people.all.get_mut(&digits(address)) {
        one.record.stands = stands;
        one.news = true;
    }
}

/// Says something about being friends. What the person does may cost a text where nothing else is up.
pub fn say(core: &mut Core, address: &str, what: &str, metered: bool) {
    if let Some(id) = core.friends.people.id_of(address) {
        tell(core, &id, what, metered);
    }
}

fn tell(core: &mut Core, id: &str, what: &str, metered: bool) {
    let said = envelope(core, "friend", json!({"do": what}));
    to_friend(core, id, said, metered, |_, _| {});
}

/// Something came from an install that is not this account.
pub fn heard(core: &mut Core, from: &str, envelope: Envelope) {
    let is_known = heard_from(core, from, &envelope);
    if is_known || !matches!(envelope.kind.as_str(), "friend" | "text") {
        return;
    }
    // Their keys may have been exchanged since the records were read.
    let (now, people) = (core.now, &mut core.friends.people);
    let lately = people.read_for_unknown.is_some_and(|at| now - at < READ_AGAIN);
    if lately && !people.reading && people.failed == 0 {
        return no_friend(core, from, &envelope);
    }
    if people.unknown.len() < UNKNOWN {
        people.unknown.push((from.into(), envelope));
    }
    if !lately {
        people.read_for_unknown = Some(now);
        refresh(core, false);
    }
}

/// Whether a record names who it is from.
fn heard_from(core: &mut Core, from: &str, envelope: &Envelope) -> bool {
    let Some(address) = core.friends.people.address_of(from).map(str::to_owned) else { return false };
    match envelope.kind.as_str() {
        "typing" => heard_typing(core, &address, from, envelope),
        "friend" => heard_friend(core, &address, &says(&envelope.body, "do").unwrap_or_default()),
        "text" => texts::heard(core, &address, envelope),
        _ => {}
    }
    true
}

fn heard_friend(core: &mut Core, address: &str, what: &str) {
    // Someone with a username says that they stop in another way, which the list of friends takes.
    if address.starts_with('@') && matches!(what, "end" | "no") {
        return;
    }
    let mine = core.friends.people.stands(address);
    match (what, mine) {
        ("ask", Stands::Yes) => say(core, address, "yes", false),
        ("ask", Stands::Want | Stands::Asked) => {
            set(core, address, Stands::Yes);
            say(core, address, "yes", false);
        }
        ("ask", Stands::Nothing) => {
            friend_sound(core);
            set(core, address, Stands::Invited);
        }
        ("yes", Stands::Want | Stands::Asked) => {
            friend_sound(core);
            set(core, address, Stands::Yes);
        }
        ("yes", Stands::Invited) => set(core, address, Stands::Yes),
        // They hold this device to have asked, and it has not, or has taken it back.
        ("yes", Stands::Nothing) => set(core, address, Stands::Invited),
        ("no", Stands::Want | Stands::Asked) | ("end", Stands::Want | Stands::Asked | Stands::Invited | Stands::Yes) => {
            set(core, address, Stands::Nothing);
        }
        _ => {}
    }
}

/// Someone writes as a friend does. One who was asked has said yes, and it was lost on its way. One who is no friend here is
/// told; the words are kept all the same, since they come from someone encryption is on with.
pub fn wrote(core: &mut Core, address: &str) {
    match core.friends.people.stands(address) {
        Stands::Yes => {}
        Stands::Want | Stands::Asked => set(core, address, Stands::Yes),
        Stands::Nothing | Stands::Invited => say(core, address, "end", false),
    }
}

/// Words came from an install no record names: a member of a group, or someone who holds this phone a friend and is none
/// here. They are told, so that what they write goes as a text again. Never for anything but words, or two phones would
/// answer each other for ever; and never by a device that has not all the records.
fn no_friend(core: &mut Core, from: &str, envelope: &Envelope) {
    let now = core.now;
    let friends = &mut *core.friends;
    let people = &mut friends.people;
    if !friends.phone || envelope.kind != "text" || people.listed.contains(from) || people.all.values().any(|it| it.record.lists(from)) {
        return;
    }
    people.told.retain(|_, at| now - *at < TOLD_AGAIN);
    if people.told.contains_key(from) || people.told.len() >= 1000 {
        return;
    }
    people.told.insert(from.into(), now);
    tell(core, from, "end", false);
}

#[test]
fn the_phone_list_keeps_first_position_and_the_install_owner_used_by_the_core() {
    let row =
        |address: &str, on: bool, id: &str| FriendRecord { address: address.into(), on, stands: Stands::Yes, id: Some(id.into()), others: vec![] };
    let mut people = People::default();
    people.take(
        FriendRecords {
            all: vec![row("@Zed", true, "old"), row("1234567890", true, "a"), row("@zed", true, "a"), row("@off", false, "b")],
            listed: vec![],
            blocked: vec![],
        },
        true,
    );
    let all = people.directory(true, true).unwrap().records;
    assert_eq!(all[0].key, "@zed");
    assert!(all[0].installs.is_empty());
    assert_eq!(all[1].installs, ["a"]);
    assert!(!all[2].friend && all[2].id.is_none());
    people.settle(true);
    assert!(people.directory(false, true).is_none());
}
