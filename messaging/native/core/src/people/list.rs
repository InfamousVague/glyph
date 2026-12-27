//! The list of friends: who is in it and who was let go of, what a list from elsewhere brings, and who is someone else
//! now. A block or a removal wins over any older list.
use super::friend::{ASKED, BLOCKED, CONTESTED, Friend, INVITED, WAS_MOST, YES};
use super::outside::{AccountKey, FriendNews, RelayHere, friend_news};
use super::requests::Waits;
use super::{FriendRow, People, WalletSaid, introductions, name_watch, new_devices, numbers, profile, write_numbers};
use crate::crypto::name_of;
use crate::json;
use crate::json::{Json, Map};
use crate::net::homes;
use crate::running::Core;
use crate::signed::tidy_username;
use crate::text::base64;
use std::collections::{HashMap, HashSet};

const GONE: &str = "buddies_gone";
const GONE_MOST: usize = 400;
/// What is looked at again after the list changed.
const CHANGED: &str = "people: the list changed";

/// Someone in the list, with what is known of them only while the app runs.
#[derive(Default)]
pub struct Held {
    pub friend: Friend,
    pub place: Place,
    /// What was last sent to them, who are on another relay, did not reach it.
    pub unreached: bool,
    /// The relay holds the request to them.
    pub waits: Option<Waits>,
    /// When they were last answered with where this account lives.
    pub answered: i64,
    /// When they vouched, or took it back, within the hour.
    pub vouched: Vec<i64>,
    /// What the next feed says of them.
    news: News,
}

#[derive(Default)]
struct News {
    any: bool,
    line: bool,
    picture: bool,
    banner: bool,
}

/// Where someone is, seen from the relay of this account.
#[derive(Clone, Copy, Default, PartialEq)]
pub enum Place {
    #[default]
    Here,
    /// On another relay of the same network.
    Near,
    /// On a network of its own.
    Beyond,
}

impl Place {
    fn of(friend: &Friend, relay: Option<&RelayHere>) -> Self {
        let homes = friend.homes();
        match relay {
            Some(relay) if !homes.is_empty() && !homes.iter().any(|home| relay.is_at(home)) => {
                if homes.iter().any(|home| relay.is_near(home)) {
                    Self::Near
                } else {
                    Self::Beyond
                }
            }
            _ => Self::Here,
        }
    }
}

impl Held {
    pub(super) fn changed_for_disk(&self) -> bool {
        self.news.line || self.news.picture || self.news.banner
    }

    /// Whether what is sent to them goes by another relay, or did not get to it.
    pub fn crosses(&self) -> bool {
        self.place != Place::Here || self.unreached
    }

    fn row(&self, people: &People, whole: bool) -> FriendRow {
        let (it, news) = (&self.friend, &self.news);
        let checked = it.wallet.as_ref().filter(|word| word.is_from(&it.id, &it.key));
        FriendRow {
            id: it.id.clone(),
            line: (whole || news.line).then(|| Json::Map(it.line()).to_string()),
            picture: (whole || news.picture).then(|| it.picture.clone()),
            banner: (whole || news.banner).then(|| it.banner.clone()),
            wallet: checked.map(|word| WalletSaid { chain: word.chain, address: word.address.clone() }),
            relay: if self.place == Place::Here { String::new() } else { it.home_host() },
            beyond: self.place == Place::Beyond,
            unreached: self.unreached,
            claims: if it.is(CONTESTED) { people.claims_of(it).to_vec() } else { Vec::new() },
        }
    }
}

/// When each was let go of that is not in the list any more, so that an older list does not bring them back.
#[derive(Default)]
pub struct Gone(Vec<(String, i64)>);

impl From<Vec<(String, i64)>> for Gone {
    fn from(all: Vec<(String, i64)>) -> Self {
        Self(all)
    }
}

impl Gone {
    pub fn read(kept: &str) -> Self {
        let kept = Json::read(kept).unwrap_or(Json::Null);
        Self(numbers(kept.members()).collect())
    }

    pub fn at(&self, id: &str) -> Option<i64> {
        self.0.iter().find(|(gone, _)| gone == id).map(|(_, at)| *at)
    }

    /// Notes one, and lets go of the oldest past what is kept.
    fn note(&mut self, id: &str, at: i64) {
        self.0.retain(|(gone, _)| gone != id);
        self.0.push((id.into(), at));
        if self.0.len() > GONE_MOST {
            let oldest = (0..self.0.len()).min_by_key(|&i| self.0[i].1).expect("more than none");
            self.0.remove(oldest);
        }
    }

    pub(super) fn write(&self) -> String {
        write_numbers(self.0.iter().map(|(id, at)| (id, at))).to_string()
    }
}

