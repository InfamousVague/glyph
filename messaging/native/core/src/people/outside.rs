//! What people ask of the parts of the app that this core does not know yet, and what is told of them here: the relay and
//! the routes, the accounts that moved to new keys, the person's own profile, and what the app shows, sounds and counts.
use crate::json::Json;
use crate::net;
use crate::net::board::{self, Letter, NetWent};
use crate::net::homes::{link, whois};
use crate::net::own::{self, By, OwnHow};
use crate::packets::envelope::Envelope;
use crate::packets::{Name, digits};
use crate::relays::address::{Hosted, canonical, hub_of_host};
use crate::relays::choice::{is_home, official};
use crate::relays::here::relay_names;
use crate::relays::link::{Link, LinkPhase};
use crate::running::{Core, net_key, whois_here};
pub use crate::running::{friend_did, friend_news, my_words_due, name_notice, sign};
use crate::{names, wire};
use std::vec::IntoIter;

/// The relay this account is signed in to.
#[derive(Clone, Debug, PartialEq)]
pub struct RelayHere {
    /// Where it says it is, and where it was dialled.
    pub address: String,
    pub dialled: String,
    /// Whether the account is signed in to it now.
    pub up: bool,
    /// Since when it runs, in milliseconds; 0 where it does not say.
    pub since: i64,
}

wire! {
    /// An account, and its key in base64.
    pub struct AccountKey {
        pub id: String,
        pub key: String,
    }
    /// An account that started over with new keys.
    pub struct Moved {
        pub old: String,
        /// Which one it is now, after every move there was. None where that is not certain.
        pub to: Option<AccountKey>,
        /// Those that claim to be it, where they are two or more and the person has not chosen yet.
        pub claims: Vec<AccountKey>,
    }
    /// One part of the person's own profile, and when it was last changed on any of the account's devices.
    pub struct ProfilePart {
        pub part: String,
        pub at: i64,
    }
    /// What this account says of itself.
    pub struct MyProfile {
        /// Empty where it has none.
        pub username: String,
        pub name: String,
        pub bio: String,
        pub status: String,
        /// The pictures, where one of them changed since they were last said.
        pub pictures: Option<MyPictures>,
        /// The accounts on other networks it shows, `{"github": "maya"}`.
        pub links: String,
        /// What it wears, and the links it put there itself, as they are sent.
        pub cosmetics: String,
        pub own: String,
        pub parts: Vec<ProfilePart>,
        /// Which of the account's devices this one is, and how many there are.
        pub device: u32,
        pub devices: u32,
    }
    /// The person's pictures, in base64: the small one, the sharp one, which is the same where there is no sharper, and the
    /// banner.
    pub struct MyPictures {
        pub picture: String,
        pub sharp: String,
        pub banner: String,
    }
    /// What became of something that was sent to someone.
    pub struct Went {
        pub sent: bool,
        /// Another relay took it for them.
        pub passed_on: bool,
        /// The relay keeps it until they are there.
        pub held: bool,
        /// They are there now.
        pub here: bool,
    }
    /// What a directory of usernames answered.
    pub struct WhoIs {
        /// Whose the name is; none where it is nobody's.
        pub who: Option<AccountKey>,
        /// Where they live, as they signed it; empty where that is not known.
        pub home: String,
        /// Whether this account's own relay answered for its own names.
        pub here: bool,
        /// Whether the relay they are on passes packets on to other relays.
        pub talks: bool,
        /// Why it could not be asked, in words for the person. Empty where it was.
        pub trouble: String,
        /// It could not, because this account has asked too often within the hour.
        pub too_many: bool,
    }
    /// What the directory of this account's own relay answered: whose the name is, or in words why it could not be asked.
    pub struct WhoHere {
        pub who: Option<AccountKey>,
        pub trouble: String,
    }
}

names! {
    /// How something goes to someone.
    pub enum Way {
        Sealed,
        /// Sealed, and with nothing in it that a phone is to be woken for.
        Quiet,
        /// Sealed, by the relay and by any other way that is open: for what a relay may not want them to know.
        Every,
        /// For whoever is on the way to read.
        Clear,
    }
    /// What happened between this account and someone, for the app to sound, count or pay for.
    pub enum FriendNews {
        /// They were asked to be friends, for the first time or again.
        Asked,
        AskedAgain,
        /// They ask.
        Asks,
        /// They said yes, or this person did.
        SaidYes,
        Accepted,
        Blocked,
        /// What they play or listen to now is said with it; empty for nothing.
        Plays,
    }
}

