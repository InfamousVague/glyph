//! The account's directory on the current link. Replies carry a kind and a network, not a request number.
use super::tasks::{self, profile_done};
use super::{active, badges, handles, mine, read_profile, seen_key, updates};
use crate::account::profile::{
    accounts,
    lookups::{self, Lookups},
    usernames::{self, Usernames, Why},
};
use crate::json::Json;
use crate::money::{
    chain,
    names::{self, Names, Verdict},
    told::Ask,
};
use crate::net::{links, moves};
use crate::people::outside::{AccountKey, WhoIs};
use crate::relays::link::LinkPhase;
use crate::running::{self, Core};
use crate::signed::tidy_username;
use crate::time::{MINUTE, SECOND};
use crate::{calls, json, wire};
use std::collections::BTreeMap;
use std::mem::take;

pub const TIMER: &str = "profile: directory";
const CHANGED: &str = "connection";
const BUSY: &str = "busy";
const UNREACHABLE: &str = "unreachable";

wire! {
    pub struct ProfileReply {
        pub status: u32,
        pub body: Vec<u8>,
    }
    pub struct NameVerdict {
        pub verdict: String,
        pub holder: Option<AccountKey>,
        pub since: Option<i64>,
    }
}

type Lookup = Box<dyn FnOnce(&mut Core, Option<WhoIs>) + Send>;
type Held = Box<dyn FnOnce(&mut Core, Option<String>) + Send>;

#[derive(Default)]
pub struct Directory {
    pub names: Option<Usernames>,
    pub paired: bool,
    pub phone_said: Option<String>,
    pub up: bool,
    pub(super) link: Option<u32>,
    key: Option<[u8; 33]>,
    waiting: BTreeMap<(String, String), Pending>,
    changing: Option<u32>,
    checking: Vec<u32>,
    held: Vec<Held>,
    looking: BTreeMap<String, Vec<Lookup>>,
    lookups: Lookups,
    chain: Names,
    serial: u64,
    #[cfg(test)]
    pub(super) sent: Option<Vec<String>>,
}

struct Pending {
    until: i64,
    action: Action,
    serial: u64,
}

enum Action {
    Request(u32),
    Account(u32, Option<i64>),
    Browser(u32, i64),
    Opening(u32, Option<Json>),
    Login(u32),
    Unlink(u32),
    Forget(u32),
    Follows(u32),
    Referral(Vec<u32>, bool),
    Name,
    Held,
    Lookup(String),
    Badges,
}

pub fn begin(core: &mut Core, key: &[u8], paired: bool) {
    let dir = &mut core.own_profile.directory;
    dir.key = key.try_into().ok();
    dir.paired = paired;
    let key = dir.key.unwrap_or([0; 33]);
    core.own_profile.directory.names = Some(Usernames::new(key, "", |n| core.kept(n).to_owned()));
    if paired {
        return follow(core, None);
    }
    handles::tell_number(core);
    if in_use(core) {
        tasks::profile_connect(core)
    }
    attached(core);
}

fn in_use(core: &Core) -> bool {
    core.own_profile.woken || core.own_profile.handles.in_use() || core.kept("me_used") == "on"
}

pub fn attached(core: &mut Core) {
    if !active(core) || core.own_profile.directory.paired {
        return;
    }
    use_link(core, core.net.homes.link());
}

fn use_link(core: &mut Core, link: Option<u32>) {
    if !active(core) || core.own_profile.directory.paired || core.own_profile.directory.link == link {
        return;
    }
    core.own_profile.directory.link = link;
    reset(core);
    if let Some(link) = link.filter(|l| core.net.links.is_up(*l)) {
        state(core, link, LinkPhase::Up)
    }
}

pub fn state(core: &mut Core, link: u32, phase: LinkPhase) {
    if core.own_profile.directory.link != Some(link) {
        return;
    }
    if phase != LinkPhase::Up {
        return reset(core);
    }
    if !core.own_profile.directory.up {
        core.own_profile.directory.up = true;
        if in_use(core) {
            greet(core)
        }
    }
}

pub fn cancel_requests(core: &mut Core) {
    let waiting = &mut core.own_profile.directory.waiting;
    let cancelled: Vec<_> = waiting.extract_if(.., |_, it| matches!(it.action, Action::Account(..))).collect();
    for ((_, network), wait) in cancelled {
        finish(core, &network, wait.action, None, Some(CHANGED));
    }
    timer(core)
}

