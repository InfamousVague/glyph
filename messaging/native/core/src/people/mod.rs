//! Friends by username: who asks whom, who said yes, who is blocked and who moved to new keys; what they say of themselves
//! and whom they vouch for; where they live; introductions between them; and whether a name still leads to whom it did.
//!
//! The list is kept by whoever runs the core, because a phone reads it while the app is closed: [`friend_list`] gives it
//! line by line, only who changed. What is heard of someone counts only as far as a seal or a signature goes.
pub mod choices;
pub mod desktop;
mod devices;
pub mod friend;
pub mod homes;
mod introductions;
mod list;
mod name_watch;
pub mod new_devices;
pub mod outside;
pub mod profile;
mod requests;
pub(crate) use requests::is_key_of;
#[cfg(test)]
mod tests;

use crate::json::{Json, Map};
use crate::money::spending;
use crate::net::{self, moves};
use crate::running::{Core, Engine};
use crate::signed::{Move, Vouches};
use crate::time::MINUTE;
use crate::{calls, names, wire};
use introductions::{Introductions, Intros};
use list::{Gone, Held};
pub use list::{join, stood};
pub use name_watch::NameChange;
use name_watch::{Names, NamesWatched};
use new_devices::NewDevices;
use outside::{AccountKey, Moved, MyProfile, RelayHere};

/// How long after its beginning the app says what waits to be said, and how often then.
const BEGIN_AFTER: i64 = 15_000;
const EVERY: i64 = 5 * MINUTE;
const START: &str = "people: start";
const AGAIN: &str = "people: again";
const ARRIVE: &str = "people: at another relay";

/// Everyone this account knows by username.
#[derive(Default)]
pub struct People {
    /// Whether what was kept has been read. Until then nothing is known, and nothing is kept over it.
    pub ready: bool,
    /// A paired desktop owes a fresh request for the phone's list this turn.
    desktop_due: bool,
    profile_devices: Option<(u32, u32)>,
    /// Whether they are nobody's: it is not known yet whose, or the account left this device. There are no introductions
    /// then, and no names are asked about.
    nobodys: bool,
    me: AccountKey,
    mine: Option<MyProfile>,
    /// None where the app is linked to none.
    relay: Option<RelayHere>,
    moved: Vec<Moved>,
    all: Vec<Held>,
    gone: Gone,
    /// Who went from the list since it was last told.
    left: Vec<String>,
    homes: homes::Homes,
    wallet: profile::Wallet,
    vouches: Vouches,
    devices: devices::Devices,
    intros: Intros,
    names: Names,
    new_devices: new_devices::Known,
    /// The time as what is shown goes by it, which is a few minutes behind at most: a watch may not go by the clock.
    minute: i64,
}

impl People {
    /// Whether friends do not see who vouches for this account; none before that is known.
    pub fn hides_vouches(&self) -> Option<bool> {
        self.ready.then(|| self.vouches.are_hidden())
    }
    /// Whether these are the friends of this account, as they were kept.
    pub fn is_of(&self, me: &str) -> bool {
        self.ready && !self.nobodys && self.me.id == me
    }
}
impl Engine for People {
    fn settle(&mut self) {
        self.desktop_due = false;
        self.told();
    }
}

