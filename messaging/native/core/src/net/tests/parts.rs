//! What friends, people, the rail and circles say to others over the network, and what comes for them.
use super::*;
use crate::chats::{chat_rows, chat_with};
use crate::circles::turns::{circles, circles_begin, circles_sign_in};
use crate::friends::outside::{FriendRecords, Routes, Stands};
use crate::friends::{friend_send, friend_types, friends_begin, friends_end};
use crate::net::kinds;
use crate::people::friend::{ASKED, INVITED, YES};
use crate::people::outside::{MyProfile, WhoHere};
use crate::people::{friend_accept, friend_add, people_begin, people_mine};
use crate::rail::{rail_begin, rail_combine, rail_say};
use crate::running::signed_in;

const NAMES: [&str; 3] = ["ann", "ben", "cat"];

fn account(who: u8) -> AccountKey {
    let (own, id) = someone(who);
    AccountKey { id, key: base64::encode(&public_key(&own).unwrap()) }
}

impl Phone {
    /// What the app answers to a question of these parts; none where this one can't.
    pub fn answers_a_part(&mut self, name: &str, given: &[u8]) -> Option<Vec<u8>> {
        let from = &mut In::new(given);
        let mut text = || <&str as Take>::take(from).unwrap();
        match name {
            "friend_records" => Some(bytes(FriendRecords { all: self.friends.clone(), listed: Vec::new(), blocked: Vec::new() })),
            "sign" => {
                assert_eq!(text(), self.me);
                Some(bytes(sign(&self.own, Take::take(from).unwrap()).unwrap()))
            }
            "net_key" => {
                let who = text();
                let knows = self.directory.iter().any(|it| it.1.id == who) || self.it.core.people.get(who).is_some();
                if knows {
                    let key = pair(&self.me, who);
                    self.keys.insert(who.into(), key);
                    self.turn(|core| net_keys(core, false, vec![NetKey { who, key: Some(&key) }]));
                }
                Some(bytes(knows))
            }
            "whois_here" => {
                let name = text();
                let who = self.directory.iter().find(|it| it.0 == name).map(|it| it.1.clone());
                Some(bytes(WhoHere { who, trouble: String::new() }))
            }
            "held_name" => Some(bytes("")),
            "may_introduce" => Some(bytes(false)),
            "my_part" => Some(bytes(Vec::<String>::new())),
            _ => None,
        }
    }

    /// Has its friends begin, all of whom it writes to.
    pub fn has_friends(&mut self, others: &[u8]) {
        let one = |who: &u8| FriendRecord {
            address: format!("@{}", NAMES[usize::from(*who) - 1]),
            on: true,
            stands: Stands::Yes,
            id: Some(someone(*who).1),
            others: Vec::new(),
        };
        self.friends = others.iter().map(one).collect();
        let routes = Routes { up: true, relay: HUB.into(), device: None };
        self.turn(|core| friends_begin(core, false, routes));
    }

    /// Has its list of people begin, with those it is friends with.
    fn has_people(&mut self, who: u8, others: &[u8]) {
        let one = |who: &u8| {
            let AccountKey { id, key } = account(*who);
            json!({"i": id, "k": key, "u": NAMES[usize::from(*who) - 1], "s": YES, "a": NOW})
        };
        let list = Json::List(others.iter().map(one).collect()).to_string();
        let (name, texts) = (NAMES[usize::from(who) - 1].to_owned(), String::new);
        let mine = MyProfile {
            username: name.clone(),
            name,
            bio: texts(),
            status: texts(),
            pictures: None,
            links: "{}".into(),
            cosmetics: "{}".into(),
            own: "[]".into(),
            parts: Vec::new(),
            device: 0,
            devices: 1,
        };
        self.turn(|core| {
            homes_at(core, Some(1));
            people_begin(core, account(who), &list);
            people_mine(core, mine);
        });
    }

    pub fn chat(&mut self, address: &str) -> Vec<String> {
        let rows = self.turn(|core| {
            let thread = chat_with(core, address);
            chat_rows(core, thread, 0)
        });
        rows.iter().rev().map(|row| format!("{} {:?}", row.body, row.state)).collect()
    }