/// What a device of this account says when it comes.
pub const OWN_HELLO: &str = "mine-here";

#[allow(clippy::derivable_impls)] // the macro that makes it derives none
impl Default for AccountKey {
    fn default() -> Self {
        Self { id: String::new(), key: String::new() }
    }
}

/// Sends something to the account `to`, as an envelope of this kind.
pub fn say(core: &mut Core, to: &str, kind: &str, body: impl Into<Json>, way: Way, then: impl FnOnce(&mut Core, Went) + Send + 'static) {
    #[cfg(test)]
    if net::is_played(core) {
        let then = |core: &mut Core, went: Option<Went>| then(core, went.unwrap_or_else(Went::not));
        return crate::running::say(core, to, kind, &body.into().to_string(), way, then);
    }
    let Some(to) = digits(to) else { return then(core, Went::not()) };
    let envelope = Envelope::new(kind, body.into().into_map(), core.now);
    let only = vec![board::RELAY.into()];
    if way == Way::Clear {
        let letter = Letter { sealed: false, only: Some(only), ..Letter::new(to, None, envelope) };
        return post(core, vec![letter].into_iter(), false, then);
    }
    with_key(core, to, move |core, key| {
        let letter = Letter { quiet: way == Way::Quiet, only: Some(only), ..Letter::new(to, key, envelope) };
        if way != Way::Every {
            return post(core, vec![letter].into_iter(), false, then);
        }
        // Each on its own: they take it once.
        let by = |way: String| Letter { links_only: true, only: Some(vec![way]), ..letter.clone() };
        let letters = Vec::from_iter(board::free(core).into_iter().map(by));
        post(core, letters.into_iter(), false, then);
    });
}

/// Sends these, which are all to one account, one after the other. `sent`: one before them went.
fn post(core: &mut Core, mut left: IntoIter<Letter>, sent: bool, then: impl FnOnce(&mut Core, Went) + Send + 'static) {
    let Some(letter) = left.next() else { return then(core, Went { sent, ..Went::not() }) };
    let to = letter.to;
    let went = move |core: &mut Core, went: NetWent| {
        let sent = sent || went.via.is_some();
        if left.len() > 0 {
            return post(core, left, sent, then);
        }
        let (passed_on, here) = net::person(core, &to).map_or((false, false), |it| (it.crossed, it.here));
        then(core, Went { sent, passed_on, held: went.held, here });
    };
    board::send(core, letter, Box::new(went));
}

/// The key that something is sealed with for `who`. That of someone who was only just made a friend may not be told yet.
fn with_key(core: &mut Core, who: Name, then: impl FnOnce(&mut Core, Option<[u8; 32]>) + Send + 'static) {
    let key = move |core: &Core| core.net.board.keys.get(&who).copied();
    match key(core) {
        None if core.net.board.is_begun() => net_key(core, &crate::files::hex(&who), move |core, _| then(core, key(core))),
        key => then(core, key),
    }
}

/// Tells the account's other devices something of this kind: those that are away too, or only those that are there. Whether
/// it went.
pub fn send_mine(core: &mut Core, kind: &str, body: impl Into<Json>, keep: bool, then: impl FnOnce(&mut Core, bool) + Send + 'static) {
    #[cfg(test)]
    if net::is_played(core) {
        return crate::running::send_mine(core, kind, &body.into().to_string(), keep, |core, sent| then(core, sent == Some(true)));
    }
    let envelope = Envelope::new(kind, body.into().into_map(), core.now);
    let room = if keep { OwnHow::Kept } else { OwnHow::Live };
    own::tell(core, envelope, By::Any, Some(room), |core, went| then(core, went.via.is_some()));
}

/// Which of these accounts are there now.
pub fn friends_here(core: &mut Core, ids: Vec<String>, then: impl FnOnce(&mut Core, Vec<String>) + Send + 'static) {
    #[cfg(test)]
    if net::is_played(core) {
        return crate::running::friends_here(core, ids, |core, here| then(core, here.unwrap_or_default()));
    }
    let here = |id: &String| link(core).and_then(|it| it.person(id)).is_some_and(|it| it.here);
    let here = ids.into_iter().filter(here).collect();
    then(core, here);
}