pub fn reset(core: &mut Core) {
    if active(core) {
        updates::afresh(core);
    }
    core.own_profile.generation = core.own_profile.generation.wrapping_add(1);
    core.own_profile.handles.ready = false;
    let dir = &mut core.own_profile.directory;
    dir.up = false;
    dir.chain = Names::default();
    dir.lookups = Lookups::default();
    let waiting = take(&mut dir.waiting);
    let held = take(&mut dir.held);
    let looking = take(&mut dir.looking);
    let changing = dir.changing.take();
    let checking = take(&mut dir.checking);
    let hub = dir.link.and_then(|link| core.net.links.link(link));
    dir.key = hub.and_then(|it| it.key.as_slice().try_into().ok()).or(dir.key);
    let key = dir.key.unwrap_or([0; 33]);
    if active(core) {
        let url = hub.map(|it| it.url.as_str()).unwrap_or_default();
        core.own_profile.directory.names = Some(Usernames::new(key, url, |n| core.kept(n).into()))
    }
    core.not_later(TIMER);
    for ((_, network), wait) in waiting {
        if !matches!(wait.action, Action::Name | Action::Held | Action::Lookup(_)) {
            finish(core, &network, wait.action, None, Some(CHANGED));
        }
    }
    for n in checking {
        profile_done(core, n, Some(CHANGED), "")
    }
    if let Some(n) = changing {
        profile_done(core, n, Some(CHANGED), "")
    }
    for then in held {
        then(core, None)
    }
    for then in looking.into_values().flatten() {
        then(core, None)
    }
}

pub fn tell(core: &mut Core, what: &Json) -> bool {
    #[cfg(test)]
    if let Some(sent) = &mut core.own_profile.directory.sent {
        sent.push(what.to_string());
        return true;
    }
    let dir = &core.own_profile.directory;
    dir.up && dir.link.is_some_and(|link| links::tell(core, link, &what.to_string()))
}

pub fn greet(core: &mut Core) {
    let name = core.kept(usernames::NAME);
    let hello = json!({"dir":"hello","sync":2}).and("name", (!name.is_empty()).then_some(name));
    tell(core, &hello);
}

fn follow(core: &mut Core, request: Option<u32>) {
    let generation = core.own_profile.generation;
    tasks::profile_phone(core, r#"{"dir":"state"}"#, move |core, answer| {
        if generation != core.own_profile.generation {
            return;
        }
        let said = answer.as_deref().and_then(Json::read).unwrap_or_default();
        let me = &mut core.own_profile;
        me.handles.ready = said.get("ready").and_then(Json::bool) == Some(true);
        me.directory.phone_said = (!me.handles.ready).then(|| said.get_text("err").unwrap_or_else(|| "phone".into()));
        if let Some(links) = said.get("links") {
            me.handles.links = handles::strings(links)
        }
        if let Some(ways) = said.get("ways") {
            me.handles.ways = handles::strings(ways)
        }
        if let Some(on) = said.get("listed").and_then(Json::bool) {
            me.handles.listed = on
        }
        if let Some(n) = request {
            profile_done(core, n, None, "");
        }
    })
}

pub fn phone_list(core: &mut Core, on: bool) {
    let was = core.own_profile.handles.listed;
    core.own_profile.handles.listed = on;
    let generation = core.own_profile.generation;
    tasks::profile_phone(core, &json!({"dir":"listed","on":on}).to_string(), move |core, answer| {
        if generation != core.own_profile.generation {
            return;
        }
        let said = answer.as_deref().and_then(Json::read);
        let chosen = said.as_ref().and_then(|it| it.get("on")).and_then(Json::bool);
        core.own_profile.handles.listed = chosen.unwrap_or(was);
        core.own_profile.directory.phone_said = chosen.is_none().then(|| said.and_then(|it| it.get_text("err")).unwrap_or_else(|| "phone".into()));
    })
}

