//! Several people with their devices, a relay's directory and what is on its way between them, run in one test.
use super::friend::{ASKED, BLOCKED, CONTESTED, Friend, INVITED, LinkedAccount, NOBODYS, OTHERS, ProfileLink, THEIRS, YES};
use super::outside::{AccountKey, FriendNews, Moved, MyPictures, MyProfile, ProfilePart, RelayHere, Way, Went, WhoIs};
use super::profile::say_wallet;
use super::*;
use crate::calls::Outcome;
use crate::crypto::{name_of, new_key, public_key, sha256, sign, verify};
use crate::files::hex;
use crate::json;
use crate::money::outside::{MoneyRelay, WebHeader, WebSaid};
use crate::money::spending::stardust_said;
use crate::money::wallet::wallet_own;
use crate::relays::choice::HOME;
use crate::running::tests::Device;
use crate::running::{QUESTIONS, signed_in};
use crate::signed::{HomeRecord, Move, Vouch};
use crate::text::base64;
use crate::time::{DAY, HOUR};
use crate::wire::{In, Out, Put, Take};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};

mod names;

const NOON: i64 = 1_790_000_000_000;
const ELSEWHERE: &str = "wss://relay.example.org/hub";

/// Somebody's keys.
#[derive(Clone)]
struct Keys {
    id: String,
    key: String,
    secret: Vec<u8>,
}

impl Keys {
    fn new() -> Self {
        let secret = new_key();
        let key = public_key(&secret).unwrap();
        Self { id: name_of(&key).unwrap(), key: base64::encode(&key), secret }
    }

    fn account(&self) -> AccountKey {
        AccountKey { id: self.id.clone(), key: self.key.clone() }
    }

    fn signed(&self, words: &[u8]) -> [u8; 64] {
        sign(&self.secret, words).unwrap().try_into().unwrap()
    }

    /// Says that this account goes on as `next`, signed by both.
    fn goes_on(&self, next: &Self, at: i64) -> String {
        let key = |it: &Self| base64::exactly(&it.key).unwrap();
        let mut it = Move::unsigned(key(self), key(next), "", at).unwrap();
        it.old_signature = self.signed(&it.words_to_sign());
        it.new_signature = next.signed(&it.words_to_countersign());
        json!({"m": it.to_json()}).to_string()
    }

    fn home(&self, address: &str, count: u32, at: i64) -> String {
        let mut home = HomeRecord::unsigned(base64::exactly(&self.key).unwrap(), vec![address.into()], count, at).unwrap();
        home.signature = self.signed(&home.words_to_sign());
        home.to_json().to_string()
    }
}

/// One device of somebody's, and whoever runs its core: what it keeps of the list, and what it was told.
struct Phone {
    device: Device,
    keys: Keys,
    username: String,
    on: bool,
    /// The mirror, made of the feed alone: each as they are kept, and what else is said of them; and the list line by line.
    friends: BTreeMap<String, Friend>,
    rows: BTreeMap<String, FriendRow>,
    lines: Vec<(String, String)>,
    pictures: BTreeMap<String, String>,
    did: Vec<Did>,
    news: Vec<(String, FriendNews, String)>,
    notices: Vec<NameChange>,
    parts: BTreeMap<String, String>,
    /// What came for the host: records of its own home.
    heard: Vec<(String, String)>,
    /// What it said, by the kind of envelope.
    said: Vec<(String, String, String, Way)>,
    lets_strangers: bool,
}

impl Phone {
    fn mirror(&mut self) {
        for seen in std::mem::take(&mut self.device.seen) {
            let list = FriendList::take(&mut In::new(&seen.what)).unwrap();
            if list.whole {
                self.friends.clear();
                self.rows.clear();
                self.lines.clear();
            }
            for id in &list.gone {
                self.friends.remove(id);
                self.rows.remove(id);
                self.pictures.remove(id);
                self.lines.retain(|(had, _)| had != id);
            }
            for mut row in list.friends {
                if let Some(line) = row.line.take() {
                    self.friends.insert(row.id.clone(), Friend::read(&Json::read(&line).unwrap()).unwrap());
                    match self.lines.iter_mut().find(|(id, _)| *id == row.id) {
                        Some(had) => had.1 = line,
                        None => self.lines.push((row.id.clone(), line)),
                    }
                }
                if let Some(picture) = row.picture.take() {
                    self.pictures.insert(row.id.clone(), picture);
                }
                row.banner = None;
                self.rows.insert(row.id.clone(), row);
            }
        }
        // What the feed said one after another is what there is.
        let whole = self.device.core.people.rows(true);
        assert_eq!(whole.len(), self.friends.len());
        for mut row in whole {
            assert_eq!(row.picture.as_ref(), self.pictures.get(&row.id));
            assert_eq!(row.line, self.lines.iter().find(|(id, _)| *id == row.id).map(|(_, line)| line.clone()));
            (row.picture, row.banner, row.line) = (None, None, None);
            assert_eq!(self.rows.get(&row.id), Some(&row));
        }
    }

    /// The list as the host keeps it, with the pictures put in.
    fn kept(&self) -> String {
        let line = |(id, line): &(String, String)| {
            let picture = self.pictures.get(id).filter(|it| !it.is_empty());
            picture.map_or(line.clone(), |it| format!("{},\"p\":\"{it}\"}}", line.strip_suffix('}').unwrap()))
        };
        format!("[{}]", self.lines.iter().map(line).collect::<Vec<_>>().join(","))
    }

    fn turn<T>(&mut self, what: impl FnOnce(&mut Core) -> T) -> T {
        let said = self.device.turn(what);
        self.mirror();
        said
    }

    fn state(&self, id: &str) -> &str {
        self.friends.get(id).map_or("", |it| &it.state)
    }

    fn mine(&self) -> MyProfile {
        MyProfile {
            username: self.username.clone(),
            name: self.username.to_uppercase(),
            bio: String::new(),
            status: "busy".into(),
            pictures: Some(MyPictures { picture: "AAAA".into(), sharp: "AAAA".into(), banner: String::new() }),
            links: r#"{"github":"me"}"#.into(),
            cosmetics: "{}".into(),
            own: "[]".into(),
            parts: self.parts.iter().map(|(part, said)| ProfilePart { part: part.clone(), at: said.len() as i64 }).collect(),
            device: 0,
            devices: 1,
        }
    }

    fn begin(&mut self) {
        let (me, kept, mine) = (self.keys.account(), self.kept(), self.mine());
        self.device.turn(|core| signed_in(core, &me.id));
        self.device.turn(|core| people_begin(core, me, &kept));
        self.device.turn(|core| people_mine(core, mine));
        self.device.turn(people_start);
        self.device.feed(1, |core, first, _, out| {
            if let Some(list) = friend_list(core, first) {
                list.put(out);
            }
            Outcome::Done
        });
        self.mirror();
    }

    /// The app is closed and opened again.
    fn restart(&mut self) {
        self.device.open_again();
        self.device.seen.clear();
        self.begin();
    }
}

/// What the network does with something for here.
fn person_said(core: &mut Core, from: &str, kind: &str, body: &str, sealed: bool) {
    if let Some(body) = Json::read(body).filter(|it| it.map().is_some()) {
        hear(core, from, kind, &body, sealed);
    }
}

/// Everyone, one relay with its directory, and what is on its way.
#[derive(Default)]
struct World {
    now: i64,
    phones: Vec<Phone>,
    /// Who has a username, by the name and the relay's host; empty for the network everybody is on.
    names: BTreeMap<(String, String), Keys>,
    homes: BTreeMap<String, String>,
    /// Whether the directory answers, and whether it says that it was asked too often.
    shut: bool,
    too_many: bool,
    /// Whose names were asked about: by which device, and when.
    asked: Vec<(usize, String, i64)>,
    /// Those whose packets are lost.
    lost: BTreeSet<String>,
    waiting: VecDeque<(usize, String, String, String, bool)>,
}

impl World {
    /// So many people, each with one device, who all have a username: `a1`, `b1` and so on.
    fn of(people: usize) -> Self {
        let mut world = Self { now: NOON, ..Self::default() };
        for i in 0..people {
            let name = format!("{}nna", (b'a' + i as u8) as char);
            world.join(Keys::new(), &name);
        }
        world
    }

    /// One more device, which signs in with these keys. Which it is.
    fn join(&mut self, keys: Keys, name: &str) -> usize {
        if !name.is_empty() {
            self.names.insert((name.into(), String::new()), keys.clone());
        }
        let mut device = Device::new([]);
        device.now = self.now;
        let mut phone = Phone {
            device,
            keys,
            username: name.into(),
            on: true,
            friends: BTreeMap::new(),
            rows: BTreeMap::new(),
            lines: Vec::new(),
            pictures: BTreeMap::new(),
            did: Vec::new(),
            news: Vec::new(),
            notices: Vec::new(),
            parts: BTreeMap::new(),
            heard: Vec::new(),
            said: Vec::new(),
            lets_strangers: true,
        };
        phone.begin();
        self.phones.push(phone);
        self.phones.len() - 1
    }

    fn id(&self, i: usize) -> String {
        self.phones[i].keys.id.clone()
    }

    fn at_relay(&mut self, i: usize, address: &str, count: u32) {
        let home = self.phones[i].keys.home(address, count, self.now);
        let relay = RelayHere { address: address.into(), dialled: address.into(), up: true, since: NOON };
        self.homes.insert(self.id(i), home.clone());
        self.phones[i].turn(|core| {
            core.net.homes.live(&home);
            relay_now(core, Some(relay));
        });
    }

    fn act(&mut self, i: usize, what: impl FnOnce(&mut Core)) -> Option<Did> {
        self.phones[i].device.now = self.now;
        self.phones[i].turn(what);
        self.settle();
        self.phones[i].did.pop()
    }

    fn add(&mut self, i: usize, name: &str) -> Option<Did> {
        self.act(i, |core| friend_add(core, 1, name, None, ""))
    }