wire! {
    pub struct WalletSaid {
        pub chain: i64,
        pub address: String,
    }
    /// Someone in the list of friends.
    pub struct FriendRow {
        /// The name of their account.
        pub id: String,
        /// How they are kept, where that changed: a JSON object, to which the pictures go as `p` and `bp`.
        pub line: Option<String>,
        /// Their pictures in base64, where those changed.
        pub picture: Option<String>,
        pub banner: Option<String>,
        /// Their wallet, where they signed that it is.
        pub wallet: Option<WalletSaid>,
        /// The host of the relay they are on, where that is another; and whether it is on a network of its own.
        pub relay: String,
        pub beyond: bool,
        /// What was last sent to them there did not reach it.
        pub unreached: bool,
        /// The accounts that claim to be them now, where the person has to choose.
        pub claims: Vec<AccountKey>,
    }
    /// Someone under a username, and since when.
    pub struct NamedSince {
        pub username: String,
        pub at: i64,
    }
    /// Who changed in the list of friends. All of them are said once, `whole`, and then only those.
    pub struct FriendList {
        pub whole: bool,
        /// A changed list that needs to reach the phone's key store.
        pub save: bool,
        /// Authoritative order after applying this batch of row and media changes.
        pub order: Vec<String>,
        pub friends: Vec<FriendRow>,
        /// Who is to be taken out of it before those are put in.
        pub gone: Vec<String>,
    }
    /// Who vouches for someone, and until when this account does.
    pub struct FriendVouches {
        pub by: Vec<String>,
        pub until: Option<i64>,
    }
    /// How something a person did came out.
    pub struct Did {
        /// Why it was not done; none where it was.
        pub no: Option<No>,
        /// The account it was about, the name as it was typed, and the relay it was typed with.
        pub id: String,
        pub name: String,
        pub host: String,
        /// In how many minutes the directory may be asked again.
        pub minutes: u32,
        /// What the directory said was wrong.
        pub words: String,
    }
}

names! {
    /// Why something a person did was not done.
    pub enum No {
        /// They have no username of their own yet.
        ChooseName,
        NotAnAddress,
        /// There is no relay that others can be asked through.
        Unlinked,
        Nobody,
        /// Nobody was asked: the username is on another relay, which is asked when they are added.
        Elsewhere,
        /// Their relay passes nothing to other relays.
        NotPassedOn,
        /// They never said where they live.
        OldVersion,
        /// The directory gives another key than the link they were added by.
        OtherKey,
        /// It is this account.
        You,
        /// The username of the request is somebody else's.
        NotTheirs,
        /// The directory does not know the username of the request.
        Unknown,
        /// The directory was asked too often within the hour.
        Busy,
        /// It could not be asked whose the username of the request is.
        CannotCheck,
        /// It could not be asked: `words` says why, where it is known.
        Trouble,
        /// There is no such request any more.
        NotHere,
        /// Only a friend can be vouched for.
        OnlyFriends,
        /// The key could not sign.
        NotSigned,
        /// The introduction is over, or cannot be.
        Gone,
        /// The question is empty or too long, or it was put to nobody or to too many.
        Question,
        /// This person takes no messages from people who are no friends.
        Settings,
    }
}

impl Did {
    fn of(id: &str) -> Self {
        Self { no: None, id: id.into(), name: String::new(), host: String::new(), minutes: 0, words: String::new() }
    }

    fn no(no: No) -> Self {
        Self { no: Some(no), ..Self::of("") }
    }
}