impl People {
    pub(super) fn changed_for_disk(&self) -> bool {
        !self.left.is_empty() || self.all.iter().any(Held::changed_for_disk)
    }

    pub fn held(&self, id: &str) -> Option<&Held> {
        self.all.iter().find(|it| it.friend.id == id)
    }

    pub fn held_mut(&mut self, id: &str) -> Option<&mut Held> {
        self.all.iter_mut().find(|it| it.friend.id == id)
    }

    pub fn get(&self, id: &str) -> Option<&Friend> {
        Some(&self.held(id)?.friend)
    }

    /// Someone who is a friend.
    pub fn friend(&self, id: &str) -> Option<&Friend> {
        self.get(id).filter(|it| it.is(YES))
    }

    pub fn friends(&self) -> impl Iterator<Item = &Held> {
        self.all.iter().filter(|it| it.friend.is(YES))
    }

    /// The friends that are shown: one for each username.
    pub fn shown(&self) -> Vec<&Friend> {
        let all = Vec::from_iter(self.friends().map(|it| &it.friend));
        shown(all.iter().map(|it| (&*it.username, it.at))).into_iter().map(|i| all[i as usize]).collect()
    }

    pub fn blocked(&self) -> HashSet<String> {
        self.all.iter().filter(|it| it.friend.is(BLOCKED)).map(|it| it.friend.id.clone()).collect()
    }
    pub fn friend_ids(&self) -> Vec<String> {
        self.friends().map(|it| it.friend.id.clone()).collect()
    }

    /// The newest friend under a username, where several have it.
    pub fn standing(&self, username: &str) -> Option<&Friend> {
        let name = tidy_username(username);
        let under = self.friends().map(|it| &it.friend).filter(|it| tidy_username(&it.username) == name);
        under.reduce(|had, it| if it.at > had.at { it } else { had })
    }

    pub fn my_name(&self) -> &str {
        self.mine.as_ref().map_or("", |it| &it.username)
    }

    pub fn is_unreached(&self, id: &str) -> bool {
        self.held(id).is_some_and(|it| it.unreached)
    }

    pub fn set_unreached(&mut self, id: &str, unreached: bool) {
        if let Some(held) = self.held_mut(id).filter(|it| it.unreached != unreached) {
            held.unreached = unreached;
            held.news.any = true;
        }
    }

    /// Whether the account `id` started over with new keys, or is one that a friend was before.
    pub(super) fn is_past(&self, id: &str) -> bool {
        self.moved.iter().any(|it| it.old == id) || self.all.iter().any(|it| it.friend.was.iter().any(|was| was == id))
    }

    /// Whether a friend in an older backup can still be taken in.
    pub fn takes_back(&self, one: &Json) -> bool {
        Friend::read(one).is_some_and(|it| self.gone.at(&it.id).is_none_or(|gone| gone < it.at) && !self.is_past(&it.id))
    }

    pub fn is_retired(&self, id: &str) -> bool {
        self.moved.iter().any(|it| it.old == id)
    }

    /// The accounts that claim to be the friend now.
    pub fn claims_of(&self, friend: &Friend) -> &[AccountKey] {
        self.contested(friend).map_or(&[], |(_, claims)| claims)
    }

    /// Which account of the friend's two others claim, and those.
    pub fn contested(&self, friend: &Friend) -> Option<(&str, &[AccountKey])> {
        let of = |id: &String| self.moved.iter().find(|it| it.old == *id && it.to.is_none() && !it.claims.is_empty());
        friend.was.iter().chain([&friend.id]).find_map(of).map(|it| (&*it.old, &*it.claims))
    }

    /// Later than now, and than when they were let go of.
    pub fn after(&self, id: &str, now: i64) -> i64 {
        self.gone.at(id).map_or(now, |at| now.max(at.saturating_add(1)))
    }

    /// Puts someone in the list, or in their own place in it. True where that says anything new of them.
    pub fn set(&mut self, friend: Friend) -> bool {
        let place = Place::of(&friend, self.relay.as_ref());
        let Some(held) = self.all.iter_mut().find(|it| it.friend.id == friend.id) else {
            let news = News { any: true, line: true, picture: true, banner: true };
            self.all.push(Held { friend, place, news, ..Held::default() });
            return true;
        };
        let fresh = held.friend != friend;
        held.news.any |= fresh;
        held.news.line |= fresh;
        held.news.picture |= held.friend.picture != friend.picture;
        held.news.banner |= held.friend.banner != friend.banner;
        (held.friend, held.place) = (friend, place);
        fresh
    }

