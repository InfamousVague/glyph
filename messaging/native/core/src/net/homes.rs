//! Where this account lives, and what its relay is told of where people live.
//!
//! The account's own record names the relay this device uses first, where friends' relays pass on what is for the account,
//! and after it the relays its other devices are on: a relay takes what another passes it of someone only where their
//! record names that one. It is made anew for every other relay, and long before it runs out. Its count is never below the
//! seconds since 1970, so that a device that knows of none makes the newest all the same.
//!
//! A relay's word alone moves nothing: a newer record it says it has is asked for, and held to this account's key.
use super::links::{self, LinkAbout};
use super::{fallback, own_number, using, visits};
use crate::crypto::random;
use crate::json;
use crate::json::Json;
use crate::people;
use crate::relays::address::{canonical, hub_of_host, is_ghost_relay, may_ask};
use crate::relays::here::RelayInUse;
use crate::relays::link::{Link, LinkMode, LinkPhase};
use crate::relays::visit::{Answer, Found, Why};
use crate::running::{Core, homes_done, link_given, link_sign};
use crate::signed::{GOOD_FOR, HomeIs, HomeRecord, MOST_HOMES};
use crate::text::base64;
use crate::time::{DAY, MINUTE, SECOND};
use crate::{calls, wire};
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, VecDeque};

wire! {
    pub struct HomesNow {
        /// This account's record; none until one is made.
        pub mine: Option<HomeIs>,
        /// The highest count the account is known to have used.
        pub count: i64,
        /// The last record could not be signed.
        pub unsigned: bool,
    }
    /// How long things are given, in milliseconds.
    pub struct HomesPace {
        /// Before a record that the relay was too busy to check is given again.
        pub busy: i64,
        /// For the account's relay to say who has a username on another.
        pub answer: i64,
        /// For the relay moved to to take the record, where nothing is in between.
        pub arrive: i64,
        /// For the relay that is left to take it.
        pub leave: i64,
        /// The age at which a record is made anew.
        pub renew: i64,
    }
}

calls! {
    now {
        pub fn homes_keys() -> Vec<String> {
            [RECORD, COUNT, OTHERS].map(String::from).to_vec()
        }
    }
    turn {
        /// Begins with what was kept of where an account lives.
        pub fn homes_begin(core: &mut Core, me: &str, key: &[u8], pace: Option<HomesPace>) {
            let kept = Json::read(core.kept(RECORD));
            let mine = kept.and_then(|it| HomeRecord::check(&it, core.now, Some(me), None));
            let count = core.kept(COUNT).parse().unwrap_or(0);
            let others = Json::read(core.kept(OTHERS)).map(|it| it.members().iter().filter_map(|(at, when)| Some((at.clone(), when.int()?))).collect());
            let (me, key, others) = (me.into(), base64::encode(key), others.unwrap_or_default());
            let homes = Homes { me, key, mine, count, others, pace: pace.unwrap_or(PACE), touched: true, ..Homes::default() };
            let before = std::mem::replace(&mut core.net.homes, homes);
            before.asks.into_iter().for_each(|ask| (ask.then)(core, Err(CLOSED.into())));
            people::homes::route_all(core);
        }
        /// The link to the relay the account uses; none where it lets go of it.
        pub fn homes_at(core: &mut Core, link: Option<u32>) {
            core.net.homes.link = link;
            crate::me::outside::attached(core);
            let url = link.and_then(|link| core.net.links.link(link)).map(|it| it.url.clone());
            using::is(core, url.as_deref());
            people::relay_is(core);
            let up = link.is_some_and(|link| core.net.links.is_up(link));
            fallback::state(core, up);
            if up {
                queue(core, Job::Ensure(0, false));
            }
        }
        /// Sees to it that there is a record that names the relay in use, and is new enough. `homes_done` says under `number`
        /// that it was seen to.
        pub fn homes_ensure(core: &mut Core, number: u32) {
            queue(core, Job::Ensure(number, false));
        }
        /// The account is about to move to the relay with this address, dialled at `url` with this pass phrase. That relay is
        /// given the record first, then the one that is left, and then the friends whose relay that is. `homes_done` says
        /// under `number` that the move can be made.
        pub fn homes_move(core: &mut Core, number: u32, address: &str, url: &str, pass: Option<&str>) {
            queue(core, Job::Move(Move { number, address: address.into(), url: url.into(), pass: pass.map(Into::into) }));
        }
    }
    feed {
        pub fn homes(core: &Core, first: bool) -> Option<HomesNow> {
            core.net.homes.shown.clone().filter(|_| first || core.net.homes.new)
        }
    }
}