fn ask(core: &mut Core, what: Json, action: Action) {
    let dir = what.get_str("dir").unwrap_or_default();
    let network = what.get_str("p").unwrap_or_default();
    let (answer, seconds) = match dir {
        "unlink" => ("unlinked", 8),
        "forget" => ("forgotten", 8),
        "check" => ("linked", 40),
        "code" => ("linked", 30),
        "text" => ("text", 30),
        "follows" => ("follows", 90),
        "release" => ("released", 25),
        "referral?" | "referral-claim" => ("referral", 25),
        "showcase" => ("souls", 25),
        _ => (dir, 25),
    };
    request(core, &what, answer, network, seconds * SECOND, action)
}

fn request(core: &mut Core, what: &Json, answer: &str, network: &str, within: i64, action: Action) {
    let key = (answer.to_owned(), network.to_owned());
    if core.own_profile.directory.waiting.contains_key(&key) {
        return finish(core, network, action, None, Some(BUSY));
    }
    let paired = core.own_profile.directory.paired;
    if !paired && !tell(core, what) {
        return finish(core, network, action, None, Some(UNREACHABLE));
    }
    if !paired {
        core.keep("me_used", "on".into())
    }
    let directory = &mut core.own_profile.directory;
    directory.serial = directory.serial.wrapping_add(1);
    let serial = directory.serial;
    directory.waiting.insert(key.clone(), Pending { until: core.now.saturating_add(within), action, serial });
    if paired {
        let generation = core.own_profile.generation;
        tasks::profile_phone(core, &what.to_string(), move |core, answer| {
            if generation != core.own_profile.generation || core.own_profile.directory.waiting.get(&key).is_none_or(|it| it.serial != serial) {
                return;
            }
            let said = answer.as_deref().and_then(Json::read);
            let error = match &said {
                None => Some(UNREACHABLE),
                Some(it) if it.get_str("dir") == Some("err") => Some("relay"),
                _ => None,
            };
            if let Some(value) = &said
                && value.get_str("dir") == Some("linked")
                && let Some(handle) = value.get_str("handle")
            {
                core.own_profile.handles.links.set("phone", handle);
                handles::keep(core);
            }
            answer_one(core, key, said.as_ref(), error);
            work(core)
        });
    }
    timer(core)
}

fn answer_one(core: &mut Core, key: (String, String), said: Option<&Json>, error: Option<&str>) {
    if let Some(said) = said
        && let Some(Pending { action: Action::Account(_, expected), .. }) = core.own_profile.directory.waiting.get(&key)
        && *expected != said.get("rid").and_then(Json::int)
    {
        return;
    }
    // A linked reply can arrive before the platform returns from launching
    // the browser. The caller still needs the platform's result first.
    if let Some(said) = said
        && let Some(Pending { action: Action::Opening(_, early), .. }) = core.own_profile.directory.waiting.get_mut(&key)
    {
        early.get_or_insert_with(|| said.clone());
        return;
    }
    if let Some(wait) = core.own_profile.directory.waiting.remove(&key) {
        finish(core, &key.1, wait.action, said, error)
    }
}

