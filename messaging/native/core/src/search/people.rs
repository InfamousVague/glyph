//! Finds people: in the contacts of the phone and of every network, put together so that each is there once, and among
//! those who can be mentioned in a chat.
use super::query::{folded, words};
use crate::text::units;
use crate::{calls, wire};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

wire! {
    /// Someone in the phone's contacts, or a friend, whose address may be an `@username`.
    pub struct SearchPhoned {
        pub address: String,
        pub name: Option<String>,
        pub photo: Option<String>,
        /// What the phone calls the number, as Mobile.
        pub label: Option<String>,
        pub is_friend: bool,
    }
    /// Someone in the contacts of a network.
    pub struct SearchContact {
        pub network: String,
        pub id: String,
        pub name: String,
        pub number: Option<String>,
        pub handle: Option<String>,
        pub photo: Option<String>,
    }
    /// One person, however many ways there are to write to them.
    pub struct SearchSomeone {
        pub name: String,
        /// What is shown under the name: a number, or an `@username`.
        pub number: Option<String>,
        pub photo: Option<String>,
        pub label: Option<String>,
        pub is_friend: bool,
        /// Whether they are in the phone's contacts, and whether a text can go to their number.
        pub is_phoned: bool,
        pub is_texted: bool,
        /// Who they are on the networks, by the places of those contacts.
        pub contacts: Vec<u32>,
    }
    /// Someone who can be mentioned in a chat.
    pub struct SearchMember<'a> {
        pub id: &'a str,
        pub name: &'a str,
        pub username: &'a str,
        pub is_here: bool,
        /// When they last wrote in it, or 0.
        pub last: i64,
    }
}

wire! {
    /// One read of the phone book, including incomplete rows a phone can return.
    pub struct DirectoryPhone {
        pub address: Option<String>,
        pub name: Option<String>,
        pub photo: Option<String>,
        pub label: Option<String>,
    }
    pub struct FriendReading {
        pub address: String,
        pub person: Option<DirectoryPhone>,
    }
    pub struct DirectorySource<'a> {
        pub source: &'a str,
        pub hidden: Vec<&'a str>,
        pub local: u32,
        pub contacts: Vec<ContactDirectoryKey<'a>>,
    }
    pub struct ContactDirectoryKey<'a> {
        pub network: &'a str,
        pub workspace: Option<&'a str>,
        pub id: &'a str,
    }
    pub struct ContactRequest {
        pub query: String,
        pub filter: String,
        pub filters: bool,
        pub phone: bool,
        pub remember: bool,
        pub networks: Vec<u32>,
        pub delay: u32,
        pub timeout: u32,
    }
}

/// The phone can return a number twice under different names. Replace an identical
/// entry in place, then use the last alias with matching digits for a friend.
fn phone_directory(book: Vec<DirectoryPhone>, friends: Vec<FriendReading>) -> Vec<SearchPhoned> {
    use crate::friends::friend_address_key as digits;
    let mut places = HashMap::new();
    let mut rows: Vec<&DirectoryPhone> = Vec::new();
    for contact in &book {
        let pos = places.entry((&contact.address, &contact.name)).or_insert(rows.len());
        if *pos == rows.len() {
            rows.push(contact);
        } else {
            rows[*pos] = contact;
        }
    }
    let by_number: HashMap<_, _> = rows.iter().map(|row| (digits(row.address.as_deref().unwrap_or("")), *row)).collect();
    let mut known = HashSet::new();
    let mut out = Vec::with_capacity(friends.len() + rows.len());
    for friend in friends {
        let key = digits(&friend.address);
        let found = by_number.get(&key);
        known.insert(key);
        let p = friend.person;
        out.push(SearchPhoned {
            address: p.as_ref().and_then(|v| v.address.clone()).or_else(|| found.and_then(|v| v.address.clone())).unwrap_or(friend.address),
            name: p.as_ref().and_then(|v| v.name.clone()).or_else(|| found.and_then(|v| v.name.clone())),
            photo: p.and_then(|v| v.photo).or_else(|| found.and_then(|v| v.photo.clone())),
            label: found.and_then(|v| v.label.clone()),
            is_friend: true,
        });
    }
    for row in rows {
        let Some(address) = &row.address else { continue };
        if address.is_empty() || address.starts_with('@') || known.contains(&digits(address)) {
            continue;
        }
        out.push(SearchPhoned {
            address: address.clone(),
            name: row.name.clone(),
            photo: row.photo.clone(),
            label: row.label.clone(),
            is_friend: false,
        });
    }
    out
}

