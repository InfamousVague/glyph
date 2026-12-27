//! Where this account lives, as its friends are told: each of them once of every record, and all of them when it moves.
use super::friend::{BLOCKED, Friend, YES};
use super::list::{Place, put, route};
use super::outside::{Way, say, send_mine};
use super::{heard_move, listed, numbers, under, write_numbers};
use crate::json;
use crate::json::Json;
use crate::net;
use crate::running::{Core, Next};
use crate::signed::{HomeRecord, split_username};
use crate::time::MINUTE;
use std::collections::{BTreeMap, HashSet, VecDeque};

/// How far apart friends are told, so that a move is no burst of packets.
const APART: i64 = 2_000;
const TELL: &str = "people: tell a home";

#[derive(Default)]
pub struct Homes {
    /// Which record of this account's each friend is known to have, by its count, and which was sent to them.
    has: BTreeMap<String, i64>,
    sent: BTreeMap<String, i64>,
    /// Where it lived when friends were last told.
    told: Vec<String>,
    /// Which record its other devices were told of, and which of those that came were told it again.
    own: i64,
    own_told: HashSet<String>,
    waiting: VecDeque<String>,
    leaving: Leaving,
}

/// What waits for friends to be told before the relay is left, and how many of them still are. A later one takes the place
/// of it, and has another number.
#[derive(Default)]
struct Leaving {
    number: u32,
    left: usize,
    then: Option<Next>,
}

fn kept_as(core: &Core) -> String {
    format!("buddies_home_told2:{}", core.people.me.id)
}

impl Homes {
    pub fn read(kept: &str) -> Self {
        let kept = Json::read(kept).unwrap_or(Json::Null);
        let told = listed(&kept, "where").iter().filter_map(Json::str);
        Self {
            has: numbers(under(&kept, "told")).collect(),
            sent: numbers(under(&kept, "sent")).collect(),
            told: told.map(Into::into).collect(),
            own: kept.get("own").and_then(Json::int).unwrap_or(0),
            ..Self::default()
        }
    }

    fn is_sent(&self, id: &str, mine: &HomeRecord) -> bool {
        self.sent.get(id) == Some(&mine.count.into())
    }
}

fn keep(core: &mut Core) {
    let people = &mut *core.people;
    let known: HashSet<&str> = people.all.iter().map(|it| &*it.friend.id).collect();
    let homes = &mut people.homes;
    homes.has.retain(|id, _| known.contains(&**id));
    homes.sent.retain(|id, _| known.contains(&**id));
    let kept =
        json!({"told": write_numbers(&homes.has), "sent": write_numbers(&homes.sent), "where": homes.told.clone(), "own": homes.own}).to_string();
    core.keep(&kept_as(core), kept);
}

/// Tells this account's other devices where it lives: once of each record, and `again` when one of them came.
fn tell_own(core: &mut Core, again: bool) {
    let had = core.people.homes.own;
    let Some(mine) = net::homes::mine(core).filter(|mine| again || had != i64::from(mine.count)) else { return };
    let (count, body) = (i64::from(mine.count), json!({"rec": mine.to_json()}));
    core.people.homes.own = count;
    keep(core);
    send_mine(core, "home-mine", body, !again, move |core, sent| {
        if !sent && core.people.homes.own == count {
            core.people.homes.own = 0;
        }
    });
}

/// A device of this account is there: it is told once in a run of the app where the account lives.
pub fn own_device_is_here(core: &mut Core, device: &str) {
    if core.people.homes.own_told.insert(device.into()) {
        tell_own(core, true);
    }
}

/// Another device of this account said where it lives.
pub fn heard_own(core: &mut Core, record: Option<&Json>) {
    if let Some(record) = record {
        net::homes::heard_own(core, record);
    }
}

/// The account is at another relay than before. Friends whose names were of another network, and are of this one, go by
/// their bare names here.
pub fn arrive(core: &mut Core) {
    let Some(relay) = &core.people.relay else { return };
    let bare = |friend: &Friend| {
        let (name, host) = split_username(&friend.username);
        host.filter(|host| relay.is_official() && relay.is_near_host(host)).map(|_| Friend { username: name, ..friend.clone() })
    };
    let bare = Vec::from_iter(core.people.all.iter().filter_map(|it| bare(&it.friend)));
    for friend in bare {
        put(core, friend);
    }
}

/// Has the routes know where everyone lives.
pub fn route_all(core: &mut Core) {
    let ids = Vec::from_iter(core.people.all.iter().map(|it| it.friend.id.clone()));
    ids.iter().for_each(|id| route(core, id));
}