fn finish(core: &mut Core, network: &str, action: Action, said: Option<&Json>, error: Option<&str>) {
    let success = said.filter(|_| error.is_none());
    let body = || said.map(ToString::to_string).unwrap_or_default();
    match action {
        Action::Name | Action::Held => {
            let hash = success.map(|it| it.get_text("k").unwrap_or_default());
            for then in take(&mut core.own_profile.directory.held) {
                then(core, hash.clone())
            }
            if matches!(action, Action::Name)
                && let Some(names) = core.own_profile.directory.names.as_mut()
            {
                if error == Some("relay") && names.failed_change(core.now) {
                    if let Some(n) = core.own_profile.directory.changing.take() {
                        profile_done(core, n, error, &body())
                    }
                    return;
                }
                names.heard(success, core.now);
                if let Some(reply) = success {
                    reuse_name(core, reply)
                }
            }
        }
        Action::Lookup(name) => {
            if let Some(error) = error {
                let trouble = said.and_then(|it| it.get_text("err")).unwrap_or_else(|| error.into());
                found(core, &name, None, trouble)
            }
            if let Some(reply) = success {
                for statement in reply.get("move").into_iter().chain(reply.get("moves").and_then(Json::list).unwrap_or_default()).take(64) {
                    moves::heard(core, statement, core.now, None);
                }
            }
            core.own_profile.directory.lookups.heard_with(success, core.now, |id| core.net.moves.retired(id))
        }
        Action::Badges => badges::heard(core, success),
        Action::Browser(n, within) => {
            let Some(url) = success.and_then(|it| it.get_str("url")) else { return profile_done(core, n, error.or(Some("address")), &body()) };
            let key = ("linked".to_string(), network.to_string());
            if core.own_profile.directory.waiting.contains_key(&key) {
                return profile_done(core, n, Some(BUSY), "");
            }
            let directory = &mut core.own_profile.directory;
            directory.serial = directory.serial.wrapping_add(1);
            let serial = directory.serial;
            // profile_open has its own deadline. The sign-in wait starts on success.
            directory.waiting.insert(key.clone(), Pending { until: i64::MAX, serial, action: Action::Opening(n, None) });
            let generation = core.own_profile.generation;
            tasks::profile_open(core, n, url, move |core, opened| {
                if generation != core.own_profile.generation {
                    return;
                }
                let Some(wait) = core.own_profile.directory.waiting.get_mut(&key).filter(|it| it.serial == serial) else { return };
                let Action::Opening(_, early) = &mut wait.action else { return };
                let early = early.take();
                wait.action = Action::Login(n);
                wait.until = core.now.saturating_add(within.max(0));
                if opened != Some(true) {
                    answer_one(core, key, None, Some("browser"));
                } else if let Some(early) = early {
                    let failure = (early.get_str("dir") == Some("err")).then_some("relay");
                    answer_one(core, key, Some(&early), failure);
                }
                timer(core)
            });
        }
        Action::Opening(n, _) => profile_done(core, n, error, ""),
        Action::Login(n) => {
            let account = success.map(super::rules::login);
            profile_done(core, n, error, &account.map_or_else(body, |it| it.to_string()))
        }
        Action::Request(n) | Action::Account(n, _) => profile_done(core, n, error, &body()),
        Action::Unlink(n) => {
            if error.is_some() {
                let dropped = core.kept("me_dropped");
                if !dropped.split(',').any(|it| it == network) {
                    let next = [dropped, network].into_iter().filter(|it| !it.is_empty()).collect::<Vec<_>>().join(",");
                    core.keep("me_dropped", next)
                }
            }
            profile_done(core, n, None, "")
        }
        Action::Forget(n) => {
            handles::clear(core);
            profile_done(core, n, error, &body())
        }
        Action::Follows(n) => {
            if let Some(reply) = success {
                let list = reply.get("handles").and_then(Json::list).unwrap_or_default();
                let count = handles::add(core, network, list.iter().filter_map(Json::str));
                profile_done(core, n, None, &count.to_string())
            } else {
                profile_done(core, n, error, &body())
            }
        }
        Action::Referral(numbers, verified) => {
            let now = core.own_profile.handles.number().is_some();
            if success.is_some() && now != verified {
                return ask(core, json!({"dir":"referral?"}), Action::Referral(numbers, now));
            }
            let body = body();
            for n in numbers {
                profile_done(core, n, error, &body)
            }
        }
    }
}

/// A greeting may ask for the name to settle it, then immediately want the chain state from the same answer.
fn reuse_name(core: &mut Core, reply: &Json) {
    let Some(names) = core.own_profile.directory.names.as_mut() else { return };
    if names.reuse_greeting() {
        names.heard(Some(reply), core.now)
    }
}

fn greeted(core: &mut Core, url: &str, chain: bool) {
    let has_account = !core.kept("acct_address").is_empty();
    if let Some(names) = core.own_profile.directory.names.as_mut().filter(|_| !url.is_empty()) {
        names.greeting(url, core.now, chain);
        if has_account {
            names.find(core.now)
        }
    }
}