calls! {
    now {
        /// Re-evaluate a selected source when a device, permission or linked account changes.
        pub fn contact_request(typed: &str, filter: &str, phone: bool, friends: bool, networks: Vec<&str>, typing: bool) -> ContactRequest {
            let filters = friends || !networks.is_empty();
            let filter = if filters && (filter == "friends" || (filter == "phone" && phone) || networks.contains(&filter)) { filter } else { "all" };
            let query = units::trim(typed);
            let sources = networks.iter().enumerate()
                .filter(|(_, id)| !query.is_empty() && (filter == "all" || **id == filter))
                .map(|(i, _)| i as u32).collect();
            ContactRequest {
                query: query.into(), filter: filter.into(), filters,
                phone: phone && matches!(filter, "all" | "phone" | "friends"),
                remember: query.is_empty(), networks: sources,
                delay: if typing && !query.is_empty() { 180 } else { 0 }, timeout: 8_000,
            }
        }
        pub fn contact_phone(book: Vec<DirectoryPhone>, friends: Vec<FriendReading>) -> Vec<SearchPhoned> {
            phone_directory(book, friends)
        }
        /// Remote matches replace local contacts in place, scoped to the same workspace.
        /// A late reply may neither unhide someone nor claim to be another network.
        pub fn contact_order(sources: Vec<DirectorySource>) -> Vec<u32> {
            let mut order = vec![];
            let mut base = 0;
            for source in sources {
                let mut positions = HashMap::new();
                let hidden: HashSet<_> = source.hidden.into_iter().collect();
                for (i, c) in source.contacts.iter().enumerate() {
                    if i >= source.local as usize && (c.network != source.source || c.id.is_empty() || hidden.contains(c.id)) {
                        continue;
                    }
                    let pos = positions.entry((c.network, c.workspace, c.id)).or_insert(order.len());
                    let index = base + i as u32;
                    if *pos == order.len() {
                        order.push(index);
                    } else {
                        order[*pos] = index;
                    }
                }
                base += source.contacts.len() as u32;
            }
            order
        }
        /// The contacts as their page lists them, each person once and friends first. `friends` are those by username, who
        /// are added where nobody listed has theirs. `on_phone` are the numbers the phone itself found for what was typed.
        /// `whom` is `all`, `phone`, `friends` or a network.
        pub fn search_people(
            phone: Vec<SearchPhoned>, contacts: Vec<SearchContact>, friends: Vec<SearchPhoned>, whom: &str, typed: &str, on_phone: Vec<&str>,
        ) -> Vec<SearchSomeone> {
            let places: HashMap<_, _> = contacts.iter().map(std::ptr::from_ref).zip(0..).collect();
            let shown = |it: Someone| SearchSomeone {
                name: it.name.into(),
                number: it.number.map(Into::into),
                photo: it.photo.map(Into::into),
                label: it.phoned.and_then(|it| it.label.clone()),
                is_friend: it.is_friend,
                is_phoned: it.phoned.is_some(),
                is_texted: it.texted_at().is_some(),
                contacts: it.contacts.iter().map(|on| places[&std::ptr::from_ref(*on)]).collect(),
            };
            page(&phone, &contacts, &friends, whom, typed, &on_phone).into_iter().map(shown).collect()
        }
        /// The places of the `most` of these who are best offered for what is written after an `@`.
        pub fn search_members(among: Vec<SearchMember>, written: &str, most: u32) -> Vec<u32> {
            members(written, &among, most as usize).into_iter().map(|at| at as u32).collect()
        }
    }
}

/// One person, with every way to write to them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Someone<'a> {
    pub name: &'a str,
    /// What is shown under the name: a number, or an `@username`.
    pub number: Option<&'a str>,
    pub photo: Option<&'a str>,
    pub is_friend: bool,
    pub phoned: Option<&'a SearchPhoned>,
    /// One on a network at most.
    pub contacts: Vec<&'a SearchContact>,
}