const RECORD: &str = "net_home";
const COUNT: &str = "net_home_n";
const OTHERS: &str = "net_home_others";

const PACE: HomesPace = HomesPace { busy: 3 * SECOND, answer: 12 * SECOND, arrive: 10 * SECOND, leave: 4 * SECOND, renew: 10 * DAY };
/// Why a relay could not be asked for a username, in words for the person.
const CLOSED: &str = "That relay closed the connection.";

/// How long friends are told of a move before it is made.
const TELL: i64 = 5 * SECOND;
/// How often a record that a relay is too busy for is given again.
const TRIES: u32 = 5;

/// Where someone lives, and the whole of their record.
type Friend = (Vec<String>, String);

struct Move {
    number: u32,
    address: String,
    url: String,
    pass: Option<String>,
}

enum Job {
    /// A record for the relay in use; with true another one, whatever there is.
    Ensure(u32, bool),
    Move(Move),
}

/// What a move waits for.
enum Stage {
    /// The relay moved to, over a link of its own: whether it took the record, and how much it has handed over of what it
    /// kept for this account.
    Arriving {
        link: u32,
        record: HomeRecord,
        took: bool,
        handed: i64,
        again: Option<i64>,
        tried: bool,
    },
    /// The relay that is left.
    Leaving {
        again: Option<i64>,
        tried: bool,
    },
    Telling,
}

struct Moving {
    number: u32,
    stage: Stage,
    until: i64,
}

/// Whom a relay has under a username.
#[derive(Debug, PartialEq)]
pub struct WhoThere {
    pub id: String,
    /// In base64.
    pub key: String,
    /// Where they live, where the relay has that by their own signature: without it they can't be reached from another.
    pub home: Option<HomeRecord>,
    /// The relay asked is this app's own.
    pub here: bool,
    /// Their relay passes messages on to others.
    pub talks: bool,
}

/// What is done once it is known who has a username, or that nobody has; or else why nobody could be asked, in words for the
/// person.
type Told = Box<dyn FnOnce(&mut Core, Result<Option<WhoThere>, String>) + Send>;

struct Ask {
    name: String,
    host: String,
    through: bool,
    until: i64,
    then: Told,
}

struct Busy {
    id: String,
    tries: u32,
    /// When it is given again, until it is.
    at: Option<i64>,
}

#[derive(Default)]
pub struct Homes {
    me: String,
    key: String,
    pace: HomesPace,
    link: Option<u32>,
    mine: Option<HomeRecord>,
    count: i64,
    unsigned: bool,
    others: HashMap<String, i64>,
    friends: BTreeMap<String, Friend>,
    /// Whose record is given again, in the order the relay turned them away.
    busy: Vec<Busy>,
    /// When a record was last given again of someone the relay said it does not know the home of.
    said_again: HashMap<String, i64>,
    /// One at a time, in the order they were asked for; and whether one is under way.
    jobs: VecDeque<Job>,
    at_work: bool,
    moving: Option<Moving>,
    /// Where the account is moving, until it is there: no record is made for the relay that is left, which would take the
    /// move back.
    going: Option<(String, i64)>,
    asks: Vec<Ask>,
    touched: bool,
    shown: Option<HomesNow>,
    new: bool,
}

impl Default for HomesPace {
    fn default() -> Self {
        PACE
    }
}

impl Homes {
    pub fn me(&self) -> &str {
        &self.me
    }

    /// The link to the account's relay.
    pub fn link(&self) -> Option<u32> {
        self.link
    }