    /// Makes friends of two.
    fn befriend(&mut self, i: usize, k: usize) {
        let name = self.phones[k].username.clone();
        assert_eq!(self.add(i, &name).unwrap().no, None);
        let id = self.id(i);
        assert_eq!(self.act(k, |core| friend_accept(core, 2, &id)).unwrap().no, None);
        assert_eq!((self.state(i, k), self.state(k, i)), (YES, YES));
    }

    fn state(&self, i: usize, k: usize) -> &str {
        self.phones[i].state(&self.phones[k].keys.id)
    }

    /// Answers what everybody asks and brings what they say, until nothing is left.
    fn settle(&mut self) {
        loop {
            while let Some((to, from, kind, body, sealed)) = self.waiting.pop_front() {
                self.phones[to].device.now = self.now;
                self.phones[to].turn(|core| person_said(core, &from, &kind, &body, sealed));
            }
            let Some(i) = self.phones.iter().position(|it| it.on && !it.device.asked.is_empty()) else { return };
            self.answer(i);
        }
    }

    /// Lets time go by for everyone.
    fn wait(&mut self, ms: i64) {
        let until = self.now + ms;
        loop {
            self.settle();
            let due = self.phones.iter().filter(|it| it.on).filter_map(|it| it.device.wake).min();
            let Some(at) = due.filter(|at| *at <= until) else { break };
            self.now = self.now.max(at);
            for phone in self.phones.iter_mut().filter(|it| it.on && it.device.wake.is_some_and(|at| at <= self.now)) {
                phone.device.now = self.now;
                phone.turn(crate::running::_wake);
            }
        }
        self.now = until;
        self.phones.iter_mut().for_each(|it| it.device.now = until);
    }

    fn answer(&mut self, i: usize) {
        let asked = self.phones[i].device.asked.remove(0);
        let mut given = In::new(&asked.given);
        let given = &mut given;
        let mut said = Out::default();
        let me = self.id(i);
        fn text<'a>(from: &mut In<'a>) -> &'a str {
            Take::take(from).unwrap()
        }
        match QUESTIONS[asked.question as usize].name {
            "say" => {
                let (to, kind, body, way) = (text(given), text(given), text(given), Way::take(given).unwrap());
                self.phones[i].said.push((to.into(), kind.into(), body.into(), way));
                let lost = self.lost.contains(&me);
                let there = Vec::from_iter((0..self.phones.len()).filter(|k| self.phones[*k].keys.id == to && self.phones[*k].on));
                if !lost {
                    self.waiting.extend(there.iter().map(|k| (*k, me.clone(), kind.into(), body.into(), way != Way::Clear)));
                }
                Went { sent: !lost, passed_on: !lost, held: !lost && there.is_empty(), here: !there.is_empty() }.put(&mut said);
            }
            "send_mine" => {
                let (kind, body) = (text(given), text(given));
                let others = (0..self.phones.len()).filter(|k| *k != i && self.phones[*k].keys.id == me && self.phones[*k].on);
                self.waiting.extend(others.map(|k| (k, me.clone(), kind.into(), body.into(), true)).collect::<Vec<_>>());
                true.put(&mut said);
            }
            "who_is" => {
                let (name, host) = (text(given), text(given));
                self.asked.push((i, name.into(), self.now));
                let found = self.names.get(&(name.into(), host.into()));
                let home = found.and_then(|it| self.homes.get(&it.id)).cloned().unwrap_or_default();
                let trouble = if self.shut { "The relay server can't be reached.".into() } else { String::new() };
                let who = found.filter(|_| !self.shut && !self.too_many).map(Keys::account);
                WhoIs { who, home, here: false, talks: true, trouble, too_many: self.too_many }.put(&mut said);
            }
            "sign" => {
                assert_eq!(text(given), me);
                sign(&self.phones[i].keys.secret, Take::take(given).unwrap()).unwrap().as_slice().put(&mut said);
            }
            "held_name" => {
                let holds = self.names.iter().find(|((_, host), it)| host.is_empty() && it.id == me).map(|((name, _), _)| name);
                holds.map_or(String::new(), |name| hex(&sha256(format!("ghost-name v1|{name}").as_bytes()))).put(&mut said);
            }
            "money_relay" => {
                let key = base64::decode(&self.phones[i].keys.key).unwrap();
                MoneyRelay { hub: ELSEWHERE.into(), id: me, key }.put(&mut said);
            }
            "web_ask" => {
                let (url, _, body) = (text(given), Vec::<WebHeader>::take(given), <Option<&str> as Take>::take(given).unwrap());
                let price = if self.phones[i].lets_strangers { r#"{"ok":true,"n":0}"# } else { r#"{"ok":true,"n":5}"# };
                self.phones[i].heard.push((url.into(), body.unwrap_or_default().into()));
                WebSaid { status: 200, body: price.into(), passed: None }.put(&mut said);
            }
            "friends_here" => {
                let mut ids = Vec::<String>::take(given).unwrap();
                ids.retain(|id| self.phones.iter().any(|it| it.on && it.keys.id == *id));
                ids.put(&mut said);
            }
            "handing_over" => false.put(&mut said),
            "my_part" => vec![json!({"x": self.phones[i].parts.get(text(given)).unwrap().as_str()}).to_string()].put(&mut said),
            "take_my_part" => {
                let (part, _, body) = (text(given), i64::take(given), text(given));
                self.phones[i].parts.insert(part.into(), Json::read(body).unwrap().get_str("x").unwrap_or_default().into());
                let mine = self.phones[i].mine();
                self.phones[i].turn(|core| people_mine(core, mine));
            }
            "friend_news" => self.phones[i].news.push((text(given).into(), FriendNews::take(given).unwrap(), text(given).into())),
            "name_notice" => self.phones[i].notices.push(NameChange::take(given).unwrap()),
            "friend_did" => drop((u32::take(given), self.phones[i].did.push(Did::take(given).unwrap()))),
            "my_words_due" => {}
            name => self.phones[i].heard.push((name.into(), text(given).into())),
        }
        if asked.ticket > 0 {
            self.phones[i].device.answer(asked.ticket, Some(&said.0));
            self.phones[i].mirror();
        }
    }
}

#[test]
fn one_friend_is_shown_for_each_username() {
    let all = [("maya", 5), ("sam", 1), ("Maya", 9), ("@maya", 9), ("maya@relay.example.org", 1)];
    let all = all.map(|(username, at)| NamedSince { username: username.into(), at });
    assert_eq!(friends_shown(all.into()), [1, 2, 4], "the newest, and the first of two as new");
}

#[test]
fn one_asks_and_the_other_says_yes() {
    let mut world = World::of(2);
    let did = world.add(0, "Bnna").unwrap();
    assert_eq!((did.no, did.id), (None, world.id(1)));
    assert_eq!((world.state(0, 1), world.state(1, 0)), (ASKED, INVITED));
    let asking = &world.phones[1].friends[&world.id(0)];
    assert_eq!((&*asking.name, &*asking.status, &*asking.check, &*asking.username), ("ANNA", "busy", THEIRS, "anna"));
    assert_eq!(asking.links, [LinkedAccount { network: "github".into(), handle: "me".into() }]);

    let anna = world.id(0);
    world.act(1, |core| friend_accept(core, 1, &anna));
    assert_eq!((world.state(0, 1), world.state(1, 0)), (YES, YES));
    assert_eq!(world.phones[0].friends[&world.id(1)].name, "BNNA");
    assert_eq!(world.phones[0].pictures[&world.id(1)], "AAAA");
    let news = |i: usize| world.phones[i].news.iter().map(|(_, news, _)| *news).collect::<Vec<_>>();
    assert_eq!((news(0), news(1)), (vec![FriendNews::Asked, FriendNews::SaidYes], vec![FriendNews::Asks, FriendNews::Accepted]));
}

#[test]
fn nobody_yourself_or_no_name_of_your_own_is_refused_and_a_link_goes_by_its_key() {
    let mut world = World::of(2);
    let no = |did: Option<Did>| did.unwrap().no;
    assert_eq!(no(world.add(0, "nobody")), Some(No::Nobody));
    assert_eq!(no(world.add(0, "@anna")), Some(No::You));
    assert_eq!(no(world.add(0, "bnna@relay")), Some(No::NotAnAddress));
    assert_eq!(no(world.add(0, "bnna@relay.example.org")), Some(No::Unlinked));
    let link = |key: String| move |core: &mut Core| friend_add(core, 1, "bnna", Some(&key), "");
    assert_eq!(no(world.act(0, link("0000".into()))), Some(No::OtherKey));
    assert_eq!(no(world.act(0, link(String::new()))), Some(No::OtherKey));
    assert!(world.phones[0].friends.is_empty());
    let key = world.id(1)[..8].to_uppercase();
    assert_eq!(no(world.act(0, link(key))), None);
    world.shut = true;
    let did = world.add(0, "bnna").unwrap();
    assert_eq!((did.no, &*did.words), (Some(No::Trouble), "The relay server can't be reached."));
    let nameless = world.join(Keys::new(), "");
    assert_eq!(no(world.add(nameless, "bnna")), Some(No::ChooseName));
}

#[test]
fn a_name_is_looked_up_before_anyone_is_added() {
    let mut world = World::of(2);
    world.at_relay(0, HOME, 1);
    let mut find = |name: &str| world.act(0, |core| friend_find(core, 7, name)).unwrap();
    let found = ["bnna", "anna", "nobody", "bnna@relay.example.org", "bnna@10.0.0.1", "bnna@relay"].map(|name| find(name).no);
    assert_eq!(found, [None, Some(No::You), Some(No::Nobody), Some(No::Elsewhere), Some(No::Nobody), Some(No::Nobody)]);
    let did = find("bnna");
    assert_eq!(did.id, world.id(1));
}