    /// What was logged of someone.
    fn log_of(&mut self, who: u8) -> Vec<Logged> {
        let who = someone(who).1;
        self.logged().into_iter().filter(|it| it.1 == who).map(|it| it.0).collect()
    }

    fn state(&self, who: u8) -> String {
        self.it.core.people.get(&someone(who).1).map_or(String::new(), |it| it.state.clone())
    }
}

/// Ann and Ben, who are friends and write to each other.
fn two() -> World {
    let mut world = World::new(vec![Phone::new(1, 0x11, &[2]), Phone::new(2, 0x22, &[1])]);
    world.phones[0].has_friends(&[2]);
    world.phones[1].has_friends(&[1]);
    world.go();
    world.phones.iter_mut().for_each(|it| drop(it.told()));
    world
}

fn write(world: &mut World, words: &str) {
    world.phones[0].turn(|core| friend_send(core, 1, "@ben", words, None));
    world.go();
}

#[test]
fn a_message_goes_to_a_friend_and_its_answer_comes_back() {
    let mut world = two();
    write(&mut world, "hello");
    assert_eq!(world.phones[1].chat("@ann"), ["hello Received"]);
    assert_eq!(world.phones[0].chat("@ben"), ["hello Delivered"]);
    assert_eq!((world.phones[0].log_of(2), world.phones[1].log_of(1)), (vec![Logged::Passed, Logged::Answered], vec![Logged::Came]));
    // Nothing of it was for whoever runs the core.
    assert!(world.phones.iter().all(|it| !it.told.iter().any(|it| matches!(it, Told::Came(_)))));

    // What only says how something stands goes to nobody who is away, and nobody answers it.
    world.close(1);
    world.phones[0].turn(|core| friend_types(core, "@ben", true, None));
    assert!(!world.phones[0].told().iter().any(|it| matches!(it, Told::SayBytes(..))));
    write(&mut world, "are you there?");
    assert_eq!(world.phones[0].chat("@ben"), ["hello Delivered", "are you there? Sent"]);
}

#[test]
fn what_comes_before_its_part_can_take_it_waits_and_is_not_answered_until_then() {
    let mut world = two();
    world.phones[1].turn(friends_end);
    write(&mut world, "early");
    world.wait(MINUTE);
    assert_eq!(world.phones[1].log_of(1), []);
    assert_ne!(world.phones[0].chat("@ben"), ["early Delivered"]);
    world.phones[1].has_friends(&[1]);
    world.go();
    assert_eq!((world.phones[0].chat("@ben"), world.phones[1].chat("@ann")), (vec!["early Delivered".into()], vec!["early Received".into()]));

    // The app is closed while something waits: it comes again, and is taken once.
    world.phones[1].turn(friends_end);
    write(&mut world, "again");
    world.close(1);
    world.open(1);
    world.phones[1].has_friends(&[1]);
    world.wait(3 * DAY);
    assert_eq!(world.phones[0].chat("@ben").last().unwrap(), "again Delivered");
    assert_eq!(world.phones[1].chat("@ann"), ["early Received", "again Received"]);
}

#[test]
fn a_vouch_waits_for_the_key_even_when_the_friend_list_has_started() {
    use crate::people::{friend_vouch, friend_vouches};

    let mut world = two();
    world.phones[0].has_people(1, &[2]);
    world.phones[1].turn(|core| people_begin(core, AccountKey::default(), "[]"));
    let (ann, ben) = (account(1).id, account(2).id);
    world.phones[0].turn(|core| friend_vouch(core, 1, &ben, true));
    world.go();
    assert!(friend_vouches(&world.phones[1].it.core, "").by.is_empty());
    assert!(world.phones[1].it.core.net.board.waits.has_of(&digits(&ann).unwrap()));
    world.phones[1].has_people(2, &[1]);
    world.go();
    assert_eq!(friend_vouches(&world.phones[1].it.core, "").by, [ann]);
}