calls! {
    now {
        /// Which of some friends are shown, by their places among them: of those under one username, the newest.
        pub fn friends_shown(all: Vec<NamedSince>) -> Vec<u32> {
            list::shown(all.iter().map(|it| (&*it.username, it.at)))
        }
    }
    turn {
        /// Begins as the account `me`, with the list of friends as it was kept, and before anything else here is asked.
        pub fn people_begin(core: &mut Core, me: AccountKey, list: &str) {
            let left = Vec::from_iter(core.people.all.iter().map(|it| it.friend.id.clone()));
            left.iter().for_each(|id| crate::net::homes::friend_gone(core, id));
            let own = |name: &str| core.kept(&format!("{name}:{}", me.id));
            *core.people = People {
                ready: true,
                nobodys: me.id.is_empty(),
                minute: core.now,
                left,
                gone: Gone::read(core.kept("buddies_gone")),
                homes: homes::Homes::read(own("buddies_home_told2")),
                wallet: profile::Wallet::read(own("buddies_wallet"), &me.id, &me.key),
                vouches: Vouches::read(&me.id, &me.key, own("vouches")),
                devices: devices::Devices::read(core.kept("me_untold")),
                intros: Intros::read(own("introductions"), core.now),
                names: name_watch::read(core, &me.id),
                new_devices: new_devices::read(core),
                me,
                ..People::default()
            };
            for friend in friend::read_list(list) {
                core.people.set(friend);
            }
            homes::route_all(core);
            moves::tell_soon(core);
            spending::tell_friends(core);
            relay_is(core);
            crate::me::mine(core, true);
        }
        /// Has what waits be said, in a moment and then every few minutes: the app runs with this account from now on.
        pub fn people_start(core: &mut Core) {
            profile::tell_vouches_if_owed(core);
            core.later(START, BEGIN_AFTER, begun);
            core.later(AGAIN, EVERY, again);
        }
        /// Lets go of everyone, and of all that was to be done.
        pub fn people_end(core: &mut Core) {
            *core.people = People::default();
            core.none_later("people: ");
        }
        /// What this account says of itself, whenever something of it changed.
        pub fn people_mine(core: &mut Core, mine: MyProfile) {
            let renamed = core.people.mine.as_ref().is_some_and(|it| it.username != mine.username);
            let devices = mine.devices;
            if !profile_changed(&mut core.people.mine, mine) {
                return;
            }
            core.people.names.lookups.share(devices);
            if renamed {
                name_watch::renamed(core);
            }
            list::changed(core);
        }
        /// A part of the profile was changed by the person on this device, after [`people_mine`] was told so: `words`,
        /// `picture`, `banner` or `callsign`. The account's other devices are told.
        pub fn people_changed_mine(core: &mut Core, part: &str) {
            devices::part_changed(core, part);
        }
        /// Finds out who has a username, which [`outside::friend_did`] answers with their account, or why it has none.
        pub fn friend_find(core: &mut Core, number: u32, username: &str) {
            requests::find(core, number, username);
        }
        /// Asks someone to be friends, or says yes where they asked already. A link says how the name of their account has
        /// to begin (`key`); `pay` is what was paid to ask, empty for nothing.
        pub fn friend_add(core: &mut Core, number: u32, username: &str, key: Option<&str>, pay: &str) {
            requests::add(core, number, username, key.map(Into::into), pay.into());
        }
        pub fn friend_accept(core: &mut Core, number: u32, id: &str) {
            requests::accept(core, Some(number), id);
        }
        pub fn friend_decline(core: &mut Core, number: u32, id: &str) {
            requests::decline(core, number, id.into());
        }
        /// Lets go of a friend, who is told.
        pub fn friend_remove(core: &mut Core, number: u32, id: &str) {
            requests::remove(core, number, id.into());
        }
        /// Blocks an account. Its key and username are for one that is not in the list.
        pub fn friend_block(core: &mut Core, number: u32, id: &str, key: &str, username: &str) {
            requests::shut_out(core, number, id.into(), key.into(), username);
        }
        pub fn friend_unblock(core: &mut Core, id: &str) {
            list::let_go(core, id);
        }
        /// Says which of the accounts that claim to be a friend is the friend. The others are blocked.
        pub fn friend_choose(core: &mut Core, id: &str, to: &str) {
            requests::choose(core, id, to);
        }
        /// Vouches for a friend, or takes it back.
        pub fn friend_vouch(core: &mut Core, number: u32, id: &str, on: bool) {
            profile::vouch(core, number, id, on);
        }
        /// Whether friends are told who vouches for this account.
        pub fn vouches_hide(core: &mut Core, hide: bool) {
            profile::hide_vouches(core, hide);
        }
        /// Tells every friend the profile as it is now.
        pub fn friends_tell(core: &mut Core) {
            profile::share(core);
        }
        /// Tells a friend in the clear that this account goes on under new keys, whose signed word is `statement`: nothing they
        /// seal can be opened there yet.
        pub fn friend_tell_move(core: &mut Core, number: u32, id: &str, statement: &str) {
            requests::tell_move(core, number, id, statement);
        }
        /// Announces the move to everyone eligible when this request starts. Already delivered ids survive retries.
        pub fn friend_tell_moves(core: &mut Core, number: u32, statement: &str, done: Vec<String>) {
            requests::tell_moves(core, number, statement, done);
        }
        /// Tells every friend what this person plays or listens to, as a JSON object; nothing, where it is empty.
        pub fn friends_tell_playing(core: &mut Core, playing: &str) {
            profile::say_playing(core, playing);
        }
        /// Joins a list of friends that another device or a copy of the account held, and `gone`, whom it let go of and
        /// when, to the one here. How many friends are new.
        pub fn friends_join(core: &mut Core, list: &str, gone: &str) -> u32 {
            list::join(core, friend::read_list(list), Gone::read(gone))
        }
        /// Puts a question to friends: whether they know somebody for it.
        pub fn introduction_ask(core: &mut Core, number: u32, question: &str, friends: Vec<String>) {
            introductions::ask(core, number, question, friends);
        }
        /// Offers the friend `candidate` for the question of an introduction, with a word about them.
        pub fn introduction_offer(core: &mut Core, number: u32, id: &str, candidate: &str, note: &str) {
            introductions::offer(core, number, id, candidate, note);
        }
        pub fn introduction_accept(core: &mut Core, number: u32, id: &str) {
            introductions::accept(core, number, id);
        }
        pub fn introduction_close(core: &mut Core, id: &str) {
            introductions::close(core, id);
        }
        /// Lets go of what is only this account's own: its introductions and what the watch on names found.
        pub fn people_forget(core: &mut Core) {
            core.people.nobodys = true;
            introductions::forget(core);
            name_watch::forget(core);
        }
    }
    watch {
        /// Who vouches for someone; for this account, where `id` is empty.
        pub fn friend_vouches(core: &Core, id: &str) -> FriendVouches {
            core.people.vouches_of(id)
        }
        /// Whether friends are not told who vouches for this account.
        pub fn vouches_hidden(core: &Core) -> bool {
            core.people.vouches.are_hidden()
        }
        pub fn introductions(core: &Core) -> Introductions {
            core.people.introductions()
        }
        /// The friends who can be asked for an introduction, or introduced.
        pub fn introducible(core: &Core) -> Vec<String> {
            core.people.to_introduce()
        }
        pub fn names_watched(core: &Core) -> NamesWatched {
            core.people.names_watched()
        }
        /// When new devices of a friend's were heard from, the oldest first.
        pub fn friend_devices(core: &Core, id: &str) -> Vec<NewDevices> {
            core.people.new_devices.notes(id)
        }
    }
    feed {
        /// Everyone in the list of friends, in the order they came to it.
        pub fn friend_list(core: &Core, first: bool) -> Option<FriendList> {
            let people = &core.people;
            let friends = Some(people).filter(|it| it.ready)?.rows(first);
            (first || !friends.is_empty() || !people.left.is_empty()).then(|| FriendList {
                whole: first, save: !first && people.changed_for_disk(),
                order: people.all.iter().map(|it| it.friend.id.clone()).collect(),
                friends, gone: people.left.clone(),
            })
        }
    }
}

