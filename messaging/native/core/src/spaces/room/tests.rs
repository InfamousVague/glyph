//! Whole spaces played: people with a core each, and between them a relay that hands over what is said and keeps what it is
//! to. What each has on their screen is what the feed told them, and is held against all there is after every turn.
use super::*;
use crate::automod::{Action, Approval};
use crate::crypto::{name_of, public_key, sign, verify};
use crate::files::hex;
use crate::json;
use crate::running::tests::Device;
use crate::running::{_said, _wake, Asked, QUESTIONS};
use crate::spaces::roster::{ADMIN, LISTENER, MEMBER, MODERATOR};
use crate::spaces::seals;
use crate::spaces::tests::{Dice, spoil};
use crate::time::{DAY, MINUTE};
use crate::wire::{In, Out, Put, Take};
use outside::{RoomCircle, RoomWeb};
use shown::{RoomPerson, RoomRoles, RoomSaid};

const ROOM: &str = "0123456789abcdef0123456789abcdef";
const START: i64 = 1_790_000_000_000;

#[cfg(not(target_family = "wasm"))]
#[test]
fn legacy_space_exports_wait_for_the_imported_rows_to_reach_the_database_file() {
    use crate::calls::{Answer, Outcome};
    use crate::database::{beside, tests::ROOM as AVAILABLE};
    use std::fs;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("uplink-space-export-{}-{now}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("spaces.db");
    let mut core = Core::default();
    rooms_begin(&mut core, Some(path.to_str().unwrap())).unwrap();
    let row = br#"{"id":"one","at":1,"x":"local message","f":"aa"}"#;
    room_take_files(&mut core, ROOM, true, Some(b"[]"), Some(row), vec![]);
    core.database.as_ref().unwrap().commit();
    assert!(fs::metadata(beside(&path, "-wal")).unwrap().len() > 0);

    // Simulate a disk with no room for the checkpoint, then let it recover.
    AVAILABLE.set(Some(0));
    let denied = room_give_old(&mut core, ROOM).write(&mut Out::default());
    AVAILABLE.set(None);
    let mut out = Out::default();
    let retried = room_give_old(&mut core, ROOM).write(&mut out);

    // Copy just the main file while the writer is alive. Closing SQLite would
    // checkpoint it and turn a missed flush into an apparent success.
    let copy = dir.join("main-only.db");
    fs::copy(&path, &copy).unwrap();
    let rows = rusqlite::Connection::open(&copy).unwrap().query_row("SELECT count(*) FROM space_messages", [], |r| r.get::<_, i64>(0));
    drop(core);
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(denied, Outcome::Refused);
    assert_eq!(retried, Outcome::Done);
    assert!(out.0.windows(b"local message".len()).any(|s| s == b"local message"));
    assert_eq!(rows.unwrap(), 1);
}

/// What the relay hands over.
#[derive(Clone, Debug)]
struct Sent {
    from: String,
    said: String,
    key: RoomKey,
    reaction: bool,
}

/// What somebody sees.
#[derive(Default)]
struct Screen {
    state: Option<RoomState>,
    roles: Option<RoomRoles>,
    people: BTreeMap<String, RoomPerson>,
    messages: BTreeMap<String, RoomMessage>,
    said: BTreeMap<String, RoomSaid>,
}

impl Screen {
    fn take(&mut self, news: RoomShows) {
        if news.whole {
            *self = Self::default();
        }
        if news.roles.is_some() {
            self.people.clear();
        }
        self.state = news.state.or(self.state.take());
        self.roles = news.roles.or(self.roles.take());
        self.people.extend(news.people.into_iter().map(|it| (it.id.clone(), it)));
        news.gone.iter().for_each(|id| drop((self.messages.remove(id), self.said.remove(id))));
        self.messages.extend(news.messages.into_iter().map(|it| (it.id.clone(), it)));
        self.said.extend(news.said.into_iter().map(|it| (it.message.clone(), it)));
    }
    /// What it was told bit by bit is all there is.
    fn is(&self, news: &RoomShows) {
        assert_eq!((&self.state, &self.roles), (&news.state, &news.roles));
        news.people.iter().for_each(|it| assert_eq!(self.people.get(&it.id), Some(it)));
        let (known, stranger) = (news.people.iter().map(|it| &it.id).collect::<BTreeSet<_>>(), &self.roles.as_ref().unwrap().stranger);
        self.people
            .values()
            .filter(|it| !known.contains(&it.id))
            .for_each(|it| assert_eq!(it, &RoomPerson { id: it.id.clone(), ..stranger.clone() }));
        assert!(self.messages.values().map(|it| &it.id).eq(news.messages.iter().map(|it| &it.id).collect::<BTreeSet<_>>()));
        news.messages.iter().for_each(|it| assert_eq!(&self.messages[&it.id], it));
        assert!(news.messages.is_sorted_by_key(|it| it.at));
        news.said.iter().for_each(|it| assert_eq!(self.said.get(&it.message), Some(it)));
        assert!(self.said.keys().all(|id| self.messages.contains_key(id)));
    }
}

struct Someone {
    id: String,
    own: Vec<u8>,
    /// The key they had before.
    former: Option<Vec<u8>>,
    device: Device,
    room: u32,
    space: RoomSpace,
    facts: RoomFacts,
    who: RoomWho,
    keeps: bool,
    /// Whether their device can reach the relay, whether it may write there, and whether they sign what they are asked to.
    online: bool,
    locked: bool,
    signs: bool,
    /// Which of the messages they are asked about may not stand, and whether they have an answer at all.
    refuses: fn(&RoomMessage) -> bool,
    judges: bool,
    /// How far the relay handed the room over for good.
    kept_to: usize,
    /// How far their clock is ahead.
    ahead: i64,
    screen: Screen,
    passed: Vec<(String, String)>,
    done: BTreeMap<u32, bool>,
    tasks: u32,
}

struct World {
    now: i64,
    people: Vec<Someone>,
    /// Those who are in the room on the relay, and what it kept.
    there: BTreeSet<usize>,
    kept: Vec<Sent>,
    /// All it was given, by whom and for whom.
    log: Vec<(usize, Option<String>, Sent)>,
    ids: u64,
    turns: u32,
    /// How many messages there were before the week one is away for.
    ids_before: usize,
    /// Whose turn it is, where many are at it at once.
    dice: Option<Dice>,
    /// Whether what each sees is held against all there is only now and then, where much happens.
    seldom: bool,
}

impl Drop for World {
    fn drop(&mut self) {
        self.people.iter().filter_map(|it| it.device.file.as_ref()).for_each(|it| drop(std::fs::remove_file(it)));
    }
}

/// The next thing a question was asked with.
fn next<'a, T: Take<'a>>(given: &mut In<'a>) -> T {
    T::take(given).unwrap()
}
fn own_key(who: usize) -> Vec<u8> {
    [&[0; 30][..], &[(who >> 8) as u8 + 1, who as u8]].concat()
}
fn id_of(own: &[u8]) -> String {
    name_of(&public_key(own).unwrap()).unwrap()
}

/// A space that people may write in, as one of its own circle is told of it.
fn facts() -> RoomFacts {
    RoomFacts {
        open: true,
        but: Vec::new(),
        removed: Vec::new(),
        admins: Vec::new(),
        moderators: Vec::new(),
        changed_by: String::new(),
        automod: None,
        paid: false,
        can_pay: false,
        circles: Vec::new(),
        host: String::new(),
        tag: None,
        out_of_blend: false,
    }
}

fn a_role(id: &str, name: &str, rank: i64, color: Option<&str>, perms: &[&str]) -> String {
    json!({"id": id, "n": name, "p": perms.to_vec(), "r": rank, "c": color}).to_string()
}

fn who(name: &str) -> RoomWho {
    RoomWho {
        name: name.into(),
        username: Some(name.to_lowercase()),
        in_call: false,
        music: String::new(),
        camera: false,
        screen: false,
        status: String::new(),
        picture: String::new(),
        game: None,
        worn: None,
    }
}

impl World {
    /// So many people, of whom the first owns the space.
    fn new(people: usize) -> Self {
        let mut world = Self {
            now: START,
            people: Vec::new(),
            there: BTreeSet::new(),
            kept: Vec::new(),
            log: Vec::new(),
            ids: 0,
            turns: 0,
            ids_before: 0,
            dice: None,
            seldom: false,
        };
        for it in 0..people {
            world.join(it, &format!("P{it}"));
        }
        world
    }
    /// Somebody new, who signs as the one of that number: another device of theirs, where there is one.
    fn join(&mut self, who_is: usize, name: &str) -> usize {
        let own = own_key(who_is);
        let space = RoomSpace { room: ROOM.into(), owner: hex(&public_key(&own_key(0)).unwrap()), files: false, blend: false, web: RoomWeb::Never };
        let mut device = Device::new([]);
        device.now = self.now;
        self.people.push(Someone {
            id: id_of(&own),
            own,
            former: None,
            device,
            room: 1,
            space,
            facts: facts(),
            who: who(name),
            keeps: true,
            online: true,
            locked: false,
            signs: true,
            refuses: |_| false,
            judges: true,
            kept_to: 0,
            ahead: 0,
            screen: Screen::default(),
            passed: Vec::new(),
            done: BTreeMap::new(),
            tasks: 0,
        });
        self.begin(self.people.len() - 1);
        self.people.len() - 1
    }
    fn begin(&mut self, p: usize) {
        let it = &mut self.people[p];
        let seat = RoomSeat { me: it.id.clone(), key: public_key(&it.own).unwrap(), keeps: it.keeps };
        let (number, space, facts, who) = (it.room, it.space.clone(), it.facts.clone(), it.who.clone());
        it.device.now = self.now + it.ahead;
        it.device.turn(|core| room_begin(core, number, seat, space, facts, who)).unwrap();
        it.screen = Screen::default();
        self.first_look(p);
    }
    /// Has their device keep things in a database, as every one does but a browser.
    fn in_database(&mut self, p: usize, name: &str) {
        let file = std::env::temp_dir().join(format!("uplink-core-{}-room-{name}-{p}.db", std::process::id()));
        self.people[p].device.file = file.to_str().map(Into::into);
        self.restart(p);
    }
    fn first_look(&mut self, p: usize) {
        let it = &mut self.people[p];
        let number = it.room;
        let news = it.device.turn(|core| room(core, true, number)).unwrap();
        it.screen.take(news);
    }
    /// Their app is started again, with what it kept.
    fn restart(&mut self, p: usize) {
        self.there.remove(&p);
        self.people[p].device.now = self.now;
        self.people[p].device.open_again();
        self.begin(p);
    }

    /// Something happens on somebody's device, and they see what became of it.
    fn turn<T>(&mut self, p: usize, what: impl FnOnce(&mut Core, u32) -> T) -> T {
        let it = &mut self.people[p];
        it.device.now = self.now + it.ahead;
        let number = it.room;
        self.turns += 1;
        let is_checked = !self.seldom || self.turns.is_multiple_of(32);
        let (said, news, whole) = it.device.turn(|core| {
            let said = what(core, number);
            (said, room(core, false, number), is_checked.then(|| room(core, true, number)).flatten())
        });
        news.into_iter().for_each(|it| self.people[p].screen.take(it));
        if let Some(whole) = whole {
            self.people[p].screen.is(&whole);
        }
        said
    }
    /// The same where a turn ends in `room_done`: whether it was.
    fn does(&mut self, p: usize, what: impl FnOnce(&mut Core, u32, u32)) -> bool {
        self.people[p].tasks += 1;
        let task = self.people[p].tasks;
        self.turn(p, |core, room| what(core, room, task));
        self.settle();
        self.people[p].done.remove(&task).expect("it was done, or was not")
    }

    fn open(&mut self, p: usize) {
        self.turn(p, room_open);
        self.settle();
    }
    fn close(&mut self, p: usize) {
        self.turn(p, room_close);
        self.settle();
    }
    fn open_all(&mut self) {
        (0..self.people.len()).for_each(|p| self.open(p));
        self.wait(5000);
    }

    /// Answers whatever is asked until nobody asks for more: what somebody asks in its order, and one person before the
    /// other as it happens.
    fn settle(&mut self) {
        loop {
            let mut asking: Vec<_> = (0..self.people.len()).filter(|p| !self.people[*p].device.asked.is_empty()).collect();
            if asking.is_empty() {
                return;
            }
            if let Some(dice) = &mut self.dice {
                asking = vec![asking[dice.below(asking.len())]];
            }
            for p in asking {
                let asked = self.people[p].device.asked.remove(0);
                self.asked(p, &asked);
            }
        }
    }
    fn wait(&mut self, ms: i64) {
        let until = self.now + ms;
        loop {
            self.settle();
            let next =
                (0..self.people.len()).filter_map(|p| Some((self.people[p].device.wake? - self.people[p].ahead, p))).min().filter(|it| it.0 <= until);
            let Some((at, p)) = next else { break };
            self.now = self.now.max(at);
            self.turn(p, |core, _| _wake(core));
        }
        self.now = until;
    }

    fn asked(&mut self, p: usize, asked: &Asked) {
        let mut given = In::new(&asked.given);
        let given = &mut given;
        assert_eq!(u32::take(given), Some(self.people[p].room));
        match QUESTIONS[asked.question as usize].name {
            "room_sign" => {
                let (by, words) = (next::<String>(given), next::<Vec<u8>>(given));
                let it = &self.people[p];
                let own = [Some(&it.own), it.former.as_ref()].into_iter().flatten().find(|own| it.signs && id_of(own) == by);
                let signature = own.map(|own| sign(own, &words).unwrap());
                self.answer(p, asked, signature);
            }
            "room_send" => {
                let (said, key, to, way): (String, RoomKey, Option<String>, RoomWay) = (next(given), next(given), next(given), next(given));
                let it = &self.people[p];
                let went = match (it.online && self.there.contains(&p), it.locked) {
                    (false, _) => RoomSent::Away,
                    (true, true) => RoomSent::Locked,
                    (true, false) => RoomSent::Gone,
                };
                if went == RoomSent::Gone {
                    let sent = Sent { from: it.id.clone(), said, key, reaction: way == RoomWay::Reaction };
                    self.log.push((p, to.clone(), sent.clone()));
                    if way != RoomWay::Passing {
                        self.kept.push(sent.clone());
                    }
                    self.hand_over(p, to.as_deref(), &sent);
                }
                self.answer(p, asked, Some(went));
            }
            "room_join" => {
                let all: bool = next(given);
                if !self.people[p].online {
                    return self.answer(p, asked, None::<Vec<String>>);
                }
                let there: Vec<_> = self.there.iter().filter(|it| **it != p).map(|it| self.people[*it].id.clone()).collect();
                let id = self.people[p].id.clone();
                if self.there.insert(p) && !there.contains(&id) {
                    self.tell_others(p, |core, room| room_came(core, room, &id));
                }
                self.answer(p, asked, Some(there));
                let (from, mark) = (if all { 0 } else { self.people[p].kept_to.min(self.kept.len()) }, self.kept.len() as i64);
                let kept = self.kept[from..].to_vec();
                self.hear(p, &kept);
                self.turn(p, |core, room| room_caught_up(core, room, mark));
            }
            "room_leave" => self.leaves(p),
            "room_admits" => {
                let (messages, refuses) = (next::<Vec<RoomMessage>>(given), self.people[p].refuses);
                self.answer(p, asked, self.people[p].judges.then(|| messages.iter().map(|it| !refuses(it)).collect::<Vec<_>>()));
            }
            "room_pass" => {
                let passed = (next(given), next(given));
                self.people[p].passed.push(passed);
            }
            "room_kept" => {
                let (mark, all) = (next::<i64>(given) as usize, next::<bool>(given));
                self.people[p].kept_to = if all { mark } else { self.people[p].kept_to };
            }
            "room_done" => {
                let (task, went) = (next(given), next(given));
                self.people[p].done.insert(task, went);
            }
            name => panic!("{name} is asked"),
        }
    }
    fn answer(&mut self, p: usize, asked: &Asked, said: Option<impl Put>) {
        let mut out = Out::default();
        let said = said.map(|it| it.put(&mut out)).map(|()| out.0);
        self.turn(p, |core, _| _said(core, asked.ticket, said.as_deref()));
    }

    /// Hands something to everyone who is there, or to one of them.
    fn hand_over(&mut self, but: usize, to: Option<&str>, sent: &Sent) {
        for p in self.there.clone().into_iter().filter(|p| *p != but) {
            if to.is_none_or(|to| to == self.people[p].id) {
                self.hear(p, std::slice::from_ref(sent));
            }
        }
    }
    fn hear(&mut self, p: usize, all: &[Sent]) {
        // The app has found the proof of a page's word that its writer is in the circle to be one.
        let one = |it: &'_ Sent| it.said.contains(r#""im":"#);
        let packets =
            all.iter().map(|it| RoomPacket { from: &it.from, said: &it.said, key: it.key, reaction: it.reaction, member: one(it) }).collect();
        self.turn(p, |core, room| room_heard(core, room, packets));
    }
    fn tell_others(&mut self, but: usize, what: impl Fn(&mut Core, u32)) {
        self.there.clone().into_iter().filter(|p| *p != but).for_each(|p| self.turn(p, &what));
    }
    fn leaves(&mut self, p: usize) {
        let id = self.people[p].id.clone();
        if self.there.remove(&p) && !self.there.iter().any(|it| self.people[*it].id == id) {
            self.tell_others(p, |core, room| room_went(core, room, &id));
        }
    }
    /// Their line is gone, and comes back.
    fn drops(&mut self, p: usize) {
        self.people[p].online = false;
        self.leaves(p);
        self.turn(p, room_dropped);
        self.settle();
    }
    fn is_back(&mut self, p: usize) {
        self.people[p].online = true;
        self.close(p);
        self.open(p);
    }

    /// Says something in the room as `from`, whatever their app would.
    fn forge(&mut self, from: usize, said: &str, key: RoomKey) {
        let sent = Sent { from: self.people[from].id.clone(), said: said.into(), key, reaction: false };
        self.kept.push(sent.clone());
        self.hand_over(from, None, &sent);
        self.settle();
    }

    fn new_id(&mut self) -> String {
        self.ids += 1;
        format!("{:08x}{:08x}", self.ids, 0)
    }
    /// Says a message, with what `more` it has; its id.
    fn says(&mut self, p: usize, words: &str, more: &str) -> Option<String> {
        let id = self.new_id();
        let draft = json!({"id": id.as_str(), "x": words}).to_string().replacen('}', &format!("{more}}}"), 1);
        self.turn(p, |core, room| room_say(core, room, &draft)).then_some(id)
    }
    fn say(&mut self, p: usize, words: &str) -> String {
        let id = self.says(p, words, "").expect("they may write");
        self.settle();
        id
    }
    /// The words in the chat, the oldest first; those that wait for a moderator in brackets.
    fn words(&self, p: usize) -> Vec<String> {
        let mut all: Vec<_> = self.people[p].screen.messages.values().collect();
        all.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
        all.into_iter().map(|it| if it.held { format!("({})", it.text) } else { it.text.clone() }).collect()
    }
    fn state(&self, p: usize) -> &RoomState {
        self.people[p].screen.state.as_ref().unwrap()
    }
    fn person(&self, p: usize, other: usize) -> &RoomPerson {
        &self.people[p].screen.people[&self.people[other].id]
    }
    /// How much of what they said has not gone yet.
    fn unsent(&self, p: usize) -> usize {
        let books = self.people[p].device.core.rooms.shelves.as_ref().unwrap().read(ROOM);
        books.all(Book::Signing).count() + books.all(Book::Unsent).count()
    }
    fn roster(&self, p: usize) -> Roster {
        Roster::read(&Json::read(&self.people[p].screen.roles.as_ref().unwrap().roster).unwrap()).unwrap()
    }
    fn is_role(&self, p: usize, other: usize) -> String {
        self.roster(p).role_of(&self.people[other].id).id.clone()
    }
    fn reactions(&self, p: usize, message: &str) -> Vec<(String, bool, usize)> {
        let said = self.people[p].screen.said.get(message);
        said.into_iter().flat_map(|it| &it.reactions).map(|it| (it.emoji.clone(), it.mine, it.who.len())).collect()
    }
}

#[test]
fn what_one_says_everyone_has_with_its_seal_and_after_a_restart() {
    let mut world = World::new(3);
    world.open_all();
    let first = world.say(0, "hello");
    world.say(1, "hello to you");
    for p in 0..3 {
        assert_eq!(world.words(p), ["hello", "hello to you"]);
    }
    let kept: Vec<_> = world.kept.iter().map(|it| Json::read(&it.said).unwrap()).filter(|it| it.get("t").unwrap().str() == Some("msg")).collect();
    assert!(kept.len() == 2 && kept.iter().all(|it| it.get("sl").is_some()));
    assert_eq!(world.unsent(0), 0);
    world.restart(2);
    assert_eq!(world.words(2), ["hello", "hello to you"]);
    assert_eq!(world.people[2].screen.messages[&first].from, world.people[0].id);
}

#[test]
fn words_of_one_moment_stand_in_the_order_they_were_said() {
    let mut world = World::new(2);
    world.open_all();
    for it in ["one", "two", "three"] {
        world.say(0, it);
    }
    assert_eq!(world.words(1), ["one", "two", "three"]);
    // Nobody's words follow those of whoever has a clock that is ahead.
    let ahead = json!({"t": "msg", "id": "0123456789abcdef", "x": "of tomorrow", "n": "P1", "at": world.now + 60_000});
    world.forge(1, &ahead.to_string(), RoomKey::Space);
    world.now += 10;
    world.say(0, "four");
    assert_eq!(world.words(0), ["one", "two", "three", "four", "of tomorrow"]);
}

#[test]
fn a_message_is_changed_and_taken_away_by_who_may() {
    let mut world = World::new(3);
    world.open_all();
    let id = world.say(1, "one");
    let edit = |world: &mut World, p, id: &str, words: &str| {
        let went = world.turn(p, |core, room| room_edit(core, room, id, words, "[]"));
        world.settle();
        went
    };
    assert!(edit(&mut world, 1, &id, "two"));
    // The clock has not moved on, and the last edit still is the last.
    assert!(edit(&mut world, 1, &id, "three") && !edit(&mut world, 1, &id, "three"));
    assert!(!edit(&mut world, 2, &id, "mine") && !edit(&mut world, 0, &id, "mine"));
    world.people.iter().for_each(|it| assert_eq!(it.screen.messages[&id].text, "three"));
    assert!(world.people[2].screen.messages[&id].edited > Some(START));

    let delete = |world: &mut World, p, id: &str| {
        let went = world.turn(p, |core, room| room_delete(core, room, id));
        world.settle();
        went
    };
    assert!(!delete(&mut world, 2, &id));
    assert!(delete(&mut world, 1, &id));
    let other = world.say(2, "of another");
    assert!(delete(&mut world, 0, &other) && !delete(&mut world, 0, &other));
    (0..3).for_each(|p| assert_eq!(world.words(p), [""; 0]));

    // Whoever may not says it all the same, and nobody hears.
    let id = world.say(1, "stays");
    let by_name = |text: String| text.replace("ID", &id);
    world.forge(2, &by_name(r#"{"t":"edit","id":"ID","x":"mine","ed":9999999999999}"#.into()), RoomKey::Space);
    world.forge(2, &by_name(r#"{"t":"del","id":"ID"}"#.into()), RoomKey::Space);
    (0..3).for_each(|p| assert_eq!(world.words(p), ["stays"]));
}

#[test]
fn what_comes_before_its_message_waits_for_it() {
    let mut world = World::new(3);
    world.open_all();
    let (a, b) = (world.say(1, "one"), world.say(1, "two"));
    world.turn(1, |core, room| room_edit(core, room, &a, "one again", "[]"));
    world.turn(0, |core, room| room_delete(core, room, &b));
    world.turn(2, |core, room| room_react(core, room, &a, "👍"));
    world.settle();
    // The relay hands it over the other way round.
    world.kept.reverse();
    let late = world.join(3, "Late");
    world.open(late);
    world.wait(5000);
    assert_eq!((world.words(late), world.reactions(late, &a).len()), (vec!["one again".into()], 1));
}

#[test]
fn emoji_and_votes_count_once_for_each_person() {
    let mut world = World::new(3);
    let other_device = world.join(1, "P1");
    world.open_all();
    let id = world.say(0, "hello");
    for p in [0, 1, 2, other_device] {
        assert!(world.turn(p, |core, room| room_react(core, room, &id, "👍")));
        world.settle();
    }
    // The second device of one took it off again.
    assert_eq!(world.reactions(0, &id), [("👍".into(), true, 2)]);
    assert_eq!(world.reactions(1, &id), [("👍".into(), false, 2)]);

    let poll = world.says(0, "When?", r#","w":"When?","pl":{"o":["now","later"]}"#).unwrap();
    world.settle();
    for (p, choice) in [(0, 0), (1, 0), (2, 1), (other_device, 1)] {
        world.now += 1;
        assert!(world.turn(p, |core, room| room_vote(core, room, &poll, vec![choice])));
        world.settle();
    }
    for p in 0..4 {
        let it = &world.people[p];
        let asked = it.screen.messages[&poll].poll.clone().unwrap();
        let tally = poll_tally(asked, it.screen.said[&poll].votes.clone(), &it.id, &world.state(p).person);
        let ids = |of: usize| world.people[of].id.clone();
        assert_eq!((tally.voters, tally.answers[0].people.clone()), (3, vec![ids(0)]), "{p}");
        assert_eq!(tally.answers[1].people.len(), 2);
        assert_eq!(tally.mine, [i64::from(p != 0)]);
    }
}

#[test]
fn nobody_speaks_for_somebody_else() {
    let mut world = World::new(4);
    world.open_all();
    let ids = world.ids();
    let id = world.say(0, "hello");
    let poll = world.says(0, "?", r#","w":"?","pl":{"o":["a","b"]}"#).unwrap();
    world.settle();
    world.turn(1, |core, room| (room_react(core, room, &id, "🔥"), room_vote(core, room, &poll, vec![0])));
    world.settle();
    let (at, victim) = (world.now + 5, &*ids[1]);
    // A seal of theirs, on something else that they said.
    let seal = world.log.iter().find(|it| it.0 == 1 && it.2.said.contains(r#""t":"react""#)).unwrap();
    let seal = Json::read(&seal.2.said).unwrap().get("sl").unwrap().str().unwrap().to_owned();
    for seal in [None, Some(&*seal)] {
        let of = |what: &str| seal.map_or_else(String::new, |it| format!(r#","{what}":"{it}""#));
        let beside = |key: &str, on: &str, word: &str| {
            seal.map_or_else(String::new, |it| format!(r#","{key}":{{"{on}":{{"{victim}":{}}}}}"#, word.replace("SEAL", it)))
        };
        let all = [
            format!(r#"{{"t":"votes","v":{{"{poll}":{{"{victim}":[[1],{at}]}}}}{}}}"#, beside("vs", &poll, r#""SEAL""#)),
            format!(
                r#"{{"t":"reacts","r":{{"{id}":{{"{victim}":{{"👍":[1,{at}],"🔥":[0,{at}]}}}}}}{}}}"#,
                beside("rs", &id, r#"{"👍":"SEAL","🔥":"SEAL"}"#)
            ),
            format!(r#"{{"t":"hist","m":[{{"id":"made up","x":"by them","at":{at},"f":"{victim}"{}}}]}}"#, of("sl")),
            format!(r#"{{"t":"hist","m":[{{"id":"{id}","x":"changed","at":{START},"ed":{at},"f":"{}"{}}}]}}"#, ids[0], of("se")),
            format!(r#"{{"t":"dels","d":[{{"id":"{id}","by":"{}"{}}}]}}"#, ids[0], of("sl")),
        ];
        all.iter().for_each(|it| world.forge(3, it, RoomKey::Space));
    }
    // Nor are somebody's own words heard under a seal that is not on them.
    world.forge(1, &format!(r#"{{"t":"msg","id":"made up","x":"by them","at":{at},"sl":"{seal}"}}"#), RoomKey::Space);
    world.forge(0, &format!(r#"{{"t":"del","id":"{id}","sl":"{seal}"}}"#), RoomKey::Space);
    for p in 0..4 {
        let it = &world.people[p].screen;
        assert!(it.messages.len() == 2 && it.messages[&id].text == "hello", "{p}");
        assert_eq!(it.said[&id].reactions.iter().map(|it| &*it.emoji).collect::<Vec<_>>(), ["🔥"]);
        assert_eq!(it.said[&poll].votes[0].choices, [0]);
    }
}

#[test]
fn what_is_said_while_away_goes_once_the_relay_is_back() {
    let mut world = World::new(2);
    world.open_all();
    world.drops(0);
    assert!(world.state(0).dropped && !world.state(0).reached);
    world.say(0, "one");
    let id = world.say(0, "two");
    world.turn(0, |core, room| room_react(core, room, &id, "👍"));
    world.settle();
    assert_eq!((world.words(0).len(), world.words(1).len(), world.unsent(0)), (2, 0, 3));
    // Nothing is lost where the app ends meanwhile.
    world.restart(0);
    assert_eq!(world.unsent(0), 3);
    world.is_back(0);
    assert_eq!((world.words(1), world.unsent(0)), (vec!["one".into(), "two".into()], 0));
    assert_eq!(world.reactions(1, &id).len(), 1);
}

#[test]
fn a_relay_that_takes_nothing_is_asked_again_later_and_later() {
    let mut world = World::new(2);
    world.open_all();
    // The line is there, but the relay takes nothing.
    world.people[0].online = false;
    world.say(0, "one");
    assert_eq!(world.unsent(0), 1);
    world.wait(6 * MINUTE);
    let wakes = world.people[0].device.wake.unwrap() - world.now;
    assert!((0..=2 * (RETRY_MOST)).contains(&wakes), "{wakes}");
    world.people[0].online = true;
    world.wait(2 * RETRY_MOST);
    assert_eq!((world.words(1).len(), world.unsent(0)), (1, 0));
}
const RETRY_MOST: i64 = 3000 << 6;

#[test]
fn without_the_key_nothing_goes_and_with_it_everything_does() {
    let mut world = World::new(2);
    world.people[0].locked = true;
    world.open_all();
    world.say(0, "one");
    assert!(world.state(0).waiting && world.unsent(0) == 1);
    assert!(!world.person(1, 0).heard);
    world.people[0].locked = false;
    world.turn(0, |core, room| room_locked(core, room, false));
    world.settle();
    assert!(!world.state(0).waiting && world.unsent(0) == 0);
    assert_eq!(world.words(1), ["one"]);
    assert_eq!(world.person(1, 0).name, "P0");
    // Another came meanwhile, and a message is all that waits for it.
    world.people[0].locked = true;
    world.say(0, "two");
    world.people[0].locked = false;
    world.turn(0, |core, room| room_locked(core, room, false));
    world.settle();
    assert_eq!(world.words(1), ["one", "two"]);
}

#[test]
fn a_signature_that_is_not_given_leaves_the_words_unsigned() {
    let mut world = World::new(3);
    world.people[0].signs = false;
    world.open_all();
    world.say(0, "one");
    assert_eq!(world.words(1), ["one"]);
    // Whoever comes later hears of it from its writer alone.
    world.kept.clear();
    world.close(0);
    let late = world.join(3, "Late");
    world.open(late);
    world.wait(5000);
    assert_eq!(world.words(late), [""; 0]);
    world.open(0);
    world.wait(100);
    world.close(late);
    world.open(late);
    world.wait(100);
    assert_eq!(world.words(late), if world.people[0].id < world.people[1].id.clone().min(world.people[2].id.clone()) { vec!["one"] } else { vec![] });
}

#[test]
fn a_message_handed_over_before_it_was_signed_gets_its_seal() {
    let mut world = World::new(2);
    world.open(0);
    world.says(0, "one", "").unwrap();
    // The other comes in while the first one is asked to sign, and is told what is there.
    let sign = world.people[0].device.asked.remove(0);
    world.open(1);
    assert_eq!(world.words(1), ["one"]);
    world.asked(0, &sign);
    world.settle();
    world.close(0);
    world.kept.clear();
    let late = world.join(2, "Late");
    world.open(late);
    world.wait(1000);
    assert_eq!(world.words(late), ["one"]);
}

#[test]
fn whoever_was_away_is_told_by_one_of_those_who_were_there() {
    let mut world = World::new(4);
    world.open_all();
    let had = world.say(1, "had by all");
    world.close(3);
    let ids: Vec<_> = (0..250).map(|i| world.say(i % 3, &format!("word {i}"))).collect();
    world.turn(1, |core, room| room_react(core, room, &ids[9], "🔥"));
    world.turn(0, |core, room| (room_delete(core, room, &ids[7]), room_delete(core, room, &had)));
    let poll = world.says(2, "?", r#","w":"?","pl":{"o":["a","b"]}"#).unwrap();
    world.settle();
    world.turn(2, |core, room| room_vote(core, room, &poll, vec![1]));
    world.does(0, |core, room, task| room_set_about(core, room, task, "what it is for"));
    // The relay lost all of it.
    world.kept.clear();
    world.open(3);
    world.wait(1000);
    assert_eq!(world.words(3), world.words(0));
    assert_eq!(world.words(3).len(), 250);
    assert_eq!(world.reactions(3, &ids[9]).len(), 1);
    assert_eq!(world.people[3].screen.said[&poll].votes.len(), 1);
    assert_eq!(world.state(3).about.as_deref(), Some("what it is for"));
    // What they had and was deleted since is gone here too, with the seal that shows it to others.
    let gone = world.people[3].device.core.rooms.shelves.as_ref().unwrap().read(ROOM).deletion(&had);
    assert!(gone.is_some_and(|it| it.seal.is_some()));
    // Only one of them was heard from, and it asked the app for what it knows besides.
    let answered: Vec<_> = (0..3).filter(|p| world.people[*p].passed.iter().any(|it| it.1.contains("sync?"))).collect();
    assert_eq!(answered.len(), 1);
    let lowest = (0..3).min_by_key(|p| &world.people[*p].id).unwrap();
    assert_eq!(answered, [lowest]);
}

#[test]
fn whoever_is_banned_and_stays_keeps_nobody_from_what_they_missed() {
    let mut world = World::new(6);
    let ids = world.ids();
    (0..5).for_each(|p| world.open(p));
    world.say(0, "said before");
    // Of those who are there, the lowest id is the one to answer.
    let banned = (1..5).min_by_key(|p| &ids[*p]).unwrap();
    assert!(world.does(0, |core, room, task| room_ban(core, room, task, &ids[banned], true)));
    world.close(0);
    for p in (1..5).filter(|p| *p != banned) {
        world.is_back(p);
    }
    world.kept.clear();
    world.open(5);
    world.wait(1000);
    assert_eq!(world.words(5), ["said before"]);
}

#[test]
fn the_relays_mark_is_kept_once_all_up_to_it_was_judged() {
    let mut world = World::new(2);
    world.people[1].facts.paid = true;
    world.restart(1);
    world.open(0);
    world.say(0, "one");
    let asked =
        |world: &mut World, p: usize| -> Vec<&str> { world.people[p].device.asked.iter().map(|it| QUESTIONS[it.question as usize].name).collect() };
    world.turn(1, room_open);
    // It is let in, and handed what there is.
    let join = world.people[1].device.asked.pop().unwrap();
    assert!(world.people[1].device.asked.is_empty());
    world.asked(1, &join);
    let after = asked(&mut world, 1);
    assert!(after.contains(&"room_admits") && !after.contains(&"room_kept"), "{after:?}");
    assert_eq!(world.words(1), [""; 0]);
    world.settle();
    assert_eq!((world.words(1), world.people[1].kept_to), (vec!["one".into()], world.kept.len()));

    // So is an agent's message, and what it is changed to.
    let [agent, person] = [0, 1].map(|p| (id_of(&own_key(p)), hex(&public_key(&own_key(p)).unwrap())));
    let paper = json!({"aid": agent.0, "ak": agent.1, "an": "Agent", "pid": person.0, "pk": person.1, "pn": "P1", "all": true, "at": START, "s": "0".repeat(128)});
    let said = json!({"t": "msg", "id": "aa", "x": "by an agent", "at": world.now, "ag": json!({"d": paper})});
    world.forge(0, &said.to_string(), RoomKey::Space);
    world.close(1);
    world.forge(0, r#"{"t":"edit","id":"aa","x":"changed","ed":1890000000000}"#, RoomKey::Space);
    world.turn(1, room_open);
    let join = world.people[1].device.asked.pop().unwrap();
    world.asked(1, &join);
    let after = asked(&mut world, 1);
    assert!(after.contains(&"room_admits") && !after.contains(&"room_kept"), "{after:?}");
    world.settle();
    assert_eq!((world.words(1), world.people[1].kept_to), (vec!["one".into(), "changed".into()], world.kept.len()));
}

#[test]
fn what_the_app_could_not_judge_is_asked_of_the_relay_again() {
    let mut world = World::new(2);
    world.people[1].facts.paid = true;
    world.restart(1);
    world.open(0);
    world.say(0, "one");
    // Their app is put away while it is asked.
    world.people[1].judges = false;
    world.open(1);
    assert_eq!((world.words(1).len(), world.people[1].kept_to), (0, 0));
    world.people[1].judges = true;
    world.is_back(1);
    assert_eq!((world.words(1), world.people[1].kept_to), (vec!["one".into()], world.kept.len()));
    // The relay may say only later that this was all.
    let before = world.people[1].kept_to;
    world.people[1].judges = false;
    world.say(0, "two");
    world.turn(1, |core, room| room_caught_up(core, room, 99));
    world.settle();
    assert_eq!(world.people[1].kept_to, before);
}

#[test]
fn a_room_shows_what_comes_at_the_first_pause() {
    let mut world = World::new(2);
    world.open(0);
    world.say(0, "one");
    world.turn(1, room_open);
    assert!(world.state(1).receiving);
    world.settle();
    assert!(world.state(1).receiving);
    world.wait(2000);
    assert!(!world.state(1).receiving);
    // One that has something shows that at once.
    world.restart(1);
    world.turn(1, room_open);
    assert!(!world.state(1).receiving);
    // Asked for again, it says whether everything came.
    world.settle();
    assert!(!world.does_later(1, room_again));
    world.wait(2000);
    assert!(world.people[1].done.values().last().unwrap());
    // One that was seen to be empty is not waited for again.
    let mut world = World::new(1);
    world.open(0);
    assert!(world.state(0).receiving);
    world.wait(2000);
    world.turn(0, room_close);
    world.turn(0, room_open);
    assert!(!world.state(0).receiving);
}

impl World {
    /// The same of a turn that is not done by the time all are quiet: whether it was.
    fn does_later(&mut self, p: usize, what: impl FnOnce(&mut Core, u32, u32)) -> bool {
        self.people[p].tasks += 1;
        let task = self.people[p].tasks;
        self.turn(p, |core, room| what(core, room, task));
        self.settle();
        self.people[p].done.contains_key(&task)
    }
}

#[test]
fn roles_are_given_and_what_they_allow_holds_everywhere() {
    let mut world = World::new(4);
    world.open_all();
    let ids = world.ids();
    assert!(!world.does(1, |core, room, task| room_set_role(core, room, task, &ids[2], MODERATOR)));
    assert!(world.does(0, |core, room, task| room_set_role(core, room, task, &ids[1], ADMIN)));
    assert!(world.does(1, |core, room, task| room_set_role(core, room, task, &ids[2], MODERATOR)));
    // An admin makes no admin, and nobody acts on who is above them.
    assert!(!world.does(1, |core, room, task| room_set_role(core, room, task, &ids[2], ADMIN)));
    assert!(!world.does(1, |core, room, task| room_ban(core, room, task, &ids[0], true)));
    assert!(!world.does(0, |core, room, task| room_set_role(core, room, task, &ids[2], "no such role")));
    for p in 0..4 {
        assert_eq!([0, 1, 2, 3].map(|it| world.is_role(p, it)), [ADMIN, ADMIN, MODERATOR, MEMBER]);
        assert_eq!(world.state(p).manages, p < 2);
        assert_eq!((world.person(p, 3).removable, world.person(p, 3).deletable), (p < 3, true));
    }
    let id = world.say(3, "one");
    assert!(world.turn(2, |core, room| room_delete(core, room, &id)));
    world.settle();
    assert_eq!(world.words(0), [""; 0]);

    // A role of their own, that may only listen and comment.
    let quiet = a_role("quiet", "Quiet", 99, Some("#AABBCC"), &["comment", "uploadFiles"]);
    assert!(world.does(1, |core, room, task| room_save_role(core, room, task, &quiet)));
    let quiet = a_role("quiet", "Quiet", 29, Some("#aabbcc"), &["comment"]);
    assert_eq!(world.roster(3).role("quiet").map(Role::write), Json::read(&quiet));
    assert!(world.does(1, |core, room, task| room_set_role(core, room, task, &ids[3], "quiet")));
    assert_eq!((world.state(3).writes, world.state(3).comments, world.state(3).reacts), (false, true, true));
    assert_eq!(world.says(3, "no", ""), None);
    // Their app may let them: nobody hears it.
    world.forge(3, r#"{"t":"msg","id":"x","x":"no","at":1790000000000}"#, RoomKey::Space);
    let root = world.say(0, "root");
    assert!(world.says(3, "yes", &format!(r#","th":"{root}""#)).is_some());
    world.settle();
    assert_eq!(world.words(1), ["root", "yes"]);
    // It answers what its thread is of.
    assert_eq!(world.people[1].screen.messages.values().find_map(|it| it.reply.clone()).unwrap().text, "root");
    assert!(!world.does(1, |core, room, task| room_delete_role(core, room, task, MEMBER)));
    assert!(world.does(1, |core, room, task| room_delete_role(core, room, task, "quiet")));
    assert_eq!(world.is_role(3, 3), MEMBER);
}

#[test]
fn whoever_owned_the_space_by_an_earlier_key_makes_themself_an_admin() {
    let mut world = World::new(4);
    let (ids, owner, other) = (world.ids(), public_key(&own_key(0)).unwrap(), public_key(&own_key(3)).unwrap());
    world.people[1].former = Some(own_key(0));
    let grant = |world: &mut World, p: usize, key: &[u8]| world.does(p, |core, room, task| room_grant(core, room, task, key, &ids[p]));
    assert!(!grant(&mut world, 1, &owner), "not where nobody would hear of it");
    world.open_all();
    assert!(!grant(&mut world, 2, &owner), "nor without the key");
    // There is nothing to do with one that is not the owner's, or where they are an admin.
    assert!(grant(&mut world, 1, &other));
    assert_eq!(world.roster(3).version, 0);
    assert!(grant(&mut world, 1, &owner) && grant(&mut world, 1, &owner));
    assert_eq!(world.roster(3).version, 1);
    assert_eq!([1, 2].map(|it| world.is_role(3, it)), [ADMIN, MEMBER]);
}

#[test]
fn a_stage_has_everyone_listen_who_was_not_asked_to_speak() {
    let mut world = World::new(3);
    world.open_all();
    let id = world.people[1].id.clone();
    assert!(world.does(0, |core, room, task| room_set_stage(core, room, task, true)));
    assert!(!world.does(0, |core, room, task| room_set_stage(core, room, task, true)));
    assert!(world.does(0, |core, room, task| room_set_role(core, room, task, &id, MEMBER)));
    assert!(world.state(2).stage && world.person(2, 2).listens && !world.person(2, 1).listens);
    assert_eq!(world.is_role(2, 2), LISTENER);
    assert!(world.does(0, |core, room, task| room_set_stage(core, room, task, false)));
    assert!(!world.state(2).stage && world.person(1, 2).speaks);
}

#[test]
fn a_mute_holds_for_everyone_until_somebody_lifts_it() {
    let mut world = World::new(4);
    world.open_all();
    let ids = world.ids();
    world.does(0, |core, room, task| room_set_role(core, room, task, &ids[1], MODERATOR));
    // A moderator signs no roster: theirs is heard by those who are there, and by who comes later.
    assert!(world.does(1, |core, room, task| room_mute(core, room, task, &ids[2], true)));
    assert!(world.person(3, 2).muted && !world.person(3, 2).speaks);
    let late = world.join(4, "Late");
    world.open(late);
    assert!(world.person(late, 2).muted);
    // Nobody hears one who may not.
    let forged = json!({"t": "mute", "who": ids[1].as_str(), "on": true}).to_string();
    world.forge(3, &forged, RoomKey::Space);
    assert!(!world.person(2, 1).muted);
    // The owner's stands in the roster, and lifts the other.
    assert!(world.does(0, |core, room, task| room_mute(core, room, task, &ids[3], true)));
    assert!(world.does(0, |core, room, task| room_mute(core, room, task, &ids[2], false)));
    for p in 0..5 {
        assert_eq!((world.person(p, 2).muted, world.person(p, 3).muted), (false, true), "{p}");
    }
    assert!(world.does(0, |core, room, task| room_mute(core, room, task, &ids[3], false)));
    assert!(world.person(late, 3).speaks);
}

#[test]
fn whoever_is_put_out_is_out_and_who_is_banned_stays_out() {
    let mut world = World::new(3);
    // Nobody knows more of them than that they are there.
    world.people[2].who.username = None;
    world.open_all();
    let ids = world.ids();
    world.forge(1, &json!({"t": "kick", "to": ids[2].as_str()}).to_string(), RoomKey::Space);
    assert!(world.state(2).out.is_none() && world.person(0, 2).here);
    assert!(world.turn(0, |core, room| room_remove(core, room, &ids[2])));
    world.settle();
    assert_eq!((world.state(2).out, world.state(2).writes), (Some(RoomOut::Removed), false));
    world.close(2);
    assert!(!world.person(1, 2).here);
    world.open(2);
    assert_eq!(world.state(2).out, None);

    assert!(world.does(0, |core, room, task| room_ban(core, room, task, &ids[2], true)));
    assert_eq!(world.state(2).out, Some(RoomOut::Banned));
    world.restart(2);
    world.open(2);
    assert_eq!(world.state(2).out, Some(RoomOut::Banned));
    // Nothing they say is heard, whatever their app lets them.
    world.forge(2, r#"{"t":"msg","id":"x","x":"let me in","at":1790000000000}"#, RoomKey::Space);
    assert_eq!(world.words(0), [""; 0]);
    // Nor are they told anything, though they ask.
    world.say(1, "without them");
    let from = world.log.len();
    world.forge(2, r#"{"t":"sync?","since":0}"#, RoomKey::Space);
    world.forge(2, r#"{"t":"hi","n":"Still here","q":true}"#, RoomKey::Space);
    world.wait(1000);
    assert!(world.log[from..].iter().all(|it| it.0 == 2 || it.1.as_ref() != Some(&ids[2])));
    assert_eq!(world.person(0, 2).name, "");
    // Let in again while they are gone, they are a stranger.
    world.close(2);
    assert!(world.does(0, |core, room, task| room_ban(core, room, task, &ids[2], false)));
    world.open(2);
    assert!(world.state(2).out.is_none() && world.state(2).writes);
    // One who is away meanwhile finds it in the roster.
    world.drops(2);
    assert!(world.does(0, |core, room, task| room_ban(core, room, task, &ids[2], true)));
    world.is_back(2);
    assert_eq!(world.state(2).out, Some(RoomOut::Banned));
}

#[test]
fn of_two_rosters_at_once_every_device_ends_with_the_same() {
    for seen_first in [0, 1] {
        let mut world = World::new(6);
        world.open_all();
        let ids = world.ids();
        for it in [1, 2] {
            assert!(world.does(0, |core, room, task| room_set_role(core, room, task, &ids[it], ADMIN)));
        }
        world.now += 1000 * seen_first;
        // Both change it before either hears of the other.
        world.turn(1, |core, room| room_mute(core, room, 7, &ids[3], true));
        world.turn(2, |core, room| room_ban(core, room, 7, &ids[4], true));
        world.settle();
        assert_eq!((world.people[1].done[&7], world.people[2].done[&7]), (true, true));
        let has = |world: &World, p: usize| (world.person(p, 3).muted, world.roster(p).banned.contains(&ids[4]));
        let all: Vec<_> = (0..6).map(|p| has(&world, p)).collect();
        assert!(all.iter().all(|it| *it == all[0]) && all[0].0 != all[0].1, "{all:?}");
        // One who comes later has it too, whoever tells them.
        let late = world.join(6, "Late");
        world.open(late);
        world.wait(5000);
        assert_eq!(has(&world, late), all[0]);
        // The next is taken by all, and stands after a restart.
        world.does(0, |core, room, task| room_mute(core, room, task, &ids[3], !all[0].0));
        world.restart(5);
        (0..7).for_each(|p| assert_eq!(world.person(p, 3).muted, !all[0].0, "{p}"));
    }
}

#[test]
fn of_two_changes_by_one_person_at_once_both_are_made() {
    let mut world = World::new(3);
    world.open_all();
    let ids = world.ids();
    world.turn(0, |core, room| {
        room_mute(core, room, 1, &ids[1], true);
        room_mute(core, room, 2, &ids[2], true);
        ["one", "other"].iter().for_each(|it| room_set_about(core, room, 3, it));
        ["{}", RULES].iter().for_each(|it| room_set_automod(core, room, 4, it));
    });
    world.settle();
    assert_eq!(world.people[0].done, BTreeMap::from([1, 2, 3, 4].map(|it| (it, true))));
    let rules = Json::read(RULES).unwrap().get("b").cloned();
    for p in 0..3 {
        assert_eq!((world.person(p, 1).muted, world.person(p, 2).muted, world.state(p).about.as_deref()), (true, true, Some("other")), "{p}");
        assert_eq!(Json::read(&world.people[p].screen.roles.as_ref().unwrap().automod).unwrap().get("b").cloned(), rules, "{p}");
    }
}

#[test]
fn the_description_and_the_pin_are_of_who_may_and_come_with_the_roster_that_lets_them() {
    let mut world = World::new(4);
    world.open_all();
    let ids = world.ids();
    assert!(!world.does(1, |core, room, task| room_set_about(core, room, task, "mine")));
    world.does(0, |core, room, task| room_set_role(core, room, task, &ids[1], ADMIN));
    assert!(world.does(1, |core, room, task| room_set_about(core, room, task, &format!(" {} ", "long".repeat(100)))));
    let id = world.say(2, "look");
    assert!(world.does(1, |core, room, task| room_set_pin(core, room, task, &id)));
    assert_eq!((world.state(3).about.as_ref().unwrap().len(), world.state(3).pinned.as_ref()), (300, Some(&id)));

    // The relay hands the words over before the roster that makes their writer an admin.
    world.kept.reverse();
    let late = world.join(4, "Late");
    (0..4).for_each(|p| world.close(p));
    world.open(late);
    assert_eq!(world.state(late).pinned.as_ref(), Some(&id));
    // And once they are one no longer, theirs count no more.
    world.open_all();
    world.does(0, |core, room, task| room_set_role(core, room, task, &ids[1], MEMBER));
    (0..5).for_each(|p| assert_eq!((world.state(p).about.as_ref(), world.state(p).pinned.as_ref()), (None, None)));
    world.does(0, |core, room, task| room_set_role(core, room, task, &ids[1], ADMIN));
    (0..5).for_each(|p| assert_eq!(world.state(p).pinned.as_ref(), Some(&id)));
    world.restart(3);
    assert_eq!(world.state(3).pinned.as_ref(), Some(&id));
    assert!(world.does(0, |core, room, task| room_set_pin(core, room, task, "")));
    assert_eq!(world.state(2).pinned, None);
}

const RULES: &str = r#"{"l":"standard","b":["nougat"],"h":["marzipan"],"n":true,"ai":"off"}"#;

#[test]
fn what_is_against_the_rules_waits_for_a_moderator() {
    let mut world = World::new(4);
    world.open_all();
    let ids = world.ids();
    assert!(!world.does(1, |core, room, task| room_set_automod(core, room, task, RULES)));
    assert!(world.does(0, |core, room, task| room_set_automod(core, room, task, RULES)));
    world.does(0, |core, room, task| room_set_role(core, room, task, &ids[1], MODERATOR));
    let rules = world.people[2].screen.roles.as_ref().unwrap().automod.clone();
    assert_eq!(["nougat", "marzipan", "cake"].map(|it| room_verdict(it, &rules).action), [Action::Block, Action::Hold, Action::Allow]);
    assert_eq!([0, 1, 2].map(|p| world.state(p).moderates), [true, true, false]);

    // Whoever may let others' through writes what they like. What is refused is not said at all.
    world.say(1, "marzipan for all");
    assert_eq!(world.says(2, "nougat", ""), None);
    let id = world.say(2, "marzipan");
    assert_eq!(world.words(2), ["marzipan for all", "marzipan"]);
    assert!(world.people[2].screen.messages[&id].held_elsewhere);
    for p in [0, 1, 3] {
        assert_eq!(world.words(p), ["marzipan for all", "(marzipan)"]);
        assert_eq!((world.people[p].screen.messages[&id].reviewable, world.state(p).reviews), (p != 3, p != 3));
    }
    // It waits after a restart too, and the word that lets it through is anyone's who may.
    world.restart(1);
    world.open(1);
    assert!(!world.does(3, |core, room, task| room_approve(core, room, task, &id)));
    let (own, it) = (own_key(3), world.people[1].screen.messages[&id].clone());
    let mut approval = Approval::new(&id, 0, &it.text, &ids[3], &hex(&public_key(&own).unwrap()));
    approval.signature = hex(&sign(&own, approval.words_to_sign(ROOM).as_bytes()).unwrap());
    world.forge(3, &json!({"t": "amok", "a": approval.write()}).to_string(), RoomKey::Space);
    assert_eq!(world.words(1), ["marzipan for all", "(marzipan)"]);
    assert_eq!(world.people[1].device.core.rooms.shelves.as_ref().unwrap().read(ROOM).approvals(&id).len(), 0);
    assert!(world.does(1, |core, room, task| room_approve(core, room, task, &id)));
    (0..4).for_each(|p| assert_eq!(world.words(p), ["marzipan for all", "marzipan"]));
    assert!(!world.people[2].screen.messages[&id].held_elsewhere);

    // Other words are not what was let through.
    let other = world.say(2, "fine");
    let edit = |world: &mut World, id: &str, words: &str| {
        assert!(world.turn(2, |core, room| room_edit(core, room, id, words, "[]")));
        world.settle();
    };
    edit(&mut world, &id, "marzipan and more marzipan");
    edit(&mut world, &other, "marzipan");
    assert_eq!(world.words(3), ["marzipan for all", "(marzipan and more marzipan)", "(marzipan)"]);
    edit(&mut world, &other, "fine again");
    assert_eq!(world.words(3), ["marzipan for all", "(marzipan and more marzipan)", "fine again"]);
    // Taken away, it is gone everywhere.
    assert!(world.turn(1, |core, room| room_delete(core, room, &id)));
    world.settle();
    (0..4).for_each(|p| assert_eq!(world.words(p), ["marzipan for all", "fine again"]));

    // One who was away gets the moderators' words with the messages.
    let last = world.say(3, "marzipan at last");
    world.does(0, |core, room, task| room_approve(core, room, task, &last));
    world.kept.clear();
    let late = world.join(5, "Late");
    world.open(late);
    world.wait(5000);
    assert_eq!(world.words(late), ["marzipan for all", "fine again", "marzipan at last"]);
    // With other rules nothing waits.
    world.say(2, "marzipan once more");
    assert_eq!(world.words(late)[3], "(marzipan once more)");
    assert!(world.does(0, |core, room, task| room_set_automod(core, room, task, "{}")));
    assert_eq!(world.words(late)[3], "marzipan once more");
}

#[test]
fn a_name_that_is_unfit_has_another_in_its_place() {
    let mut world = World::new(2);
    world.does(0, |core, room, task| room_set_automod(core, room, task, RULES));
    world.open_all();
    let bad = world.join(2, "Nougat");
    world.open(bad);
    let id = world.say(bad, "hello");
    let start = &world.people[bad].id[..4].to_string();
    let instead = format!("Member {start}");
    assert_eq!((&world.person(1, bad).name, &world.people[1].screen.messages[&id].name), (&instead, &instead));
    // The app goes over to another language.
    world.turn(1, |core, _| rooms_names(core, vec![], vec![], "Mitglied {id}"));
    assert_eq!(world.person(1, bad).name, format!("Mitglied {start}"));
    assert_eq!(world.person(bad, bad).name, "");
    // What they make up of the message they answer is as unfit; what it truly said is not theirs.
    let first = world.say(0, "marzipan");
    let reply = |id: &str, words: &str| format!(r#","rp":{{"id":"{id}","f":"{}","n":"P0","x":"{words}"}}"#, world.people[0].id);
    let more = [reply(&first, "marzipan"), reply("not here", "marzipan")];
    let ids: Vec<_> = more.iter().map(|it| world.says(bad, "yes", it).unwrap()).collect();
    world.settle();
    let quotes: Vec<_> = ids.iter().map(|id| world.people[1].screen.messages[id].reply.clone().unwrap().text).collect();
    assert_eq!(quotes, ["marzipan", "…"]);
    // Whoever moderates is called what they like.
    let bad_id = world.people[bad].id.clone();
    assert!(world.does(0, |core, room, task| room_set_role(core, room, task, &bad_id, MODERATOR)));
    assert_eq!(world.person(1, bad).name, "Nougat");
}

#[test]
fn rules_that_come_before_the_roster_that_lets_their_signer_make_them_wait_for_it() {
    let mut world = World::new(3);
    world.open_all();
    let id = world.people[1].id.clone();
    world.does(0, |core, room, task| room_set_role(core, room, task, &id, ADMIN));
    assert!(world.does(1, |core, room, task| room_set_automod(core, room, task, RULES)));
    world.say(2, "marzipan");
    (0..3).for_each(|p| world.close(p));
    let rules = world.kept.iter().position(|it| it.said.contains("automod")).unwrap();
    world.kept[..=rules].reverse();
    let late = world.join(4, "Late");
    world.open(late);
    world.wait(5000);
    assert_eq!(world.words(late), ["(marzipan)"]);
    // Once they are an admin no longer, the rules are as they were before them.
    world.open(0);
    world.open(2);
    world.does(0, |core, room, task| room_set_role(core, room, task, &id, MEMBER));
    assert_eq!(world.words(late), ["marzipan"]);
    // Where the circle has rules they go before the space's.
    world.does(0, |core, room, task| room_set_role(core, room, task, &id, ADMIN));
    world.say(2, "marzipan again");
    world.turn(late, |core, room| tell(core, room, |it| it.automod = Some("{}".into())));
    assert_eq!(world.words(late), ["marzipan", "marzipan again"]);
}

/// Has the circles know something else of the space.
fn tell(core: &mut Core, room: u32, change: impl FnOnce(&mut RoomFacts)) {
    let mut it = facts();
    change(&mut it);
    room_facts(core, room, it);
}

#[test]
fn who_the_circle_lets_write_is_heard_and_nobody_else() {
    let mut world = World::new(3);
    world.open_all();
    let ids = world.ids();
    // Read-only, but for one.
    let only: RoomFacts = RoomFacts { open: false, but: vec![ids[0].clone()], ..facts() };
    for p in 0..3 {
        world.turn(p, |core, room| room_facts(core, room, only.clone()));
    }
    let id = world.say(0, "news");
    let poll = world.says(0, "?", r#","w":"?","pl":{"o":["a","b"]}"#).unwrap();
    world.settle();
    assert!(!world.turn(1, |core, room| room_vote(core, room, &poll, vec![0])));
    world.forge(1, &json!({"t": "vote", "p": &*poll, "c": vec![0_i64], "at": world.now}).to_string(), RoomKey::Space);
    assert!(!world.people[2].screen.said.contains_key(&poll));
    assert!(world.turn(0, |core, room| room_delete(core, room, &poll)));
    world.settle();
    assert_eq!((world.state(1).writes, world.state(1).comments, world.state(1).reacts), (false, false, true));
    assert_eq!(world.says(1, "mine", ""), None);
    world.forge(1, r#"{"t":"msg","id":"x","x":"mine","at":1790000000000}"#, RoomKey::Space);
    assert_eq!(world.words(2), ["news"]);
    assert!(world.turn(1, |core, room| room_react(core, room, &id, "👍")));
    world.settle();
    assert_eq!(world.reactions(2, &id).len(), 1);
    // A plugin's card may be by others, where the app says so.
    let card = r#"{"t":"msg","id":"y","x":"a card","at":1790000000000,"pn":{"p":"git","k":"push","d":{"a":"b"}}}"#;
    world.people[2].refuses = |_| true;
    world.forge(1, card, RoomKey::Space);
    assert_eq!((world.words(0).len(), world.words(2).len()), (2, 1));
    // It is the app's to judge too where they may write: the circle may have no agents there.
    world.forge(0, &card.replace("\"y\"", "\"z\""), RoomKey::Space);
    assert_eq!((world.words(1).len(), world.words(2).len()), (2, 1));

    // Whom the circle put out is not heard, on a list or by their id of now.
    world.turn(0, |core, room| tell(core, room, |it| it.removed = vec![ids[2].clone()]));
    world.turn(1, |core, room| tell(core, room, |it| it.removed = vec![ids[2].clone()]));
    world.turn(2, |core, room| room_facts(core, room, facts()));
    world.say(2, "hello?");
    assert!(!world.words(0).contains(&"hello?".to_owned()) && !world.words(1).contains(&"hello?".to_owned()));
}

#[test]
fn a_post_that_is_paid_for_stands_once_the_app_found_it_was() {
    let mut world = World::new(2);
    let paid = RoomFacts { paid: true, ..facts() };
    for p in 0..2 {
        world.people[p].facts = paid.clone();
        world.restart(p);
    }
    world.people[1].refuses = |it| it.paid.is_none();
    world.open_all();
    assert_eq!(world.says(0, "one", ""), None);
    world.turn(0, |core, room| room_facts(core, room, RoomFacts { can_pay: true, ..paid }));
    // Before it is paid for, it is asked whether it would be said.
    let goes = |world: &mut World, draft: &str| world.turn(0, |core, room| room_may_say(core, room, draft));
    assert_eq!([r#"{"x":"one"}"#, r#"{"x":" "}"#].map(|it| goes(&mut world, it)), [true, false]);
    assert_eq!(world.words(0), [""; 0]);
    world.says(0, "one", "").unwrap();
    world.says(0, "two", r#","pr":{"i":"a receipt"}"#).unwrap();
    world.settle();
    assert_eq!(world.words(1), ["two"]);
}

impl World {
    /// Has the space be another, for everyone, whose apps are started again.
    fn becomes(&mut self, space: impl Fn(&mut RoomSpace), facts: impl Fn(usize, &mut RoomFacts)) {
        for p in 0..self.people.len() {
            space(&mut self.people[p].space);
            facts(p, &mut self.people[p].facts);
            self.restart(p);
        }
    }
    /// Has the space be something else while everyone is there.
    fn is(&mut self, change: impl Fn(&mut RoomSpace)) {
        for p in 0..self.people.len() {
            change(&mut self.people[p].space);
            let space = self.people[p].space.clone();
            self.turn(p, |core, room| room_space(core, room, space));
        }
        self.settle();
    }
    /// The key the last packet of a kind went under, and what was in it.
    fn last(&self, kind: &str) -> (RoomKey, Json) {
        let of_kind = |it: &Sent| Json::read(&it.said).filter(|it| it.get("t").and_then(Json::str) == Some(kind));
        self.log.iter().rev().find_map(|it| Some((it.2.key, of_kind(&it.2)?))).unwrap()
    }
    /// Says a message there as the SDK does, with its seal.
    fn page_signs(&mut self, who: usize, id: &str, words: &str, more: &str) {
        let own = own_key(who);
        let said = json!({"t": "msg", "id": id, "x": words, "at": self.now}).to_string().replace('}', &format!("{more}}}"));
        let fields = seals::sdk_fields(Json::read(&said).unwrap().map().unwrap(), &public_key(&own).unwrap());
        let signature = sign(&own, &seals::sdk_words(ROOM, "msg", &fields)).unwrap();
        self.page_says(who, &Json::Map(seals::sdk_packet("msg", fields, &signature)).to_string());
    }
    /// Says something as a visitor of a website: as somebody who is not among the people.
    fn page_says(&mut self, who: usize, said: &str) {
        let sent = Sent { from: id_of(&own_key(who)), said: said.into(), key: RoomKey::Page, reaction: false };
        self.kept.push(sent.clone());
        self.hand_over(usize::MAX, None, &sent);
        self.settle();
    }
    fn ids(&self) -> Vec<String> {
        self.people.iter().map(|it| it.id.clone()).collect()
    }
}

#[test]
fn a_space_open_to_websites_tells_pages_what_is_said_for_them_and_nothing_else() {
    let mut world = World::new(4);
    let ids = world.ids();
    world.open_all();
    let old = world.say(1, "from before");
    let circle = |p: usize, facts: &mut RoomFacts| {
        (facts.admins, facts.moderators) = (vec![ids[1].clone(), ids[0].clone()], vec![ids[2].clone()]);
        facts.automod = Some(RULES.into());
        facts.changed_by = if p < 4 { ids[0].clone() } else { String::new() };
    };
    world.becomes(|it| it.web = RoomWeb::Open, circle);
    world.open_all();
    // What is from before stays the circle's, and what is said on it.
    assert!(world.people[2].screen.messages[&old].inside);
    assert!(world.turn(1, |core, room| room_react(core, room, &old, "👍")));
    world.settle();
    assert_eq!(world.last("react").0, RoomKey::Inside);
    world.turn(1, |core, room| room_who(core, room, RoomWho { status: "busy".into(), ..who("P1") }));
    let id = world.say(1, "for all to read");
    assert_eq!(world.last("msg").0, RoomKey::Page);
    // Who writes there is named to pages, by nothing but their name. The circle knows more of them all the same.
    assert_eq!((world.person(3, 1).username.as_deref(), &*world.person(3, 1).status), (Some("p1"), "busy"));
    let hi = world.log.iter().rev().find(|it| it.2.key == RoomKey::Page && it.2.said.contains(r#""t":"hi""#)).unwrap();
    assert_eq!((Json::read(&hi.2.said).unwrap().get("n").unwrap().str(), hi.2.said.contains("p1")), (Some("P1"), false));
    let first = world.new_id();
    world.turn(1, |core, room| (room_keep_inside(core, room, &first), room_say(core, room, &format!(r#"{{"id":"{first}","x":"to us"}}"#))));
    world.settle();
    let (key, _) = world.last("msg");
    assert!(key == RoomKey::Inside && world.people[3].screen.messages[&first].inside && !world.people[3].screen.messages[&id].inside);
    // Pages go by what the owner signs of the circle, and by its rules.
    let web = |world: &World, p: usize| world.people[p].device.core.rooms.all[&world.people[p].room].web.clone().unwrap();
    for p in 0..4 {
        assert_eq!((web(&world, p).assigned.len(), web(&world, p).manages(&ids[1])), (3, true));
    }
    assert!(world.last("automod").1.to_string().contains("nougat"));
    assert_eq!((world.last("roster").0, world.last("automod").0), (RoomKey::Page, RoomKey::Page));
    // An admin puts somebody out: pages hear it from them.
    for p in 0..4 {
        let mut it = world.people[p].facts.clone();
        (it.removed, it.changed_by) = (vec![ids[3].clone()], ids[1].clone());
        world.people[p].facts = it.clone();
        world.turn(p, |core, room| room_facts(core, room, it));
    }
    world.settle();
    let said = |world: &World| world.log.iter().filter(|it| it.2.said.contains(r#""t":"roster""#)).count();
    assert!(web(&world, 2).banned.contains(&ids[3]) && [ids[0].clone(), ids[1].clone()].contains(&web(&world, 2).by));
    // It is said again every so often, for the relay forgets.
    let had = said(&world);
    world.wait(21 * DAY);
    world.close(0);
    world.open(0);
    assert_eq!(said(&world), had + 1);
}

#[test]
fn visitor_greetings_wait_from_the_last_reply() {
    // 0.16.6 HangoutRoom._greet with hello requests at 0, 6 and 11 seconds.
    let mut world = World::new(1);
    world.becomes(|it| it.web = RoomWeb::Open, |_, _| {});
    world.open_all();
    world.say(0, "hello");
    let visitor = id_of(&own_key(50));
    let count = |world: &World| {
        world.log.iter().filter(|it| it.1.as_ref() == Some(&visitor) && it.2.key == RoomKey::Page && it.2.said.contains(r#""t":"hi""#)).count()
    };
    for (delay, expected) in [(0, 1), (6000, 1), (5000, 2)] {
        world.wait(delay);
        world.page_says(50, r#"{"t":"hi","n":"Visitor","q":true}"#);
        assert_eq!(count(&world), expected);
    }
}

#[test]
fn visitor_greetings_follow_current_posts() {
    // 0.16.6 _spokeOnWeb considers only posts still shown.
    let mut world = World::new(1);
    world.becomes(|it| it.web = RoomWeb::Open, |_, _| {});
    world.open_all();
    let first = world.say(0, "first");
    let second = world.say(0, "second");
    for (post, visitor, expected) in [(first, 50, true), (second, 51, false)] {
        assert!(world.turn(0, |core, room| room_delete(core, room, &post)));
        world.settle();
        let id = id_of(&own_key(visitor));
        world.page_says(visitor, r#"{"t":"hi","n":"Visitor","q":true}"#);
        let greeted = world.log.iter().any(|it| it.1.as_ref() == Some(&id) && it.2.key == RoomKey::Page && it.2.said.contains(r#""t":"hi""#));
        assert_eq!(greeted, expected);
    }
}

#[test]
fn visitor_greetings_resume_with_the_first_post_after_restart() {
    let mut world = World::new(1);
    world.becomes(|it| it.web = RoomWeb::Open, |_, _| {});
    world.open_all();
    world.say(0, "before");
    world.restart(0);
    world.open_all();
    let from = world.log.len();
    world.say(0, "after");
    world.say(0, "another");
    let greetings = world.log[from..].iter().filter(|it| it.1.is_none() && it.2.key == RoomKey::Page && it.2.said.contains(r#""t":"hi""#));
    assert_eq!(greetings.count(), 1);
}

#[test]
fn a_page_is_heard_for_what_a_page_may_say() {
    let mut world = World::new(3);
    let ids = world.ids();
    world.becomes(|it| it.web = RoomWeb::Open, |_, facts| facts.admins = vec![ids[0].clone()]);
    world.open_all();
    let inside = world.new_id();
    world.turn(1, |core, room| (room_keep_inside(core, room, &inside), room_say(core, room, &format!(r#"{{"id":"{inside}","x":"to us"}}"#))));
    world.settle();
    let page = id_of(&own_key(50));
    world.turn(0, |core, room| room_came(core, room, &page));
    world.page_says(50, r#"{"t":"hi","n":"A visitor","u":"p1","c":true}"#);
    let visitor = world.people[0].screen.people[&page].clone();
    assert_eq!((&*visitor.name, visitor.username, visitor.in_call), ("A visitor", None, false));
    world.page_signs(50, "aaaaaaaaaaaaaaaa", "hello from a page", "");
    let shown = world.people[2].screen.messages["aaaaaaaaaaaaaaaa"].clone();
    assert_eq!((shown.member, shown.inside, &*shown.text), (false, false, "hello from a page"));
    world.page_signs(50, "bbbbbbbbbbbbbbbb", "with a proof", r#","im":{"a":1}"#);
    assert!(world.people[2].screen.messages["bbbbbbbbbbbbbbbb"].member);
    // What only the circle does is not done by the word of a page, though it says it is the owner's.
    world.page_says(50, r#"{"t":"msg","id":"cccccccccccccccc","x":"x","at":1790000000002,"st":"stars-wave"}"#);
    for said in [json!({"t": "mute", "who": ids[2].as_str(), "on": true}), json!({"t": "kick", "to": ids[2].as_str()})] {
        world.page_says(0, &said.to_string());
    }
    assert!(!world.people[2].screen.messages.contains_key("cccccccccccccccc"));
    assert!(!world.person(1, 2).muted && world.state(2).out.is_none());
    // Nor is a word heard whose seal of the SDK's is none.
    world.page_says(50, r#"{"t":"msg","id":"dddddddddddddddd","x":"signed","at":1790000000003,"sg":"00","k":"00"}"#);
    assert!(!world.people[2].screen.messages.contains_key("dddddddddddddddd"));

    // It asks, and is told of nothing that is the circle's alone.
    let public = world.says(1, "for all to read", r#","im":{"a":1}"#).unwrap();
    world.settle();
    let from = world.log.len();
    world.page_says(50, r#"{"t":"sync?","since":0}"#);
    world.wait(1000);
    let told: Vec<_> = world.log[from..].iter().filter(|it| it.1.as_ref() == Some(&page)).collect();
    assert!(told.iter().any(|it| it.2.said.contains("for all to read")) && told.iter().all(|it| it.2.key == RoomKey::Page));
    assert!(told.iter().all(|it| !it.2.said.contains(&inside) && !it.2.said.contains("sync?")));
    // Whoever comes later of the circle is told which is which.
    world.kept.clear();
    let late = world.join(3, "Late");
    world.people[late].space.web = RoomWeb::Open;
    world.restart(late);
    world.open(late);
    world.wait(1000);
    let has = |id: &str| (world.people[late].screen.messages[id].inside, world.people[late].screen.messages[id].member);
    assert_eq!([has(&inside), has(&public)], [(true, true), (false, true)]);

    // Once it is shut no page is heard, and all is the circle's.
    world.is(|it| it.web = RoomWeb::Shut);
    world.page_says(50, r#"{"t":"msg","id":"eeeeeeeeeeeeeeee","x":"still here?","at":1790000000009}"#);
    world.say(1, "among us again");
    assert!(world.last("msg").0 == RoomKey::Inside && !world.words(0).contains(&"still here?".to_owned()));
}

#[test]
fn circles_of_a_blend_moderate_their_own_and_the_hosts_everyone() {
    let mut world = World::new(5);
    let ids = world.ids();
    let tag = |id: &str| RoomCircle { id: id.into(), moderators: Vec::new() };
    let circles = vec![
        RoomCircle { moderators: vec![ids[0].clone(), ids[1].clone()], ..tag("host") },
        RoomCircle { moderators: vec![ids[2].clone()], ..tag("guest") },
    ];
    world.becomes(
        |it| it.blend = true,
        |p, facts| {
            (facts.circles, facts.host) = (circles.clone(), ids[0].clone());
            let id = if p < 2 { "host" } else { "guest" };
            facts.tag = Some(shown::RoomTag { id: id.into(), name: id.to_uppercase(), hue: "blue".into() });
        },
    );
    world.open_all();
    let (host, guest) = (world.say(1, "from the host"), world.say(3, "from the guest"));
    assert_eq!(world.people[4].screen.messages[&guest].circle.as_ref().unwrap().name, "GUEST");
    assert_eq!(world.person(4, 1).circle.as_ref().unwrap().id, "host");
    let may =
        |world: &World, by: usize, who: usize| (world.person(by, who).removable, world.person(by, who).mutable, world.person(by, who).deletable);
    assert_eq!(
        [may(&world, 1, 3), may(&world, 2, 3), may(&world, 2, 1), may(&world, 3, 4), may(&world, 1, 0)].map(|it| it.0),
        [true, true, false, false, false]
    );
    assert!(!world.turn(2, |core, room| room_delete(core, room, &host)));
    assert!(world.turn(2, |core, room| room_delete(core, room, &guest)));
    assert!(world.turn(1, |core, room| room_remove(core, room, &ids[4])));
    world.settle();
    assert_eq!((world.words(0), world.state(4).out), (vec!["from the host".into()], Some(RoomOut::Removed)));
    // A blend's circles speak of it under its own key, and of nothing else.
    world.turn(0, |core, room| room_tell(core, room, r#"{"t":"blend-hi","a":1}"#, false));
    world.settle();
    assert_eq!(world.last("blend-hi").0, RoomKey::Seed);
    assert!(world.people[1].passed.iter().any(|it| it.1.contains("blend-hi")));
    world.forge(1, r#"{"t":"msg","id":"x","x":"under the wrong key","at":1790000000000}"#, RoomKey::Seed);
    assert_eq!(world.words(0), ["from the host"]);
    // A circle that was taken out hears and says nothing any more.
    let mut facts = world.people[3].facts.clone();
    facts.out_of_blend = true;
    world.turn(3, |core, room| room_facts(core, room, facts));
    assert!(!world.state(3).writes && world.says(3, "still here", "").is_none());
    // It asks to come in again all the same, and what it had to say before goes once it is in.
    for (said, keep) in [(r#"{"t":"blend?","n":3}"#, true), (r#"{"t":"blend-hi","n":3}"#, false)] {
        world.turn(3, |core, room| room_tell(core, room, said, keep));
        world.settle();
        let (key, said) = world.last(["blend-hi", "blend?"][usize::from(keep)]);
        assert_eq!((key, said.get("n").unwrap().int()), (RoomKey::Seed, Some(3)));
    }
    let facts = world.people[3].facts.clone();
    world.drops(3);
    world.turn(3, |core, room| room_facts(core, room, facts.clone()));
    world.say(3, "from before");
    world.turn(3, |core, room| room_facts(core, room, RoomFacts { out_of_blend: true, ..facts.clone() }));
    world.is_back(3);
    assert_eq!(world.unsent(3), 1);
    world.turn(3, |core, room| room_facts(core, room, facts.clone()));
    world.settle();
    assert_eq!((world.unsent(3), world.words(0)), (0, vec!["from the host".into(), "from before".into()]));
    // They write from another circle now, though they did not say so before.
    let said = json!({"t": "msg", "id": "x", "x": "from another", "at": world.now, "cb": json!({"i": "host", "n": "HOST", "h": "blue"})});
    world.forge(3, &said.to_string(), RoomKey::Space);
    assert_eq!(world.person(0, 3).circle.as_ref().unwrap().id, "host");
}

#[test]
fn the_blend_key_that_comes_late_has_what_was_said_said_again() {
    let mut world = World::new(2);
    world.open_all();
    world.say(0, "one");
    world.say(1, "two");
    world.kept.clear();
    assert!(world.turn(0, room_say_again));
    world.settle();
    assert_eq!(world.kept.len(), 1);
    assert_eq!(world.words(1), ["one", "two"]);
    world.close(0);
    assert!(!world.turn(0, room_say_again));
}

#[test]
fn an_answer_goes_a_packet_a_turn_and_the_rest_before_they_leave() {
    let mut world = World::new(1);
    world.open(0);
    let words = "many words ".repeat(90);
    (0..300).for_each(|i| drop(world.say(0, &format!("{i} {words}"))));
    world.kept.clear();
    world.join(1, "Late");
    let from = world.log.len();
    let told = |world: &World| world.log[from..].iter().filter(|it| it.0 == 0 && it.1.is_some() && it.2.said.contains(r#""t":"hist""#)).count();
    world.open(1);
    let at_once = told(&world);
    assert!((1..=2).contains(&at_once), "{at_once}");
    world.wait(1);
    assert_eq!(told(&world), at_once + 1);
    world.close(0);
    let all = told(&world);
    assert!(all > 8);
    world.wait(5000);
    assert_eq!((world.words(1).len(), told(&world)), (300, all));
    let most = world.log[from..].iter().map(|it| it.2.said.len()).max().unwrap();
    assert!(most <= crate::spaces::message::WIRE_MOST + 1024, "{most}");
}

#[test]
fn an_answer_says_what_is_so_as_it_goes_and_nothing_to_whom_is_put_out() {
    let mut world = World::new(1);
    world.open(0);
    let words = "many words ".repeat(90);
    let ids: Vec<_> = (0..300).map(|i| world.say(0, &format!("{i} {words}"))).collect();
    world.kept.clear();
    world.join(1, "Late");
    let told = |world: &World, p: usize, id: &str| {
        let to = Some(&world.people[p].id);
        world
            .log
            .iter()
            .filter(|it| it.1.as_ref() == to && it.2.said.contains(r#""t":"hist""#) && it.2.said.contains(id))
            .map(|it| it.2.said.clone())
            .next()
    };
    world.open(1);
    let [.., changed, gone] = &ids[..] else { unreachable!() };
    assert!(told(&world, 1, &ids[0]).is_some() && told(&world, 1, gone).is_none());
    world.turn(0, |core, room| (room_delete(core, room, gone), room_edit(core, room, changed, "fewer", "[]")));
    world.wait(5000);
    assert!(told(&world, 1, gone).is_none());
    assert!(told(&world, 1, changed).is_some_and(|it| it.contains("fewer") && !it.contains(&format!("298 {words}"))));
    assert_eq!((world.words(1).len(), world.words(1).last().unwrap().as_str()), (299, "fewer"));
    world.join(2, "Out");
    world.open(2);
    assert!(told(&world, 2, &ids[0]).is_some());
    let out = world.people[2].id.clone();
    assert!(world.does(0, |core, room, task| room_ban(core, room, task, &out, true)));
    world.wait(5000);
    assert!(told(&world, 2, changed).is_none());
}

#[test]
fn an_agents_room_keeps_nothing_and_takes_nothing_from_its_persons() {
    let mut world = World::new(2);
    world.open_all();
    world.say(1, "one");
    // The same device has a room for an agent, who signs with a key of its own.
    let own = own_key(90);
    let seat = RoomSeat { me: id_of(&own), key: public_key(&own).unwrap(), keeps: false };
    let (agent, space) = (2, world.people[0].space.clone());
    world.people[0].device.turn(|core| room_begin(core, agent, seat, space, facts(), who("Agent"))).unwrap();
    let device = &mut world.people[0].device;
    let blocks = device.blocks();
    let packet = RoomPacket {
        from: "0".repeat(32).leak(),
        said: r#"{"t":"msg","id":"y","x":"to the agent","at":1790000000500}"#,
        key: RoomKey::Space,
        reaction: false,
        member: false,
    };
    device.turn(|core| room_heard(core, agent, vec![packet]));
    let news = device.turn(|core| room(core, true, agent)).unwrap();
    assert_eq!(news.messages.iter().map(|it| &*it.text).collect::<Vec<_>>(), ["to the agent"]);
    assert_eq!(device.blocks(), blocks);
    assert_eq!(world.words(0), ["one"]);
    // The rooms end with what is kept of the spaces.
    world.people[0].device.turn(rooms_forget);
    assert!(world.people[0].device.core.rooms.all.is_empty());
    world.restart(0);
    assert_eq!(world.words(0), [""; 0]);
}

/// What everybody is to have the same of a space in the end: messages with all that is on them, and what it is run by.
fn ends(world: &World, p: usize, but: &str) -> String {
    use std::fmt::Write;
    let (screen, state) = (&world.people[p].screen, world.state(p));
    let mut all = format!("{:?} {:?} {:?}\n", state.about, state.pinned, state.stage);
    let roles = screen.roles.as_ref().unwrap();
    writeln!(all, "{} {}", roles.roster, roles.automod).unwrap();
    for it in world.people.iter().map(|it| &screen.people[&it.id]) {
        writeln!(all, "{} {}", it.id, it.muted).unwrap();
    }
    for it in screen.messages.values().filter(|it| it.from != but) {
        // Their own is before them all the same.
        let held = if it.from == world.people[p].id { world.people[0].screen.messages.get(&it.id).is_some_and(|it| it.held) } else { it.held };
        // And so are the words of theirs that they answer.
        let answers = it.reply.as_ref().map(|it| &it.id);
        writeln!(all, "{} {} {:?} {:?} {answers:?} {held}", it.id, it.from, it.text, it.edited).unwrap();
        let Some(said) = screen.said.get(&it.id) else { continue };
        let mut on: Vec<_> = said.reactions.iter().flat_map(|it| it.who.iter().map(|who| format!("{} {who}", it.emoji))).collect();
        on.extend(said.votes.iter().map(|it| format!("{} {:?} {}", it.voter, it.choices, it.at)));
        on.sort();
        on.into_iter().for_each(|it| writeln!(all, "  {it}").unwrap());
    }
    all
}

impl World {
    /// One of ten people does something, as it falls.
    fn happens(&mut self, dice: &mut Dice, ids: &mut Vec<String>, week: bool) {
        if dice.below(4) == 0 {
            // Whoever signs has done so long before.
            self.settle();
            self.now += MINUTE / 2;
        }
        self.now += [1, 40, 700][dice.below(3)];
        let (p, people) = (dice.below(9), self.ids());
        // One is away for all of that week, and what was said before it stands as it is.
        if week && p == 4 {
            return;
        }
        let recent = if week { ids.len().saturating_sub(8).max(self.ids_before) } else { ids.len().saturating_sub(12) };
        // Whether words wait goes by their writer's role as each device has it at the time: here theirs never changes.
        let may_wait = !week && [4, 8].contains(&p);
        let id = ids.get(recent + dice.below((ids.len() - recent).max(1))).cloned().unwrap_or_default();
        let who = people[dice.below(10)].clone();
        match dice.below(30) {
            0..=9 => ids.extend(self.says(p, ["hello", "how are you", "🎉", "marzipan"][dice.below(if may_wait { 4 } else { 3 })], "")),
            10 => ids.extend(self.says(p, "in a thread", &format!(r#","th":"{id}""#))),
            11 => ids.extend(self.says(p, "?", r#","w":"?","pl":{"o":["a","b","c"],"m":1}"#)),
            12..=14 => drop(self.turn(p, |core, room| room_edit(core, room, &id, ["other words", "marzipan!"][usize::from(may_wait)], "[]"))),
            15 | 16 => drop(self.turn(p, |core, room| room_delete(core, room, &id))),
            17..=19 => drop(self.turn(p, |core, room| room_react(core, room, &id, ["👍", "🔥"][p % 2]))),
            20 | 21 => {
                let choices = vec![dice.below(3) as i64, dice.below(3) as i64];
                self.turn(p, |core, room| room_vote(core, room, &id, choices));
            }
            22 => self.turn(p % 4, |core, room| room_approve(core, room, 1, &id)),
            23 => self.turn(p % 3, |core, room| room_mute(core, room, 1, &who, p % 2 == 0)),
            // Nobody becomes a moderator: whose words count goes by the roster each device has when it hears them.
            24 => self.turn(p % 3, |core, room| room_set_role(core, room, 1, &people[5 + p % 3], [MEMBER, "helper"][p % 2])),
            25 => {
                // Two at once.
                self.turn(1, |core, room| room_set_newcomer(core, room, 1, MEMBER));
                self.turn(2, |core, room| room_save_role(core, room, 1, &a_role("helper", &format!("Helper {p}"), 5, None, &["chat", "speak"])));
                self.turn(1, |core, room| room_set_about(core, room, 1, &format!("by one, {p}")));
                self.turn(2, |core, room| room_set_about(core, room, 1, &format!("by the other, {p}")));
            }
            26 => self.turn(p % 3, |core, room| room_set_pin(core, room, 1, &id)),
            27 => self.close(p),
            28 if self.people[p].online => self.drops(p),
            28 => self.is_back(p),
            _ => {
                self.restart(p);
                self.turn(p, room_open);
            }
        }
        if dice.below(3) > 0 {
            self.settle();
        }
    }
    /// One who is up to no good says what they like: what others said, a little otherwise.
    fn is_hostile(&mut self, dice: &mut Dice, from: usize) {
        let Some(sent) = self.log.get(dice.below(self.log.len().max(1))) else { return };
        let mut json = Json::read(&sent.2.said).unwrap();
        for _ in 0..dice.below(4) {
            spoil(&mut json, dice);
        }
        let json = if dice.below(3) == 0 { json!({"t": "hist", "m": vec![json]}) } else { json };
        let key = [RoomKey::Space, RoomKey::Space, RoomKey::Page, RoomKey::Inside, RoomKey::Seed][dice.below(5)];
        self.forge(from, &json.to_string(), key);
    }
}

/// Ten people for a month: some leave and come back, one is away for a week of which the relay keeps nothing, one is
/// hostile, and two admins change things at once.
fn play(seed: u64, in_database: bool) {
    let mut world = World::new(10);
    let mut dice = Dice(seed);
    world.dice = Some(Dice(seed + 1));
    world.seldom = true;
    if in_database {
        (0..10).step_by(2).for_each(|p| world.in_database(p, "play"));
    }
    // Clocks are never quite the same.
    (world.people[6].ahead, world.people[7].ahead) = (90_000, -45_000);
    (0..10).for_each(|p| world.open(p));
    let people = world.ids();
    for p in [1, 2] {
        assert!(world.does(0, |core, room, task| room_set_role(core, room, task, &people[p], ADMIN)));
    }
    assert!(world.does(1, |core, room, task| room_set_role(core, room, task, &people[3], MODERATOR)));
    assert!(world.does(2, |core, room, task| room_set_automod(core, room, task, RULES)));
    let mut ids = Vec::new();
    let gathers = |world: &mut World| {
        for p in 0..10 {
            if !world.people[p].online {
                world.is_back(p);
            }
            world.open(p);
        }
        world.wait(10 * MINUTE);
    };
    for part in 0..3 {
        let week = part == 1;
        if week {
            gathers(&mut world);
            world.close(4);
            world.ids_before = ids.len();
        }
        for _ in 0..120 {
            world.happens(&mut dice, &mut ids, week);
            if dice.below(3) == 0 {
                world.is_hostile(&mut dice, 9);
            }
        }
        if week {
            // Everybody else has it all when the relay lets go of it.
            let came = world.kept.len();
            for p in (0..10).filter(|p| *p != 4) {
                world.is_back(p);
            }
            world.wait(7 * DAY);
            world.kept.drain(..came);
            world.people.iter_mut().for_each(|it| it.kept_to = it.kept_to.saturating_sub(came));
            world.is_back(4);
            world.wait(10 * MINUTE);
        }
    }
    gathers(&mut world);
    // Who was away longest may have been told of something by one who lacked it: now all are there.
    (0..9).for_each(|p| world.is_back(p));
    world.wait(10 * MINUTE);
    let all: Vec<_> = (0..9).map(|p| ends(&world, p, &people[9])).collect();
    for (p, it) in all.iter().enumerate() {
        if *it != all[0] {
            let differs: Vec<_> = it.lines().zip(all[0].lines()).filter(|it| it.0 != it.1).take(6).collect();
            panic!(
                "seed {seed}: {p} ends with something else than the owner, {} and {} lines: {differs:#?}",
                it.lines().count(),
                all[0].lines().count()
            );
        }
    }
    assert!(all[0].lines().count() > 60, "{}", all[0]);
    // And as it is on the screen it is kept.
    for p in 0..9 {
        assert_eq!(world.unsent(p), 0);
        world.restart(p);
        assert_eq!(ends(&world, p, &people[9]), all[0]);
    }
}

#[test]
fn a_whole_space_ends_the_same_for_everyone() {
    play(7919, false);
}

#[test]
fn a_whole_space_ends_the_same_where_some_have_a_database() {
    play(42, true);
}

#[test]
fn a_room_that_was_left_and_entered_again_goes_by_the_last_answer() {
    let mut world = World::new(2);
    world.open(0);
    for how in [room_open, room_close, room_open] {
        world.turn(1, how);
    }
    let first = world.people[1].device.asked.remove(0);
    world.settle();
    world.answer(1, &first, None::<Vec<String>>);
    assert!(world.person(0, 1).heard && world.state(1).reached);
}

#[test]
fn whoever_comes_is_greeted_once_and_told_who_is_muted() {
    let mut world = World::new(3);
    let ids = world.ids();
    world.open(0);
    world.open(1);
    let greeted = |world: &World, by: usize, from: usize| {
        world.log[from..].iter().filter(|it| it.0 == by && it.1.as_ref() == Some(&ids[2]) && it.2.said.contains(r#""t":"hi""#)).count()
    };
    let from = world.log.len();
    world.open(2);
    assert_eq!((greeted(&world, 0, from), greeted(&world, 1, from)), (1, 1));
    world.close(2);
    world.open(2);
    assert_eq!(greeted(&world, 0, from), 1);
    world.close(2);
    world.wait(11_000);
    world.open(2);
    assert_eq!(greeted(&world, 0, from), 2);

    // Who is typing is told only of those who are there, and until their words come.
    world.turn(1, |core, room| room_tell(core, room, r#"{"t":"typing","on":true}"#, false));
    world.settle();
    world.say(1, "there");
    let typing: Vec<_> = world.people[0].passed.iter().filter(|it| it.1.contains("typing")).map(|it| it.1.contains("true")).collect();
    assert_eq!(typing, [true, false]);
    // So it is of one whom the relay names to nobody.
    world.people[0].passed.clear();
    let of_stranger = |said: &str| Sent { from: "e".repeat(32), said: said.into(), key: RoomKey::Space, reaction: false };
    world.hear(0, &[of_stranger(r#"{"t":"typing","on":true}"#), of_stranger(r#"{"t":"msg","id":"x","x":"here","at":1790000000000}"#)]);
    world.settle();
    assert_eq!(world.people[0].passed.iter().map(|it| it.1.contains("true")).collect::<Vec<_>>(), [true, false]);
    // What somebody does is on the other screens at once, and what they wear and are called stays.
    let mut it = who("Another name");
    (it.in_call, it.music, it.worn) = (true, "a song".into(), Some(r#"{"n":"galaxy"}"#.into()));
    world.turn(1, |core, room| room_who(core, room, it));
    world.settle();
    let seen = world.person(0, 1).clone();
    assert_eq!((&*seen.name, &*seen.music, seen.worn.as_deref()), ("Another name", "a song", Some(r#"{"n":"galaxy"}"#)));
    world.close(1);
    assert!(!world.person(0, 1).here && world.person(0, 1).worn.is_some() && world.person(0, 1).name.is_empty());
}

#[test]
fn a_person_with_another_id_or_a_second_device_votes_once() {
    let mut world = World::new(2);
    let moved = world.join(5, "P1");
    world.people[moved].who.username = Some("p9".into());
    world.restart(moved);
    world.open_all();
    let poll = world.says(0, "?", r#","w":"?","pl":{"o":["a","b"]}"#).unwrap();
    world.settle();
    for (p, choice) in [(1, 0), (moved, 1)] {
        world.now += 5;
        world.turn(p, |core, room| room_vote(core, room, &poll, vec![choice]));
        world.settle();
    }
    let voters = |world: &World| {
        let it = &world.people[0];
        let asked = it.screen.messages[&poll].poll.clone().unwrap();
        poll_tally(asked, it.screen.said[&poll].votes.clone(), &it.id, &world.state(0).person).voters
    };
    assert_eq!(voters(&world), 2);
    // They say they are who the other was: it is one person's vote, the last one they gave.
    let ids = world.ids();
    let itself = who("P1");
    world.turn(moved, |core, room| room_who(core, room, itself));
    world.settle();
    assert_eq!(voters(&world), 1);
    world.turn(0, |core, _| rooms_names(core, vec![&ids[1]], vec![&ids[moved]], "Member {id}"));
    assert_eq!(voters(&world), 1);
    // Whoever was somebody else before may change what they wrote then.
    let id = world.say(1, "as I was");
    let own = |core: &mut Core, _| rooms_names(core, vec![&ids[1]], vec![&ids[moved]], "Member {id}");
    (0..3).for_each(|p| world.turn(p, own));
    assert!(world.person(moved, 1).me);
    assert!(world.turn(moved, |core, room| room_edit(core, room, &id, "as I am", "[]")));
    world.settle();
    (0..3).for_each(|p| assert_eq!(world.words(p)[1], "as I am"));
}

#[test]
fn a_gathering_takes_no_votes_once_it_is_over() {
    let mut world = World::new(2);
    world.open_all();
    let ends = world.now + 10 * MINUTE;
    let poll = world.says(0, "Who is in?", &format!(r#","w":"Who is in?","pl":{{"o":["I'm in","I can't"],"g":[2,{ends}]}}"#)).unwrap();
    world.settle();
    let asked = world.people[1].screen.messages[&poll].poll.clone().unwrap();
    let count = |world: &mut World, p: usize| world.turn(p, |core, room| room_vote(core, room, &poll, vec![0]));
    assert!(count(&mut world, 1));
    world.wait(11 * MINUTE);
    assert_eq!(count(&mut world, 0), asked.until.is_none());
}

#[test]
fn nothing_a_stranger_says_harms_a_room() {
    let mut world = World::new(3);
    world.open_all();
    let ids = world.ids();
    for p in 0..3 {
        world.does(0, |core, room, task| room_set_role(core, room, task, &ids[1], [ADMIN, MEMBER, ADMIN][p]));
        let id = world.say(p, "one");
        world.says(p, "?", r#","w":"?","pl":{"o":["a","b"]}"#);
        world.turn(p, |core, room| (room_react(core, room, &id, "👍"), room_edit(core, room, &id, "two", "[]")));
        world.settle();
    }
    world.does(0, |core, room, task| room_set_about(core, room, task, "about"));
    world.does(1, |core, room, task| room_set_automod(core, room, task, RULES));
    world.close(2);
    world.open(2);
    world.wait(1000);
    let shows = |world: &World| (ends(world, 0, ""), world.words(0));
    let before = shows(&world);
    let all: Vec<_> = world.log.iter().map(|it| it.2.said.clone()).collect();
    let mut dice = Dice(3);
    for round in 0..3000 {
        let mut json = Json::read(&all[dice.below(all.len())]).unwrap();
        for _ in 0..1 + dice.below(5) {
            spoil(&mut json, &mut dice);
        }
        let key = [RoomKey::Space, RoomKey::Page, RoomKey::Inside, RoomKey::Seed][dice.below(4)];
        // By somebody in the space who is nobody there, and who may write nothing.
        let sent = Sent { from: "f".repeat(32), said: json.to_string(), key, reaction: round % 5 == 0 };
        world.hear(0, &[sent]);
    }
    world.settle();
    world.wait(1000);
    // They may have said things of their own. Nothing of anybody else's is another thing now.
    let own = |it: &RoomMessage| it.from == "f".repeat(32);
    let theirs: Vec<_> = world.people[0].screen.messages.values().filter(|it| own(it)).map(|it| it.id.clone()).collect();
    for id in theirs {
        world.turn(0, |core, room| room_delete(core, room, &id));
    }
    world.settle();
    let is_others = |it: &&str| !it.contains(&*"f".repeat(32));
    let of = |it: &(String, Vec<String>)| (it.0.lines().filter(is_others).map(str::to_owned).collect::<Vec<_>>(), it.1.clone());
    assert_eq!(of(&shows(&world)), of(&before));
    world.restart(0);
    assert_eq!(of(&shows(&world)), of(&before));
}

#[test]
fn what_nobody_asked_for_is_kept_only_so_far() {
    let mut world = World::new(2);
    world.open_all();
    let ids = world.ids();
    let from = |said: String| Sent { from: ids[1].clone(), said, key: RoomKey::Space, reaction: false };
    let all: Vec<_> = (0..3000)
        .flat_map(|i| {
            let id = format!("{i:016x}");
            [
                json!({"t": "edit", "id": &*id, "x": "words", "ed": 5}),
                json!({"t": "del", "id": &*id}),
                json!({"t": "react", "id": &*id, "e": "👍", "on": true, "at": 5}),
                json!({"t": "typing", "on": true, "i": i}),
            ]
        })
        .map(|it| from(it.to_string()))
        .collect();
    world.hear(0, &all);
    let rules = |i: i64| format!(r#"{{"t":"roster","r":{{"v":{i}}}}}"#);
    world.hear(0, &(0..100).map(|i| from(rules(i))).collect::<Vec<_>>());
    let number = world.people[0].room;
    let room = &world.people[0].device.core.rooms.all[&number];
    assert!((1..=200).contains(&room.early_edits.len()) && (1..=200).contains(&room.early_deletions.len()));
    assert_eq!(room.typing.len(), 1);
}

#[test]
fn a_newcomer_gets_the_newest_thousand_that_they_lack() {
    let mut world = World::new(1);
    world.seldom = true;
    world.in_database(0, "newcomer");
    world.open(0);
    for i in 0..1100 {
        world.now += 1;
        world.say(0, &format!("{i}"));
    }
    world.kept.clear();
    let late = world.join(1, "Late");
    world.in_database(late, "newcomer");
    world.open(late);
    world.wait(5000);
    let words = world.words(late);
    assert_eq!((words.len(), &*words[0], &*words[999]), (1000, "100", "1099"));
}

#[test]
fn a_room_goes_on_from_what_an_earlier_version_kept() {
    let mut world = World::new(2);
    let (me, other) = (world.people[0].id.clone(), world.people[1].id.clone());
    let old = |id: &str, from: &str, words: &str, at: i64| json!({"id": id, "x": words, "at": at, "n": "", "f": from}).to_string();
    let file = format!("[{},{}]", old("a1", &other, "first", START - 9000), old("a2", &me, "second", START - 8000));
    let tail = format!("{}\n", old("a3", &other, "third", START - 7000));
    let waiting = format!(r#"[{{"w":{{"t":"msg","id":"a4","x":"not gone yet","at":{}}},"k":true}}]"#, START - 6000);
    let choices = vec![Kept { name: format!("hangout_{ROOM}:u_v"), value: waiting }];
    let device = &mut world.people[0].device;
    device.turn(|core| {
        rooms_begin(core, None).unwrap();
        room_take_old(core, ROOM, Some(file.as_bytes()), Some(tail.as_bytes()), choices);
    });
    world.restart(0);
    assert_eq!(world.words(0), ["first", "second", "third"]);
    let kept = world.people[0].device.turn(|core| room_messages(core, ROOM, 2));
    assert_eq!(kept.iter().map(|it| &*it.text).collect::<Vec<_>>(), ["second", "third"]);
    world.open_all();
    // What waited goes, signed.
    let (_, said) = world.last("msg");
    assert_eq!((said.get("x").unwrap().str(), said.get("sl").is_some()), (Some("not gone yet"), true));
    world.say(1, "to be found by an older version");
    let given = world.people[0].device.turn(|core| room_give_old(core, ROOM)).unwrap();
    let file = given.iter().find(|it| it.name == format!("hangout_{ROOM}_m")).unwrap();
    assert!(file.value.contains("third") && file.value.contains("to be found by an older version"));
    // A file that can't be read is as good as none.
    let nothing = world.people[1].device.turn(|core| {
        room_take_old(core, "another", Some(b"nothing of the sort"), None, vec![]);
        room_messages(core, "another", 2)
    });
    assert!(nothing.is_empty());
}

/// Told by `cargo test --release -- --ignored --nocapture busy_room`: what everyday turns take in a room of 5,000 messages.
#[test]
#[ignore = "takes a while, and tells times rather than right from wrong"]
fn busy_room() {
    let mut world = World::new(2);
    world.seldom = true;
    (0..2).for_each(|p| world.in_database(p, "busy"));
    world.open(1);
    let mut ids = Vec::new();
    for i in 0..5700 {
        world.now += 1000;
        ids.push(world.say(1, &format!("message {i} of a long talk about this and that")));
    }
    for id in &ids[5600..] {
        world.turn(1, |core, room| room_react(core, room, id, "👍"));
        world.settle();
    }
    let kept = std::mem::take(&mut world.kept);
    let (messages, reactions) = kept.split_at(5700);
    let mut took = |name: &str, times: usize, what: &mut dyn FnMut(&mut World, usize)| {
        let began = std::time::Instant::now();
        (0..times).for_each(|i| what(&mut world, i));
        println!("{name}: {:?}", began.elapsed() / times as u32);
    };
    let hear = |world: &mut World, all: &[Sent]| {
        let it = &mut world.people[0];
        let packets = all.iter().map(|it| RoomPacket { from: &it.from, said: &it.said, key: it.key, reaction: it.reaction, member: false }).collect();
        let number = it.room;
        it.device.now = world.now;
        it.device.turn(|core| {
            room_heard(core, number, packets);
            room(core, false, number)
        })
    };
    let (key, words) = (public_key(&own_key(1)).unwrap(), [7; 200]);
    let seal = sign(&own_key(1), &words).unwrap();
    took("a signature checked, which each of these begins with", 100, &mut |_, _| assert!(verify(&key, &words, &seal)));
    took("a month of 5,000 handed over at once", 1, &mut |world, _| drop(hear(world, &messages[..5000])));
    took("the same again, all known", 5, &mut |world, _| drop(hear(world, &messages[..5000])));
    took("the app opened again, and the full room shown", 5, &mut |world, _| world.restart(0));
    took("200 new at once", 3, &mut |world, i| drop(hear(world, &messages[5000 + i * 200..][..200])));
    took("a message heard", 100, &mut |world, i| drop(hear(world, &messages[5600 + i..][..1])));
    took("one that is known already", 100, &mut |world, i| drop(hear(world, &messages[5600 + i..][..1])));
    took("a reaction heard", 100, &mut |world, i| drop(hear(world, &reactions[i..][..1])));
    took("a message said, without its signature", 100, &mut |world, i| {
        let draft = format!(r#"{{"x":"{i} by me"}}"#);
        let it = &mut world.people[0];
        let number = it.room;
        it.device.turn(|core| (room_say(core, number, &draft), room(core, false, number)));
    });
    took("a turn of something else", 1000, &mut |world, _| {
        let it = &mut world.people[0];
        let number = it.room;
        it.device.turn(|core| room(core, false, number));
    });
}

#[test]
fn circle_activity_belongs_to_the_turn_that_admits_a_live_message() {
    let mut device = Device::new([]);
    device.now = START;
    let seat = RoomSeat { me: "1".repeat(32), key: vec![], keeps: false };
    let space = RoomSpace { room: ROOM.into(), owner: String::new(), files: false, blend: false, web: RoomWeb::Never };
    device.turn(|core| room_begin(core, 1, seat, space, facts(), who("Reader"))).unwrap();
    let hear = |core: &mut Core, said: &str| {
        let packet = RoomPacket { from: "00000000000000000000000000000000", said, key: RoomKey::Space, reaction: false, member: false };
        room_heard(core, 1, vec![packet]);
        room(core, true, 1).unwrap()
    };
    let live = r#"{"t":"msg","id":"one","x":"late","at":1789992800000}"#;
    let first = device.turn(|core| hear(core, live));
    assert_eq!(first.messages.len(), 1);
    assert!(first.activity);
    let restore = device.turn(|core| room(core, true, 1)).unwrap();
    assert_eq!(restore.messages, first.messages);
    assert!(!restore.activity);
    assert!(!device.turn(|core| hear(core, live)).activity);
    let page = r#"{"t":"hist","m":[{"id":"two","f":"00000000000000000000000000000000","x":"history","at":1789999999999}]}"#;
    let past = device.turn(|core| hear(core, page));
    assert_eq!(past.messages.len(), 2);
    assert!(!past.activity);
}