/// Has friends told who are to know a new record: those on other relays, and everyone once the account has moved.
pub fn tell_soon(core: &mut Core) {
    if core.people.relay.is_none() {
        return;
    }
    tell_own(core, false);
    let (people, homes) = (&core.people, &core.people.homes);
    let Some(mine) = net::homes::mine(core) else { return };
    let moved = !homes.told.is_empty() && homes.told != mine.homes;
    let lacks = |id: &String| homes.has.get(id).is_none_or(|had| *had < mine.count.into()) && !homes.is_sent(id, mine) && !homes.waiting.contains(id);
    let told = people.friends().filter(|it| moved || it.place != Place::Here).map(|it| it.friend.id.clone()).filter(lacks);
    let told = Vec::from_iter(told);
    core.people.homes.waiting.extend(told);
    if !core.is_later(TELL) {
        go_on(core);
    }
}

/// Has the next friend told. That the account moved is over only when all were, so that a run cut short goes on.
fn go_on(core: &mut Core) {
    let homes = &core.people.homes;
    if !homes.waiting.is_empty() {
        core.later(TELL, APART, tell_next);
    } else if let Some(mine) = net::homes::mine(core).filter(|mine| mine.homes != homes.told) {
        core.people.homes.told = mine.homes.clone();
        keep(core);
    }
}

fn tell_next(core: &mut Core) {
    if let Some(id) =
        core.people.homes.waiting.pop_front().filter(|id| net::homes::mine(core).is_some_and(|mine| !core.people.homes.is_sent(id, mine)))
    {
        tell(core, &id, |_| {});
    }
    go_on(core);
}

/// Tells a friend where this account lives, and which record of theirs is known here.
pub fn tell(core: &mut Core, id: &str, then: impl FnOnce(&mut Core) + Send + 'static) {
    let (Some(mine), Some(friend)) = (net::homes::mine(core), core.people.friend(id)) else { return then(core) };
    let (count, id) = (mine.count.into(), id.to_owned());
    let body = json!({"rec": mine.to_json(), "has": friend.home_count()});
    say(core, &id.clone(), "home", body, Way::Sealed, move |core, went| {
        if went.sent {
            core.people.homes.sent.insert(id, count);
            keep(core);
        }
        then(core);
    });
}

/// Tells every friend on this relay where the account goes, while it still can, and goes on with `then`.
pub fn tell_before_leaving(core: &mut Core, then: impl FnOnce(&mut Core) + Send + 'static) {
    let (people, mine) = (&core.people, net::homes::mine(core));
    let here = people.friends().filter(|it| it.place == Place::Here).map(|it| it.friend.id.clone());
    let here = Vec::from_iter(here.filter(|id| mine.is_some_and(|mine| !people.homes.is_sent(id, mine))));
    let number = core.people.homes.leaving.number.wrapping_add(1);
    core.people.homes.leaving = Leaving { number, left: here.len() + 1, then: Some(Box::new(then)) };
    here.iter().for_each(|id| tell(core, id, move |core| one_told(core, number)));
    one_told(core, number);
}

fn one_told(core: &mut Core, number: u32) {
    let leaving = &mut core.people.homes.leaving;
    if leaving.number == number {
        leaving.left -= 1;
        if let Some(then) = leaving.then.take_if(|_| leaving.left == 0) {
            then(core);
        }
    }
}

/// A friend said where they live, and which record of this account's they have: `has`. They are answered where that is an
/// old one, once in a minute.
pub fn heard(core: &mut Core, from: &str, body: &Json) {
    let said = body.get("rec");
    if let Some(said) = said {
        heard_move(core, said);
    }
    let Some(mut friend) = core.people.get(from).filter(|it| !it.is(BLOCKED)).cloned() else { return };
    if friend.take_home(said, core.now) {
        let relay = core.people.relay.as_ref();
        let near = relay.is_none_or(|relay| friend.homes().iter().any(|home| relay.is_near(home)));
        let (name, host) = split_username(&friend.username);
        if host.is_some() || !near {
            let host = if near { String::new() } else { friend.home_host() };
            let username = if host.is_empty() { name } else { format!("{name}@{host}") };
            // Another directory has the name now, which was not asked.
            if username != friend.username {
                (friend.username, friend.check) = (username, String::new());
            }
        }
        put(core, friend);
        route(core, from);
    }
    let has = body.get("has").and_then(Json::int);
    if let Some(has) = has.filter(|has| core.people.homes.has.get(from).is_none_or(|had| had < has)) {
        core.people.homes.has.insert(from.into(), has);
        keep(core);
    }
    let count = net::homes::mine(core).map_or(0, |mine| mine.count.into());
    let now = core.now;
    let Some(held) = core.people.held_mut(from).filter(|it| it.friend.is(YES)) else { return };
    let waits = held.answered > 0 && (0..MINUTE).contains(&(now - held.answered));
    if count > has.unwrap_or(0) && !waits {
        held.answered = now;
        tell(core, from, |_| {});
    }
}
