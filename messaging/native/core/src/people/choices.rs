//! Choices on the way to a conversation: finding a person, asking, introducing, inviting, blocking.
//! The words on the buttons are the face's. A payment is to the person who was looked up.
use super::friend::{ASKED, INVITED, YES};
use super::introductions::{self, IntroRole};
use crate::json::Json;
use crate::relays::address::is_relay_host;
use crate::running::Core;
use crate::search::people::{SearchContact as Contact, Someone, Sought, last_ten};
use crate::signed::{is_username, split_username, tidy_username};
use crate::text::{is_gap, units::trim};
use crate::{calls, names, wire};
use std::collections::{HashMap, HashSet};

names! {
    /// Whose directory may supply an Uplink presence for an address.
    pub enum PresenceLookup {
        Username,
        Phone,
        Other,
    }
}

wire! {
    pub struct FriendQuery {
        pub name: String,
        pub relay: Option<String>,
        pub delay: u32,
    }
    pub struct FriendRequestOptions<'a> {
        pub found: &'a str,
        pub known: Option<&'a str>,
        pub queued: bool,
        pub id: Option<&'a str>,
        pub price: i64,
        pub spends: bool,
        pub store: bool,
        pub holds: bool,
    }
    pub struct RequestChoice {
        pub action: String,
        pub ask_price: Option<String>,
        pub price: i64,
    }
    pub struct PaidRequest {
        pub id: String,
        pub name: String,
        pub amount: i64,
        pub receipt: String,
    }
    /// A card becoming live. It can take the place of an older subscription.
    pub struct VouchWatch {
        pub close: Option<String>,
    }
    pub struct IntroductionLimits {
        pub lifetime: i64,
        pub question: u32,
        pub note: u32,
        pub friends: u32,
    }
    pub struct PersonPresence {
        pub online: bool,
        pub busy: bool,
        pub away: bool,
        pub seen: Option<i64>,
    }
    pub struct PersonBlock {
        pub effect: String,
        pub archive: bool,
    }
    pub struct ChosenFriend {
        pub address: String,
        pub id: Option<String>,
    }
    pub struct NamedPhone {
        pub name: String,
        pub address: String,
    }
    pub struct InvitationContact {
        pub network: String,
        pub id: String,
        pub workspace: Option<String>,
    }
    pub struct ContactMatch {
        pub name: String,
        pub number: Option<String>,
        pub handle: Option<String>,
    }
    pub struct PersonReach {
        pub network: Option<String>,
        pub id: String,
    }
    pub struct ReachedPerson {
        pub name: String,
        pub reaches: Vec<PersonReach>,
    }
    pub struct OtherReaches {
        pub person: u32,
        pub reaches: Vec<u32>,
    }
    /// Username friends as offered by the friends list, with the relay's reach.
    pub struct Invitable {
        pub id: String,
        pub name: String,
        pub username: String,
        pub beyond: bool,
    }
    /// The id, if any, is the one held for this number by its encryption record.
    pub struct InviteContact {
        pub name: String,
        pub number: String,
        pub friend: bool,
        pub id: Option<String>,
        pub contacts: Vec<ContactMatch>,
    }
    /// Either a username friend or a number to text. A typed number has no place in the contacts.
    pub struct InviteCandidate {
        pub key: String,
        pub name: String,
        pub id: Option<String>,
        pub number: Option<String>,
        pub on_app: bool,
        pub contact: Option<u32>,
    }
    pub struct InviteDelivery {
        pub action: String,
        pub friends: Vec<String>,
        pub texts: Vec<InviteCandidate>,
    }
}

fn matches_contact(sought: &Sought, one: &InviteContact) -> bool {
    let person = Someone { name: &one.name, number: Some(&one.number), ..Someone::default() };
    sought.finds(&person, false)
        || one.contacts.iter().any(|on| {
            sought.finds_contact(&Contact {
                name: on.name.clone(),
                number: on.number.clone(),
                handle: on.handle.clone(),
                network: String::new(),
                id: String::new(),
                photo: None,
            })
        })
}

fn same_name(a: &str, b: &str) -> bool {
    trim(a).to_lowercase() == trim(b).to_lowercase()
}

fn found_here(reach: &PersonReach, network: Option<&str>, id: &str) -> bool {
    reach.network.as_deref() == network && if network.is_none() { last_ten(&reach.id) == last_ten(id) } else { reach.id == id }
}