    /// The link that one of its own stands in for: what the relay moved to hands over is the account's.
    pub fn stands_for(&mut self, link: u32) -> Option<u32> {
        match self.moving.as_mut().map(|it| &mut it.stage) {
            Some(Stage::Arriving { link: own, handed, .. }) if *own == link => {
                *handed += 1;
                self.link
            }
            _ => None,
        }
    }

    pub fn wake(&self) -> Option<i64> {
        let moving = self.moving.iter().flat_map(|it| {
            let again = match it.stage {
                Stage::Arriving { again, .. } | Stage::Leaving { again, .. } => again,
                Stage::Telling => None,
            };
            [Some(it.until), again]
        });
        let busy = self.busy.iter().map(|it| it.at);
        moving.chain(busy).flatten().chain(self.asks.iter().map(|it| it.until)).min()
    }

    /// The highest count that a record of this account's is known to have.
    fn known(&self) -> i64 {
        self.count.max(self.mine.as_ref().map_or(0, |it| it.count.into()))
    }

    #[cfg(test)]
    pub fn live(&mut self, record: &str) {
        self.mine = HomeRecord::read(&Json::read(record).unwrap());
    }

    /// Where a friend lives, as the relay is told; none where nothing is known of it.
    #[cfg(test)]
    pub fn of_friend(&self, id: &str) -> Option<&str> {
        self.friends.get(id).map(|it| &*it.1)
    }

    fn next_count(&self, now: i64) -> u32 {
        u32::try_from((self.known() + 1).max(now / SECOND)).unwrap_or(u32::MAX)
    }

    /// The addresses of a record for this device on the relay at `here`, the last heard of the others first.
    fn addresses(&self, now: i64, here: &str) -> Vec<String> {
        let is_other = |(at, when): &(&String, &i64)| now - *when < GOOD_FOR && canonical(at).as_deref() != Some(here) && *at != here;
        let mut others: Vec<_> = self.others.iter().filter(is_other).collect();
        others.sort_by_key(|(at, when)| (Reverse(*when), *at));
        [here].into_iter().chain(others.into_iter().map(|(at, _)| &**at)).take(MOST_HOMES).map(Into::into).collect()
    }

    /// Whether the record there is will do for the relay at `here`. One that leaves out another device's relay only does where
    /// it is full: two devices that know of more than it holds would each make one again and again.
    fn will_do(&self, now: i64, here: &str) -> bool {
        self.mine.as_ref().is_some_and(|it| {
            let names_all = || self.addresses(now, here).iter().all(|at| it.is_at(at));
            it.homes[0] == here && now - it.at < self.pace.renew && (it.homes.len() >= MOST_HOMES || names_all())
        })
    }

    /// Has the feed see what changed.
    pub fn look(&mut self) {
        if std::mem::take(&mut self.touched) {
            let now = Some(HomesNow { mine: self.mine.clone().map(Into::into), count: self.known(), unsigned: self.unsigned });
            self.new = self.shown != now;
            self.shown = now;
        }
    }

    pub fn settle(&mut self) {
        self.new = false;
    }
}

/// The link of the account, and that link's relay.
pub fn link(core: &Core) -> Option<&Link> {
    core.net.links.link(core.net.homes.link?)
}

impl Link {
    pub fn here(&self) -> RelayInUse<'_> {
        let relay = self.hello.relay.as_ref();
        RelayInUse {
            url: &self.url,
            id: relay.map(|it| &*it.id),
            own: relay.and_then(|it| it.url.as_deref()),
            via: relay.and_then(|it| it.via.as_deref()),
        }
    }

    fn talks(&self) -> bool {
        self.hello.relay.as_ref().is_some_and(|it| it.talks)
    }
}

fn is_up(core: &Core) -> bool {
    link(core).is_some_and(|it| it.state == LinkPhase::Up)
}

fn talks(core: &Core) -> bool {
    link(core).is_some_and(|it| it.state == LinkPhase::Up && it.talks())
}

