//! Asking someone to be friends, and what a person answers: until the other has said yes, a request is said again and
//! again. One that came in counts only once the directory says that the username is theirs.
use super::friend::{ASKED, BLOCKED, CONTESTED, Friend, INVITED, NOBODYS, OTHERS, Said, THEIRS, YES, mark, payment};
use super::list::{Place, block, fold_moves, let_go, put, route};
use super::outside::{FriendNews, Way, Went, WhoIs, friend_did, friend_news, friends_here, say, who_is};
use super::{Did, No, homes, name_watch, profile};
use crate::crypto::name_of;
use crate::json;
use crate::json::{Json, Map};
use crate::money::spending::answered_asker;
use crate::net::{self, moves};
use crate::relays::address::{is_relay_host, may_ask};
use crate::running::{Core, friend_move_progress};
use crate::signed::{HomeRecord, is_username, split_username, tidy_username};
use crate::text::base64;
use crate::time::{DAY, HOUR};
use std::collections::{HashMap, HashSet};

/// How long an unanswered request is said again.
const ASKED_FOR: i64 = 14 * DAY;
/// The most turns that pass before a request the relay holds is said again.
const TURNS_MOST: u32 = 12;
/// Two times of a relay's start are one where they are no further apart.
const SAME_START: i64 = 5_000;
/// How many requests are kept that nobody answered. Past it, the oldest whose username is not theirs goes.
const INVITED_MOST: usize = 200;
/// The other requests whose usernames were looked up within the hour.
const LOOKED_UP_MOST: usize = 500;

/// A request the relay holds until they are there: saying it again would tell them nothing.
pub struct Waits {
    /// What was said, by its mark, and on which relay, which runs since `since`.
    said: String,
    relay: String,
    since: i64,
    /// How many turns pass before it is said again, and how many still do.
    turns: u32,
    left: u32,
}

/// Whose key a directory gave, where that is the key of the name it gave.
pub fn is_key_of(key: &str, id: &str) -> bool {
    base64::decode(key).and_then(|key| name_of(&key)).as_deref() == Some(id)
}

/// Asks who has `name` on the relay `host`, or here where that is empty. What the directory says of being asked too often
/// is noted.
pub fn look_up(core: &mut Core, name: &str, host: &str, dial: bool, then: impl FnOnce(&mut Core, Option<WhoIs>) + Send + 'static) {
    who_is(core, name, host, dial, |core, found| {
        if found.as_ref().is_some_and(|it| it.too_many) {
            core.people.names.lookups.refused(core.now);
        }
        then(core, found);
    });
}