impl<'a> Someone<'a> {
    fn of(phoned: Option<&'a SearchPhoned>, contacts: Vec<&'a SearchContact>) -> Self {
        let address = phoned.map(|it| &*it.address).filter(|it| !it.is_empty());
        let number = address.or_else(|| contacts.iter().find_map(|on| on.number.as_deref()));
        let photo = phoned.and_then(|it| it.photo.as_deref()).or_else(|| contacts.iter().find_map(|on| on.photo.as_deref()));
        let name = name_on_phone(phoned).or_else(|| contacts.iter().map(|on| &*on.name).find(|name| !units::trim(name).is_empty()));
        let name = name.or(number).unwrap_or("Someone");
        Self { name, number, photo, is_friend: phoned.is_some_and(|it| it.is_friend), phoned, contacts }
    }

    /// Where a text goes to them: any number of theirs, or the username of a friend.
    pub fn texted_at(&self) -> Option<&'a str> {
        self.number.filter(|number| !last_ten(number).is_empty() || self.is_friend && number.starts_with('@'))
    }
}

fn name_on_phone(phoned: Option<&SearchPhoned>) -> Option<&str> {
    phoned.and_then(|it| it.name.as_deref()).map(units::trim).filter(|name| !name.is_empty())
}

fn digits(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}

/// The last ten digits of a number, in which two ways to write it agree. Empty for what is too short to be one.
pub fn last_ten(number: &str) -> String {
    let digits = digits(number);
    if digits.len() < 7 { String::new() } else { digits[digits.len().saturating_sub(10)..].into() }
}

/// A name as two ways to write it agree.
fn plain(name: &str) -> String {
    words(&folded(name)).collect::<Vec<_>>().join(" ")
}

/// What names are sorted by: their small letters, as Dart orders them.
fn placed(name: &str) -> Vec<u16> {
    folded(name).encode_utf16().collect()
}

/// Everyone in the contacts, once each: those of the phone as they came, then the rest by name. Two contacts are one person
/// where their numbers agree, or their names, where these are of two words or more and nobody else's. Two on one network
/// never are, nor two whose numbers differ.
pub fn gather<'a>(phone: &'a [SearchPhoned], contacts: &'a [SearchContact]) -> Vec<Someone<'a>> {
    let mut people: Vec<Someone> = phone.iter().map(|it| Someone::of(Some(it), Vec::new())).collect();
    let mut by_number: HashMap<String, usize> = HashMap::new();
    let mut by_name = Names::default();
    for (at, it) in phone.iter().enumerate() {
        by_number.entry(last_ten(&it.address)).or_insert(at);
        by_name.add(people[at].name, at);
    }
    let mut same: HashMap<(&str, String), u32> = HashMap::new();
    for it in contacts {
        *same.entry((&it.network, plain(&it.name))).or_default() += 1;
    }
    for it in contacts {
        let number = last_ten(it.number.as_deref().unwrap_or_default());
        let numbered = by_number.get(&number).filter(|_| !number.is_empty()).copied();
        let found = numbered.or_else(|| {
            let name = plain(&it.name);
            let at = by_name.0.get(&name).copied().flatten()?;
            let theirs = last_ten(people[at].number.unwrap_or_default());
            let agree = number.is_empty() || theirs.is_empty() || theirs == number;
            (agree && same[&(&*it.network, name)] == 1).then_some(at)
        });
        let at = found.filter(|&at| people[at].contacts.iter().all(|on| on.network != it.network)).unwrap_or(people.len());
        if at == people.len() {
            people.push(Someone::default());
        }
        let Someone { phoned, contacts: mut on, .. } = std::mem::take(&mut people[at]);
        let had_name = !on.is_empty() || name_on_phone(phoned).is_some();
        on.push(it);
        people[at] = Someone::of(phoned, on);
        if !had_name {
            by_name.add(people[at].name, at);
        }
        by_number.entry(number).or_insert(at);
    }
    people[phone.len()..].sort_by_cached_key(|it| placed(it.name));
    for it in &mut people {
        it.contacts.sort_by_key(|on| ["telegram", "signal"].iter().position(|network| *network == on.network).unwrap_or(2));
    }
    people
}

/// Who has each name of two words or more. None for one that two have.
#[derive(Default)]
struct Names(HashMap<String, Option<usize>>);

impl Names {
    fn add(&mut self, name: &str, at: usize) {
        let name = plain(name);
        if name.contains(' ') {
            self.0.entry(name).and_modify(|had| *had = None).or_insert(Some(at));
        }
    }
}