/// Who has the username `name` on the relay `host`; where that is empty, on the network this account is on, where one name
/// is one person on all of its relays. `dial` where the person waits for it, so that a relay that is not connected is
/// dialled. None where it could not be asked at all.
pub fn who_is(core: &mut Core, name: &str, host: &str, dial: bool, then: impl FnOnce(&mut Core, Option<WhoIs>) + Send + 'static) {
    #[cfg(test)]
    if net::is_played(core) {
        return crate::running::who_is(core, name, host, dial, then);
    }
    let names = || link(core).and_then(|it| relay_names(it.here()));
    let Some(at) = Some(host.to_owned()).filter(|it| !it.is_empty()).or_else(names) else {
        if me::active(core) {
            return me::outside::lookup(core, name, then);
        }
        return whois_here(core, name, |core, said| {
            let who = |WhoHere { who, trouble }| WhoIs { who, home: String::new(), here: true, talks: true, ..WhoIs::no(trouble) };
            then(core, said.map(who));
        });
    };
    let through = !dial && !host.is_empty();
    whois(
        core,
        name,
        &at,
        through,
        Box::new(|core, said| {
            let who = match said {
                Ok(None) => WhoIs::no(String::new()),
                Ok(Some(it)) => {
                    let home = it.home.map(|home| home.to_json().to_string()).unwrap_or_default();
                    WhoIs { who: Some(AccountKey { id: it.id, key: it.key }), home, here: it.here, talks: it.talks, ..WhoIs::no(String::new()) }
                }
                Err(trouble) => WhoIs::no(trouble),
            };
            then(core, Some(who));
        }),
    );
}

impl Went {
    pub fn not() -> Self {
        Self { sent: false, passed_on: false, held: false, here: false }
    }
}

impl WhoIs {
    /// Nobody, or why not, where that has words.
    fn no(trouble: String) -> Self {
        let too_many = trouble.contains("Too many lookups");
        Self { who: None, home: String::new(), here: false, talks: true, trouble, too_many }
    }
}

impl RelayHere {
    /// The one that a link goes to.
    pub fn of(link: &Link) -> Self {
        let address = link.here().address().unwrap_or_default();
        Self { address, dialled: link.url.clone(), up: link.state == LinkPhase::Up, since: link.started_at }
    }

    /// Whether `address` is this relay, under any of its names.
    pub fn is_at(&self, address: &str) -> bool {
        let same = |here: &str| match (Hosted::read(here), Hosted::read(address)) {
            (Some(here), Some(it)) => here.relay == it.relay,
            (None, None) => canonical(here).is_some_and(|here| canonical(address) == Some(here)),
            _ => false,
        };
        same(&self.address) || same(&self.dialled) || (is_home(address) && is_home(&self.address) && is_home(&self.dialled))
    }

    /// Whether it is one of Uplink's.
    pub fn is_official(&self) -> bool {
        official(&self.dialled).is_some()
    }

    /// Whether `address` is on this relay's network: the relay itself, or both are Uplink's.
    pub fn is_near(&self, address: &str) -> bool {
        self.is_at(address) || (self.is_official() && official(address).is_some())
    }

    /// Whether `host`, as it is written after a username, is this relay. The first of Uplink's has the names of all of them.
    pub fn is_host(&self, host: &str) -> bool {
        hub_of_host(host).is_some_and(|hub| self.is_at(&hub) || (is_home(&hub) && self.is_near(&hub)))
    }

    pub fn is_near_host(&self, host: &str) -> bool {
        hub_of_host(host).is_some_and(|hub| self.is_near(&hub))
    }
}

use crate::{me, running};

pub fn my_part(core: &mut Core, part: &str, then: impl FnOnce(&mut Core, Option<Vec<String>>) + Send + 'static) {
    if me::active(core) { then(core, me::pieces(core, part)) } else { running::my_part(core, part, then) }
}

pub fn take_my_part(core: &mut Core, part: &str, at: i64, said: &str) {
    if me::active(core) {
        me::profile_take(core, part, at, said);
    } else {
        running::take_my_part(core, part, at, said)
    }
}

pub fn held_name(core: &mut Core, then: impl FnOnce(&mut Core, Option<String>) + Send + 'static) {
    if me::active(core) { me::outside::held_name(core, then) } else { running::held_name(core, then) }
}