#[test]
fn no_more_waits_than_there_is_room_for() {
    let (mut ann, mut ben) = (Phone::new(1, 0x11, &[2]), Phone::new(2, 0x22, &[1]));
    let him = ben.me.clone();
    ann.route(RELAY, false, Says::Passed);
    ben.route(RELAY, false, Says::Passed);
    for n in 0..kinds::LATE_MOST + 50 {
        let said = Envelope { kind: "text".into(), ..words(&format!("m{n}"), NOW) };
        ann.send(0, &him, &said, |_| {});
        for (_, _, packet) in ann.carried() {
            // Whoever sends it again fills nothing.
            (0..2).for_each(|_| ben.came("hub", None, 0, &packet));
        }
    }
    assert_eq!(ben.log_of(1), []);
    ben.has_friends(&[1]);
    assert_eq!(ben.log_of(1).len(), kinds::LATE_MOST);
}

#[test]
fn someone_is_asked_to_be_a_friend_in_the_open_and_answers_sealed() {
    let mut world = World::new(vec![Phone::new(1, 0x11, &[]), Phone::new(2, 0x22, &[])]);
    world.phones[0].directory = vec![("ben".into(), account(2))];
    world.phones[1].directory = vec![("ann".into(), account(1))];
    world.phones[0].has_people(1, &[]);
    // He has not begun, and hears of it as he does.
    world.phones[0].turn(|core| friend_add(core, 1, "ben", None, ""));
    world.go();
    assert_eq!((world.phones[0].state(2), world.phones[1].state(1)), (ASKED.into(), String::new()));
    world.phones[1].has_people(2, &[]);
    world.go();
    assert_eq!(world.phones[1].state(1), INVITED);
    // Her app holds his key from then on. His tells hers as it is asked for.
    let (ann, ben) = (someone(1).1, someone(2).1);
    let key = pair(&ann, &ben);
    world.phones[0].turn(|core| net_keys(core, false, vec![NetKey { who: &ben, key: Some(&key) }]));
    world.phones[1].turn(|core| friend_accept(core, 2, &ann));
    world.go();
    assert_eq!((world.phones[0].state(2), world.phones[1].state(1)), (YES.into(), YES.into()));
}

#[test]
fn the_rail_and_its_changes_reach_the_accounts_other_devices() {
    let mut world = World::new(vec![Phone::new(1, 0x11, &[]), Phone::new(1, 0x12, &[])]);
    let me = someone(1).1;
    for phone in &mut world.phones {
        phone.turn(|core| {
            signed_in(core, &me);
            rail_begin(core);
            rail_say(core);
        });
    }
    world.go();
    world.phones[0].turn(|core| rail_combine(core, vec!["c:one", "c:two"], "c:one", "c:two"));
    world.wait(MINUTE);
    let orders = [0, 1].map(|i| world.phones[i].it.core.rail.shared().flatten().expect("shared order").1);
    assert!(orders[0].contains("c:two"));
    assert_eq!(orders[0], orders[1]);
}

#[test]
fn a_circles_invite_waits_for_the_person_where_a_friend_sent_it() {
    let mut world = World::new(vec![Phone::new(1, 0x11, &[2]), Phone::new(2, 0x22, &[1])]);
    let invite = |world: &mut World| {
        let body = json!({"t": "circle", "s": "ab".repeat(32), "o": hex(&public_key(&someone(1).0).unwrap()), "n": "Larks"}).into_map();
        let (now, to) = (world.now, world.phones[1].me.clone());
        world.phones[0].send(0, &to, &Envelope { kind: "voice".into(), body, ..words(&format!("i{now}"), now) }, |_| {});
        world.go();
        let shown = circles(&world.phones[1].it.core, true).unwrap();
        shown.invites.unwrap_or_default().into_iter().map(|it| it.from).collect::<Vec<_>>()
    };
    let key = public_key(&someone(2).0).unwrap();
    world.phones[1].has_people(2, &[]);
    world.phones[1].turn(|core| {
        circles_begin(core, None, "", true);
        circles_sign_in(core, Some(&key), "Ben");
    });
    assert_eq!(invite(&mut world), Vec::<String>::new());
    world.phones[1].has_people(2, &[1]);
    world.wait(1);
    assert_eq!(invite(&mut world), ["ann"]);
}