    /// Takes someone out of the list as if they had never been in it.
    pub fn take_out(&mut self, id: &str) {
        let had = self.all.len();
        self.all.retain(|it| it.friend.id != id);
        if self.all.len() < had {
            self.left.push(id.into());
        }
    }

    /// Notes again where everyone is, seen from the relay there is now.
    pub fn place_all(&mut self) {
        let relay = self.relay.as_ref();
        for held in &mut self.all {
            let place = Place::of(&held.friend, relay);
            held.news.any |= held.place != place;
            held.place = place;
        }
    }

    /// Those to tell of: all, or whoever changed.
    pub fn rows(&self, whole: bool) -> Vec<FriendRow> {
        self.all.iter().filter(|it| whole || it.news.any).map(|it| it.row(self, whole)).collect()
    }

    /// They were told of.
    pub fn told(&mut self) {
        self.left.clear();
        self.all.iter_mut().for_each(|it| it.news = News::default());
    }
}

/// The newest under each username, by their places among `all`, who each have one and a time.
pub fn shown<'a>(all: impl Iterator<Item = (&'a str, i64)>) -> Vec<u32> {
    let mut best = HashMap::<String, (i64, u32)>::new();
    for (i, (username, at)) in (0..).zip(all) {
        let had = best.entry(tidy_username(username)).or_insert((at, i));
        if at > had.0 {
            *had = (at, i);
        }
    }
    let mut shown = Vec::from_iter(best.into_values().map(|(_, i)| i));
    shown.sort_unstable();
    shown
}

/// Puts someone in the list. True where that says anything new of them.
pub fn put(core: &mut Core, friend: Friend) -> bool {
    let fresh = core.people.set(friend);
    if fresh {
        changed(core);
    }
    fresh
}

/// The introductions and the watch on names go by who is a friend.
pub fn changed(core: &mut Core) {
    core.later(CHANGED, 0, |core| {
        introductions::tidy(core);
        name_watch::friends_changed(core);
    });
}

/// Has the routes know where a friend lives.
pub fn route(core: &mut Core, id: &str) {
    let friend = core.people.get(id).filter(|it| it.is(YES) || it.is(ASKED));
    if let Some(home) = friend.and_then(|it| it.home.clone()) {
        homes::friend_lives(core, &home);
    }
}

/// Lets go of all that is held of someone but their place in the list.
fn forget(core: &mut Core, id: &str) {
    friend_news(core, id, FriendNews::Plays, "");
    homes::friend_gone(core, id);
    profile::forget_vouches(core, id);
    changed(core);
}

/// Takes someone out of the list, and notes that they were let go of now.
pub fn let_go(core: &mut Core, id: &str) {
    let at = core.people.get(id).map_or(core.now, |it| core.now.max(it.at.saturating_add(1)));
    leave(core, id, at);
    keep_gone(core);
}

fn leave(core: &mut Core, id: &str, at: i64) {
    if core.people.gone.at(id).is_none_or(|gone| gone <= at) {
        core.people.gone.note(id, at);
    }
    if core.people.get(id).is_some() {
        core.people.take_out(id);
        forget(core, id);
    }
}

fn keep_gone(core: &mut Core) {
    let gone = core.people.gone.write();
    core.keep(GONE, gone);
}

/// Puts someone in the list as blocked since `at`, with nothing of them but what they are known by.
pub fn block(core: &mut Core, id: &str, key: &str, username: &str, at: i64) {
    let had = core.people.get(id).cloned();
    let known = had.unwrap_or_else(|| Friend { id: id.into(), key: key.into(), username: username.into(), ..Friend::default() });
    let Friend { id: named, key, username, name, picture, .. } = known;
    put(core, Friend { id: named, key, username, name, picture, at, state: BLOCKED.into(), ..Friend::default() });
    if let Some(held) = core.people.held_mut(id) {
        *held = Held { friend: std::mem::take(&mut held.friend), news: std::mem::take(&mut held.news), ..Held::default() };
    }
    forget(core, id);
}

/// A friend as the account's record says of them: since when, with what they are known by.
fn stands(friend: &Friend) -> Option<(String, Json)> {
    if !friend.is(YES) && !friend.is(BLOCKED) {
        return None;
    }
    let mut line = Map(vec![("at".into(), friend.at.into()), ("u".into(), (*friend.username).into()), ("k".into(), (*friend.key).into())]);
    if friend.is(BLOCKED) {
        line.set("s", BLOCKED);
    } else if let Some(home) = friend.home.as_ref().filter(|_| friend.username.contains('@')) {
        line.set("h", home.clone());
    }
    Some((friend.id.clone(), line.into()))
}