fn is_here(core: &Core, homes: &[String]) -> bool {
    link(core).is_some_and(|it| it.here().is_any(homes.iter().map(|home| &**home)))
}

/// Says something to the account's relay, where that is up.
fn say(core: &mut Core, what: String) -> bool {
    core.net.homes.link.is_some_and(|link| links::tell(core, link, &what))
}

fn as_said(record: &str) -> String {
    format!(r#"{{"dir":"home","rec":{record}}}"#)
}

fn telling(record: &HomeRecord) -> String {
    as_said(&record.to_json().to_string())
}

/// Gives the relay a friend's record, where they live on another.
fn give(core: &mut Core, (homes, record): &Friend) {
    if is_up(core) && !is_here(core, homes) {
        say(core, as_said(record));
    }
}

/// What a relay is told as this account signs in to it, before anything else can be sent: where the account lives, where that
/// is there, and then its friends who live elsewhere. None for a link that is no home of its.
pub fn first(core: &Core, of: u32) -> Option<Vec<String>> {
    let homes = &core.net.homes;
    if let Some(Moving { stage: Stage::Arriving { link, record, .. }, .. }) = &homes.moving
        && *link == of
    {
        return Some(vec![telling(record)]);
    }
    if homes.link != Some(of) {
        return None;
    }
    let own = homes.mine.iter().filter(|it| is_here(core, &it.homes)).map(telling);
    let friends = homes.friends.values().filter(|(homes, _)| !is_here(core, homes)).map(|(_, record)| as_said(record));
    Some(own.chain(friends).collect())
}

fn queue(core: &mut Core, job: Job) {
    core.net.homes.jobs.push_back(job);
    next(core);
}

/// The job there was is done, and so is what was asked for under this number.
fn done(core: &mut Core, number: u32) {
    let homes = &mut core.net.homes;
    (homes.at_work, homes.moving) = (false, None);
    if number > 0 {
        homes_done(core, number);
    }
    next(core);
}

fn next(core: &mut Core) {
    let homes = &mut core.net.homes;
    let Some(job) = (!homes.at_work).then(|| homes.jobs.pop_front()).flatten() else { return };
    homes.at_work = true;
    let now = core.now;
    let here = link(core).and_then(|it| it.here().address());
    match job {
        Job::Ensure(number, anew) => {
            let homes = &mut core.net.homes;
            homes.going.take_if(|(to, since)| Some(&*to) == here.as_ref() || now - *since > MINUTE);
            match here.filter(|here| anew || homes.going.is_none() && !homes.will_do(now, here)) {
                Some(here) => sign(core, &here, number, |core, record, number| {
                    keep(core, record);
                    done(core, number);
                }),
                None => done(core, number),
            }
        }
        Job::Move(it) => {
            let to = if is_ghost_relay(&it.address) { Some(it.address.clone()) } else { canonical(&it.address) };
            let homes = &mut core.net.homes;
            match to.filter(|to| homes.mine.as_ref().is_none_or(|mine| mine.homes[0] != *to)) {
                Some(to) => {
                    homes.going = Some((to.clone(), now));
                    sign(core, &to, it.number, |core, record, number| arrive(core, record, Move { number, ..it }));
                }
                None => done(core, it.number),
            }
        }
    }
}

/// Signs a record for the relay at `here`. Its count is kept at once, so that it is never used twice. Where it can't be
/// signed the job is over.
fn sign(core: &mut Core, here: &str, number: u32, then: impl FnOnce(&mut Core, HomeRecord, u32) + Send + 'static) {
    let (homes, now) = (&core.net.homes, core.now);
    let key = base64::decode(&homes.key).and_then(|key| key.try_into().ok());
    let record = key.and_then(|key| HomeRecord::unsigned(key, homes.addresses(now, here), homes.next_count(now), now));
    let Some((record, link)) = record.zip(homes.link) else { return done(core, number) };
    let me = homes.me.clone();
    link_sign(core, link, &record.words_to_sign(), move |core, signature| {
        if core.net.homes.me != me {
            return;
        }
        match signature.and_then(|it| it.try_into().ok()) {
            Some(signature) => {
                counted(core, record.count.into());
                then(core, HomeRecord { signature, ..record }, number);
            }
            None => {
                (core.net.homes.unsigned, core.net.homes.touched) = (true, true);
                done(core, number);
            }
        }
    });
}

/// Another record of this account's was made with this count.
fn counted(core: &mut Core, count: i64) {
    let homes = &mut core.net.homes;
    if count > homes.known() {
        (homes.count, homes.touched) = (count, true);
        core.keep(COUNT, count.to_string());
    }
}

fn is_mine(core: &mut Core, record: HomeRecord) {
    core.keep(RECORD, record.to_json().to_string());
    let homes = &mut core.net.homes;
    (homes.mine, homes.unsigned, homes.touched) = (Some(record), false, true);
    people::homes::tell_soon(core);
}

/// Keeps a record as this device's, and gives it to the relay.
fn keep(core: &mut Core, record: HomeRecord) {
    let said = telling(&record);
    is_mine(core, record);
    say(core, said);
}

/// The relay moved to is given the record before any other relay or friend is. A relay takes what another passes it for
/// someone only where they have signed in there, and packets of friends who had the record first would be refused.
///
/// That is over a connection of its own, which nobody who watches sees.
fn arrive(core: &mut Core, record: HomeRecord, to: Move) {
    // Where the account's relay is not up, no relay is given the record before the new one is, as the app signs in there.
    if !is_up(core) {
        keep(core, record);
        return done(core, to.number);
    }
    let within = core.net.homes.pace.arrive;
    let (url, me) = (to.url.clone(), core.net.homes.me.clone());
    link_given(core, &url, within, move |core, given| {
        if core.net.homes.me != me {
            return;
        }
        let (link, until) = (own_number(core), core.now + given.unwrap_or(within));
        let homes = &mut core.net.homes;
        let key = base64::decode(&homes.key).unwrap_or_default();
        let stage = Stage::Arriving { link, record, took: false, handed: 0, again: None, tried: false };
        homes.moving = Some(Moving { number: to.number, stage, until });
        links::make(core, LinkAbout { link, url: &to.url, id: &me, key: &key, device: "", keeps: false, pace: None }, |it| {
            it.mode_is(LinkMode::Invisible);
            it.pass = to.pass;
            it.start();
        });
    });
}

/// Whether the relay moved to is done with: it answered and handed over all that it kept for this account, or it won't.
pub fn arrived(core: &mut Core) {
    let homes = &core.net.homes;
    let Some(Moving { stage: Stage::Arriving { link, took, handed, .. }, until, .. }) = &homes.moving else { return };
    let (link, late) = (*link, *until <= core.now);
    let over = core.net.links.link(link).is_none_or(|it| match it.state {
        LinkPhase::Up => (*took || !it.talks()) && *handed >= it.welcome.held,
        // It is not tried again: a relay that is down holds up no move by more than that.
        LinkPhase::Down => true,
        _ => false,
    });
    if late || over {
        let leave = homes.pace.leave;
        links::let_go(core, link);
        let Some(it) = core.net.homes.moving.take() else { return };
        if let Stage::Arriving { record, .. } = it.stage {
            let until = core.now + leave;
            core.net.homes.moving = Some(Moving { stage: Stage::Leaving { again: None, tried: false }, until, ..it });
            keep(core, record);
        }
        if !is_up(core) {
            done(core, it.number);
        }
    }
}

/// The relay that is left knows where the account goes, or had its time. Whoever is to hear it while that relay still takes
/// what is for them is told now.
fn left(core: &mut Core) {
    let until = core.now + TELL;
    let Some(it) = &mut core.net.homes.moving else { return };
    (it.stage, it.until) = (Stage::Telling, until);
    let number = it.number;
    people::homes::tell_before_leaving(core, move |core| {
        if core.net.homes.moving.as_ref().is_some_and(|it| it.number == number && matches!(it.stage, Stage::Telling)) {
            done(core, number);
        }
    });
}

/// The state of a link changed.
pub fn state(core: &mut Core, link: u32, now: LinkPhase) {
    if core.net.homes.link == Some(link) && now == LinkPhase::Up {
        queue(core, Job::Ensure(0, false));
    }
    if core.net.homes.link == Some(link) {
        fallback::state(core, now == LinkPhase::Up);
        people::relay_is(core);
    }
    arrived(core);
}

/// What a relay said of records: its answer to one it was given, or this account's own that it was asked for.
pub fn heard(core: &mut Core, link: u32, words: &str) {
    let Some(said) = Json::read(words) else { return };
    let (word, about) = (said.get_str("dir").unwrap_or_default(), said.get_str("a").unwrap_or_default());
    let (yes, why) = (said.get("ok") == Some(&Json::Bool(true)), said.get_str("err").unwrap_or_default());
    let homes = &mut core.net.homes;
    let (own, now, busy, leave) = (about == homes.me, core.now, homes.pace.busy, homes.pace.leave);
    match homes.moving.as_mut().map(|it| (&mut it.until, &mut it.stage)) {
        Some((_, Stage::Arriving { link: there, took, again, tried, .. })) if *there == link => {
            if (word == "err" && said.get_str("about") == Some("home")) || (word == "home" && own) {
                if why == "busy" && !yes && !*tried {
                    (*again, *tried) = (Some(now + busy), true);
                } else {
                    *took = true;
                }
            }
            return arrived(core);
        }
        Some((until, Stage::Leaving { again, tried })) if homes.link == Some(link) && word == "home" && own => {
            if why == "busy" && !yes && !*tried {
                (*again, *tried, *until) = (Some(now + busy), true, now + busy + leave);
                return;
            }
            left(core);
        }
        _ => {}
    }
    let homes = &mut core.net.homes;
    if homes.link != Some(link) || (word != "home" && word != "home?") {
        return;
    }
    if word == "home?" {
        if own {
            own_there(core, &said);
        }
    } else if yes {
        homes.busy.retain(|it| it.id != about);
        let known = homes.known();
        if own && said.get("n").and_then(Json::int).is_some_and(|n| n > known) {
            let me = homes.me.clone();
            say(core, json!({"dir": "home?", "a": me}).to_string());
        }
    } else if why == "old" && own {
        queue(core, Job::Ensure(0, true));
    } else if why == "busy" && (own || homes.friends.contains_key(about)) {
        let had = homes.busy.iter().position(|it| it.id == about).map(|at| homes.busy.remove(at));
        let tries = had.map_or(0, |it| it.tries) + 1;
        if tries <= TRIES {
            homes.busy.push(Busy { id: about.into(), tries, at: Some(now + busy * i64::from(tries)) });
        }
    }
}

/// This account's own record, as a relay has it. Where it names this relay first it is this device's; where it names
/// another first, a device that is there made it, and only the next record here is another for it.
fn own_there(core: &mut Core, said: &Json) {
    let homes = &core.net.homes;
    let record = said.get("rec").and_then(|it| HomeRecord::check(it, core.now, Some(&homes.me), Some(&homes.key)));
    let Some(record) = record.filter(|it| homes.mine.as_ref().is_none_or(|mine| it.is_newer_than(mine))) else { return };
    counted(core, record.count.into());
    if is_here(core, &record.homes[..1]) {
        is_mine(core, record);
    } else {
        of_mine(core, &record);
    }
}

/// Where this account lives, as it signed it itself; none until it has.
pub fn mine(core: &Core) -> Option<&HomeRecord> {
    core.net.homes.mine.as_ref()
}

/// Another device of this account said that it lives there.
pub fn heard_own(core: &mut Core, record: &Json) {
    let homes = &core.net.homes;
    if let Some(it) = HomeRecord::check(record, core.now, Some(&homes.me), Some(&homes.key)) {
        of_mine(core, &it);
    }
}

/// A friend lives there, by a record that was checked: the relay is given it where that is another.
pub fn friend_lives(core: &mut Core, record: &Json) {
    if let Some(it) = HomeRecord::read(record) {
        let (id, one) = (it.name, (it.homes, record.to_string()));
        give(core, &one);
        core.net.homes.friends.insert(id, one);
    }
}

/// This is no friend any more.
pub fn friend_gone(core: &mut Core, id: &str) {
    core.net.homes.friends.remove(id);
    core.net.homes.said_again.remove(id);
}

fn of_mine(core: &mut Core, record: &HomeRecord) {
    counted(core, record.count.into());
    let (at, now) = (&record.homes[0], core.now);
    let here = link(core).and_then(|it| it.here().address());
    let homes = &mut core.net.homes;
    if Some(at) == here.as_ref() || (here.is_some() && canonical(at) == here) || homes.others.get(at).is_some_and(|when| *when >= record.at) {
        return;
    }
    homes.others.insert(at.clone(), record.at);
    homes.others.retain(|_, when| now - *when < GOOD_FOR);
    homes.touched = true;
    let mut others: Vec<_> = homes.others.iter().map(|(at, when)| (at.clone(), Json::Int(*when))).collect();
    others.sort_by(|(one, _), (other, _)| one.cmp(other));
    core.keep(OTHERS, Json::Map(json::Map(others)).to_string());
    if is_up(core) {
        queue(core, Job::Ensure(0, false));
    }
}

/// Whether a record may be given again now that the relay said it does not have it: once a minute at most.
fn again(core: &mut Core, id: &str) -> bool {
    let (now, all) = (core.now, &mut core.net.homes.said_again);
    let yes = all.get(id).is_none_or(|at| now - at >= MINUTE);
    if yes {
        all.insert(id.into(), now);
    }
    yes
}

/// The relay only kept a packet here for a friend who lives on another: it knows that no longer.
pub fn kept_here(core: &mut Core, link: u32, id: &str) {
    let Some(one) = core.net.homes.friends.get(id).cloned() else { return };
    if core.net.homes.link == Some(link) && talks(core) && !is_here(core, &one.0) && again(core, id) {
        give(core, &one);
    }
}

/// The relay passes nothing on for this account, since it doesn't know where it lives. Where the record names another relay a
/// move is under way, which tells the relay itself.
pub fn no_home(core: &mut Core, link: u32) {
    let homes = &core.net.homes;
    let Some(mine) = homes.mine.clone().filter(|_| homes.link == Some(link)) else { return };
    if is_here(core, &mine.homes) && is_up(core) && again(core, "") {
        say(core, telling(&mine));
    }
}

/// What the account's relay says of a username. True where it answers something that was asked here.
pub fn named(core: &mut Core, link: u32, words: &str) -> bool {
    if core.net.homes.link != Some(link) || core.net.homes.asks.is_empty() {
        return false;
    }
    let Some(said) = Json::read(words) else { return false };
    let is = |key: &str, one: &str| said.get_str(key) == Some(one);
    let wrong = is("dir", "err") && is("about", "whois");
    let answers = |it: &Ask| is("at", &it.host) && (wrong || (is("dir", "whois") && is("name", &it.name)));
    let asks = &mut core.net.homes.asks;
    let all: Vec<_> = asks.extract_if(.., |it| answers(it)).collect();
    let answered = !all.is_empty();
    for ask in all {
        let who = said.get_str("id").zip(said.get_str("key"));
        let answer = match (who, said.get("why").filter(|it| !it.is_null()).map(Json::str)) {
            _ if wrong => Err(said.get_text("err").unwrap_or_else(|| "That did not work.".into())),
            (Some((id, key)), _) => {
                let home = said.get("home").and_then(|it| HomeRecord::check(it, core.now, Some(id), Some(key)));
                let here = said.get("here") == Some(&Json::Bool(true));
                Ok(Some(WhoThere { id: id.into(), key: key.into(), home, here, talks: true }))
            }
            (None, None) => Ok(None),
            (None, Some(Some("off"))) => Err(format!("Your relay doesn't pass messages to {}.", ask.host)),
            (None, Some(Some("refused"))) => Err(format!("{} doesn't take messages from your relay.", ask.host)),
            _ => {
                itself(core, ask);
                continue;
            }
        };
        (ask.then)(core, answer);
    }
    answered
}

/// Who has a username on the relay at `host`: this account's relay is asked, where it talks to others; and that relay itself
/// where it does not or got no answer, unless `through` says to ask no one else.
pub fn whois(core: &mut Core, name: &str, host: &str, through: bool, then: Told) {
    if hub_of_host(host).is_none() {
        return then(core, Err(format!("\"{host}\" isn't a relay's address.")));
    }
    if !may_ask(host) {
        let why = "isn't a relay this app can ask: a relay's address is a name on the internet, on the usual port.";
        return then(core, Err(format!("\"{host}\" {why}")));
    }
    let ask = Ask { name: name.into(), host: host.into(), through, until: core.now + core.net.homes.pace.answer, then };
    let asked = json!({"dir": "whois", "name": name, "at": host}).to_string();
    if talks(core) && say(core, asked) { core.net.homes.asks.push(ask) } else { itself(core, ask) }
}

/// Asks the relay itself, as nobody. The account's could not say.
fn itself(core: &mut Core, ask: Ask) {
    let Ask { name, host, then, .. } = ask;
    let Some(url) = hub_of_host(&host).filter(|_| !ask.through) else {
        return then(core, Err(format!("{host} can't be asked through your relay just now.")));
    };
    visits::whois(core, &url, &name, &random::<32>(), move |core, met| {
        let answer = match met.what {
            Ok(Answer::Found(who)) => Ok(who.map(|it| there(core.now, it))),
            Err(Why::Unreached) => Err("That relay couldn't be reached.".into()),
            Err(Why::Refused) => Err("That relay refused this app.".into()),
            Err(Why::Closed) => Err(CLOSED.into()),
            Err(Why::Silent) => Err("That relay didn't answer.".into()),
            Err(Why::Unknown(Some(said))) => Err(said),
            _ => Err("That relay couldn't say.".into()),
        };
        then(core, answer);
    });
}

fn there(now: i64, it: Found) -> WhoThere {
    let home = it.home.and_then(|home| HomeRecord::check(&home, now, Some(&it.id), Some(&it.key)));
    WhoThere { id: it.id, key: it.key, home, here: false, talks: it.talks }
}

/// Goes on with what was waited for long enough.
pub fn woke(core: &mut Core) {
    let now = core.now;
    let homes = &mut core.net.homes;
    let late: Vec<_> = homes.asks.extract_if(.., |it| it.until <= now).collect();
    let again: Vec<_> = homes.busy.iter_mut().filter_map(|it| it.at.take_if(|at| *at <= now).map(|_| it.id.clone())).collect();
    let mut stage_again = None;
    let own_link = homes.link;
    if let Some(Moving { stage: Stage::Arriving { again, .. } | Stage::Leaving { again, .. }, .. }) = &mut homes.moving {
        stage_again = again.take_if(|at| *at <= now);
    }
    if stage_again.is_some()
        && let Some(it) = &homes.moving
    {
        let (link, record) = match &it.stage {
            Stage::Arriving { link, record, .. } => (Some(*link), Some(record)),
            _ => (own_link, homes.mine.as_ref()),
        };
        if let Some((link, said)) = link.zip(record.map(telling)) {
            links::tell(core, link, &said);
        }
    }
    late.into_iter().for_each(|ask| itself(core, ask));
    for id in again {
        let homes = &core.net.homes;
        let own = homes.mine.as_ref().filter(|_| id == homes.me).map(telling);
        if let Some(said) = own.or_else(|| homes.friends.get(&id).map(|(_, record)| as_said(record))) {
            say(core, said);
        }
    }
    arrived(core);
    match &core.net.homes.moving {
        Some(Moving { stage: Stage::Leaving { .. }, until, .. }) if *until <= now => left(core),
        Some(Moving { stage: Stage::Telling, until, number }) if *until <= now => done(core, *number),
        _ => {}
    }
}