/// Whether someone is among those a list is narrowed to: `all`, those of the `phone`, `friends`, or those of a network.
pub fn is_among(it: &Someone, whom: &str) -> bool {
    match whom {
        "all" => true,
        "phone" => it.phoned.is_some() && !it.number.is_some_and(|number| number.starts_with('@')),
        "friends" => it.is_friend,
        network => it.contacts.iter().any(|on| on.network == network),
    }
}

/// Friends by name, then everyone else as they came.
pub fn friends_first(people: &mut [Someone]) {
    people.sort_by_cached_key(|it| if it.is_friend { (false, placed(it.name)) } else { (true, Vec::new()) });
}

/// What was typed to find someone by.
pub struct Sought {
    query: String,
    digits: String,
}

impl Sought {
    pub fn new(typed: &str) -> Self {
        let query = folded(units::trim(typed));
        Self { digits: digits(&query), query }
    }

    /// By name, by three digits of a number or more, or by username. With `on_networks`, by all that a network knows them
    /// by too, which the name on the phone may hide.
    pub fn finds(&self, it: &Someone, on_networks: bool) -> bool {
        let named = |name: &str| folded(name).contains(&self.query);
        named(it.name)
            || it.number.is_some_and(|number| self.is_in(number) || number.starts_with('@') && named(number))
            || on_networks && it.contacts.iter().any(|on| self.finds_contact(on))
    }

    /// By name, by handle with its `@` or without, or by three digits of a number or more. Nothing typed finds nobody.
    pub fn finds_contact(&self, it: &SearchContact) -> bool {
        let handle = self.query.strip_prefix('@').unwrap_or(&self.query);
        !self.query.is_empty()
            && (folded(&it.name).contains(&self.query)
                || !handle.is_empty() && it.handle.as_ref().is_some_and(|it| folded(it).contains(handle))
                || it.number.as_ref().is_some_and(|it| self.is_in(it)))
    }

    fn is_in(&self, number: &str) -> bool {
        self.digits.len() >= 3 && digits(number).contains(&self.digits)
    }
}

pub fn page<'a>(
    phone: &'a [SearchPhoned],
    contacts: &'a [SearchContact],
    friends: &'a [SearchPhoned],
    whom: &str,
    typed: &str,
    on_phone: &[&str],
) -> Vec<Someone<'a>> {
    let mut people = gather(phone, contacts);
    let mut listed: HashSet<String> = people.iter().filter_map(|it| it.number).map(folded).collect();
    let more = friends.iter().filter(|it| listed.insert(folded(&it.address)));
    people.extend(more.map(|it| Someone { phoned: None, ..Someone::of(Some(it), Vec::new()) }));
    let sought = Sought::new(typed);
    people.retain(|it| {
        let found = match whom {
            _ if sought.query.is_empty() => true,
            "all" | "phone" | "friends" => {
                let by_phone = it.phoned.is_some() && it.number.is_some_and(|number| on_phone.contains(&number));
                by_phone || sought.finds(it, whom == "all")
            }
            network => it.contacts.iter().any(|on| on.network == network && sought.finds_contact(on)),
        };
        found && is_among(it, whom)
    });
    friends_first(&mut people);
    people
}

/// The places of the `most` that what is written after an `@` finds: those whose name begins with it, then those of whom
/// another word of the name or the username does, then, from two letters on, those that have it anywhere. Among these those
/// who are here, then who wrote last, then by name.
pub fn members(written: &str, among: &[SearchMember], most: usize) -> Vec<usize> {
    let query = folded(written);
    let how = |it: &SearchMember| {
        let (name, username) = (folded(it.name), folded(it.username));
        if name.is_empty() {
            None
        } else if name.starts_with(&query) {
            Some(0)
        } else if username.starts_with(&query) || name.split(' ').skip(1).any(|word| word.starts_with(&query)) {
            Some(1)
        } else {
            (units::length(&query) >= 2 && (name.contains(&query) || username.contains(&query))).then_some(2)
        }
    };
    let found = among.iter().enumerate().filter_map(|(at, it)| Some(((how(it)?, !it.is_here, Reverse(it.last), placed(it.name), it.id), at)));
    let mut found: Vec<_> = found.collect();
    found.sort();
    found.into_iter().take(most).map(|it| it.1).collect()
}