/// The friend that a line of the record is about; none where the key is not the one their id is made of, or something else
/// would be sealed to than was agreed on.
pub fn stood(id: &str, line: &Json, at: i64) -> Option<Friend> {
    let (key, username) = (line.get_str("k")?, line.get_str("u")?);
    if name_of(&base64::decode(key)?)? != id {
        return None;
    }
    let state = if line.get_str("s") == Some(BLOCKED) { BLOCKED } else { YES };
    let home = line.get("h").filter(|it| it.map().is_some()).cloned();
    Some(Friend { id: id.into(), key: key.into(), username: username.into(), state: state.into(), at, home, ..Friend::default() })
}

impl People {
    /// Lines for the account's record: of those let go of when, and of friends and who is blocked. None before they are known.
    pub fn standings(&self) -> Option<Map> {
        let gone = self.gone.0.iter().map(|(id, at)| (id.clone(), json!({"gone": *at})));
        self.ready.then(|| Map(gone.chain(self.all.iter().filter_map(|it| stands(&it.friend))).collect()))
    }
}

/// Joins what another device or a copy of the account held to the list here. How many friends are new.
pub fn join(core: &mut Core, theirs: Vec<Friend>, gone: Gone) -> u32 {
    for (id, at) in gone.0 {
        if core.people.get(&id).is_none_or(|had| had.at <= at) {
            leave(core, &id, at);
        }
    }
    keep_gone(core);
    let mut new = 0;
    for it in theirs {
        let people = &core.people;
        if people.gone.at(&it.id).is_some_and(|gone| gone >= it.at) || people.is_past(&it.id) || it.id == people.me.id {
            continue;
        }
        let Some(had) = people.get(&it.id).cloned() else {
            if it.is(BLOCKED) {
                block(core, &it.id, &it.key, &it.username, it.at);
            } else {
                new += u32::from(it.is(YES));
                take_in(core, it);
            }
            continue;
        };
        if it.is(BLOCKED) {
            // Said at the same moment, a block stands.
            if !had.is(BLOCKED) && had.at <= it.at {
                block(core, &had.id, "", "", it.at);
            }
        } else if it.is(YES) && had.is(BLOCKED) {
            if had.at < it.at {
                new += 1;
                take_in(core, it);
            }
        } else if it.is(YES) && (had.is(ASKED) || had.is(INVITED)) {
            new += 1;
            let mut friend = Friend { state: YES.into(), ..had };
            friend.take_home(it.home.as_ref(), core.now);
            take_in(core, friend);
        }
    }
    new
}

fn take_in(core: &mut Core, friend: Friend) {
    let id = friend.id.clone();
    put(core, friend);
    route(core, &id);
}

/// Has everyone who started over with new keys go on as who they are now.
pub fn fold_moves(core: &mut Core) {
    let ids: Vec<_> = core.people.all.iter().map(|it| it.friend.id.clone()).collect();
    for id in ids {
        let people = &core.people;
        let Some(friend) = people.get(&id) else { continue };
        let Some(moved) = friend.was.iter().chain([&friend.id]).find_map(|id| people.moved.iter().find(|it| it.old == *id)) else { continue };
        if people.contested(friend).is_some() {
            if friend.is(YES) {
                put(core, Friend { state: CONTESTED.into(), ..friend.clone() });
            }
            // Who claims to be them may be news, also where the claiming is none.
            if let Some(held) = core.people.held_mut(&id) {
                held.news.any = true;
            }
            continue;
        }
        let Some(new) = moved.to.clone() else { continue };
        if new.id == friend.id {
            if friend.is(CONTESTED) {
                put(core, Friend { state: YES.into(), ..friend.clone() });
            }
            continue;
        }
        let friend = friend.clone();
        go_on(core, friend, new);
    }
}

/// `friend` is the account `new` now. What they signed as the one before does not go with them.
fn go_on(core: &mut Core, friend: Friend, new: AccountKey) {
    let people = &core.people;
    let blocked = people.get(&new.id).is_some_and(|had| had.is(BLOCKED));
    let state = if blocked {
        BLOCKED.into()
    } else if friend.is(CONTESTED) {
        YES.into()
    } else {
        friend.state
    };
    let mut was = Vec::<String>::new();
    let folded = people.moved.iter().filter(|it| it.to.as_ref().is_some_and(|it| it.id == new.id)).map(|it| it.old.clone());
    for id in friend.was.into_iter().chain([friend.id.clone()]).chain(folded) {
        if id != new.id && !was.contains(&id) && was.len() < WAS_MOST {
            was.push(id);
        }
    }
    let old = friend.id;
    core.people.take_out(&old);
    forget(core, &old);
    new_devices::forget(core, &old);
    put(core, Friend { id: new.id, key: new.key, state, was, home: None, wallet: None, pay: String::new(), ..friend });
}