/// A host can repeat its snapshot on every lookup. Pictures are sent separately
/// only when they change. Compare the other fields without copying that media.
fn profile_changed(old: &mut Option<MyProfile>, next: MyProfile) -> bool {
    let previous = old.as_mut().and_then(|it| it.pictures.take());
    let changed = next.pictures.is_some() || old.as_ref() != Some(&next);
    *old = Some(MyProfile { pictures: next.pictures.or(previous), ..next });
    changed
}

/// The kinds of envelope that are for here, besides what each device says as it comes.
pub const KINDS: [&str; 10] = ["hello", "moved", "buddy", "home", "vouch", "name", introductions::KIND, "vouch-mine", "profile-mine", "home-mine"];

/// Something came that is for here, and whether it was `sealed` by the account `from`.
pub fn hear(core: &mut Core, from: &str, kind: &str, body: &Json, sealed: bool) {
    let mine = from == core.people.me.id;
    match kind {
        "moved" => heard_move(core, body),
        "hello" if !sealed && !mine => requests::asked(core, from, body),
        _ if !sealed => {}
        "vouch-mine" if mine => devices::heard_vouches(core, body),
        "profile-mine" if mine => devices::heard_profile(core, body),
        "home-mine" if mine => homes::heard_own(core, body.get("rec")),
        outside::OWN_HELLO if mine => devices::came(core, body.get_str("d").unwrap_or_default()),
        "buddy" => profile::heard(core, from, body),
        "home" => homes::heard(core, from, body),
        "vouch" => profile::heard_vouch(core, from, body),
        "name" => name_watch::heard(core, from, body),
        introductions::KIND => introductions::heard(core, from, body),
        _ => {}
    }
}