/// Whether the username of `friend` is theirs, by the directory it is in: one of the three words for it, or empty where it
/// could not be asked.
fn look_up_theirs(core: &mut Core, friend: &Friend, dial: bool, then: impl FnOnce(&mut Core, &'static str) + Send + 'static) {
    let (name, host) = split_username(&friend.username);
    // Another relay of the same network may know them before this one does.
    let near = core.people.held(&friend.id).is_some_and(|it| it.place == Place::Near);
    let host = host.unwrap_or_else(|| if near { friend.home_host() } else { String::new() });
    let id = friend.id.clone();
    look_up(core, &name, &host, dial, move |core, found| {
        let said = found.filter(|it| it.trouble.is_empty() && !it.too_many).map(|it| match it.who {
            Some(who) if who.id == id => THEIRS,
            Some(_) => OTHERS,
            None => NOBODYS,
        });
        then(core, said.unwrap_or_default());
    });
}

/// The same for a request that came in, which nobody waits for: once an hour for each, and no more than there is room for.
fn check(core: &mut Core, friend: &Friend, then: impl FnOnce(&mut Core, &'static str) + Send + 'static) {
    let (now, names) = (core.now, &mut core.people.names);
    let what = format!("{}:{}", friend.id, friend.username);
    names.looked_up.retain(|(_, at)| (0..HOUR).contains(&(now - at)));
    if names.looked_up.iter().any(|(had, _)| *had == what) || !names.lookups.take(now) {
        return then(core, "");
    }
    look_up_theirs(core, friend, false, move |core, said| {
        let looked_up = &mut core.people.names.looked_up;
        if !said.is_empty() {
            looked_up.truncate(LOOKED_UP_MOST - 1);
            looked_up.insert(0, (what, core.now));
        }
        then(core, said);
    });
}

/// Looks up the usernames of the requests that are not known to be theirs yet.
pub fn check_all(core: &mut Core) {
    let open = core.people.all.iter().map(|it| &it.friend).filter(|it| it.is(INVITED) && it.check != THEIRS);
    for friend in open.cloned().collect::<Vec<_>>() {
        check(core, &friend.clone(), move |core, said| note_check(core, &friend, said));
    }
}

/// Notes what the directory said of a request, if it is still the one that was asked about.
fn note_check(core: &mut Core, asked: &Friend, said: &str) {
    let now = core.people.get(&asked.id).filter(|it| it.is(INVITED) && it.username == asked.username);
    if let Some(now) = now.filter(|_| !said.is_empty()) {
        let friend = Friend { check: said.into(), ..now.clone() };
        put(core, friend);
    }
}

/// A username someone typed, to look up or to add.
struct Typed {
    name: String,
    /// The relay it is on, where that is another.
    host: String,
}

impl Typed {
    fn read(core: &Core, typed: &str) -> Result<Self, No> {
        let (name, host) = split_username(typed);
        let relay = core.people.relay.as_ref();
        let Some(host) = host.filter(|host| !relay.is_some_and(|relay| relay.is_host(host))) else { return Ok(Self { name, host: String::new() }) };
        if !is_username(&name) || !is_relay_host(&host) {
            return Err(No::NotAnAddress);
        }
        if relay.is_some() { Ok(Self { name, host }) } else { Err(No::Unlinked) }
    }

    fn no(&self, no: No) -> Did {
        Did { name: self.name.clone(), host: self.host.clone(), ..Did::no(no) }
    }
}

/// Who has a username, before they are added. One on another relay is not asked for until then.
pub fn find(core: &mut Core, number: u32, typed: &str) {
    let typed = match Typed::read(core, typed) {
        Ok(typed) if typed.host.is_empty() => typed,
        Ok(typed) => return friend_did(core, number, typed.no(if may_ask(&typed.host) { No::Elsewhere } else { No::Nobody })),
        Err(_) => return friend_did(core, number, Did::no(No::Nobody)),
    };
    look_up(core, &typed.name.clone(), "", false, move |core, found| {
        let did = match found {
            None => typed.no(No::Trouble),
            Some(it) if !it.trouble.is_empty() => Did { words: it.trouble, ..typed.no(No::Trouble) },
            Some(WhoIs { who: None, .. }) => typed.no(No::Nobody),
            Some(WhoIs { who: Some(who), .. }) if who.id == core.people.me.id => typed.no(No::You),
            Some(WhoIs { who: Some(who), .. }) => Did::of(&who.id),
        };
        friend_did(core, number, did);
    });
}

/// Asks someone to be friends. `key` is how the name of their account has to begin, where a link said so, and `pay` what
/// was paid to ask.
pub fn add(core: &mut Core, number: u32, typed: &str, key: Option<String>, pay: String) {
    if core.people.mine.as_ref().is_none_or(|mine| mine.username.is_empty()) {
        return friend_did(core, number, Did::no(No::ChooseName));
    }
    let typed = match Typed::read(core, typed) {
        Ok(typed) => typed,
        Err(no) => return friend_did(core, number, Did::no(no)),
    };
    look_up(core, &typed.name.clone(), &typed.host.clone(), true, move |core, found| match found_to_add(core, &typed, found, key, pay) {
        Err(did) => friend_did(core, number, did),
        Ok(friend) => add_found(core, number, friend),
    });
}

/// Whom a directory gave under the username, ready to be asked.
fn found_to_add(core: &mut Core, typed: &Typed, found: Option<WhoIs>, key: Option<String>, pay: String) -> Result<Friend, Did> {
    let Some(found) = found else { return Err(typed.no(No::Trouble)) };
    if !found.trouble.is_empty() {
        return Err(Did { words: found.trouble, ..typed.no(No::Trouble) });
    }
    let Some(who) = found.who else { return Err(typed.no(No::Nobody)) };
    let mut friend =
        Friend { id: who.id, key: who.key, username: typed.name.clone(), state: ASKED.into(), check: THEIRS.into(), pay, ..Friend::default() };
    let here = typed.host.is_empty() || found.here;
    if !typed.host.is_empty() {
        friend.take_home(Json::read(&found.home).as_ref(), core.now);
        let relay = core.people.relay.as_ref();
        let near = |host: &str| relay.is_some_and(|relay| relay.is_near_host(host));
        if !here && !friend.homes().iter().any(|home| relay.is_some_and(|relay| relay.is_at(home))) {
            if !found.talks {
                return Err(typed.no(No::NotPassedOn));
            }
            if friend.home.is_none() {
                return Err(typed.no(No::OldVersion));
            }
            if !near(&typed.host) {
                friend.username = format!("{}@{}", typed.name, typed.host);
            }
        }
    }
    let theirs = is_key_of(&friend.key, &friend.id);
    if key.is_some_and(|key| key.is_empty() || !theirs || !friend.id.starts_with(&key.to_ascii_lowercase())) {
        return Err(typed.no(No::OtherKey));
    }
    if friend.id == core.people.me.id {
        return Err(typed.no(No::You));
    }
    if here && theirs {
        name_watch::confirmed(core, &friend.id);
    }
    Ok(friend)
}

fn add_found(core: &mut Core, number: u32, mut friend: Friend) {
    let id = friend.id.clone();
    let had = core.people.get(&id).cloned();
    if let Some(had) = &had {
        if had.is(YES) {
            return friend_did(core, number, Did::of(&id));
        }
        let new = friend.home.take();
        friend.home = had.home.clone();
        friend.take_home(new.as_ref(), core.now);
    }
    if let Some(had) = had.as_ref().filter(|it| it.is(INVITED)) {
        let friend = Friend { username: friend.username, check: THEIRS.into(), home: friend.home, ..had.clone() };
        put(core, friend);
        return accept(core, Some(number), &id);
    }
    let again = had.as_ref().is_some_and(|it| it.is(ASKED));
    if friend.pay.is_empty() {
        friend.pay = had.map(|it| it.pay).unwrap_or_default();
    }
    friend.at = core.people.after(&id, core.now);
    put(core, friend);
    route(core, &id);
    ask(core, &id.clone(), move |core, went| {
        if went.sent && !core.people.is_unreached(&id) {
            friend_news(core, &id, if again { FriendNews::AskedAgain } else { FriendNews::Asked }, "");
        }
        friend_did(core, number, Did::of(&id));
    });
}

/// Says the request to someone, and notes whether it got to the relay they are on.
fn ask(core: &mut Core, id: &str, then: impl FnOnce(&mut Core, Went) + Send + 'static) {
    let Some(friend) = core.people.get(id) else { return };
    let mut body = Map(vec![("buddy".into(), "ask".into()), ("k".into(), core.people.me.key.as_str().into())]);
    body.0.extend(profile::said_openly(&core.people).0);
    if let Some(mine) = net::homes::mine(core) {
        body.set("h", mine.to_json());
    }
    if !friend.pay.is_empty() {
        body.set("pay", friend.pay.as_str());
    }
    let id = id.to_owned();
    say(core, &id.clone(), "hello", body, Way::Clear, move |core, went| {
        let elsewhere = core.people.held(&id).is_some_and(|it| it.place != Place::Here);
        core.people.set_unreached(&id, elsewhere && !(went.sent && went.passed_on));
        then(core, went);
    });
}

/// Says again every request nobody answered. In turn, one that the relay holds is left to it for a while, unless what it
/// says changed, the relay is another, or they are there now.
pub fn ask_again(core: &mut Core, in_turn: bool) {
    let now = core.now;
    let open: Vec<_> =
        core.people.all.iter().filter(|it| it.friend.is(ASKED) && now - it.friend.at < ASKED_FOR).map(|it| it.friend.id.clone()).collect();
    if open.is_empty() {
        return;
    }
    if !in_turn {
        return open.iter().for_each(|id| ask(core, id, |_, _| {}));
    }
    let home = net::homes::mine(core).map_or(Json::Null, HomeRecord::to_json);
    let says = mark(&json!([profile::said_openly(&core.people), home]).to_string());
    let (due, held): (Vec<_>, Vec<_>) = open.into_iter().partition(|id| is_due(core, id, &says));
    due.iter().for_each(|id| ask_in_turn(core, id, says.clone()));
    if !held.is_empty() {
        friends_here(core, held, move |core, here| here.iter().for_each(|id| ask_in_turn(core, id, says.clone())));
    }
}

fn is_due(core: &mut Core, id: &str, says: &str) -> bool {
    let relay = core.people.relay.as_ref().map(|it| (it.dialled.clone(), it.since)).unwrap_or_default();
    let Some(held) = core.people.held_mut(id) else { return false };
    let (crosses, said) = (held.crosses(), format!("{says} {} {}", held.friend.at, held.friend.pay));
    let Some(waits) = &mut held.waits else { return true };
    let there = waits.relay == relay.0 && relay.1 > 0 && (relay.1 - waits.since).abs() <= SAME_START;
    if !there || waits.said != said || crosses {
        held.waits = None;
        return true;
    }
    if waits.left > 1 {
        waits.left -= 1;
        return false;
    }
    true
}

fn ask_in_turn(core: &mut Core, id: &str, says: String) {
    let before = core.people.held_mut(id).and_then(|it| it.waits.take());
    let id = id.to_owned();
    ask(core, &id.clone(), move |core, went| {
        let (relay, since) = core.people.relay.as_ref().map(|it| (it.dialled.clone(), it.since)).unwrap_or_default();
        let Some(held) = core.people.held_mut(&id).filter(|it| went.sent && !it.crosses()) else { return };
        held.waits = if went.held {
            let turns = TURNS_MOST.min(before.map_or(1, |it| it.turns) * 2);
            Some(Waits { said: format!("{says} {} {}", held.friend.at, held.friend.pay), relay, since, turns, left: turns })
        } else {
            before.filter(|_| went.here)
        };
    });
}

/// Says yes to someone's request, once the directory says the username is theirs. `number` where somebody waits for it.
pub fn accept(core: &mut Core, number: Option<u32>, id: &str) {
    let did = move |core: &mut Core, did: Did| {
        if let Some(number) = number {
            friend_did(core, number, did);
        }
    };
    let Some(friend) = core.people.get(id).cloned() else { return did(core, Did::no(No::NotHere)) };
    if !friend.is(INVITED) || friend.check == THEIRS {
        return say_yes(core, friend, move |core, id| did(core, Did::of(id)));
    }
    look_up_theirs(core, &friend.clone(), true, move |core, said| {
        note_check(core, &friend, said);
        let now = core.people.get(&friend.id).filter(|it| it.is(INVITED) && it.username == friend.username).cloned();
        let no = match (said, now) {
            (THEIRS, Some(now)) => return say_yes(core, now, move |core, id| did(core, Did::of(id))),
            (THEIRS, None) => No::NotHere,
            (OTHERS, _) => No::NotTheirs,
            (NOBODYS, _) => No::Unknown,
            _ if core.people.names.lookups.is_refused(core.now) => No::Busy,
            _ => No::CannotCheck,
        };
        let minutes = core.people.names.lookups.frees_in(core.now);
        did(core, Did { id: friend.id, name: friend.username, minutes, ..Did::no(no) });
    });
}

fn say_yes(core: &mut Core, friend: Friend, then: impl FnOnce(&mut Core, &str) + Send + 'static) {
    let (id, came_in) = (friend.id.clone(), friend.is(INVITED));
    if came_in && split_username(&friend.username).1.is_none() {
        name_watch::confirmed(core, &id);
    }
    let pay = friend.pay.clone();
    put(core, Friend { state: YES.into(), ..friend });
    route(core, &id);
    if came_in {
        friend_news(core, &id, FriendNews::Accepted, "");
    }
    if came_in && !pay.is_empty() {
        answered_asker(core, &id, &pay, false);
    }
    profile::tell(core, &id.clone(), "yes", move |core| {
        homes::tell(core, &id.clone(), move |core| then(core, &id));
    });
}

/// Says something to someone that they are let go of with, and does `then` once it went: after that they have no key here
/// to say anything with.
fn part(core: &mut Core, id: &str, word: &str, then: impl FnOnce(&mut Core) + Send + 'static) {
    say(core, id, "buddy", json!({"s": word}), Way::Sealed, |core, _| then(core));
}

pub fn decline(core: &mut Core, number: u32, id: String) {
    part(core, &id.clone(), "no", move |core| {
        pay_back(core, &id, false);
        let_go(core, &id);
        friend_did(core, number, Did::of(&id));
    });
}

/// Gives back what someone whose request is answered with a no paid to ask, or keeps it.
fn pay_back(core: &mut Core, id: &str, keep: bool) {
    let pay = core.people.get(id).filter(|it| it.is(INVITED)).map(|it| it.pay.clone()).unwrap_or_default();
    if !pay.is_empty() {
        answered_asker(core, id, &pay, keep);
    }
}

pub fn remove(core: &mut Core, number: u32, id: String) {
    part(core, &id.clone(), "end", move |core| {
        let_go(core, &id);
        friend_did(core, number, Did::of(&id));
    });
}

/// Blocks an account, whether it is in the list or not: `key` and `username` are for one that is not.
pub fn shut_out(core: &mut Core, number: u32, id: String, key: String, username: &str) {
    friend_news(core, &id, FriendNews::Blocked, "");
    pay_back(core, &id, true);
    let word = core.people.get(&id).and_then(|it| match &*it.state {
        YES | ASKED => Some("end"),
        INVITED => Some("no"),
        _ => None,
    });
    let (to, username) = (id.clone(), tidy_username(username));
    let shut = move |core: &mut Core| {
        let last = core.people.get(&id).map_or(0, |it| it.at.saturating_add(1));
        let at = core.people.after(&id, core.now).max(last);
        block(core, &id, &key, &username, at);
        friend_did(core, number, Did::of(&id));
    };
    match word {
        Some(word) => part(core, &to, word, shut),
        None => shut(core),
    }
}

/// The person says which of the accounts that claim to be the friend `id` is the friend: `new`. The others are blocked.
pub fn choose(core: &mut Core, id: &str, new: &str) {
    let Some(friend) = core.people.get(id).cloned() else { return };
    let Some((old, claims)) = core.people.contested(&friend).map(|(old, claims)| (old.to_owned(), claims.to_vec())) else { return };
    let Some(chosen) = claims.iter().find(|it| it.id == new).cloned() else { return };
    for moved in core.people.moved.iter_mut().filter(|it| it.old == old) {
        (moved.to, moved.claims) = (Some(chosen.clone()), Vec::new());
    }
    fold_moves(core);
    for other in claims.into_iter().filter(|it| it.id != new) {
        let at = core.people.after(&other.id, core.now);
        block(core, &other.id, &other.key, &friend.username, at);
    }
    moves::choose(core, &old, new);
}

/// Tells a friend in the clear that this account goes on under new keys, by its signed word.
pub fn tell_move(core: &mut Core, number: u32, id: &str, statement: &str) {
    let done = move |core: &mut Core, did| friend_did(core, number, did);
    let Some(word) = Json::read(statement) else { return done(core, Did::no(No::Trouble)) };
    let told = Did::of(id);
    send_move(core, id, word, move |core, went| done(core, if went.sent { told } else { Did::no(No::Trouble) }));
}

fn send_move(core: &mut Core, id: &str, statement: Json, then: impl FnOnce(&mut Core, Went) + Send + 'static) {
    say(core, id, "moved", json!({"m": statement}), Way::Clear, then);
}

/// A snapshot of recipients. A repeated id is only tried again if its earlier send failed.
/// The count is by entries in this snapshot, even if a restored list contains a duplicate.
struct MoveRecipients {
    left: std::vec::IntoIter<String>,
    due: HashMap<String, u32>,
    told: u32,
    of: u32,
}

impl MoveRecipients {
    fn new(mut friends: Vec<String>, contested: impl Iterator<Item = String>, done: Vec<String>) -> Self {
        friends.extend(contested);
        let done: HashSet<_> = done.into_iter().collect();
        let of = friends.len() as u32;
        friends.retain(|id| !done.contains(id));
        let told = of - friends.len() as u32;
        let mut due = HashMap::new();
        for id in &friends {
            *due.entry(id.clone()).or_default() += 1;
        }
        Self { left: friends.into_iter(), due, told, of }
    }

    fn next(&mut self) -> Option<String> {
        self.left.find(|id| self.due.contains_key(id))
    }

    fn sent(&mut self, id: &str) {
        self.told += self.due.remove(id).unwrap_or_default();
    }

    fn deliver(mut self, core: &mut Core, number: u32, owner: String, statement: Json) {
        let next = self.next().filter(|_| core.people.is_of(&owner));
        let Some(id) = next else { return friend_move_progress(core, number, None, self.told, self.of) };
        send_move(core, &id.clone(), statement.clone(), move |core, went| {
            if went.sent {
                self.sent(&id);
                friend_move_progress(core, number, Some(&id), self.told, self.of);
            }
            // A disconnected route can fail synchronously for every recipient.
            core.soon(move |core| self.deliver(core, number, owner, statement));
        });
    }
}

pub fn tell_moves(core: &mut Core, number: u32, statement: &str, done: Vec<String>) {
    let people = &core.people;
    let contested = people.all.iter().filter(|it| it.friend.is(CONTESTED)).map(|it| it.friend.id.clone());
    let batch = MoveRecipients::new(people.friend_ids(), contested, done);
    let Some(statement) = Json::read(statement) else { return friend_move_progress(core, number, None, batch.told, batch.of) };
    let owner = people.me.id.clone();
    batch.deliver(core, number, owner, statement);
}

/// Somebody asks to be friends, in the clear: they may be nobody known.
pub fn asked(core: &mut Core, from: &str, body: &Json) {
    let text = |name: &str| body.get(name).and_then(Json::str);
    let (Some("ask"), Some(key), Some(username)) = (text("buddy"), text("k"), text("u")) else { return };
    if core.people.is_retired(from) || !is_username(username) || !is_key_of(key, from) {
        return;
    }
    let had = core.people.get(from).cloned();
    let mut friend = had.clone().unwrap_or_else(|| Friend { id: from.into(), key: key.into(), ..Friend::default() });
    let moved = friend.take_home(body.get("h"), core.now);
    match &*friend.state {
        BLOCKED => {}
        // They ask again: their yes was lost, or they let go of this account and think better of it.
        YES => {
            if moved && put(core, friend) {
                route(core, from);
            }
            profile::tell(core, from, "yes", |_| {});
        }
        ASKED => both_asked(core, from, body),
        _ => {
            let relay = core.people.relay.as_ref();
            let beyond = relay.is_some_and(|relay| !friend.homes().is_empty() && !friend.homes().iter().any(|home| relay.is_near(home)));
            let host = if beyond { friend.home_host() } else { String::new() };
            let name = tidy_username(username);
            friend.username = if host.is_empty() { name } else { format!("{name}@{host}") };
            let known = had.is_some_and(|had| had.is(INVITED) && had.username == friend.username && had.check == THEIRS);
            let body = body.clone();
            if known {
                return asks(core, friend, &body, "");
            }
            check(core, &friend.clone(), move |core, said| asks(core, friend, &body, said));
        }
    }
}

/// Both asked each other: that is a yes from both.
fn both_asked(core: &mut Core, id: &str, body: &Json) {
    let Some(mut friend) = core.people.get(id).filter(|it| it.is(ASKED)).cloned() else { return };
    friend.take(Said::read(body));
    friend.take_home(body.get("h"), core.now);
    say_yes(core, friend, |_, _| {});
}

/// Notes someone's request, now that the directory was asked whose username it is: `said` is empty where it was not.
fn asks(core: &mut Core, asking: Friend, body: &Json, said: &str) {
    let id = asking.id.clone();
    let had = core.people.get(&id).cloned();
    let before = had.as_ref().filter(|it| it.is(INVITED));
    match &had {
        Some(had) if had.is(ASKED) => return both_asked(core, &id, body),
        Some(_) if before.is_none() => return,
        // Somebody else's username. A request that was here before under it is told of as what it is.
        _ if said == OTHERS && before.is_none_or(|had| had.username != asking.username) => return,
        _ => {}
    }
    let check = before.filter(|had| had.username == asking.username).map_or("", |had| &had.check);
    let check = if said.is_empty() { check } else { said }.to_owned();
    if before.is_none() {
        if !make_room(core) {
            return;
        }
        friend_news(core, &id, FriendNews::Asks, "");
    }
    let pay = payment(body.get("pay")).or_else(|| before.map(|had| had.pay.clone())).unwrap_or_default();
    let at = core.people.after(&id, core.now);
    let mut friend = Friend { id: asking.id, key: asking.key, username: asking.username, home: asking.home, ..Friend::default() };
    friend.take(Said::read(body));
    let friend = Friend { state: INVITED.into(), at, check, pay, ..friend };
    // A request that is only made again is not told or kept: it can be made as often as somebody likes.
    if before.is_none_or(|had| !had.is_same(&friend)) {
        put(core, friend);
    }
}

/// Whether there is room for one more request, once the oldest whose username is not known to be theirs is let go of.
fn make_room(core: &mut Core) -> bool {
    let open = Vec::from_iter(core.people.all.iter().map(|it| &it.friend).filter(|it| it.is(INVITED)));
    if open.len() < INVITED_MOST {
        return true;
    }
    let oldest = open.iter().filter(|it| it.check != THEIRS).min_by_key(|it| it.at).map(|it| it.id.clone());
    oldest.map(|id| core.people.take_out(&id)).is_some()
}

#[cfg(test)]
#[test]
fn a_move_keeps_the_original_recipients_order_and_partial_progress() {
    let data = Json::read(include_str!("../../vectors/friend_actions_v1.json")).unwrap();
    let strings = |row: &Json| row.list().unwrap().iter().map(|id| id.str().unwrap().to_owned()).collect::<Vec<_>>();
    for row in data.get("moves").unwrap().list().unwrap() {
        let [friends, contested, done, answers, sent, kept, told, of, previous] = row.list().unwrap() else { panic!() };
        let mut already = strings(done);
        let mut batch = MoveRecipients::new(strings(friends), strings(contested).into_iter(), already.clone());
        let mut attempted = vec![];
        for (i, answer) in answers.list().unwrap().iter().enumerate() {
            let id = batch.next().unwrap();
            assert_eq!(already, strings(&previous.list().unwrap()[i]));
            if answer.bool().unwrap() {
                batch.sent(&id);
                already.push(id.clone());
            }
            attempted.push(id);
        }
        assert!(batch.next().is_none());
        assert_eq!(attempted, strings(sent));
        assert_eq!(already, strings(kept));
        assert_eq!(i64::from(batch.told), told.int().unwrap());
        assert_eq!(i64::from(batch.of), of.int().unwrap());
    }
}