pub fn heard(core: &mut Core, link: u32, words: &str) -> bool {
    if core.own_profile.directory.link != Some(link) || !core.own_profile.directory.up {
        return false;
    }
    let Some(said) = Json::read(words) else { return false };
    if let Some(id) = said.get("rid").and_then(Json::int) {
        let key = ("sync".into(), format!("#{id}"));
        if !core.own_profile.directory.waiting.contains_key(&key) {
            return false;
        }
        let error = (said.get_str("dir") == Some("err")).then_some("relay");
        answer_one(core, key, Some(&said), error);
        timer(core);
        return true;
    }
    updates::signal(core, &said);
    let Some(dir) = said.get_str("dir") else { return false };
    let network = said.get_str("p").unwrap_or_default();
    let mut key = (dir.to_string(), network.to_string());
    let mut error = None;
    let mut pass = false;
    match dir {
        "hello" => {
            handles::hello(core, &said);
            updates::answer_computers(core);
            if !core.money.shop.started {
                badges::holdings(core, &said);
            }
            let url = core.net.links.link(link).map(|it| it.url.clone()).unwrap_or_default();
            greeted(core, &url, true);
            pass = true;
        }
        "souls" | "souls-gifts" => {
            if !core.money.shop.started {
                badges::holdings(core, &said);
            }
            pass = true
        }
        "linked" => {
            if let Some(handle) = said.get_str("handle") {
                handles::linked(core, network, handle)
            }
        }
        "listed" => {
            core.own_profile.handles.listed = said.get("on").and_then(Json::bool) == Some(true);
            handles::keep(core)
        }
        "joined" => handles::arrived(core, &said),
        "name-chain" if said.get("ok").is_none() => {
            if let Some(names) = core.own_profile.directory.names.as_mut() {
                names.told(&said, core.now)
            }
            work(core);
            return true;
        }
        "whois" => {
            if said.get("at").is_some() {
                return false;
            }
            if let Some(Pending { action: Action::Lookup(name), .. }) = core.own_profile.directory.waiting.get(&key)
                && said.get_str("name") != Some(name)
            {
                return true;
            }
        }
        "err" => {
            let Some(about) = said.get_str("about") else { return false };
            if about == "whois" && said.get("at").is_some() {
                return false;
            }
            key.0 = match about {
                "check" | "code" => "linked",
                "release" => "released",
                "unlink" => "unlinked",
                "forget" => "forgotten",
                "referral?" | "referral-claim" => "referral",
                "showcase" => "souls",
                other => other,
            }
            .into();
            if !core.own_profile.directory.waiting.contains_key(&key) {
                return false;
            }
            error = Some("relay");
        }
        "release" => key.0 = "released".into(),
        _ if !core.own_profile.directory.waiting.contains_key(&key) => return false,
        _ => {}
    }
    answer_one(core, key, Some(&said), error);
    work(core);
    !pass
}

pub(super) fn message(core: &mut Core, frame: &Json) {
    if let Some(id) = frame.get("rid").and_then(Json::int) {
        let error = (frame.get_str("dir") == Some("err")).then_some("relay");
        answer_one(core, ("sync".into(), format!("#{id}")), Some(frame), error);
        timer(core);
        return;
    }
    updates::signal(core, frame);
    if let Some(kind) = frame.get_str("dir") {
        let network = frame.get_str("p").unwrap_or_default();
        if kind == "linked"
            && let Some(handle) = frame.get_str("handle")
        {
            handles::linked(core, network, handle)
        }
        let error = (kind == "err").then_some("relay");
        let key = if error.is_some() { frame.get_str("about").unwrap_or_default() } else { kind };
        answer_one(core, (key.into(), network.into()), Some(frame), error);
        work(core)
    }
}

pub fn ask_badges(core: &mut Core, what: Json) {
    ask(core, what, Action::Badges)
}

pub fn held_name(core: &mut Core, then: impl FnOnce(&mut Core, Option<String>) + Send + 'static) {
    let dir = &mut core.own_profile.directory;
    dir.held.push(Box::new(then));
    if !dir.waiting.contains_key(&("name".into(), String::new())) {
        ask(core, json!({"dir":"name"}), Action::Held)
    }
}

pub fn lookup(core: &mut Core, name: &str, then: impl FnOnce(&mut Core, Option<WhoIs>) + Send + 'static) {
    let name = tidy_username(name);
    let dir = &mut core.own_profile.directory;
    dir.looking.entry(name.clone()).or_default().push(Box::new(then));
    dir.lookups.look_up(&name);
    work(core)
}