/// Both press Add before either has heard of the other.
#[test]
fn two_who_ask_each_other_at_once_are_friends_once_each() {
    let mut world = World::of(2);
    for (i, name) in [(0, "bnna"), (1, "anna")] {
        world.phones[i].turn(|core| friend_add(core, 1, name, None, ""));
    }
    world.settle();
    assert_eq!((world.state(0, 1), world.state(1, 0)), (YES, YES));

    // The same with one request on its way in while its username is looked up, as the other presses Add.
    let mut world = World::of(2);
    world.phones[0].turn(|core| friend_add(core, 1, "bnna", None, ""));
    while world.waiting.is_empty() {
        world.answer(0);
    }
    let (to, from, kind, body, sealed) = world.waiting.pop_front().unwrap();
    world.phones[to].turn(|core| person_said(core, &from, &kind, &body, sealed));
    let looked_up = world.phones[1].device.asked.pop().unwrap();
    assert_eq!(QUESTIONS[looked_up.question as usize].name, "who_is");
    world.add(1, "anna");
    assert_eq!((world.state(1, 0), world.phones[1].friends.len()), (YES, 1));
    world.phones[1].device.asked.push(looked_up);
    world.settle();
    assert_eq!((world.state(0, 1), world.state(1, 0)), (YES, YES));
}

#[test]
fn what_is_lost_is_asked_again_and_a_no_is_heard() {
    let mut world = World::of(2);
    world.lost.insert(world.id(0));
    world.add(0, "bnna");
    assert_eq!((world.state(0, 1), world.state(1, 0)), (ASKED, ""));
    world.lost.clear();
    world.wait(20_000);
    assert_eq!(world.state(1, 0), INVITED);

    // The yes is lost: her next request is answered with it again.
    let anna = world.id(0);
    world.lost.insert(world.id(1));
    world.act(1, |core| friend_accept(core, 1, &anna));
    assert_eq!((world.state(0, 1), world.state(1, 0)), (ASKED, YES));
    world.lost.clear();
    world.wait(EVERY);
    assert_eq!(world.state(0, 1), YES);

    let mut world = World::of(2);
    world.add(0, "bnna");
    let anna = world.id(0);
    world.act(1, |core| friend_decline(core, 1, &anna));
    assert!(world.phones.iter().all(|it| it.friends.is_empty()));
    let said = world.phones[0].said.len();
    world.wait(EVERY * 3);
    assert_eq!(world.phones[0].said.len(), said);
}

fn hellos(world: &World) -> usize {
    world.phones[0].said.iter().filter(|it| it.1 == "hello").count()
}

/// In which of the next turns the first says a request again.
fn turns_asked(world: &mut World, turns: i64) -> Vec<i64> {
    let mut asked = |_: &i64| {
        let had = hellos(world);
        world.wait(EVERY);
        hellos(world) > had
    };
    (1..=turns).filter(|turn| asked(turn)).collect()
}

#[test]
fn a_request_the_relay_holds_is_said_again_less_and_less() {
    let mut world = World::of(2);
    world.at_relay(0, HOME, 1);
    world.phones[1].on = false;
    world.add(0, "bnna");
    // After 2, 4, 8 and then 12 turns.
    assert_eq!(turns_asked(&mut world, 40), [1, 3, 7, 15, 27, 39]);
    // They come: said at once.
    world.phones[1].on = true;
    world.wait(EVERY);
    assert_eq!(world.state(1, 0), INVITED);
    world.wait(20 * DAY);
    let had = hellos(&world);
    world.wait(DAY);
    assert_eq!(hellos(&world), had);
}

#[test]
fn a_request_goes_at_the_next_turn_where_the_relay_or_its_words_are_others() {
    let mut world = World::of(2);
    let relay = |world: &mut World, address: &str, since: i64| {
        let relay = RelayHere { address: address.into(), dialled: address.into(), up: true, since };
        world.phones[0].turn(|core| relay_now(core, Some(relay)));
    };
    relay(&mut world, HOME, NOON);
    world.phones[1].on = false;
    world.add(0, "bnna");
    assert_eq!(turns_asked(&mut world, 41), [1, 3, 7, 15, 27, 39]);
    // It was started again, and what it kept is gone.
    relay(&mut world, HOME, NOON + HOUR);
    assert_eq!(turns_asked(&mut world, 4), [1, 3]);
    // The same one, whose start is worked out anew as it is signed in to.
    relay(&mut world, HOME, NOON + HOUR + 900);
    assert_eq!(turns_asked(&mut world, 3), [3]);
    relay(&mut world, ELSEWHERE, NOON + HOUR);
    assert_eq!(turns_asked(&mut world, 2), [1]);
    let changes: [fn(&mut MyProfile); 3] =
        [|it| it.bio = "Back on Monday".into(), |it| it.status = "Out".into(), |it| it.pictures.as_mut().unwrap().picture = "CCCC".into()];
    for change in changes {
        let mut mine = world.phones[0].mine();
        change(&mut mine);
        world.phones[0].turn(|core| people_mine(core, mine));
        assert_eq!(turns_asked(&mut world, 2), [1]);
    }
    // One that does not say since when it runs.
    relay(&mut world, ELSEWHERE, 0);
    assert_eq!(turns_asked(&mut world, 4), [1, 2, 3, 4]);
    // One that takes nothing.
    relay(&mut world, HOME, NOON);
    let id = world.id(0);
    world.lost.insert(id);
    assert_eq!(turns_asked(&mut world, 4), [1, 2, 3, 4]);
}

#[test]
fn a_request_counts_only_once_the_directory_says_whose_name_it_is() {
    let mut world = World::of(2);
    let (anna, other) = (world.id(0), Keys::new());
    // The name is somebody else's: no request at all.
    world.names.insert(("anna".into(), String::new()), other.clone());
    world.add(0, "bnna");
    assert_eq!(world.state(1, 0), "");
    // Nobody has it: it waits, and cannot be accepted.
    world.names.remove(&("anna".into(), String::new()));
    world.wait(20_000);
    assert_eq!((world.state(1, 0), &*world.phones[1].friends[&anna].check), (INVITED, ""), "asked about once in an hour");
    world.wait(HOUR + EVERY);
    assert_eq!(world.phones[1].friends[&anna].check, NOBODYS);
    let accept = |core: &mut Core| friend_accept(core, 1, &anna);
    assert_eq!(world.act(1, accept).unwrap().no, Some(No::Unknown));
    // The relay cannot be asked.
    world.shut = true;
    assert_eq!(world.act(1, accept).unwrap().no, Some(No::CannotCheck));
    // It was asked too often: that says when it may be again.
    (world.shut, world.too_many) = (false, true);
    world.wait(HOUR / 2);
    let did = world.act(1, accept).unwrap();
    assert_eq!((did.no, did.name, did.minutes), (Some(No::Busy), "anna".into(), 25), "it was last asked 35 minutes ago");
    world.too_many = false;
    // Somebody else took it since: it is told of as that, and stays until the person answers.
    world.names.insert(("anna".into(), String::new()), other);
    assert_eq!(world.act(1, accept).unwrap().no, Some(No::NotTheirs));
    assert_eq!((world.state(1, 0), &*world.phones[1].friends[&anna].check), (INVITED, OTHERS));
    world.names.insert(("anna".into(), String::new()), world.phones[0].keys.clone());
    assert_eq!(world.act(1, accept).unwrap().no, None);
    assert_eq!((world.state(0, 1), world.state(1, 0)), (YES, YES));
}

#[test]
fn whoever_asked_under_a_name_they_left_is_added_by_the_new_one() {
    let mut world = World::of(2);
    world.add(0, "bnna");
    let anna = world.phones[0].keys.clone();
    world.names.remove(&("anna".into(), String::new()));
    world.names.insert(("anna.new".into(), String::new()), anna.clone());
    assert_eq!(world.add(1, "anna.new").unwrap().no, None);
    let friends = Vec::from_iter(world.phones[1].friends.values().map(|it| (&*it.id, &*it.username, &*it.state)));
    assert_eq!(friends, [(&*anna.id, "anna.new", YES)]);
}

#[test]
fn a_block_stands_on_every_device_and_adding_them_again_takes_it_away() {
    let mut world = World::of(2);
    let keys = world.phones[1].keys.clone();
    // Three devices of one person, one of which has not heard of the block.
    let (second, third) = (world.join(keys.clone(), "bnna"), world.join(keys, "bnna"));
    world.befriend(0, 1);
    let anna = world.id(0);
    for i in [second, third] {
        let kept = world.phones[1].kept();
        assert_eq!(world.phones[i].turn(|core| friends_join(core, &kept, "{}")), 1, "they heard the request alone");
    }
    assert_eq!((world.state(second, 0), world.state(third, 0)), (YES, YES));
    world.phones[third].on = false;
    let old = world.phones[third].kept();
    world.now += 1000;
    world.act(1, |core| friend_block(core, 1, &anna, "", ""));
    assert_eq!((world.state(0, 1), world.state(1, 0)), ("", BLOCKED));
    assert!(world.phones[1].news.iter().any(|(_, news, _)| *news == FriendNews::Blocked));
    let (kept, gone) = (world.phones[1].kept(), world.phones[1].device.kept("buddies_gone").to_owned());
    world.phones[second].turn(|core| friends_join(core, &kept, &gone));
    assert_eq!(world.state(second, 0), BLOCKED);
    // The third comes, whose list is older, and joins the others' as they join its own.
    world.phones[third].on = true;
    for i in [1, second] {
        assert_eq!(world.phones[i].turn(|core| friends_join(core, &old, "{}")), 0);
        assert_eq!(world.state(i, 0), BLOCKED);
    }
    world.phones[third].turn(|core| friends_join(core, &kept, &gone));
    assert_eq!(world.state(third, 0), BLOCKED);

    // What they say goes unheard, and their asking again too.
    world.wait(1000);
    world.add(0, "bnna");
    assert_eq!((world.state(0, 1), world.state(1, 0)), (ASKED, BLOCKED));
    world.add(1, "anna");
    assert_eq!((world.state(0, 1), world.state(1, 0)), (YES, YES));
}