calls! {
    now {
        /// The account backup can be read before friends begin on this device.
        pub fn friend_obsolete(at: i64, gone: Option<i64>, retired: bool, formerly: bool) -> bool {
            gone.unwrap_or(-1) >= at || retired || formerly
        }
        /// Begins looking only once the username is whole. A remote relay waits for Add.
        pub fn friend_query(typed: &str) -> Option<FriendQuery> {
            let (name, relay) = split_username(typed);
            if !is_username(&name) || relay.as_ref().is_some_and(|relay| !is_relay_host(relay)) {
                return None;
            }
            Some(FriendQuery { name: tidy_username(typed), relay, delay: 350 })
        }
        pub fn friend_request_choice(request: FriendRequestOptions) -> RequestChoice {
            let FriendRequestOptions { found, known, queued, id, price, spends, store, holds } = request;
            let action = match found {
                "you" | "nobody" => found,
                "someone" | "elsewhere" => match known {
                    Some(YES) => "friends",
                    Some(ASKED) => {
                        if queued {
                            "queued"
                        } else {
                            "sent"
                        }
                    }
                    Some(INVITED) if found == "someone" => "accept",
                    _ if found == "elsewhere" => "elsewhere",
                    _ => "add",
                },
                _ => "looking",
            };
            let ask_price = id.filter(|id| !id.is_empty() && found == "someone" && known.is_none() && spends && !store && holds).map(str::to_string);
            let price = if ask_price.is_some() { price.max(0) } else { 0 };
            RequestChoice { action: action.into(), ask_price, price }
        }
        /// Check that the priced identity is still the one found before paying. Keep the receipt
        /// and the name together, even when the drawer has closed before payment finishes.
        pub fn friend_payment(choice: RequestChoice, name: &str, looked: Option<&str>, id: Option<&str>, receipt: &str) -> Option<PaidRequest> {
            let id = id.filter(|id| Some(*id) == choice.ask_price.as_deref())?;
            if Some(name) != looked || choice.action != "add" || choice.price <= 0 || receipt.is_empty() {
                return None;
            }
            Some(PaidRequest { id: id.into(), name: name.into(), amount: choice.price, receipt: receipt.into() })
        }
        pub fn friend_block_choice(network: Option<&str>, remote: bool, on: bool, thread: bool) -> PersonBlock {
            let effect = match network {
                None if remote => "phone",
                None => "android",
                Some("telegram") => "telegram",
                Some("signal") => "signal",
                Some("matrix") => "matrix",
                _ => "hide",
            };
            PersonBlock { effect: effect.into(), archive: on && (thread || network.is_some()) }
        }
        pub fn friend_presence_lookup(address: &str) -> PresenceLookup {
            if address.starts_with('@') {
                PresenceLookup::Username
            } else if address.contains(':') {
                PresenceLookup::Other
            } else {
                PresenceLookup::Phone
            }
        }
        /// When their status is already decisive the host should not consult other networks.
        pub fn friend_live_presence(own: PersonPresence) -> bool {
            own.busy || own.away || own.online
        }
        /// Whether to show the Uplink presence, ahead of another network's.
        pub fn friend_presence(own: Option<PersonPresence>, other: Option<PersonPresence>, apart: bool) -> bool {
            let Some(own) = own.filter(|_| !apart) else { return false };
            if friend_live_presence(own.clone()) {
                return true;
            }
            let Some(other) = other else { return true };
            !other.online && own.seen > other.seen
        }
        pub fn friend_signs_here(paired: bool, signs: bool) -> bool {
            !paired && signs
        }
        pub fn friend_can_vouch(paired: bool, signs: bool, state: &str) -> bool {
            friend_signs_here(paired, signs) && state == YES
        }
        /// Subscriptions in the order opened. Looking at a live card again leaves it in place.
        pub fn friend_vouch_watch(id: &str, watching: Vec<&str>) -> Option<VouchWatch> {
            const MOST: usize = 8;
            if watching.contains(&id) {
                return None;
            }
            Some(VouchWatch { close: (watching.len() >= MOST).then(|| watching[0].to_owned()) })
        }
        pub fn introduction_limits() -> IntroductionLimits {
            IntroductionLimits {
                lifetime: introductions::LASTS,
                question: introductions::QUESTION as u32,
                note: introductions::NOTE as u32,
                friends: introductions::FRIENDS as u32,
            }
        }
        pub fn introduction_waits(role: IntroRole, offered: bool, approved: bool, connected: bool) -> bool {
            !connected && if role == IntroRole::Mutual { !offered } else { offered && !approved }
        }
        pub fn friend_group_chosen(chosen: Vec<ChosenFriend>, current: Vec<ChosenFriend>) -> Vec<String> {
            let now: HashMap<_, _> = current.into_iter().map(|it| (it.address, it.id)).collect();
            chosen.into_iter().filter(|it| now.get(&it.address) == Some(&it.id)).map(|it| it.address).collect()
        }
        /// A lookup belongs to one chosen network and one account and workspace on it.
        pub fn contact_current(
            generation: u32,
            current: u32,
            ready: bool,
            same_network: bool,
            same_account: bool,
            scope: Option<&str>,
            scopes: Vec<&str>,
        ) -> bool {
            generation == current && ready && same_network && same_account && scope.is_none_or(|scope| scopes.contains(&scope))
        }
        pub fn contact_results(network: &str, found: Vec<InvitationContact>, hidden: Vec<&str>) -> Vec<u32> {
            let hidden: HashSet<_> = hidden.into_iter().collect();
            let mut rows = vec![];
            let mut by_key = HashMap::new();
            for (i, one) in found.into_iter().enumerate() {
                if one.network != network || hidden.contains(one.id.as_str()) {
                    continue;
                }
                let at = *by_key.entry((one.workspace, one.id)).or_insert_with(|| {
                    rows.push(0);
                    rows.len() - 1
                });
                rows[at] = i as u32;
            }
            rows
        }
        pub fn contact_open(network: &str, id: &str, hidden: bool, confirmed: bool) -> bool {
            !hidden && (network != "matrix" || !id.starts_with('@') || confirmed)
        }
        pub fn contact_number(name: &str, found: Vec<NamedPhone>) -> Option<String> {
            let mut same = found.into_iter().filter(|it| same_name(&it.name, name));
            let one = same.next()?;
            (same.next().is_none() && !one.address.is_empty()).then_some(one.address)
        }
        pub fn contact_others(network: Option<&str>, id: &str, name: &str, listed: bool, all: Vec<ReachedPerson>) -> Option<OtherReaches> {
            let here = |r: &PersonReach| found_here(r, network, id);
            let at = all
                .iter()
                .position(|person| person.reaches.iter().any(here))
                .or_else(|| if listed { None } else { all.iter().position(|person| same_name(&person.name, name)) })?;
            let reaches = all[at]
                .reaches
                .iter()
                .enumerate()
                .filter(|(_, r)| !here(r) && (network.is_none() || r.network.as_deref() != network))
                .map(|(i, _)| i as u32)
                .collect();
            Some(OtherReaches { person: at as u32, reaches })
        }
        /// One entry per phone number. A username friend who is also on the phone appears just once.
        pub fn invite_candidates(friends: Vec<Invitable>, phone: Vec<InviteContact>, typed: &str) -> Vec<InviteCandidate> {
            let query = trim(typed).to_lowercase();
            let name = query.replace('@', "");
            let sought = Sought::new(typed);
            let listed: HashSet<_> = friends.iter().map(|one| one.id.as_str()).collect();
            let mut first = Vec::new();
            for it in &friends {
                if it.beyond || !(it.name.to_lowercase().contains(&query) || it.username.to_lowercase().contains(&name)) {
                    continue;
                }
                first.push(InviteCandidate {
                    key: format!("b:{}", it.id),
                    name: it.name.clone(),
                    id: Some(it.id.clone()),
                    number: None,
                    on_app: true,
                    contact: None,
                });
            }
            let mut rest = vec![];
            let mut numbers = HashSet::new();
            for (i, it) in phone.into_iter().enumerate() {
                let key = last_ten(&it.number);
                if !key.is_empty() && !numbers.insert(key.clone()) {
                    continue;
                }
                if it.friend && it.id.as_deref().is_some_and(|id| listed.contains(id)) {
                    continue;
                }
                if !matches_contact(&sought, &it) {
                    continue;
                }
                let key = if key.is_empty() { it.number.clone() } else { key };
                let one = InviteCandidate {
                    key: format!("n:{key}"),
                    name: it.name,
                    id: None,
                    number: Some(it.number),
                    on_app: it.friend,
                    contact: Some(i as u32),
                };
                if it.friend { first.push(one) } else { rest.push(one) }
            }
            first.sort_by_cached_key(|it| it.name.to_lowercase().encode_utf16().collect::<Vec<_>>());
            let digits = last_ten(typed);
            if !digits.is_empty() && !numbers.contains(&digits) && query.chars().all(|c| c.is_ascii_digit() || is_gap(c) || "()+.-".contains(c)) {
                first.push(InviteCandidate {
                    key: format!("n:{digits}"),
                    name: query.clone(),
                    number: Some(query),
                    id: None,
                    on_app: false,
                    contact: None,
                });
            }
            first.extend(rest);
            first
        }
        /// Re-evaluate the picks against the unfiltered list. A number typed and picked is still picked.
        pub fn invite_picked(all: Vec<InviteCandidate>, typed: Vec<InviteCandidate>, chosen: Vec<&str>) -> Vec<InviteCandidate> {
            let mut known: HashMap<_, _> = typed
                .into_iter()
                .filter(|it| it.number.is_some() && it.contact.is_none() && it.id.is_none())
                .chain(all)
                .map(|it| (it.key.clone(), it))
                .collect();
            chosen.into_iter().filter_map(|key| known.remove(key)).collect()
        }
        pub fn invite_delivery(chosen: Vec<InviteCandidate>, inside: Vec<&str>, confirmed: bool, can_text: bool) -> InviteDelivery {
            let mut friends = vec![];
            let mut texts = vec![];
            for one in chosen {
                if let Some(id) = one.id {
                    if !inside.contains(&id.as_str()) {
                        friends.push(id)
                    }
                } else if one.number.is_some() {
                    texts.push(one)
                }
            }
            let action = if texts.is_empty() {
                if friends.is_empty() { "none" } else { "send" }
            } else if !confirmed {
                "ask"
            } else if can_text {
                "send"
            } else {
                "share"
            };
            InviteDelivery { action: action.into(), friends, texts }
        }
    }
    watch {
        pub fn friend_outdated(core: &Core, id: &str, at: i64) -> bool {
            friend_obsolete(at, core.people.gone.at(id), core.people.is_retired(id), core.people.is_past(id))
        }
    }
    feed {
        /// The phone still reads this exact JSON while the app is closed. Changes solely to
        /// reachability, claims or other temporary state do not rewrite the list.
        pub fn friends_kept(core: &Core, first: bool) -> Option<String> {
            let people = &core.people;
            if !people.ready || !(first || people.changed_for_disk()) {
                return None;
            }
            let rows = people.all.iter().map(|it| {
                let mut row = it.friend.line();
                for (name, photo) in [("p", &it.friend.picture), ("bp", &it.friend.banner)] {
                    if !photo.is_empty() {
                        row.set(name, photo.as_str())
                    }
                }
                Json::Map(row)
            });
            Some(Json::List(rows.collect()).to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::people::{outside::AccountKey, people_begin};

    #[test]
    fn only_an_unknown_person_found_here_can_have_a_price() {
        assert!(friend_query("may@").is_none());
        assert_eq!(friend_query(" @Maya@relay.example ").unwrap().name, "maya@relay.example");
        let pick = |found, known, store| {
            friend_request_choice(FriendRequestOptions { found, known, queued: true, id: Some("id"), price: 500, spends: true, store, holds: true })
        };
        assert_eq!(pick("elsewhere", None, false).price, 0);
        assert_eq!(pick("someone", None, true).price, 0);
        assert_eq!(pick("someone", Some(ASKED), false).action, "queued");
        assert_eq!(pick("someone", Some(INVITED), false).action, "accept");
        assert_eq!(pick("someone", Some(YES), false).price, 0);
        let offer = pick("someone", None, false);
        assert!(friend_payment(offer.clone(), "maya", Some("maya"), Some("other"), "receipt").is_none());
        assert!(friend_payment(offer.clone(), "maya", Some("sam"), Some("id"), "receipt").is_none());
        let send = friend_payment(offer, "maya", Some("maya"), Some("id"), "receipt").unwrap();
        assert_eq!((send.name.as_str(), send.id.as_str(), send.amount, send.receipt.as_str()), ("maya", "id", 500, "receipt"));
    }

    #[test]
    fn one_person_once_and_the_number_typed_is_remembered() {
        let friend = Invitable { id: "maya".into(), name: "Maya".into(), username: "maya".into(), beyond: false };
        let phone = |name: &str, n: &str, id: Option<&str>| InviteContact {
            name: name.into(),
            number: n.into(),
            friend: id.is_some(),
            id: id.map(str::to_owned),
            contacts: vec![],
        };
        let contacts = vec![
            phone("Sam", "(555) 010-0001", None),
            phone("Also Sam", "+1 555 010-0001", None),
            phone("Maya again", "5550100002", Some("maya")),
            phone("Alex", "5550100003", Some("alex")),
        ];
        let rows = invite_candidates(vec![friend], contacts, "");
        assert_eq!(rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["Alex", "Maya", "Sam"]);
        let typed = invite_candidates(vec![], vec![], "+1 555 010 0004");
        let picked = invite_picked(rows, typed, vec!["n:5550100004", "b:maya", "b:gone", "n:5550100003"]);
        assert_eq!(picked.len(), 3);
        assert_eq!(invite_delivery(picked.clone(), vec![], false, true).action, "ask");
        let send = invite_delivery(picked, vec!["maya"], true, false);
        assert_eq!(send.action, "share");
        assert_eq!(send.texts[0].number.as_deref(), Some("+1 555 010 0004"));
        assert!(send.friends.is_empty());
    }

    #[test]
    fn everyone_is_kept_as_the_phone_expects() {
        let mut c = Core::default();
        let list = r#"[{"u":"maya","i":"a","k":"k","n":"Maya","b":"","s":"yes","a":4,"extra":"new","p":"AA==","bp":"BB=="}]"#;
        people_begin(&mut c, AccountKey { id: "my".into(), key: "key".into() }, list);
        let stored = friends_kept(&c, true).unwrap();
        assert_eq!(stored, list);
        people_begin(&mut c, AccountKey { id: "my".into(), key: "key".into() }, &stored);
        assert_eq!(friends_kept(&c, true).as_deref(), Some(list));
    }

    #[test]
    fn a_contact_stays_on_the_network_and_account_searched() {
        let person = |network: &str, id: &str| InvitationContact { network: network.into(), id: id.into(), workspace: None };
        let matches = vec![person("matrix", "a"), person("matrix", "b"), person("signal", "c"), person("matrix", "d"), person("matrix", "a")];
        assert_eq!(contact_results("matrix", matches, vec!["b"]), [4, 3]);
        assert!(!contact_current(1, 1, true, true, false, None, vec![]));
        assert!(!contact_current(1, 1, true, true, true, Some("old"), vec!["new"]));
        assert!(!contact_open("matrix", "@a", false, false));
        assert!(contact_open("matrix", "@a", false, true));
        assert!(!contact_open("matrix", "@a", true, true));
        assert!(!friend_block_choice(None, false, true, false).archive);
        assert!(friend_block_choice(Some("matrix"), false, true, false).archive);
        assert!(!friend_block_choice(Some("telegram"), false, false, true).archive);
    }

    /// The lookup source and the number of calls to the other networks were recorded
    /// with the v0.16.6 Presence methods and two local directory stand-ins.
    #[test]
    fn a_live_status_skips_the_other_networks() {
        use PresenceLookup::*;
        for (address, expected) in
            [("@maya", Username), ("@maya:here", Username), ("a:other", Other), ("+1-222", Phone), ("", Phone), (" @maya", Phone)]
        {
            assert_eq!(friend_presence_lookup(address), expected);
        }
        for (online, busy, away, asks) in [(true, false, false, 0), (false, true, false, 0), (false, false, true, 0), (false, false, false, 1)] {
            let own = PersonPresence { online, busy, away, seen: None };
            assert_eq!(u32::from(!friend_live_presence(own)), asks);
        }
    }

    #[test]
    fn a_status_chosen_here_wins_and_a_remote_one_is_never_shown_as_local() {
        let away = PersonPresence { online: false, busy: false, away: true, seen: Some(2) };
        let online = PersonPresence { online: true, busy: false, away: false, seen: Some(3) };
        assert!(friend_presence(Some(away.clone()), Some(online.clone()), false));
        assert!(!friend_presence(Some(away), Some(online), true));
        assert!(introduction_waits(IntroRole::Mutual, false, false, false));
        assert!(introduction_waits(IntroRole::Guest, true, false, false));
        assert!(!introduction_waits(IntroRole::Guest, true, true, false));
        assert!(!introduction_waits(IntroRole::Asker, true, false, true));
    }

    #[test]
    fn a_card_is_watched_in_the_order_opened_including_the_accounts_own_card() {
        let data = Json::read(include_str!("../../vectors/friend_actions_v1.json")).unwrap();
        let mut active = Vec::new();
        for entry in data.get("watch").unwrap().list().unwrap() {
            let [id, after] = entry.list().unwrap() else { panic!() };
            let id = id.str().unwrap();
            if let Some(action) = friend_vouch_watch(id, active.clone()) {
                if let Some(close) = action.close {
                    assert_eq!(active.remove(0), close);
                }
                active.push(id);
            }
            assert_eq!(active, after.list().unwrap().iter().map(|s| s.str().unwrap()).collect::<Vec<_>>());
        }
    }
}