/// The relay this account is signed in to may be another, or may have come or gone.
pub fn relay_is(core: &mut Core) {
    let relay = net::homes::link(core).map(RelayHere::of);
    if core.people.ready && core.people.relay != relay {
        relay_now(core, relay);
    }
}

fn relay_now(core: &mut Core, relay: Option<RelayHere>) {
    let people = &mut *core.people;
    let had = std::mem::replace(&mut people.relay, relay);
    people.place_all();
    let Some(relay) = people.relay.as_ref() else { return };
    let another = had.as_ref().is_none_or(|had| had.dialled != relay.dialled);
    if relay.up && (another || had.is_some_and(|had| !had.up)) {
        name_watch::signed_in(core);
    }
    if another {
        // Not as the list begins: what it is then is taken for what the phone keeps.
        core.later(ARRIVE, 0, homes::arrive);
    }
    homes::tell_soon(core);
    list::changed(core);
}

/// Every account known to have started over with new keys.
pub fn people_moved(core: &mut Core, moved: Vec<Moved>) {
    core.people.moved = moved;
    if core.people.ready {
        list::fold_moves(core);
        list::changed(core);
    }
}

/// An account said that it started over with new keys. Only that of somebody known here is of any use.
fn heard_move(core: &mut Core, body: &Json) {
    let Some(moved) = body.get("m") else { return };
    let old = moved.get_str("o").unwrap_or_default();
    let known = old == core.people.me.id || core.people.all.iter().any(|it| it.friend.id == old || it.friend.was.iter().any(|was| was == old));
    if known && Move::check(moved, core.now, None).is_some() {
        moves::hear(core, moved);
    }
}

fn begun(core: &mut Core) {
    say_what_waits(core, false);
}

fn again(core: &mut Core) {
    core.later(AGAIN, EVERY, again);
    core.people.minute = core.now;
    say_what_waits(core, true);
    homes::tell_soon(core);
}

/// Says what waited for the app to run, or what nobody answered. `in_turn`: see [`requests::ask_again`].
fn say_what_waits(core: &mut Core, in_turn: bool) {
    introductions::retry(core);
    requests::ask_again(core, in_turn);
    requests::check_all(core);
    devices::ask(core);
    profile::tell_wallet(core);
    devices::tell_untold(core);
}

/// What a kept object holds in the list `name`, and in the object `name`; nothing where there is none.
fn listed<'a>(all: &'a Json, name: &str) -> &'a [Json] {
    all.get(name).and_then(Json::list).unwrap_or_default()
}

fn under<'a>(all: &'a Json, name: &str) -> &'a [(String, Json)] {
    all.get(name).map_or(&[], Json::members)
}

/// The whole numbers of an object, each with the name it is under.
fn numbers(all: &[(String, Json)]) -> impl Iterator<Item = (String, i64)> {
    all.iter().filter_map(|(name, it)| Some((name.clone(), it.int()?)))
}

fn write_numbers<'a>(all: impl IntoIterator<Item = (&'a String, &'a i64)>) -> Json {
    Json::Map(Map(all.into_iter().map(|(name, it)| (name.clone(), (*it).into())).collect()))
}

pub fn profile_ready(core: &Core) -> bool {
    core.people.ready && !core.people.nobodys
}