#[test]
fn a_block_and_a_yes_of_the_same_moment_are_a_block() {
    let mut world = World::of(2);
    let bnna = Keys::new();
    let said = |state: &str| json!([json!({"u": "bnna", "i": bnna.id.as_str(), "k": bnna.key.as_str(), "s": state, "a": NOON})]).to_string();
    for (i, order) in [[YES, BLOCKED], [BLOCKED, YES]].into_iter().enumerate() {
        for state in order {
            world.phones[i].turn(|core| friends_join(core, &said(state), "{}"));
        }
        assert_eq!(world.phones[i].state(&bnna.id), BLOCKED);
    }
}

#[test]
fn an_old_backup_brings_nobody_back() {
    let mut world = World::of(4);
    (1..4).for_each(|k| world.befriend(0, k));
    let backup = world.phones[0].kept();
    let [_, bnna, cnna, _] = [0, 1, 2, 3].map(|i| world.id(i));
    world.wait(1000);
    world.act(0, |core| friend_remove(core, 1, &bnna));
    world.act(0, |core| friend_block(core, 1, &cnna, "", ""));
    assert_eq!(world.state(1, 0), "", "a goodbye reaches whom it is for");
    assert_eq!(world.phones[0].turn(|core| friends_join(core, &backup, "{}")), 0);
    assert_eq!([1, 2, 3].map(|k| world.state(0, k)), ["", BLOCKED, YES]);
    // The same after the app was closed and opened.
    world.phones[0].restart();
    assert_eq!([1, 2, 3].map(|k| world.state(0, k)), ["", BLOCKED, YES]);
    assert_eq!(world.phones[0].turn(|core| friends_join(core, &backup, "{}")), 0);
    assert_eq!([1, 2, 3].map(|k| world.state(0, k)), ["", BLOCKED, YES]);
    // On a new device there is nothing to stand against it.
    let new = world.join(world.phones[0].keys.clone(), "anna");
    assert_eq!(world.phones[new].turn(|core| friends_join(core, &backup, "{}")), 3);
    // Taking the block away is letting go of them: the backup is older than that too.
    world.wait(1000);
    world.phones[0].turn(|core| friend_unblock(core, &cnna));
    assert_eq!(world.phones[0].turn(|core| friends_join(core, &backup, "{}")), 0);
    assert_eq!(world.state(0, 2), "");
}