fn found(core: &mut Core, name: &str, who: Option<AccountKey>, trouble: String) {
    if let Some(all) = core.own_profile.directory.looking.remove(name) {
        let it = WhoIs { who, home: String::new(), here: true, talks: true, too_many: trouble.contains("Too many lookups"), trouble };
        for then in all {
            then(core, Some(it.clone()))
        }
    }
}

fn work(core: &mut Core) {
    loop {
        let dir = &mut core.own_profile.directory;
        let names = dir.names.as_mut().map(Usernames::todo).unwrap_or_default();
        let lookups = dir.lookups.todo();
        let chain = dir.chain.take();
        if names.is_empty() && lookups.is_empty() && chain.is_empty() {
            break;
        }
        for item in names {
            name_step(core, item)
        }
        for item in lookups {
            match item {
                lookups::Do::Ask(what) => {
                    let name = what.get_text("name").unwrap_or_default();
                    ask(core, what, Action::Lookup(name))
                }
                lookups::Do::Compare { name, id, key, moved } => {
                    core.own_profile.directory.chain.compare(&name, &id, &key, moved, core.now);
                }
                lookups::Do::Moved(_) => {}
                lookups::Do::Found(name, answer) => {
                    let trouble = if answer.is_none() { "unreachable" } else { "" };
                    found(core, &name, answer.flatten().map(|it| AccountKey { id: it.id, key: it.key }), trouble.into())
                }
            }
        }
        for step in chain {
            match step {
                names::Do::Ask(run, index, Ask::Chain(question, server)) => {
                    let generation = core.own_profile.generation;
                    tasks::profile_rpc(core, server, &question.body(), move |core, reply| {
                        if generation != core.own_profile.generation {
                            return;
                        }
                        let answer = reply.map_or(Err(chain::Fault::Silent), |it| chain::read_reply(question.way, it.status as u16, None, &it.body));
                        core.own_profile.directory.chain.hear(run, index, answer, core.now);
                        work(core)
                    });
                }
                names::Do::Holding(_, answer) => {
                    if let Some(names) = core.own_profile.directory.names.as_mut() {
                        names.holds(answer.as_ref().ok(), core.now)
                    }
                }
                names::Do::Compared(_, verdict) => {
                    core.own_profile.directory.lookups.compared_with(verdict, core.now, |id| core.net.moves.retired(id))
                }
                _ => {}
            }
        }
    }
    if core.own_profile.directory.names.as_ref().is_none_or(Usernames::finished) {
        for n in take(&mut core.own_profile.directory.checking) {
            profile_done(core, n, None, "")
        }
    }
    timer(core)
}

fn name_step(core: &mut Core, step: usernames::Do) {
    match step {
        usernames::Do::Ask(what) => {
            if what.get_str("dir") == Some("name")
                && let Some(wait) = core.own_profile.directory.waiting.get_mut(&("name".into(), String::new()))
            {
                wait.action = Action::Name;
                return;
            }
            ask(core, what, Action::Name)
        }
        usernames::Do::Keep(key, value) => {
            core.keep(key, value);
            if key == usernames::NAME {
                if core.kept("acct_address").is_empty() {
                    let profile = read_profile(core);
                    core.own_profile.notes_seen = core.kept(&seen_key(profile.owner())) == "on";
                    core.own_profile.profile = Some(profile);
                }
                mine(core, false)
            }
        }
        usernames::Do::AskChain => {
            if let Some(id) = core.own_profile.directory.key.and_then(|key| crate::crypto::name_of(&key)) {
                core.own_profile.directory.chain.ask_holding(&id, core.now);
            } else if let Some(names) = core.own_profile.directory.names.as_mut() {
                names.holds(None, core.now)
            }
        }
        usernames::Do::Sign(words) => {
            let generation = core.own_profile.generation;
            if core.own_profile.directory.paired && core.own_profile.directory.key.is_some() {
                return tasks::profile_sign(core, &words, move |core, signed| {
                    if generation != core.own_profile.generation {
                        return;
                    }
                    let bytes = signed.as_deref().and_then(crate::text::base64::decode);
                    if let Some(names) = core.own_profile.directory.names.as_mut() {
                        names.signed(bytes.as_deref(), core.now)
                    }
                    work(core)
                });
            }
            let Some(link) = core.own_profile.directory.link.filter(|_| core.own_profile.directory.key.is_some()) else {
                if let Some(names) = core.own_profile.directory.names.as_mut() {
                    names.signed(None, core.now)
                }
                return;
            };
            running::link_sign(core, link, &words, move |core, signature| {
                if generation != core.own_profile.generation {
                    return;
                }
                if let Some(names) = core.own_profile.directory.names.as_mut() {
                    names.signed(signature.as_deref(), core.now)
                }
                work(core)
            });
        }
        usernames::Do::Ended(result) => {
            let reason = result.err().map(|why| match why {
                Why::Taken => "taken",
                Why::Unfit => "unfit",
                Why::Refused => "refused",
                Why::Unreachable => UNREACHABLE,
            });
            if let Some(n) = core.own_profile.directory.changing.take() {
                profile_done(core, n, reason, "")
            }
        }
    }
}

fn timer(core: &mut Core) {
    let dir = &core.own_profile.directory;
    let next = dir
        .waiting
        .values()
        .filter(|it| !matches!(it.action, Action::Opening(..)))
        .map(|it| it.until)
        .chain(dir.names.as_ref().and_then(Usernames::wake))
        .chain(dir.chain.next())
        .min();
    match next {
        Some(at) => core.later(TIMER, at.saturating_sub(core.now).max(0), woke),
        None => core.not_later(TIMER),
    }
}
fn woke(core: &mut Core) {
    let now = core.now;
    let dir = &mut core.own_profile.directory;
    let expired: Vec<_> = dir.waiting.extract_if(.., |_, it| it.until <= now).collect();
    dir.chain.tick(now);
    if let Some(names) = dir.names.as_mut() {
        names.tick(now)
    }
    for ((_, network), wait) in expired {
        let reason = if matches!(wait.action, Action::Login(_)) { "login_timeout" } else { "timeout" };
        finish(core, &network, wait.action, None, Some(reason));
    }
    work(core)
}

calls! {
    turn {
        /// A question for one of the other account services on the same directory.
        /// Session-specific request numbers take priority over the legacy matching key.
        pub fn profile_ask(core: &mut Core, number: u32, frame: &str, reply: Option<&str>, within: Option<i64>) {
            let Some(what) = Json::read(frame) else {return profile_done(core, number, Some(UNREACHABLE), "")};
            let Some(op) = what.get_str("dir") else {return profile_done(core, number, Some(UNREACHABLE), "")};
            let within = within.unwrap_or(if op == "admin" { 20 * SECOND } else { 25 * SECOND });
            let id = what.get("rid").and_then(Json::int);
            let answer = if id.is_some() {"sync"} else {reply.unwrap_or(op)};
            let network = id.map(|id| format!("#{id}")).unwrap_or_else(|| what.get_text("p").unwrap_or_default());
            request(core, &what, answer, &network, within, Action::Account(number, id))
        }
        /// The direct link on an installation which starts before the room of its own account.
        pub fn profile_hub(core: &mut Core, link: Option<u32>) {
            use_link(core, link)
        }
        /// An isolated directory can use a signer supplied by its host. A live
        /// relay always uses its own connection's identity and clock.
        pub fn profile_stand_in(core: &mut Core, key: &[u8], every: i64, tries: u8) {
            let dir = &mut core.own_profile.directory;
            if !dir.paired || dir.link.is_some() || dir.changing.is_some() || !dir.checking.is_empty() {return}
            if !key.is_empty() && key.len() != 33 { return }
            let key = key.try_into().ok();
            dir.key = key;
            core.own_profile.directory.names = Some(Usernames::stand_in(key, every, tries, |n|core.kept(n).into()))
        }
        pub fn profile_chain(core: &mut Core, number: u32) {
            core.own_profile.directory.checking.push(number);
            if let Some(names) = core.own_profile.directory.names.as_mut() { names.check_chain(core.now); }
            work(core)
        }
        pub fn profile_greeted(core: &mut Core, url: &str, chain: bool) {
            greeted(core, url, chain);
            work(core)
        }
        pub fn handle_badges(core: &mut Core, number: u32, ids: Vec<String>, names: Vec<String>) {
            ask(core, json!({"dir":"badges","ids":ids,"names":names}), Action::Request(number))
        }
        /// How long to wait for an account to be linked after opening the browser.
        pub fn handle_sign_in(core: &mut Core, number: u32, network: &str, within: i64) {
            ask(core, json!({"dir":"link","p":network}), Action::Browser(number, within));
            work(core);
        }
        /// Begins one operation. The result goes to profile_done with its number.
        pub fn handle_request(core: &mut Core, number: u32, op: &str, network: &str, handle: &str, code: &str) {
            let simple = Action::Request(number);
            let (what, action) = match op {
                "computer" => return updates::for_computer(core, number),
                "state" => {
                    if !core.own_profile.directory.paired {
                        use_link(core, None);
                        core.own_profile.directory.paired = true;
                    }
                    return follow(core, Some(number));
                }
                "link" => (json!({"dir":"link","p":network}), simple),
                "signin" => return handle_sign_in(core, number, network, 10 * MINUTE),
                "proof" | "check" => (json!({"dir":op,"p":network,"handle":tidy_username(handle)}), simple),
                "text" | "code" => {
                    (json!({"dir":op,"p":"phone","handle":accounts::tidy_number(handle)}).and("code", (op == "code").then_some(code)), simple)
                }
                "unlink" => {
                    core.own_profile.handles.links.remove(network);
                    handles::keep(core);
                    (json!({"dir":"unlink","p":network}), Action::Unlink(number))
                }
                "forget" => (json!({"dir":"forget"}), Action::Forget(number)),
                "follows" => {
                    let Some(handle) = core.own_profile.handles.links.get(network).and_then(Json::str) else {
                        return profile_done(core, number, Some("not_linked"), "");
                    };
                    (json!({"dir":"follows","p":network,"handle":handle}), Action::Follows(number))
                }
                "referral?" => {
                    if let Some(Pending { action: Action::Referral(numbers, _), .. }) =
                        core.own_profile.directory.waiting.get_mut(&("referral".into(), String::new()))
                    {
                        numbers.push(number);
                        return;
                    }
                    (json!({"dir":op}), Action::Referral(vec![number], core.own_profile.handles.number().is_some()))
                }
                "referral-claim" => (json!({"dir":op,"code":code}), simple),
                "showcase" => {
                    core.keep("me_showcase", handle.into());
                    core.own_profile.holdings_changed = true;
                    (json!({"dir":op,"badge":handle}), simple)
                }
                "name" => {
                    return held_name(core, move |core, held| {
                        profile_done(core, number, held.is_none().then_some(UNREACHABLE), &held.unwrap_or_default())
                    });
                }
                "whois" => {
                    return lookup(core, handle, move |core, said| {
                        let Some(said) = said else { return profile_done(core, number, Some(CHANGED), "") };
                        if !said.trouble.is_empty() {
                            return profile_done(core, number, Some("lookup"), &said.trouble);
                        }
                        let who = said.who.map(|it| json!({"id":it.id,"key":it.key}).to_string()).unwrap_or_default();
                        profile_done(core, number, None, &who)
                    });
                }
                "claim" | "release" => {
                    let dir = &mut core.own_profile.directory;
                    if dir.changing.is_some() {
                        return profile_done(core, number, Some(BUSY), "");
                    }
                    let Some(names) = dir.names.as_mut() else { return profile_done(core, number, Some(UNREACHABLE), "") };
                    dir.changing = Some(number);
                    if op == "claim" {
                        names.claim(handle, core.now)
                    } else {
                        names.release(core.now)
                    }
                    return work(core);
                }
                _ => return profile_done(core, number, Some("unknown"), ""),
            };
            ask(core, what, action);
            work(core);
        }
    }
    watch {
        pub fn profile_verdict(core: &Core, name: &str) -> Option<NameVerdict> {
            let (verdict, held) = match core.own_profile.directory.lookups.on_chain(name)? {
                Verdict::Same(it) => ("same", Some(it)),
                Verdict::Moving(it) => ("moving", Some(it)),
                Verdict::Differs(it) => ("differs", Some(it)),
                Verdict::Unknown => ("unknown", None),
                Verdict::NotThere => ("notThere", None),
            };
            Some(NameVerdict {
                verdict: verdict.into(),
                holder: held.map(|it| AccountKey { id: it.id.clone(), key: crate::text::base64::encode(&it.key) }),
                since: held.and_then(|it| it.since),
            })
        }
    }
}