#[test]
fn an_older_version_is_understood_and_understands() {
    let mut world = World::of(2);
    let old = Keys::new();
    world.names.insert(("oldie".into(), String::new()), old.clone());
    // Its request says nothing of a status, a home or a sharp picture, and its yes brings only a name.
    let body = json!({"buddy": "ask", "k": old.key.as_str(), "u": "Oldie", "n": "Old", "p": "BBBB"}).to_string();
    world.waiting.push_back((0, old.id.clone(), "hello".into(), body.clone(), false));
    world.settle();
    let row = &world.phones[0].friends[&old.id];
    assert_eq!((&*row.username, &*row.name, &*row.state), ("oldie", "Old", INVITED));
    assert_eq!(world.phones[0].pictures[&old.id], "BBBB");
    world.act(0, |core| friend_accept(core, 1, &old.id));
    let yes = Json::read(&world.phones[0].said.iter().find(|it| it.1 == "buddy").unwrap().2).unwrap();
    let said = ["s", "u", "n", "b", "p", "st"].map(|name| yes.get_str(name).unwrap_or_default());
    assert_eq!(said, ["yes", "anna", "ANNA", "", "AAAA", "busy"]);
    // What its profile leaves out stays as it was.
    let mut say = |body: Json| {
        world.waiting.push_back((0, old.id.clone(), "buddy".into(), body.to_string(), true));
        world.settle();
        (world.phones[0].friends[&old.id].clone(), world.phones[0].pictures[&old.id].clone())
    };
    let (row, picture) = say(json!({"s": "me", "n": "Older"}));
    assert_eq!((&*row.name, &*row.state, &*picture), ("Older", YES, "BBBB"));
    // A newer one says a sharper picture beside the small one, and has none where it says a status and no picture.
    let dressed = say(json!({"s": "me", "st": "hi", "p": "BBBB", "pp": "DDDD", "cx": json!({"d": "ring-1"})}));
    assert_eq!((&*dressed.1, dressed.0.cosmetics.0.len()), ("DDDD", 1));
    let plain = say(json!({"s": "me", "st": "hi"}));
    assert_eq!((&*plain.1, plain.0.cosmetics.0.len()), ("", 1));
    // A word that this version does not know changes nothing.
    assert_eq!(say(json!({"s": "wave", "n": "?"})).0.name, "Older");

    // The list an older version kept is read, and what a newer one kept in it goes with it.
    let kept = r#"[{"u":"x","i":"1","k":"q","n":"X","b":"","s":"yes","a":5,"ck":true,"new":{"it":1}},{"u":7},"no",{"u":"y","i":"2","k":"r"}]"#;
    let friends = friend::read_list(kept);
    assert_eq!(friends.iter().map(|it| (&*it.id, &*it.state, &*it.check)).collect::<Vec<_>>(), [("1", YES, THEIRS), ("2", YES, "")]);
    assert_eq!(Json::Map(friends[0].line()).to_string(), r#"{"u":"x","i":"1","k":"q","n":"X","b":"","s":"yes","a":5,"ck":"ok","new":{"it":1}}"#);
}

/// Their account is another now, as they signed with the keys they had.
fn moved(old: &Keys, new: &[&Keys], chosen: bool) -> Moved {
    let claims = if chosen { Vec::new() } else { new.iter().map(|it| it.account()).collect() };
    Moved { old: old.id.clone(), to: chosen.then(|| new[0].account()), claims }
}

#[test]
fn a_friend_who_starts_over_goes_on_under_the_new_keys() {
    let mut world = World::of(3);
    world.at_relay(1, HOME, 1);
    world.befriend(0, 1);
    world.act(1, |core| say_wallet(core, 143, &format!("0x{}", "1".repeat(40))));
    let (old, new) = (world.phones[1].keys.clone(), Keys::new());
    let signed = |world: &World, id: &str| [world.phones[0].friends[id].home.is_some(), world.phones[0].friends[id].wallet.is_some()];
    assert_eq!(signed(&world, &old.id), [true, true]);
    world.phones[0].turn(|core| new_devices::heard(core, &old.id, &"d".repeat(32), None, false));
    // A move is passed on to whoever keeps them, if it is of anyone known here, signed, and not of days to come.
    let (said, strange) = (old.goes_on(&new, world.now), new.goes_on(&old, world.now));
    let unsigned = json!({"m": json!({"o": old.id.as_str()})}).to_string();
    for (word, sealed) in [(&said, false), (&strange, false), (&unsigned, false), (&old.goes_on(&new, world.now + DAY), false), (&said, true)] {
        world.waiting.push_back((0, old.id.clone(), "moved".into(), word.clone(), sealed));
    }
    let home = json!({"rec": Json::read(&strange).unwrap()}).to_string();
    world.waiting.push_back((0, old.id.clone(), "home".into(), home, true));
    world.settle();
    world.phones[0].turn(|_| ());
    let row = &world.phones[0].friends[&new.id];
    assert_eq!((&*row.state, &*row.username, &*row.name, &*row.key), (YES, "bnna", "BNNA", &*new.key));
    assert_eq!((&row.was[..], world.phones[0].friends.len()), (&[old.id.clone()][..], 1));
    assert_eq!(world.phones[0].pictures[&new.id], "AAAA");
    assert_eq!(world.phones[0].device.kept("friend_devices"), "");
    assert_eq!(signed(&world, &new.id), [false, false], "what the old keys signed does not go with them");

    // The old keys are nobody's: a request under them is not heard, nor does an old list bring them back.
    let ask = json!({"buddy": "ask", "k": old.key.as_str(), "u": "bnna"}).to_string();
    world.waiting.push_back((0, old.id.clone(), "hello".into(), ask, false));
    world.settle();
    let list = json!([json!({"u": "bnna", "i": old.id.as_str(), "k": old.key.as_str(), "s": "yes", "a": NOON + DAY})]).to_string();
    assert_eq!(world.phones[0].turn(|core| friends_join(core, &list, "{}")), 0);
    assert_eq!(world.phones[0].friends.len(), 1);

    // Someone blocked who starts over stays blocked.
    let cnna = world.phones[2].keys.clone();
    world.act(0, |core| friend_block(core, 1, &cnna.id, &cnna.key, "Cnna"));
    let again = Keys::new();
    world.phones[0].turn(|core| people_moved(core, vec![moved(&old, &[&new], true), moved(&cnna, &[&again], true)]));
    assert_eq!((world.phones[0].state(&again.id), world.phones[0].state(&cnna.id)), (BLOCKED, ""));
}

#[test]
fn where_two_claim_to_be_a_friend_the_person_chooses() {
    let mut world = World::of(2);
    world.befriend(0, 1);
    let (old, one, two) = (world.phones[1].keys.clone(), Keys::new(), Keys::new());
    world.phones[0].turn(|core| people_moved(core, vec![moved(&old, &[&one, &two], false)]));
    assert_eq!(world.phones[0].state(&old.id), CONTESTED);
    assert_eq!(world.phones[0].rows[&old.id].claims, [one.account(), two.account()]);
    // The app begins with the list alone, and hears of the moves after it. A claim may come later still.
    world.phones[0].restart();
    let three = Keys::new();
    for claims in [vec![&one, &two], vec![&one, &two, &three]] {
        world.phones[0].turn(|core| people_moved(core, vec![moved(&old, &claims, false)]));
        assert_eq!(world.phones[0].rows[&old.id].claims.len(), claims.len());
    }
    world.phones[0].turn(|core| people_moved(core, vec![moved(&old, &[&one, &two], false)]));
    // Nothing is sent to someone who may be either.
    let had = world.phones[0].said.len();
    world.act(0, friends_tell);
    assert_eq!(world.phones[0].said.len(), had);

    world.act(0, |core| friend_choose(core, &old.id, &two.id));
    world.phones[0].turn(|core| people_moved(core, vec![moved(&old, &[&two], true)]));
    assert_eq!([&old, &one, &two].map(|it| world.phones[0].state(&it.id)), ["", BLOCKED, YES]);
    assert_eq!(world.phones[0].friends[&one.id].username, "bnna");

    // One of them was taken for the friend before the other came.
    let mut world = World::of(2);
    world.befriend(0, 1);
    let old = world.phones[1].keys.clone();
    world.phones[0].turn(|core| people_moved(core, vec![moved(&old, &[&one], true)]));
    world.phones[0].turn(|core| people_moved(core, vec![moved(&old, &[&one, &two], false)]));
    assert_eq!(world.phones[0].state(&one.id), CONTESTED);
    world.act(0, |core| friend_choose(core, &one.id, "nobody who claims it"));
    assert_eq!(world.phones[0].state(&one.id), CONTESTED);
    world.act(0, |core| friend_choose(core, &one.id, &two.id));
    world.phones[0].turn(|core| people_moved(core, vec![moved(&old, &[&two], true)]));
    assert_eq!([&old, &one, &two].map(|it| world.phones[0].state(&it.id)), ["", BLOCKED, YES]);
    assert_eq!((&*world.phones[0].friends[&two.id].name, &world.phones[0].friends[&one.id].was[..]), ("BNNA", &[][..]));
}

#[test]
fn requests_are_looked_up_within_what_there_is_room_for() {
    let mut world = World::of(1);
    world.shut = true;
    let strangers = Vec::from_iter((0..250).map(|_| Keys::new()));
    for (i, keys) in strangers.iter().enumerate() {
        let body = json!({"buddy": "ask", "k": keys.key.as_str(), "u": format!("stranger{i}")}).to_string();
        world.waiting.push_back((0, keys.id.clone(), "hello".into(), body, false));
        world.settle();
        world.now += 1;
    }
    assert_eq!(world.asked.len(), 20);
    // No more of them are kept than somebody can look at, and the newest are.
    assert_eq!(world.phones[0].friends.len(), 200);
    assert_eq!((world.phones[0].state(&strangers[0].id), world.phones[0].state(&strangers[249].id)), ("", INVITED));
    assert_eq!(world.phones[0].device.kept("buddies_gone"), "");

    // A key that is not the sender's, and a name that can be none, are no requests.
    let one = &strangers[0];
    for (from, body) in [
        (&strangers[1].id, json!({"buddy": "ask", "k": one.key.as_str(), "u": "stranger"})),
        (&one.id, json!({"buddy": "ask", "k": one.key.as_str(), "u": "no"})),
        (&one.id, json!({"buddy": "ask", "k": "", "u": "stranger"})),
        (&one.id, json!({"buddy": "hi", "k": one.key.as_str(), "u": "stranger"})),
    ] {
        world.waiting.push_back((0, from.clone(), "hello".into(), body.to_string(), false));
    }
    world.settle();
    assert_eq!(world.phones[0].state(&one.id), "");
}

#[test]
fn a_request_said_again_is_neither_told_nor_kept() {
    let mut world = World::of(2);
    world.add(0, "bnna");
    let keeps = |world: &mut World| {
        let body = world.phones[0].said[0].2.clone();
        world.phones[1].device.now += 1000;
        let anna = world.id(0);
        world.phones[1].device.turn(|core| person_said(core, &anna, "hello", &body, false));
        world.phones[1].device.seen.len()
    };
    assert_eq!(keeps(&mut world), 0);
    assert_eq!(world.phones[1].news.len(), 1, "and sounds once");
}

type Answer = fn(&mut Core, &str);

#[test]
fn what_was_paid_to_ask_goes_the_way_the_answer_says() {
    let pay = "ab".repeat(16);
    let answers: [(Answer, &str); 3] = [
        (|core, id| friend_accept(core, 1, id), "answer"),
        (|core, id| friend_decline(core, 1, id), "answer"),
        (|core, id| friend_block(core, 1, id, "", ""), "keep"),
    ];
    for ((answer, word), has_stardust) in answers.into_iter().flat_map(|it| [(it, true), (it, false)]) {
        let mut world = World::of(2);
        world.act(0, |core| friend_add(core, 1, "bnna", None, &pay));
        let anna = world.id(0);
        assert_eq!(world.phones[1].friends[&anna].pay, pay);
        if has_stardust {
            world.act(1, |core| stardust_said(core, ""));
        }
        world.act(1, |core| answer(core, &anna));
        let told = Vec::from_iter(world.phones[1].heard.iter().filter(|it| it.0.ends_with("/dm")).map(|it| Json::read(&it.1).unwrap()));
        let said = json!({"op": word, "id": pay.as_str()});
        assert_eq!(told, if has_stardust { vec![said] } else { vec![] });
    }
}

#[test]
fn friends_on_two_relays_are_named_by_them_and_told_when_one_moves() {
    let mut world = World::of(2);
    world.at_relay(0, HOME, 1);
    world.at_relay(1, ELSEWHERE, 1);
    let bnna = world.phones[1].keys.clone();
    world.names.insert(("bnna".into(), "relay.example.org".into()), bnna.clone());
    world.names.insert(("anna".into(), "wa.uplinkmessenger.com".into()), world.phones[0].keys.clone());
    assert_eq!(world.add(0, "bnna@relay.example.org").unwrap().no, None);
    assert_eq!(world.phones[0].friends[&bnna.id].username, "bnna@relay.example.org");
    let row = &world.phones[0].rows[&bnna.id];
    assert_eq!((&*row.relay, row.beyond, row.unreached), ("relay.example.org", true, false));
    assert!(world.phones[0].device.core.net.homes.of_friend(&bnna.id).is_some());
    // Her request names the relay she is on, as it is on another network than his.
    let anna = world.id(0);
    let asking = world.phones[1].friends[&anna].username.clone();
    let (name, host) = split_at(&asking);
    assert_eq!(name, "anna");
    world.names.insert((name.into(), host.into()), world.phones[0].keys.clone());
    assert_eq!(world.act(1, |core| friend_accept(core, 1, &anna)).unwrap().no, None);
    assert_eq!((world.state(0, 1), world.state(1, 0)), (YES, YES));

    // He moves to her relay: she is told, once, and then knows him by his bare name.
    world.phones[1].said.clear();
    world.now += 1000;
    world.at_relay(1, HOME, 2);
    world.wait(10_000);
    let homes = world.phones[1].said.iter().filter(|it| it.1 == "home").count();
    assert_eq!(homes, 1);
    assert_eq!(world.phones[0].friends[&bnna.id].username, "bnna");
    let row = &world.phones[0].rows[&bnna.id];
    assert_eq!((&*row.relay, row.beyond), ("", false));
    assert_eq!(world.phones[1].friends[&anna].username, "anna");
    // An older record of his said again changes nothing.
    let old = json!({"rec": Json::read(&bnna.home(ELSEWHERE, 1, NOON)).unwrap(), "has": 1}).to_string();
    world.waiting.push_back((0, bnna.id.clone(), "home".into(), old, true));
    world.settle();
    assert_eq!(world.phones[0].friends[&bnna.id].username, "bnna");
}

#[test]
fn a_request_under_another_name_since_it_was_looked_up_is_looked_up_again() {
    let mut world = World::of(2);
    world.at_relay(0, ELSEWHERE, 1);
    world.at_relay(1, HOME, 1);
    let anna = world.phones[0].keys.clone();
    world.names.insert(("anna".into(), "relay.example.org".into()), anna.clone());
    // At home the name is somebody else's.
    world.names.insert(("anna".into(), String::new()), Keys::new());
    world.phones[0].turn(|core| friend_add(core, 1, "bnna@wa.uplinkmessenger.com", None, ""));
    world.names.insert(("bnna".into(), "wa.uplinkmessenger.com".into()), world.phones[1].keys.clone());
    world.settle();
    let asking = &world.phones[1].friends[&anna.id];
    assert_eq!((&*asking.username, &*asking.check), ("anna@relay.example.org", THEIRS));
    world.now += 1000;
    let home = json!({"rec": Json::read(&anna.home(HOME, 2, world.now)).unwrap(), "has": 0}).to_string();
    world.waiting.push_back((1, anna.id.clone(), "home".into(), home, true));
    world.settle();
    let asking = &world.phones[1].friends[&anna.id];
    assert_eq!((&*asking.username, &*asking.check), ("anna", ""));
    assert_eq!(world.act(1, |core| friend_accept(core, 1, &anna.id)).unwrap().no, Some(No::NotTheirs));
}

fn split_at(username: &str) -> (&str, &str) {
    username.split_once('@').unwrap()
}

#[test]
fn everyone_here_is_told_before_the_account_goes_elsewhere() {
    let mut world = World::of(4);
    (0..4).for_each(|i| world.at_relay(i, HOME, 1));
    (1..4).for_each(|k| world.befriend(0, k));
    world.wait(MINUTE);
    world.phones[0].said.clear();
    world.at_relay(0, HOME, 2);
    let told = Arc::new(Mutex::new(Vec::new()));
    let leave = |number| {
        let told = told.clone();
        move |core: &mut Core| homes::tell_before_leaving(core, move |_| told.lock().unwrap().push(number))
    };
    world.act(0, leave(5));
    assert_eq!((told.lock().unwrap().len(), world.phones[0].said.iter().filter(|it| it.1 == "home").count()), (1, 3));
    world.phones[0].turn(leave(6));
    assert_eq!(*told.lock().unwrap(), [5, 6], "with nobody left to tell it is done at once");
    // It goes on elsewhere before all were told: who left last hears of each.
    world.at_relay(0, HOME, 3);
    (7..9).for_each(|number| world.phones[0].turn(leave(number)));
    world.settle();
    assert_eq!(*told.lock().unwrap(), [5, 6, 8]);
}

#[test]
fn a_profile_goes_to_friends_alone_and_a_long_banner_after_it() {
    let mut world = World::of(3);
    world.befriend(0, 1);
    world.add(0, "cnna");
    world.phones[0].said.clear();
    let mut mine = world.phones[0].mine();
    let (big, banner) = ("A".repeat(48_000), "B".repeat(12_000));
    mine.pictures = Some(MyPictures { picture: "CCCC".into(), sharp: big.clone(), banner: banner.clone() });
    mine.own = r#"[{"l":"My  site","u":"https://a.example/x"},{"l":"Bad","u":"http://a.example"},{"l":"x","u":"https://me@evil.example"}]"#.into();
    mine.cosmetics = r#"{"d":"ring-1","zz":"no","ne":"Not Good"}"#.into();
    world.act(0, |core| people_mine(core, mine));
    world.act(0, friends_tell);
    let said = Vec::from_iter(world.phones[0].said.iter().map(|it| Json::read(&it.2).unwrap()));
    assert_eq!(said.iter().map(|it| it.get_str("s").unwrap_or_default()).collect::<Vec<_>>(), ["me", "bn"]);
    let row = &world.phones[1].friends[&world.id(0)];
    assert_eq!(row.own, [ProfileLink { label: "My site".into(), address: "https://a.example/x".into() }]);
    assert_eq!(Json::Map(row.cosmetics.clone()).to_string(), r#"{"d":"ring-1"}"#);
    let held = world.phones[1].device.core.people.get(&world.id(0)).unwrap();
    assert_eq!((held.picture.len(), held.banner.len()), (big.len(), banner.len()));
    // What cannot be a picture is none.
    for banner in ["C".repeat(200_000), "<svg onload=x>".into()] {
        let body = json!({"s": "me", "bp": banner}).to_string();
        world.waiting.push_back((1, world.id(0), "buddy".into(), body, true));
        world.settle();
        assert_eq!(world.phones[1].device.core.people.get(&world.id(0)).unwrap().banner, "");
    }
    // Someone who only asked says a profile that nobody takes.
    let body = json!({"s": "me", "n": "Not yet"}).to_string();
    world.waiting.push_back((0, world.id(2), "buddy".into(), body, true));
    world.settle();
    assert_eq!(world.phones[0].friends[&world.id(2)].name, "");
}

#[test]
fn what_somebody_plays_and_their_wallet_are_told_to_friends_once() {
    let mut world = World::of(3);
    world.befriend(0, 1);
    world.act(0, |core| friends_tell_playing(core, r#"{"n":"Go"}"#));
    world.act(0, |core| friends_tell_playing(core, ""));
    let plays = |world: &World| Vec::from_iter(world.phones[1].news.iter().filter(|it| it.1 == FriendNews::Plays).map(|it| it.2.clone()));
    assert_eq!(plays(&world), [r#"{"n":"Go"}"#, ""]);

    // They hear of the wallet once it is known to be this device's own, and the account's.
    let wallet = |digit: char| format!("0x{}", String::from(digit).repeat(40));
    world.act(0, |core| wallet_own(core, Some(&wallet('1'))));
    let linked = json!({"chain": 10143, "token": wallet('9'), "wallet": wallet('1'), "balance": 1}).to_string();
    world.act(0, |core| stardust_said(core, &linked));
    world.act(0, |core| stardust_said(core, &linked));
    let told = |world: &World| world.phones[0].said.iter().filter(|it| it.2.starts_with(r#"{"s":"sw""#)).count();
    assert_eq!(told(&world), 1);
    let theirs = |world: &World| world.phones[1].rows[&world.id(0)].wallet.as_ref().map(|it| it.address.clone());
    assert_eq!(theirs(&world), Some(wallet('1')));
    let old = world.phones[0].said.last().unwrap().2.clone();
    world.now += 1000;
    world.act(0, |core| say_wallet(core, 143, &wallet('2')));
    assert_eq!(theirs(&world), Some(wallet('2')));
    // The one before, said again; the new one with another address in it; and somebody else's word.
    let new = world.phones[0].said.last().unwrap().2.clone();
    for body in [old, new.replace(&wallet('2'), &wallet('3'))] {
        world.waiting.push_back((1, world.id(0), "buddy".into(), body, true));
    }
    world.settle();
    assert_eq!(theirs(&world), Some(wallet('2')));
    // Someone who becomes a friend later hears of it with the yes.
    world.befriend(2, 0);
    assert_eq!(world.phones[2].rows[&world.id(0)].wallet.as_ref().unwrap().address, wallet('2'));
}

#[test]
fn a_vouch_is_signed_carried_by_whom_it_is_for_and_gone_with_the_friend() {
    let mut world = World::of(3);
    world.befriend(0, 1);
    world.befriend(1, 2);
    world.befriend(0, 2);
    let [anna, bnna, cnna] = [0, 1, 2].map(|i| world.id(i));
    let vouch = |core: &mut Core| friend_vouch(core, 1, &bnna, true);
    assert_eq!(world.act(0, vouch).unwrap().no, None);
    let by = |world: &World, i: usize, id: &str| friend_vouches(&world.phones[i].device.core, id).by;
    assert_eq!(by(&world, 1, ""), [&*anna]);
    assert_eq!(friend_vouches(&world.phones[0].device.core, &bnna).until, Some(NOON + 365 * DAY));
    // His friends are told of it a few minutes later, and count it because they know her too.
    assert_eq!(by(&world, 2, &bnna), [""; 0]);
    world.wait(4 * MINUTE);
    assert_eq!(by(&world, 2, &bnna), [&*anna]);
    // He does not want them to know.
    world.act(1, |core| vouches_hide(core, true));
    assert!(vouches_hidden(&world.phones[1].device.core));
    world.wait(4 * MINUTE);
    assert_eq!(by(&world, 2, &bnna), [""; 0]);
    world.act(1, |core| vouches_hide(core, false));
    world.wait(4 * MINUTE);
    // They are friends no more: it counts nowhere.
    world.act(0, |core| friend_remove(core, 1, &bnna));
    assert_eq!(by(&world, 1, ""), [""; 0]);
    world.wait(4 * MINUTE);
    assert_eq!(by(&world, 2, &bnna), [""; 0]);
    let stranger = world.act(0, vouch).unwrap();
    assert_eq!(stranger.no, Some(No::OnlyFriends));
    // It is kept: the word said to her friend is there when the app is opened again.
    world.act(2, |core| friend_vouch(core, 1, &anna, true));
    world.phones[0].restart();
    assert_eq!(by(&world, 0, ""), [cnna]);
}

#[test]
fn a_friend_who_changes_their_vouch_all_the_time_is_told_of_a_few_times_an_hour() {
    let mut world = World::of(3);
    world.befriend(0, 1);
    world.befriend(1, 2);
    let bnna = world.id(1);
    world.phones[1].said.clear();
    for i in 0..200 {
        world.now += MINUTE;
        world.act(0, |core| friend_vouch(core, 1, &bnna, i % 2 == 0));
        world.wait(0);
    }
    let told = world.phones[1].said.iter().filter(|it| it.2.starts_with(r#"{"s":"vo""#) && it.0 == world.id(2)).count();
    assert!((2..=17).contains(&told), "{told} times in 200 minutes");
}

#[test]
fn the_accounts_own_devices_tell_each_other_what_changed() {
    let mut world = World::of(2);
    world.befriend(0, 1);
    world.phones[0].parts.insert("words".into(), "older".into());
    let mine = world.phones[0].mine();
    world.act(0, |core| people_mine(core, mine));
    let second = world.join(world.phones[0].keys.clone(), "anna");
    let kept = world.phones[0].kept();
    world.phones[second].turn(|core| friends_join(core, &kept, "{}"));
    let bnna = world.id(1);
    world.act(0, |core| friend_vouch(core, 1, &bnna, true));
    assert_eq!(friend_vouches(&world.phones[second].device.core, &bnna).until, Some(world.now + 365 * DAY));
    // The second asks as it begins, and is answered with what is newer.
    world.wait(20_000);
    assert_eq!(world.phones[second].parts["words"], "older");
    // A change goes to the others two seconds later, and is noted until it did.
    world.phones[second].parts.insert("words".into(), "much newer".into());
    let mine = world.phones[second].mine();
    world.act(second, |core| people_mine(core, mine));
    world.act(second, |core| people_changed_mine(core, "words"));
    assert_eq!(world.phones[second].device.kept("me_untold"), "words");
    world.wait(3000);
    assert_eq!((world.phones[second].device.kept("me_untold"), &*world.phones[0].parts["words"]), ("", "much newer"));
    // Nobody else's word counts.
    let piece = json!({"m": "words", "t": 99, "i": 0, "of": 1, "x": "not mine"}).to_string();
    world.waiting.push_back((0, bnna, "profile-mine".into(), piece, true));
    world.settle();
    assert_eq!(world.phones[0].parts["words"], "much newer");
    // A device that comes is asked once the others are quiet.
    world.wait(HOUR);
    world.phones[0].said.clear();
    world.waiting.push_back((0, world.id(0), outside::OWN_HELLO.into(), r#"{"d":"x"}"#.into(), true));
    world.settle();
    assert!(world.phones[0].device.core.is_later("people: ask a device that came"));
    world.wait(11_000);
    assert!(!world.phones[0].device.core.is_later("people: ask a device that came"));
}

#[test]
fn devices_of_a_friend_are_told_of_after_the_first_day() {
    let mut world = World::of(1);
    let friend = "f".repeat(32);
    let name = |i: usize| format!("{i:032x}");
    let heard = |world: &mut World, i: usize, replaces: Option<usize>, unnamed: bool| {
        let replaces = replaces.map(name);
        world.phones[0].device.now = world.now;
        world.phones[0].turn(|core| new_devices::heard(core, &friend, &name(i), replaces.as_deref(), unnamed));
        friend_devices(&world.phones[0].device.core, &friend)
    };
    assert_eq!((heard(&mut world, 1, None, false), heard(&mut world, 2, None, false)), (vec![], vec![]));
    world.now += DAY;
    assert_eq!(heard(&mut world, 3, None, false), [NewDevices { at: world.now, count: 1 }]);
    assert_eq!(heard(&mut world, 3, None, false).len(), 1);
    assert_eq!(heard(&mut world, 4, None, false)[0].count, 2);
    // One in the place of another is told of only when the other is still there.
    world.now += 2 * DAY;
    assert_eq!(heard(&mut world, 5, Some(4), false).len(), 1);
    assert_eq!(heard(&mut world, 4, None, false).len(), 2);
    world.now += 2 * DAY;
    assert_eq!(heard(&mut world, 6, None, true).len(), 2);
    let core = &mut world.phones[0].device;
    core.turn(|core| new_devices::heard_unnamed(core, &friend));
    assert_eq!(friend_devices(&core.core, &friend).len(), 3);
    world.phones[0].restart();
    assert_eq!(friend_devices(&world.phones[0].device.core, &friend).len(), 3);
    // One that took the place of another is no news once a week went by, and one that names a device nobody saw is at once.
    world.now += 2 * DAY;
    assert_eq!(heard(&mut world, 7, Some(6), false).len(), 3);
    world.now += 7 * DAY;
    assert_eq!(heard(&mut world, 6, None, false).len(), 3);
    assert_eq!(heard(&mut world, 8, Some(9), false).len(), 4);
    // Whoever names a new one in every packet fills nothing.
    for i in 10..200 {
        world.now += DAY;
        heard(&mut world, i, Some(i - 1), false);
    }
    assert!(world.phones[0].device.kept("friend_devices").len() < 4000);
}

/// Three who are introduced: the first two and the last two are friends.
fn introduced() -> World {
    let mut world = World::of(3);
    (0..3).for_each(|i| world.at_relay(i, HOME, 1));
    world.befriend(0, 1);
    world.befriend(1, 2);
    world.phones.iter_mut().for_each(|it| it.said.clear());
    world
}

fn intro(world: &World, i: usize) -> Option<introductions::IntroRow> {
    introductions(&world.phones[i].device.core).items.first().cloned()
}

/// The first asks, and the one between offers the third.
fn offered(world: &mut World) -> String {
    let [_, bnna, cnna] = [0, 1, 2].map(|i| world.id(i));
    assert_eq!(introducible(&world.phones[1].device.core).len(), 2);
    world.act(0, |core| introduction_ask(core, 1, " A plumber? ", vec![bnna]));
    let id = intro(world, 1).unwrap().id;
    assert_eq!(world.act(1, |core| introduction_offer(core, 1, &id, &cnna, "Good with pipes")).unwrap().no, None);
    id
}

#[test]
fn a_friend_introduces_two_who_both_say_yes() {
    let mut world = introduced();
    let id = offered(&mut world);
    let [asker, mutual, guest] = [0, 1, 2].map(|i| intro(&world, i).unwrap());
    assert_eq!((&*asker.note, &*mutual.note, &*guest.note), ("Good with pipes", "Good with pipes", "Good with pipes"));
    assert_eq!((&*guest.question, &*guest.friend_name, &*mutual.candidate_name), ("A plumber?", "bnna", "cnna"));
    // Neither hears who the other is before both said yes.
    for body in world.phones[1].said.iter().map(|it| &it.2) {
        assert!(!body.contains("anna") && !body.contains(&world.id(0)) && !body.contains(&world.id(2)), "{body}");
    }
    assert_eq!(world.act(0, |core| introduction_accept(core, 1, &id)).unwrap().no, None);
    let [anna, bnna, cnna] = [0, 1, 2].map(|i| world.id(i));
    let tag = hex(&sha256(format!("uplink-intro-v1/{id}/{cnna}").as_bytes())[..16]);
    let words = format!(r#"["intro-v1","{id}",{},"A plumber?","Good with pipes","{bnna}",true,"{anna}","anna","{tag}"]"#, asker.at);
    let yes = Json::read(&world.phones[0].said.last().unwrap().2).unwrap();
    let key = base64::exactly::<33>(&world.phones[0].keys.key).unwrap();
    assert!(verify(&key, words.as_bytes(), &base64::exactly::<64>(yes.get_str("sig").unwrap_or_default()).unwrap()));
    assert_eq!((world.state(0, 2), world.state(2, 0)), ("", ""));
    assert_eq!(world.act(2, |core| introduction_accept(core, 1, &id)).unwrap().no, None);
    assert_eq!((world.state(0, 2), world.state(2, 0)), (YES, YES));
    let met = intro(&world, 0).unwrap();
    assert_eq!((met.connected, &*met.username, met.peer), (true, "cnna", world.id(2)));
    assert_eq!(intro(&world, 1), None);
    // A phone was woken for the question and the offers, and for nothing else.
    let woken = world.phones.iter().flat_map(|it| &it.said).filter(|it| it.1 == introductions::KIND && it.3 == Way::Sealed);
    let words = Vec::from_iter(woken.map(|it| Json::read(&it.2).unwrap().get_str("op").unwrap_or_default().to_owned()));
    assert_eq!(words, ["ask", "invite", "offer"]);
    world.phones[0].restart();
    world.at_relay(0, HOME, 1);
    assert!(intro(&world, 0).unwrap().connected);
}

#[test]
fn an_introduction_lost_on_its_way_goes_on_and_one_closed_is_over_for_all() {
    let mut world = introduced();
    let id = offered(&mut world);
    world.lost.insert(world.id(0));
    world.act(0, |core| introduction_accept(core, 1, &id));
    world.act(2, |core| introduction_accept(core, 1, &id));
    assert_eq!(world.state(0, 2), "");
    world.phones[0].restart();
    world.at_relay(0, HOME, 1);
    assert!(intro(&world, 0).unwrap().approved, "what was said yes to is kept");
    world.lost.clear();
    world.wait(HOUR);
    assert_eq!((world.state(0, 2), world.state(2, 0)), (YES, YES));

    let mut world = introduced();
    let id = offered(&mut world);
    let asked = world.phones[0].said[0].2.clone();
    world.act(2, |core| introduction_close(core, &id));
    assert_eq!([0, 1, 2].map(|i| intro(&world, i)), [None, None, None]);
    // Said again, it stays closed.
    world.waiting.push_back((1, world.id(0), introductions::KIND.into(), asked, true));
    world.settle();
    assert_eq!(intro(&world, 1), None);
    assert_eq!(world.act(0, |core| introduction_accept(core, 1, &id)).unwrap().no, Some(No::Gone));
}

#[test]
fn an_introduction_ends_with_a_block_a_name_that_leads_elsewhere_or_a_setting() {
    // The third blocked the first: not even the offer is shown, and nothing of the block is told.
    let mut world = introduced();
    let anna = world.phones[0].keys.clone();
    world.act(2, |core| friend_block(core, 1, &anna.id, &anna.key, "anna"));
    let id = offered(&mut world);
    assert_eq!(intro(&world, 2), None);
    assert_eq!(world.state(2, 0), BLOCKED);
    assert_eq!(intro(&world, 1).unwrap().id, id);

    // The name leads to somebody else by the time they are told of each other.
    let mut world = introduced();
    let id = offered(&mut world);
    world.act(0, |core| introduction_accept(core, 1, &id));
    world.names.insert(("cnna".into(), String::new()), Keys::new());
    world.act(2, |core| introduction_accept(core, 1, &id));
    world.wait(HOUR);
    assert_eq!((world.state(0, 2), world.state(2, 0)), ("", ""));

    let mut world = introduced();
    let id = offered(&mut world);
    world.phones[0].lets_strangers = false;
    assert_eq!(world.act(0, |core| introduction_accept(core, 1, &id)).unwrap().no, Some(No::Settings));
    // What nobody answers is over after a week.
    world.wait(8 * DAY);
    assert_eq!([0, 1, 2].map(|i| intro(&world, i)), [None, None, None]);
    assert_eq!(world.act(0, |core| introduction_ask(core, 1, "", vec![])).unwrap().no, Some(No::Question));
}

#[test]
fn a_forged_yes_or_opening_of_an_introduction_counts_for_nothing() {
    let mut world = introduced();
    let id = offered(&mut world);
    world.act(0, |core| introduction_accept(core, 1, &id));
    let yes = world.phones[0].said.iter().find(|it| it.2.contains(r#""op":"yes""#)).unwrap().2.clone();
    // The first's own signature, brought by the third.
    world.waiting.push_back((1, world.id(2), introductions::KIND.into(), yes, true));
    let open = json!({"op": "open", "id": id.as_str(), "at": intro(&world, 0).unwrap().at, "round": "0".repeat(32)}).to_string();
    world.waiting.push_back((0, world.id(1), introductions::KIND.into(), open, true));
    world.settle();
    world.wait(HOUR);
    assert!(!intro(&world, 0).unwrap().connected && !intro(&world, 1).unwrap().connected);
}

#[test]
fn a_friend_who_opens_and_closes_introductions_all_day_fills_nothing() {
    let mut world = introduced();
    let anna = world.id(0);
    for i in 0..700 {
        for word in ["ask", "stop"] {
            let body = json!({"op": word, "id": format!("{i:032x}"), "at": world.now, "q": "Anyone?"}).to_string();
            world.phones[1].turn(|core| person_said(core, &anna, introductions::KIND, &body, true));
        }
    }
    world.settle();
    let kept = Json::read(world.phones[1].device.kept(&format!("introductions:{}", world.id(1)))).unwrap();
    assert_eq!((listed(&kept, "items").len(), under(&kept, "closed").len()), (0, 512));
    let last = json!({"op": "ask", "id": format!("{:032x}", 699), "at": world.now, "q": "Anyone?"}).to_string();
    world.act(1, |core| person_said(core, &anna, introductions::KIND, &last, true));
    assert_eq!(intro(&world, 1), None, "the last is remembered as over");
}

#[test]
fn an_account_that_left_the_device_keeps_no_introductions_and_no_names() {
    let mut world = introduced();
    let id = offered(&mut world);
    world.wait(DAY);
    world.phones[1].turn(people_forget);
    let kept = |world: &World| {
        let introductions = format!("introductions:{}", world.id(1));
        ["name_watch", &introductions].map(|name| world.phones[1].device.kept(name).to_owned())
    };
    assert_eq!(kept(&world), ["", ""]);
    // The app may run on a while, and be spoken to.
    let bnna = world.id(1);
    world.act(0, |core| introduction_ask(core, 1, "Another?", vec![bnna]));
    world.act(2, |core| introduction_accept(core, 1, &id));
    world.at_relay(1, "wss://relay.example.org/hub", 2);
    world.at_relay(1, HOME, 3);
    world.asked.clear();
    world.wait(3 * DAY);
    assert_eq!((kept(&world), world.asked.iter().filter(|it| it.0 == 1).count()), (["", ""].map(String::from), 0));
    assert!(!introductions(&world.phones[1].device.core).open);
    // Whoever begins here next has both.
    world.phones[1].restart();
    world.at_relay(1, HOME, 4);
    assert!(introductions(&world.phones[1].device.core).open);
}

/// Every kind of packet with pieces of itself changed, from a friend, a stranger and an own device: nothing fails, no
/// more is kept than there is room for, and what the feed says stays what there is.
#[test]
fn hostile_packets_do_no_harm() {
    let mut world = introduced();
    let id = offered(&mut world);
    world.act(0, |core| introduction_accept(core, 1, &id));
    let mut packets = Vec::from_iter(world.phones.iter().flat_map(|it| &it.said).map(|it| (it.1.clone(), it.2.clone())));
    let vouch = Vouch { by: world.id(1), of: world.id(0), said: true, at: NOON, signature: [7; 64] }.whole();
    packets.push(("vouch".into(), vouch.to_string()));
    packets.push(("vouch-mine".into(), json!({"v": vec![vouch], "q": 1, "k": 1}).to_string()));
    packets.push(("profile-mine".into(), json!({"m": "picture", "t": 9, "i": 0, "of": 2, "p": "AA"}).to_string()));
    packets.push(("profile-mine".into(), json!({"q": json!({"words": 4}), "k": 1}).to_string()));
    packets.push(("name".into(), json!({"u": "anna", "i": "0".repeat(32), "at": 4}).to_string()));
    let ends = ["9223372036854775807", "-9223372036854775808", "1e999", "null", "[]", "{}", "\"\"", "true", "\"\u{202e}\"", "[[[[]]]]"];
    let mut seed = 7u64;
    let mut any = move |most: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as usize % most
    };
    for round in 0..4000 {
        let (kind, body) = &packets[any(packets.len())];
        let Some(Json::Map(mut body)) = Json::read(body) else { continue };
        for _ in 0..=any(2) {
            let at = any(body.0.len().max(1));
            if let Some(field) = body.0.get_mut(at) {
                field.1 = Json::read(ends[any(ends.len())]).unwrap_or(Json::Null);
            }
        }
        let (from, to) = (any(4), any(3));
        let from = if from < 3 { world.id(from) } else { "0".repeat(32) };
        world.phones[to].device.now = world.now;
        world.phones[to].turn(|core| person_said(core, &from, kind, &Json::Map(body).to_string(), any(4) > 0));
        if round % 50 == 0 {
            world.phones.iter_mut().for_each(|it| it.said.truncate(20));
            world.wait(MINUTE);
        }
        world.settle();
    }
    assert!(world.phones.iter().all(|it| it.friends.len() <= 4));
    world.phones[0].restart();
}

#[test]
fn friends_are_as_they_were_after_the_app_was_closed() {
    let mut world = World::of(4);
    (0..4).for_each(|i| world.at_relay(i, HOME, 1));
    (1..3).for_each(|k| world.befriend(0, k));
    world.add(3, "anna");
    world.act(0, |core| friend_vouch(core, 1, &Keys::new().id, true));
    let before = world.phones[0].friends.clone();
    let kept = world.phones[0].kept();
    world.phones[0].restart();
    world.at_relay(0, HOME, 1);
    assert_eq!(world.phones[0].friends, before);
    assert_eq!(world.phones[0].kept(), kept);
    // Nothing was lost of a friend between the way it is kept and the way it is read.
    let friends = friend::read_list(&kept);
    assert_eq!(Vec::from_iter(world.phones[0].device.core.people.all.iter().map(|it| it.friend.clone())), friends);
    assert_eq!(friends.iter().map(Friend::home_count).collect::<Vec<_>>(), [1, 1, 1]);
}

/// The list and what was said, held to what the app's Dart made of the same packets and the same person: a recording, in
/// which the times of the list are left out.
#[test]
fn the_list_is_what_it_was_in_dart() {
    let all = Json::read(include_str!("../../vectors/people_v1.json")).unwrap();
    let me = all.get_str("me").unwrap_or_default().to_owned();
    let id = |key: &str| name_of(&base64::decode(key).unwrap()).unwrap();
    for (w, world) in listed(&all, "worlds").iter().enumerate() {
        let steps = listed(world, "steps");
        let mut device = Device::new([]);
        device.now = steps[0].get("at").unwrap().int().unwrap();
        let mine = MyProfile {
            username: "sam".into(),
            name: "Sam S".into(),
            bio: "Hi".into(),
            status: String::new(),
            pictures: None,
            links: "{}".into(),
            cosmetics: "{}".into(),
            own: "[]".into(),
            parts: Vec::new(),
            device: 0,
            devices: 1,
        };
        device.turn(|core| people_begin(core, AccountKey { id: id(&me), key: me.clone() }, world.get_str("list").unwrap_or_default()));
        device.turn(|core| people_mine(core, mine));
        device.turn(people_start);
        let mut before = BTreeMap::<String, Json>::new();
        let mut changed = |device: &Device| {
            let line = |it: &Friend| {
                let mut line = it.line();
                line.0.extend(
                    [("p", &it.picture), ("bp", &it.banner)].into_iter().filter(|it| !it.1.is_empty()).map(|it| (it.0.into(), it.1.as_str().into())),
                );
                line.0.retain(|(name, _)| name != "a");
                sorted(&line.into())
            };
            let after = BTreeMap::from_iter(device.core.people.all.iter().map(|it| (it.friend.id.clone(), line(&it.friend))));
            let mut said = Vec::from_iter(after.iter().filter(|(id, it)| before.get(*id) != Some(*it)).map(|(id, it)| (id.clone(), it.clone())));
            said.extend(before.keys().filter(|id| !after.contains_key(*id)).map(|id| (id.clone(), Json::Null)));
            before = after;
            sorted(&Json::Map(json::Map(said))).to_string()
        };
        assert_eq!(changed(&device), sorted(world.get("begun").unwrap()).to_string(), "world {w}");
        for (s, step) in steps.iter().enumerate() {
            let what = listed(step, "do");
            let text = |i: usize| what.get(i).and_then(Json::str).unwrap_or_default();
            device.now = step.get("at").unwrap().int().unwrap();
            device.turn(|core| match text(0) {
                "said" => person_said(core, text(1), text(2), &what[3].to_string(), what[4] == Json::Bool(true)),
                "add" => friend_add(core, 1, text(1), None, ""),
                "accept" => friend_accept(core, 1, text(1)),
                "decline" => friend_decline(core, 1, text(1)),
                "remove" => friend_remove(core, 1, text(1)),
                "block" => friend_block(core, 1, text(1), text(3), text(2)),
                "unblock" => friend_unblock(core, text(1)),
                "join" => drop(friends_join(core, &what[1].to_string(), &what[2].to_string())),
                other => panic!("{other}"),
            });
            let (mut said, mut no) = (Vec::new(), false);
            while !device.asked.is_empty() {
                let asked = device.asked.remove(0);
                let (mut given, mut out) = (In::new(&asked.given), Out::default());
                match QUESTIONS[asked.question as usize].name {
                    "say" => {
                        let mut text = || Json::from(<&str>::take(&mut given).unwrap());
                        let (to, kind, body) = (text(), text(), text());
                        said.push(json!([to, kind, body, Way::take(&mut given).unwrap() != Way::Clear]).to_string());
                        Went { sent: true, passed_on: true, held: false, here: false }.put(&mut out);
                    }
                    "who_is" => {
                        let key = world.get("directory").unwrap().get_str(Take::take(&mut given).unwrap()).unwrap_or_default().to_owned();
                        let down = step.get("down") == Some(&Json::Bool(true));
                        let who = (!down && !key.is_empty()).then(|| AccountKey { id: id(&key), key });
                        let trouble = if down { "down".into() } else { String::new() };
                        WhoIs { who, home: String::new(), here: true, talks: false, trouble, too_many: false }.put(&mut out);
                    }
                    "friend_did" => {
                        u32::take(&mut given).unwrap();
                        no = Did::take(&mut given).unwrap().no.is_some();
                    }
                    _ => {}
                }
                if asked.ticket > 0 {
                    device.answer(asked.ticket, Some(&out.0));
                }
            }
            let sent = Vec::from_iter(listed(step, "sent").iter().map(Json::to_string));
            let had = (changed(&device), said, Json::Bool(no));
            assert_eq!(
                had,
                (sorted(step.get("lines").unwrap()).to_string(), sent, step.get("no").unwrap().clone()),
                "world {w}, step {s}: {}",
                Json::List(what.to_vec())
            );
        }
    }
}

/// The same with the names of every map in order.
fn sorted(json: &Json) -> Json {
    match json {
        Json::Map(all) => {
            let mut all = Vec::from_iter(all.0.iter().map(|(name, it)| (name.clone(), sorted(it))));
            all.sort_by(|a, b| a.0.cmp(&b.0));
            Json::Map(json::Map(all))
        }
        Json::List(all) => Json::List(all.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

#[test]
fn another_account_begins_with_its_own_list() {
    let mut world = World::of(2);
    world.befriend(0, 1);
    world.phones[0].turn(|core| people_begin(core, Keys::new().account(), "[]"));
    assert!(world.phones[0].friends.is_empty() && world.phones[0].lines.is_empty());
}

#[test]
fn nothing_is_left_to_do_once_it_ended() {
    let mut world = World::of(2);
    world.befriend(0, 1);
    world.phones[0].device.turn(people_end);
    assert_eq!(world.phones[0].device.wake, None);
}
