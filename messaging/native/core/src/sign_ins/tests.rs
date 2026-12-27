//! The rules in plain words, and three devices of one person that do anything in any order.
mod recorded;
mod world;

use super::checks::{Answer, Checks, Do as Check, Helper, Stands};
use super::exchanges::{Approval, Asks, Codes, LetIn, Show, Telegram};
use super::kept::{Do, Network, Off, SignIn, SignIns, State, entry};
use super::switches::{self, Here, Switches};
use super::{MINUTE, No, SECOND};
use crate::json;
use crate::json::{Json, Map};
use std::collections::BTreeMap;
use world::{OWN, PAIRED, PHONE, SERVICES, World, sign_in, token};

/// Slack, on a device that hasn't started it.
fn slack_here() -> Network {
    Network { id: "slack".into(), state: State::Unavailable, on: false, off: Off::No, can_connect: false, passcode: false, held: None }
}

const HOUR: i64 = 60 * MINUTE;
/// A day like any other.
const NOW: i64 = 1_790_000_000_000;

/// Numbers that are the same each time.
struct Dice(u64);

impl Dice {
    fn below(&mut self, most: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % most
    }
    fn one<'a, T>(&mut self, all: &'a [T]) -> &'a T {
        &all[self.below(all.len() as u64) as usize]
    }
    fn often(&mut self, of_ten: u64) -> bool {
        self.below(10) < of_ten
    }
}

// Three devices.

/// What the person did last with a network.
#[derive(Clone, Default)]
struct Last {
    /// The sign-in, or none once signed out.
    token: Option<String>,
    device: usize,
}

/// Any order of what three devices do. Where `skewed`, their clocks are up to a day wrong, and each hears at once of what
/// another wrote. Where not, relays and the link between the phone and its computer are away for as long as may be.
fn any_order(seed: u64, skewed: bool) {
    let mut dice = Dice(seed * 0x9E37_79B9 + 1);
    let words = skewed || dice.often(7);
    let mut world = World::new(words, NOW);
    let skews = [0; 3].map(|_| if skewed { dice.below(48) as i64 * HOUR - 24 * HOUR } else { 0 });
    let mut last: BTreeMap<&str, Last> = BTreeMap::new();
    // What the account can't be told of, as the computer that did it lacks its words.
    let mut untold: Vec<&str> = vec![];
    let mut newest: BTreeMap<&str, i64> = BTreeMap::new();
    let mut real = NOW;
    for count in 0..5 + dice.below(25) {
        let most = *dice.one(&[500, 60_000, 30_000_000]);
        real += dice.below(most) as i64 + 1;
        let i = dice.below(3) as usize;
        let id = *dice.one(&SERVICES[..3]);
        world.now = real + skews[i];
        if skewed {
            world.pull(i);
        }
        let ready = world.devices[i].nets[id].state == State::Ready;
        let ended: Vec<_> = SERVICES.into_iter().filter(|id| world.kept(id).is_some_and(|it| it.1.is_empty())).collect();
        let did = world.devices.each_ref().map(|it| it.did.len());
        let acts = [dice.below(12), dice.below(8)][usize::from(skewed)];
        match acts {
            0..=2 => {
                let made = format!("tok{count}");
                world.signs_in(i, id, sign_in(&made, ["", "Mozilla/5.0"][dice.below(2) as usize]));
                last.insert(id, Last { token: Some(made), device: i });
                untold.retain(|it| *it != id);
                if i == PAIRED && !words {
                    untold.push(id);
                }
            }
            3 | 4 if ready => {
                if acts == 3 {
                    world.signs_out(i, id)
                } else {
                    world.switches_off(i, id)
                }
                last.insert(id, Last { token: None, device: i });
                untold.retain(|it| *it != id);
                if i == PAIRED && !words {
                    untold.push(id);
                }
            }
            5 => {
                world.between = Some((i + 1 + dice.below(2) as usize) % 3);
                world.pull_sign_ins(i);
                world.between = None;
            }
            6 => world.devices[i].restart(),
            8 | 9 => world.devices[i].away = dice.often(5),
            10 => world.link_away = dice.often(5),
            _ => world.pull(i),
        }
        for id in SERVICES {
            // The account never goes back to something older.
            let (now, before) = (world.kept(id).map_or(0, |it| it.0), newest.entry(id).or_default());
            assert!(now >= *before, "seed {seed}, step {count}: {id}");
            *before = now;
            // The device it was signed out of on stays so.
            if let Some(Last { token: None, device, .. }) = last.get(id) {
                assert_ne!(world.devices[*device].nets[id].state, State::Ready, "seed {seed}, step {count}: {id} came back");
            }
        }
        // And whoever can read that it was signed out of signs in to it no more, whatever another still holds.
        for (device, did) in world.devices.iter().zip(did).filter(|it| it.0.words && !it.0.away) {
            let back = device.did[did..].iter().find(|it| ended.iter().any(|id| it.starts_with(id) && last[id].token.is_none()));
            assert_eq!(back, None, "seed {seed}, step {count}");
        }
    }
    world.comes_level();
    let writes = world.writes;
    world.comes_level();
    assert_eq!(world.writes, writes, "seed {seed}: they take turns");
    let lines = world.devices.each_ref().map(|it| it.switches.lines().iter().cloned().collect::<BTreeMap<_, _>>());
    assert!(lines[OWN] == lines[PHONE] && (!words || lines[PAIRED] == lines[PHONE]), "seed {seed}: {lines:?}");
    for (id, last) in last {
        if untold.contains(&id) {
            continue;
        }
        let (_, kept) = world.kept(id).unwrap();
        match last.token {
            Some(made) => {
                assert_eq!(kept.first(), Some(&made), "seed {seed}: {id}, the last of its sign-ins");
                assert_eq!(world.devices[PHONE].nets[id].state, State::Ready, "seed {seed}: {id} on the phone");
            }
            None => {
                assert!(kept.is_empty(), "seed {seed}: {id} is still kept");
                assert_ne!(world.devices[last.device].nets[id].state, State::Ready, "seed {seed}: {id} came back");
            }
        }
    }
}

#[test]
fn three_devices_come_level_and_what_was_done_last_stands() {
    (0..300).for_each(|seed| any_order(seed, false));
}
#[test]
fn a_wrong_clock_does_not_undo_what_was_done_last() {
    (0..150).for_each(|seed| any_order(seed, true));
}

// What the account keeps.

fn record(entries: Json) -> Json {
    json!({"v": 1, "entries": entries})
}
fn slack(token: &str, at: i64) -> Json {
    json!({"cookies": json!({"token": token}), "at": at})
}
/// The words a device keeps, which begin with `start`.
fn kept<'a>(world: &'a World, i: usize, start: &str) -> BTreeMap<&'a str, &'a str> {
    let all = world.devices[i].kept.iter().filter(|it| it.0.starts_with(start) && !it.1.is_empty());
    all.map(|(name, word)| (name.as_str(), word.as_str())).collect()
}

#[test]
fn signed_out_of_only_the_time_is_left() {
    let mut world = World::new(true, NOW);
    world.signs_in(OWN, "slack", sign_in("secret", "Mozilla/5.0"));
    world.now += MINUTE;
    world.signs_out(OWN, "slack");
    assert_eq!(world.entry("slack"), Some(&json!({"gone": NOW + MINUTE})));
    // The others stay signed in, and do not put it back.
    world.signs_in(PHONE, "discord", sign_in("other", ""));
    world.comes_level();
    assert_eq!(world.kept("slack"), Some((NOW + MINUTE, vec![])));
}

#[test]
fn what_a_newer_app_wrote_is_left_as_it_is() {
    let cookies = json!({"token": "a"});
    for whole in [
        json!({"v": 2, "entries": json!({"slack": slack("new", NOW + 5)}), "plugins": json!({"v": 1})}),
        json!({"entries": Map::default()}),
        json!({"v": 1, "entries": json!([1])}),
        json!([1]),
    ] {
        let mut world = World::new(true, NOW);
        world.record = Some(whole.clone());
        world.devices[PHONE].plugins.clear();
        world.devices[PHONE].ins.share("slack", NOW);
        let net = world.devices[PHONE].net("slack");
        (net.state, net.inside) = (State::Ready, vec![sign_in("a", "")]);
        world.devices[PHONE].restart();
        world.devices[PHONE].ins.pull(NOW);
        world.settle(PHONE);
        world.signs_out(PHONE, "slack");
        assert_eq!(world.record, Some(whole.clone()), "{whole}");
        assert!(entry(whole, "slack").is_none());
    }
    // Fields it added to a record of this version stay, also those of an entry that is made whole.
    let mut world = World::new(true, NOW);
    let first = json!({"cookies": cookies.clone(), "at": NOW - 9, "later": 1});
    world.record = Some(json!({"v": 1, "more": 2, "entries": json!({"slack": first, "mars": json!({"x": 1})}), "plugins": json!({"v": 7, "y": 1})}));
    let net = world.devices[OWN].net("slack");
    (net.state, net.on, net.inside) = (State::Ready, true, vec![sign_in("a", "Mozilla/5.0")]);
    world.devices[OWN].restart();
    world.pull(OWN);
    let whole = json!({"cookies": cookies, "at": NOW - 9, "later": 1, "from": "a device", "agent": "Mozilla/5.0"});
    assert_eq!(
        world.record,
        Some(json!({"v": 1, "more": 2, "entries": json!({"slack": whole, "mars": json!({"x": 1})}), "plugins": json!({"v": 7, "y": 1})}))
    );
}

#[test]
fn where_another_wrote_between_it_is_read_and_joined_again() {
    let mut ins = SignIns::default();
    let none = Switches::default();
    ins.unshare("slack", NOW);
    for _ in 0..4 {
        assert!(matches!(ins.todo().last(), Some(Do::Read)));
        ins.read(Ok(Some(record(json!({"slack": slack("a", NOW - 1)})))), &none, NOW);
        assert!(matches!(ins.todo().last(), Some(Do::Write(_))));
        ins.written(Err(No::Changed), NOW);
    }
    // Others go first then, and it is told at the next pull.
    assert!(ins.todo().is_empty());
    ins.pull(NOW + 1);
    assert!(matches!(ins.todo().last(), Some(Do::Read)));
    ins.read(Ok(Some(record(json!({"slack": slack("a", NOW - 1)})))), &none, NOW);
    let Some(Do::Write(whole)) = ins.todo().pop() else { panic!() };
    assert_eq!(whole, record(json!({"slack": json!({"gone": NOW})})));
}

#[test]
fn a_time_that_can_not_be_stands_over_nothing() {
    for at in [Json::from(i64::MAX), 1e300.into()] {
        let mut world = World::new(true, NOW);
        let list = json!({"v": 1, "list": json!({"netslack": json!({"on": false, "at": at.clone()})})});
        world.record = Some(json!({"v": 1, "entries": json!({"slack": json!({"gone": at})}), "plugins": list}));
        for (i, signed_in) in [(OWN, true), (OWN, false), (PHONE, true)] {
            world.now += MINUTE;
            if signed_in {
                world.signs_in(i, "slack", sign_in("a", ""))
            } else {
                world.switches_off(i, "slack")
            }
            assert_eq!(world.kept("slack").map(|it| (it.0, it.1.len())), Some((world.now, usize::from(signed_in))));
            assert_eq!(world.devices[i].switches.said_on_at("netslack", None), if signed_in { world.now } else { 0 });
        }
    }
}

#[test]
fn it_is_read_every_ten_minutes_or_every_two_where_the_relay_does_not_tell() {
    for (told, every) in [(true, 10), (false, 2)] {
        let mut ins = SignIns::default();
        ins.told = told;
        assert_eq!(ins.wake(), None);
        ins.pull(NOW);
        ins.read(Ok(None), &Switches::default(), NOW);
        assert_eq!(ins.wake(), Some(NOW + every * MINUTE));
        ins.todo();
        ins.tick(NOW + every * MINUTE - 1);
        assert!(ins.todo().is_empty());
        ins.tick(NOW + every * MINUTE);
        assert!(matches!(ins.todo()[..], [Do::Read]));
    }
}

#[test]
fn a_device_keeps_what_it_knows_under_the_names_of_older_apps() {
    let mut world = World::new(true, NOW);
    let one = sign_in("a", "");
    let mark = one.mark();
    world.devices[OWN].net("slack").inside = vec![sign_in("b", "")];
    world.signs_in(OWN, "slack", one);
    world.devices[PHONE].refused = true;
    world.now += 5;
    world.signs_in(OWN, "discord", sign_in("bad", ""));
    world.pull(PHONE);
    let (at, failed) = (NOW.to_string(), format!("{}:1:{}", sign_in("bad", "").mark(), NOW + 5));
    let others = format!("{mark},{}", sign_in("b", "").mark());
    let words = [("applied", &at), ("done", &mark), ("mine", &at), ("others", &others), ("seen", &mark), ("took", &at), ("tried", &mark)];
    let mut names: BTreeMap<_, _> = words.map(|(kind, word)| (format!("curl_{kind}_slack"), word.as_str())).into();
    names.insert("curl_failed_discord".into(), &failed);
    assert_eq!(kept(&world, PHONE, "curl_"), names.iter().map(|(name, word)| (name.as_str(), *word)).collect());
    // And what the account is still to be told.
    world.devices[PHONE].away = true;
    world.now += 5;
    world.signs_out(PHONE, "slack");
    assert_eq!(kept(&world, PHONE, "curl_gone")["curl_gone"], format!("slack:{}", NOW + 10));
    world.signs_in(PHONE, "instagram", sign_in("c", ""));
    assert_eq!(kept(&world, PHONE, "curl_due")["curl_due_instagram"], (NOW + 10).to_string());
    // It is told after the app was started again, too.
    world.devices[PHONE].restart();
    world.devices[PHONE].away = false;
    world.pull(PHONE);
    assert_eq!((world.kept("slack").unwrap().1.len(), world.kept("instagram").unwrap().1.len()), (0, 1));
    assert!(kept(&world, PHONE, "curl_due").is_empty() && kept(&world, PHONE, "curl_gone").is_empty());
}

// Signing in with what is kept.

#[test]
fn a_phone_signs_in_by_itself_and_a_computer_where_it_is_switched_on() {
    let mut world = World::new(true, NOW);
    world.signs_in(OWN, "slack", sign_in("a", ""));
    world.pull(PHONE);
    world.pull(PAIRED);
    assert_eq!((&world.devices[PHONE].did[..], world.devices[PAIRED].did.len()), (&["slack a".to_string()][..], 0));
    // Settled off by the app is no choice of the person's: they switch it on, and it is signed in.
    world.devices[PAIRED].net("slack").off = Off::Settled;
    world.devices[PAIRED].restart();
    world.switches_on(PAIRED, "slack");
    world.pull(PAIRED);
    assert_eq!(world.devices[PAIRED].did, ["slack a"]);
}

#[test]
fn a_passcode_is_asked_for_and_its_network_goes_over_no_link() {
    let mut world = World::new(true, NOW);
    world.signs_in(OWN, "twitter", sign_in("a", ""));
    world.pull(PHONE);
    assert!(world.devices[PHONE].nets["twitter"].asks_passcode && world.devices[PHONE].did.is_empty());
    let phone = &mut world.devices[PHONE];
    phone.ins.asked(&json!({}), &phone.switches, NOW);
    phone.ins.read(Ok(world.record.clone()), &phone.switches, NOW);
    assert!(phone.ins.todo().iter().any(|it| matches!(it, Do::Answer(answer) if *answer == json!({"entries": Map::default()}))));
}

#[test]
fn each_workspace_is_added_once_and_one_left_stays_away() {
    let mut world = World::new(true, NOW);
    // They sign in or out of one, and what a device holds is these.
    let hold = |world: &mut World, i: usize, tokens: &[&str]| {
        world.now += MINUTE;
        let net = world.devices[i].net("slack");
        (net.state, net.on, net.inside) = (State::Ready, true, tokens.iter().map(|it| sign_in(it, "")).collect());
        world.devices[i].restart();
        world.devices[i].ins.share("slack", world.now);
        world.settle(i);
        world.pull(PHONE);
        world.devices[PHONE].nets["slack"].inside.iter().map(token).collect::<Vec<_>>().join(" ")
    };
    world.switches_on(OWN, "slack");
    world.devices[PHONE].refused = true;
    assert_eq!(hold(&mut world, OWN, &["a"]), "a");
    assert_eq!(hold(&mut world, OWN, &["b", "bad", "a"]), "a b");
    // One that was turned away is tried again as a sign-in is.
    world.devices[PHONE].refused = false;
    assert_eq!(hold(&mut world, OWN, &["b", "bad", "a"]), "a b");
    world.now += 5 * MINUTE;
    assert_eq!(hold(&mut world, OWN, &["b", "bad", "a", "c"]), "a b bad c");
    assert!(world.devices[PHONE].kept.iter().all(|(name, word)| !name.starts_with("curl_others_slack_") || word.is_empty()));
    // One signed out of on the phone does not come back to it, although the other device still has it.
    assert_eq!(hold(&mut world, PHONE, &["a", "bad", "c"]), "a bad c");
    world.comes_level();
    assert_eq!(world.devices[PHONE].nets["slack"].inside.len(), 3);
    assert_eq!(world.kept("slack").unwrap().1, ["a", "bad", "c"]);
}

#[test]
fn one_that_fails_is_tried_five_times_over_a_day() {
    let mut world = World::new(true, NOW);
    world.signs_in(OWN, "slack", sign_in("bad", ""));
    world.devices[PHONE].refused = true;
    let mut tries = vec![];
    for minute in 0..60 * 48 {
        world.now = NOW + minute * MINUTE;
        let before = world.devices[PHONE].did.len();
        world.pull(PHONE);
        if world.devices[PHONE].did.len() > before {
            tries.push(minute);
        }
    }
    assert_eq!(tries, [0, 5, 35, 215, 1415]);
    // A new one is tried at once.
    world.devices[OWN].net("slack").inside.clear();
    world.signs_in(OWN, "slack", sign_in("a", ""));
    world.pull(PHONE);
    assert_eq!(world.devices[PHONE].did.last().unwrap(), "slack a");
}

#[test]
fn of_two_that_fail_each_is_tried_five_times() {
    let mut world = World::new(true, NOW);
    world.start_all(PAIRED);
    world.signs_in(OWN, "slack", sign_in("bad old", ""));
    // The phone holds a newer one, which the account can't be told of.
    world.devices[PHONE].away = true;
    world.now += MINUTE;
    world.signs_in(PHONE, "slack", sign_in("bad new", ""));
    world.devices[PAIRED].refused = true;
    for _ in 0..300 {
        world.now += 10 * MINUTE;
        world.pull(PAIRED);
    }
    let did = &world.devices[PAIRED].did;
    assert_eq!(["slack bad new", "slack bad old"].map(|one| did.iter().filter(|it| *it == one).count()), [5, 5]);
}

#[test]
fn one_signed_out_of_here_is_not_used_again_whatever_its_time() {
    let mut world = World::new(true, NOW);
    world.signs_in(OWN, "slack", sign_in("old", ""));
    world.now += MINUTE;
    // Here the account still had the old one as it was told of this.
    world.signs_in(PAIRED, "slack", sign_in("a", ""));
    world.pull(PHONE);
    world.signs_out(PAIRED, "slack");
    // The phone is signed in with it still, and leaves another workspace: what it holds is shared anew.
    world.now += MINUTE;
    let (now, phone) = (world.now, &mut world.devices[PHONE]);
    phone.ins.share("slack", now);
    world.settle(PHONE);
    assert_eq!(world.kept("slack"), Some((now, vec!["a".into()])));
    world.pull(PAIRED);
    assert!(world.devices[PAIRED].did.is_empty());
}

/// A phone that is about to sign in to Slack, once its helper has come up.
fn coming_up() -> SignIns {
    let mut ins = SignIns::default();
    ins.phone = true;
    ins.networks = vec![Network { can_connect: true, ..slack_here() }];
    let mut switches = Switches::new("", "", "");
    switches.switched("netslack", true, None, NOW);
    ins.pull(NOW);
    ins.read(Ok(Some(record(json!({"slack": slack("a", NOW)})))), &switches, NOW);
    assert!(matches!(&ins.todo()[..], [Do::Read, Do::SwitchOn(id)] if id == "slack"));
    ins.started("slack", NOW);
    ins
}
fn signs_in_now(ins: &mut SignIns) -> bool {
    ins.todo().iter().any(|it| matches!(it, Do::SignIn(..)))
}

#[test]
fn a_helper_has_ten_seconds_to_come_up() {
    let mut ins = coming_up();
    assert_eq!(ins.wake(), Some(NOW + 10 * SECOND));
    ins.networks[0].state = State::SignedOut;
    ins.changed(NOW + 10 * SECOND - 1);
    assert!(signs_in_now(&mut ins));
    let mut ins = coming_up();
    ins.tick(NOW + 10 * SECOND);
    ins.networks[0].state = State::SignedOut;
    ins.changed(NOW + 10 * SECOND);
    assert!(!signs_in_now(&mut ins));
}

#[test]
fn what_the_person_does_while_it_comes_up_stands() {
    let mut ins = coming_up();
    (ins.networks[0].state, ins.networks[0].off) = (State::SignedOut, Off::ByHand);
    ins.changed(NOW + 1);
    assert!(!signs_in_now(&mut ins));
    let mut ins = coming_up();
    ins.unshare("slack", NOW + 1);
    ins.networks[0].state = State::SignedOut;
    ins.changed(NOW + 1);
    assert!(!signs_in_now(&mut ins));
}

#[test]
fn an_older_sign_in_met_before_signing_out_is_not_used_after() {
    let mut ins = coming_up();
    // A computer that follows this phone offers another, older one, while the first is under way.
    let entries = record(json!({"slack": slack("a", NOW)}));
    ins.asked(&json!({"what": json!({"held": json!({"slack": slack("old", NOW - 9)})})}), &Switches::default(), NOW);
    ins.read(Ok(Some(entries.clone())), &Switches::default(), NOW);
    ins.networks[0].state = State::SignedOut;
    ins.changed(NOW);
    assert!(signs_in_now(&mut ins));
    ins.unshare("slack", NOW + 1);
    ins.read(Ok(Some(entries)), &Switches::default(), NOW + 1);
    ins.written(Ok(()), NOW + 1);
    ins.signed_in("slack", false, NOW + 2);
    assert!(!signs_in_now(&mut ins));
}

#[test]
fn signed_out_of_while_its_workspaces_are_added_no_more_are() {
    let mut ins = coming_up();
    ins.todo();
    let both = record(json!({"slack": json!({"cookies": json!({"token": "a"}), "at": NOW, "others": json!([slack("b", 0), slack("c", 0)])})}));
    ins.networks[0].state = State::Ready;
    ins.changed(NOW);
    ins.pull(NOW);
    ins.read(Ok(Some(both)), &Switches::default(), NOW);
    assert!(signs_in_now(&mut ins));
    ins.unshare("slack", NOW + 1);
    ins.signed_in("slack", true, NOW + 2);
    assert!(!signs_in_now(&mut ins));
}

#[test]
fn a_computer_that_asks_is_answered_in_six_seconds() {
    let mut phone = SignIns::default();
    phone.phone = true;
    let held = SignIn { at: NOW, ..sign_in("a", "") };
    phone.networks = vec![Network { state: State::Ready, held: Some(held), ..slack_here() }];
    phone.took("slack", &SignIn { at: NOW, ..sign_in("a", "") });
    phone.asked(&json!({"held": Map::default()}), &Switches::default(), NOW);
    // Another that asks meanwhile does not make it wait for longer.
    phone.asked(&json!({"held": Map::default()}), &Switches::default(), NOW + 1);
    assert_eq!(phone.wake(), Some(NOW + 6 * SECOND));
    phone.tick(NOW + 6 * SECOND);
    let said = phone.todo().into_iter().find_map(|it| if let Do::Answer(it) = it { Some(it) } else { None });
    assert_eq!(said, Some(json!({"entries": json!({"slack": slack("a", NOW)})})));
    // The newer of what is kept and what is here. The same one was made when the account has it.
    for (kept, said) in
        [(slack("b", NOW + 1), slack("b", NOW + 1)), (slack("b", NOW - 1), slack("a", NOW)), (slack("a", NOW - 1), slack("a", NOW - 1))]
    {
        phone.asked(&json!({}), &Switches::default(), NOW);
        phone.read(Ok(Some(record(json!({"slack": kept})))), &Switches::default(), NOW);
        phone.written(Err(No::Away), NOW);
        let answer = phone.todo().into_iter().find_map(|it| if let Do::Answer(it) = it { Some(it) } else { None }).unwrap();
        assert_eq!(answer, json!({"entries": json!({"slack": said})}));
    }
}

#[test]
fn a_computer_without_the_accounts_words_has_its_phone_tell() {
    let mut world = World::new(false, NOW);
    world.signs_in(PAIRED, "slack", sign_in("a", ""));
    // The phone was told at once, signed in with it, and told the account.
    assert_eq!(world.devices[PHONE].nets["slack"].state, State::Ready);
    assert_eq!(world.kept("slack"), Some((NOW, vec!["a".into()])));
    world.now += MINUTE;
    world.signs_in(OWN, "instagram", sign_in("b", ""));
    world.start_all(PAIRED);
    world.pull(PAIRED);
    assert_eq!(world.devices[PAIRED].did, ["instagram b"]);
}

// Of two, the newer.

/// A device with one network, Slack, that is signed in to with this.
fn holding(one: SignIn, words: &[(&str, String)]) -> SignIns {
    let mut ins = SignIns::new(words.iter().map(|(name, word)| (name.to_string(), word.clone())));
    ins.name = "Mac".into();
    ins.networks = vec![Network { state: State::Ready, on: true, held: Some(one), ..slack_here() }];
    ins
}
/// What it writes once it has read these entries: nothing where they stand.
fn writes(ins: &mut SignIns, entries: Json) -> Option<Json> {
    ins.pull(NOW);
    ins.read(Ok(Some(record(entries))), &Switches::default(), NOW);
    ins.todo().into_iter().find_map(|it| if let Do::Write(whole) = it { whole.get("entries")?.get("slack").cloned() } else { None })
}
fn mine(at: i64) -> (&'static str, String) {
    ("curl_mine_slack", at.to_string())
}

#[test]
fn a_sign_out_told_late_takes_only_what_was_made_before_it() {
    for (made, stays) in [(NOW - 1, false), (NOW, false), (NOW + 1, true)] {
        let mut ins = SignIns::new([("curl_gone".to_string(), format!("slack:{NOW}"))]);
        let written = writes(&mut ins, json!({"slack": slack("a", made)}));
        assert_eq!(written, (!stays).then(|| json!({"gone": NOW})));
    }
}

#[test]
fn what_is_done_while_the_account_is_told_is_still_to_be_told() {
    let mut ins = holding(sign_in("a", ""), &[]);
    let mut kept = BTreeMap::new();
    ins.unshare("discord", NOW - 1);
    ins.unshare("discord", NOW);
    ins.share("slack", NOW);
    ins.read(Ok(Some(record(json!({})))), &Switches::default(), NOW);
    ins.unshare("instagram", NOW + 1);
    ins.share("slack", NOW + 1);
    for told in [false, true] {
        if told {
            ins.written(Ok(()), NOW + 2);
        }
        kept.extend(ins.todo().into_iter().filter_map(|it| if let Do::Keep(name, word) = it { Some((name, word)) } else { None }));
        let gone = if told { format!("instagram:{}", NOW + 1) } else { format!("discord:{NOW},instagram:{}", NOW + 1) };
        assert_eq!([&kept["curl_gone"], &kept["curl_due_slack"]], [&gone, &(NOW + 1).to_string()]);
    }
}

#[test]
fn one_older_than_the_last_met_is_not_used_where_the_service_ended_that() {
    let mut ins = holding(sign_in("a", ""), &[]);
    ins.share("slack", NOW);
    ins.read(Ok(Some(record(json!({"slack": slack("old", NOW - 5)})))), &Switches::default(), NOW);
    ins.written(Err(No::Away), NOW);
    (ins.networks[0].state, ins.networks[0].held) = (State::SignedOut, None);
    for (at, used) in [(NOW - 2, false), (NOW + 1, true)] {
        ins.pull(NOW + 1);
        ins.read(Ok(Some(record(json!({"slack": slack("b", at)})))), &Switches::default(), NOW + 1);
        assert_eq!(signs_in_now(&mut ins), used);
    }
}

#[test]
fn the_later_of_two_sign_outs_stands() {
    let mut ins = holding(sign_in("a", ""), &[]);
    (ins.networks[0].state, ins.networks[0].held) = (State::SignedOut, None);
    ins.unshare("slack", NOW);
    ins.read(Ok(Some(record(json!({"slack": json!({"gone": NOW + 9})})))), &Switches::default(), NOW);
    ins.phone_said(Some(&json!({"entries": json!({"slack": slack("b", NOW + 5)})})), &Switches::default(), NOW);
    assert!(!signs_in_now(&mut ins));
}

#[test]
fn an_answer_that_was_not_asked_for_does_nothing() {
    let mut ins = holding(sign_in("a", ""), &[]);
    let mut switches = Switches::new("", "", "");
    switches.switched("spam", true, None, NOW);
    let whole = record(json!({}));
    ins.read(Ok(Some(whole.clone())), &switches, NOW);
    switches.read(Ok(Some(whole)), NOW);
    ins.pull(NOW);
    switches.sync(NOW);
    ins.todo();
    switches.todo();
    ins.written(Err(No::Changed), NOW);
    switches.written(Err(No::Changed), NOW);
    ins.pull(NOW);
    switches.sync(NOW);
    assert!(ins.todo().is_empty() && switches.todo().is_empty());
}

#[test]
fn a_phone_uses_what_its_computer_holds_where_the_person_has_the_network_on() {
    for (off, at, takes_part, used) in [(Off::ByHand, NOW, true, true), (Off::ByHand, Switches::SEED_ON, true, false), (Off::No, NOW, false, false)] {
        let mut ins = SignIns::default();
        ins.phone = true;
        ins.networks = vec![Network { can_connect: true, off, ..slack_here() }];
        let mut switches = Switches::new("", "", "");
        switches.switched("netslack", true, None, at);
        switches.set_on(takes_part, NOW);
        ins.asked(&json!({"what": json!({"held": json!({"slack": slack("a", NOW)})})}), &switches, NOW);
        ins.read(Err(No::Away), &switches, NOW);
        assert_eq!(ins.todo().iter().any(|it| matches!(it, Do::SwitchOn(_))), used);
    }
}

#[test]
fn two_of_one_moment_do_not_take_turns() {
    let ours = |at| writes(&mut holding(sign_in("a", ""), &[mine(at)]), json!({"slack": slack("b", NOW)}));
    assert_eq!(ours(NOW), None);
    assert_eq!(ours(NOW + 1).unwrap().get("at"), Some(&(NOW + 1).into()));
    // One of before times were kept is given the moment it is first met.
    let kept = writes(&mut holding(sign_in("a", ""), &[]), json!({}));
    assert_eq!(kept, Some(json!({"cookies": json!({"token": "a"}), "at": NOW, "from": "Mac"})));
}

#[test]
fn what_an_older_app_kept_in_part_is_made_whole_and_never_less() {
    let old = json!({"slack": slack("a", NOW - 9)});
    // The same session, by its cookies or by when this device made it, with its browser too.
    let mut renewed = sign_in("a", "Mozilla/5.0");
    renewed.cookies.insert("d".into(), "renewed".into());
    let whole = writes(&mut holding(renewed.clone(), &[mine(NOW - 9)]), old.clone()).unwrap();
    assert_eq!((whole.get("at"), whole.get("agent")), (Some(&(NOW - 9).into()), Some(&"Mozilla/5.0".into())));
    // One it took from another device is that device's to renew.
    let took = ("curl_took_slack", (NOW - 9).to_string());
    assert_eq!(writes(&mut holding(renewed, &[mine(NOW - 9), took]), old), None);
    // Less is known here of the same session: that takes nothing away, unless a workspace was left here and it was not told.
    let two = json!({"slack": json!({"cookies": json!({"token": "a"}), "at": NOW - 9, "others": json!([slack("b", 0)])})});
    assert_eq!(writes(&mut holding(sign_in("a", ""), &[mine(NOW)]), two.clone()), None);
    let left = writes(&mut holding(sign_in("a", ""), &[mine(NOW), ("curl_due_slack", NOW.to_string())]), two);
    assert_eq!(left.unwrap().get("others"), None);
}

#[test]
fn a_computer_waits_for_both_its_phone_and_the_account() {
    for phone_first in [true, false] {
        let mut ins = SignIns::default();
        ins.follows = true;
        ins.networks = vec![Network { state: State::SignedOut, on: true, ..slack_here() }];
        ins.pull(NOW);
        assert!(matches!(ins.todo()[..], [Do::AskPhone(_), Do::Read]));
        let (older, newer) = (json!({"slack": slack("old", NOW - 9)}), json!({"slack": slack("new", NOW - 1)}));
        let none = Switches::default();
        if phone_first {
            ins.phone_said(Some(&json!({"entries": older})), &none, NOW);
            assert!(!signs_in_now(&mut ins));
            ins.read(Ok(Some(record(newer))), &none, NOW);
        } else {
            ins.read(Ok(Some(record(older))), &none, NOW);
            assert!(!signs_in_now(&mut ins));
            ins.phone_said(Some(&json!({"entries": newer})), &none, NOW);
        }
        let todo = ins.todo();
        let Some(Do::SignIn(_, one)) = todo.iter().find(|it| matches!(it, Do::SignIn(..))) else { panic!() };
        assert_eq!(token(one), "new");
    }
}

#[test]
fn what_was_signed_out_of_elsewhere_is_handed_to_no_computer() {
    let mut phone = holding(sign_in("a", ""), &[mine(NOW)]);
    phone.asked(&json!({}), &Switches::default(), NOW);
    phone.read(Ok(Some(record(json!({"slack": json!({"gone": NOW + 1})})))), &Switches::default(), NOW);
    assert!(phone.todo().iter().any(|it| matches!(it, Do::Answer(answer) if *answer == json!({"entries": Map::default()}))));
    // Nor what was signed out of here, when the account is still to be told.
    let mut phone = SignIns::default();
    phone.unshare("slack", NOW);
    phone.asked(&json!({}), &Switches::default(), NOW);
    phone.read(Ok(Some(record(json!({"slack": slack("a", NOW - 1)})))), &Switches::default(), NOW);
    assert!(phone.todo().iter().any(|it| matches!(it, Do::Answer(answer) if *answer == json!({"entries": Map::default()}))));
}

#[test]
fn only_what_the_person_decided_counts_as_switched_off_or_on() {
    // The app settled it off by itself: Discord's helper runs on a computer, and is signed in.
    let mut world = World::new(true, NOW);
    world.devices[PAIRED].net("discord").off = Off::Settled;
    world.signs_in(OWN, "discord", sign_in("a", ""));
    world.pull(PAIRED);
    assert_eq!(world.devices[PAIRED].did, ["discord a"]);
    // On before the list began brings back nothing that they switched off by hand. On since does.
    for (at, many) in [(Switches::SEED_ON, 0), (NOW, 1)] {
        let mut world = World::new(true, NOW);
        let list = json!({"v": 1, "list": json!({"netslack": json!({"on": true, "at": at})})});
        world.record = Some(json!({"v": 1, "entries": json!({"slack": slack("a", NOW)}), "plugins": list}));
        world.devices[PHONE].net("slack").off = Off::ByHand;
        world.devices[PHONE].restart();
        world.pull_sign_ins(PHONE);
        assert_eq!(world.devices[PHONE].did.len(), many);
    }
}

#[test]
fn a_workspace_left_at_once_is_not_taken_back_from_the_account() {
    let mut phone = holding(sign_in("a", ""), &[]);
    phone.phone = true;
    let two = SignIn { others: vec![sign_in("a", "")], ..sign_in("b", "") };
    let mut kept = json!({});
    for held in [sign_in("a", ""), two, sign_in("a", "")] {
        phone.networks[0].held = Some(held);
        phone.share("slack", NOW);
        phone.read(Ok(Some(record(kept.clone()))), &Switches::default(), NOW);
        let mut added = false;
        for one in phone.todo() {
            match one {
                Do::Write(whole) => kept = whole.get("entries").unwrap().clone(),
                Do::SignIn(..) => added = true,
                _ => {}
            }
        }
        assert!(!added);
        phone.written(Ok(()), NOW);
    }
    assert_eq!(kept.get("slack").unwrap().get("others"), None);
}

#[test]
fn a_workspace_signed_out_of_does_not_come_back_with_another() {
    // Taken from the account, or signed in to there by hand.
    for by_hand in [false, true] {
        let mut world = World::new(true, NOW);
        if by_hand {
            world.signs_in(PHONE, "slack", sign_in("a", ""));
        }
        world.signs_in(OWN, "slack", sign_in("a", ""));
        world.pull(PHONE);
        world.now += MINUTE;
        world.signs_out(PHONE, "slack");
        world.now += MINUTE;
        // The other device has both.
        world.signs_in(OWN, "slack", sign_in("b", ""));
        world.pull(PHONE);
        assert_eq!(world.kept("slack").unwrap().1, ["b", "a"]);
        assert_eq!(world.devices[PHONE].did, ["slack a", "slack b"][usize::from(by_hand)..]);
    }
}

// What is switched on.

fn turns(switches: &mut Switches) -> Vec<String> {
    let said = |it| match it {
        switches::Do::Read => "read".into(),
        switches::Do::Write(whole) => format!("write {whole}"),
        switches::Do::Turn(id, on) => format!("turn {id} {on}"),
        switches::Do::Fetch(id, version) => format!("fetch {id} {}", version.unwrap_or_default()),
        switches::Do::Keep(name, _) => format!("keep {name}"),
    };
    let mut out: Vec<String> = switches.todo().into_iter().map(said).collect();
    out.dedup();
    out
}
fn plugin(id: &str, on: bool) -> Here {
    Here { id: id.into(), on, ..Here::default() }
}
fn lines(list: Json) -> Json {
    json!({"v": 1, "entries": Map::default(), "plugins": json!({"v": 1, "list": list})})
}

#[test]
fn a_few_switches_are_told_together_after_three_seconds() {
    let mut it = Switches::new("me", "", "");
    it.told = true;
    it.switched("spam", true, None, NOW);
    it.switched("polls", false, None, NOW + SECOND);
    it.tick(NOW + 4 * SECOND - 1);
    assert_eq!(turns(&mut it), ["keep plugins_sync"]);
    assert_eq!(it.wake(), Some(NOW + 4 * SECOND));
    it.tick(NOW + 4 * SECOND);
    it.read(Ok(None), NOW + 4 * SECOND);
    let list = format!(r#"{{"spam":{{"on":true,"at":{NOW}}},"polls":{{"on":false,"at":{}}}}}"#, NOW + SECOND);
    assert_eq!(turns(&mut it), ["keep plugins_sync", "read", &format!(r#"write {{"v":1,"entries":{{}},"plugins":{{"v":1,"list":{list}}}}}"#)]);
}

#[test]
fn a_list_never_signs_a_network_out() {
    let mut it = Switches::new("me", "", "");
    it.here = vec![Here { signed_in: true, ..plugin("netslack", true) }, plugin("spam", true)];
    it.sync(NOW);
    let off = |at: i64| json!({"on": false, "at": at});
    it.read(Ok(Some(lines(json!({"netslack": off(5), "spam": off(6)})))), NOW);
    it.done("spam", true, NOW);
    assert_eq!(turns(&mut it), ["keep plugins_sync", "read", "keep plugins_sync", "turn spam false", "keep plugins_sync"]);
    // But the person did switch it off, as a sign-in is told.
    assert!(it.said_off("netslack") && it.said_on_at("netslack", None) == 0);
    // Switched on again on another device, by what the account keeps and this one has not read yet.
    let newer = json!({"v": 1, "list": json!({"netslack": json!({"on": true, "at": 9})})});
    assert_eq!(it.said_on_at("netslack", Some(&newer)), 9);
}

#[test]
fn a_pack_that_can_not_be_fetched_yet_is_tried_less_and_less_often() {
    let mut it = Switches::new("me", "", "");
    it.dice = Some(|bytes| bytes.fill(59));
    it.sync(NOW);
    it.read(Ok(Some(lines(json!({"xmoon": json!({"on": true, "at": 9, "ver": "1.2.0"})})))), NOW);
    let mut now = NOW;
    for minutes in [1, 2, 4, 8, 16, 16] {
        assert!(turns(&mut it).contains(&"fetch xmoon 1.2.0".into()));
        it.done("xmoon", false, now);
        now += minutes * MINUTE + 29 * SECOND;
        it.tick(now - 1);
        assert!(!turns(&mut it).iter().any(|it| it.starts_with("fetch")));
        it.tick(now);
    }
    turns(&mut it);
    it.done("xmoon", true, now);
    it.look_again(now);
    assert!(!turns(&mut it).iter().any(|it| it.starts_with("fetch")));
}

#[test]
fn a_network_that_is_not_started_yet_is_switched_on_later() {
    let mut it = Switches::new("me", "", "");
    it.dice = Some(|bytes| bytes.fill(0));
    it.sync(NOW);
    it.read(Ok(Some(lines(json!({"netslack": json!({"on": true, "at": 9})})))), NOW);
    it.here = vec![plugin("netslack", false)];
    assert_eq!(it.wake(), Some(NOW + MINUTE));
    it.tick(NOW + MINUTE);
    assert!(turns(&mut it).contains(&"turn netslack true".into()));
}

#[test]
fn coming_to_the_front_reads_it_once_a_minute() {
    let mut it = Switches::new("me", "", "");
    it.sync(NOW);
    it.read(Ok(None), NOW);
    it.todo();
    for (after, reads) in [(MINUTE - 1, false), (MINUTE, true)] {
        it.front(NOW + after);
        assert_eq!(turns(&mut it).contains(&"read".into()), reads);
    }
}

#[test]
fn a_record_that_always_changes_is_written_four_times() {
    let mut it = Switches::new("me", "", "");
    it.switched("spam", true, None, NOW);
    it.sync(NOW);
    let mut writes = 0;
    while turns(&mut it).iter().any(|it| it == "read") && writes < 9 {
        it.read(Ok(None), NOW);
        writes += 1;
        it.written(Err(No::Changed), NOW);
    }
    assert_eq!(writes, 4);
}

#[test]
fn nothing_is_tried_again_while_a_pack_is_being_fetched() {
    let mut it = Switches::new("me", "", "");
    it.told = true;
    let all = lines(json!({"xmoon": json!({"on": true, "at": 9})}));
    for (after, fetched) in [(0, true), (30 * SECOND, false)] {
        it.sync(NOW + after);
        it.read(Ok(Some(all.clone())), NOW + after);
        if fetched {
            it.done("xmoon", false, NOW + after);
        }
    }
    // The first try left a time for the next, which has begun meanwhile.
    assert_eq!(it.wake(), Some(NOW + 30 * SECOND + 10 * MINUTE));
}

#[test]
fn a_switch_moved_again_while_it_is_applied_is_applied_again() {
    let mut it = Switches::new("me", "", "");
    it.here = vec![plugin("spam", false), plugin("polls", false)];
    for (on, at) in [(true, 5), (false, 6)] {
        it.sync(NOW);
        it.read(Ok(Some(lines(json!({"spam": json!({"on": on, "at": at}), "polls": json!({"on": true, "at": 5})})))), NOW);
    }
    assert!(turns(&mut it).contains(&"turn spam true".into()));
    it.here[0].on = true;
    it.done("spam", true, NOW);
    it.here[1].on = true;
    it.done("polls", true, NOW);
    let did = turns(&mut it);
    assert_eq!(did.iter().filter(|it| it.starts_with("turn")).collect::<Vec<_>>(), ["turn polls true", "turn spam false"]);
}

#[test]
fn a_list_too_long_is_not_written_again_and_again() {
    let many = Map((0..1500).map(|i| (format!("p{i}"), json!({"on": true, "at": 9}))).collect());
    let mut it = Switches::new("me", "", "");
    it.switched("spam", true, None, NOW);
    let mut whole = lines(many.into());
    for writes in [1, 0] {
        it.sync(NOW);
        it.read(Ok(Some(whole.clone())), NOW);
        let written: Vec<_> = it.todo().into_iter().filter_map(|it| if let switches::Do::Write(it) = it { Some(it) } else { None }).collect();
        assert_eq!(written.len(), writes);
        written.into_iter().for_each(|it| whole = it);
        it.written(Ok(()), NOW);
    }
    assert_eq!((it.lines().len(), whole.get("plugins").unwrap().get("list").unwrap().map().unwrap().0.len()), (1000, 1501));
}

#[test]
fn a_device_that_takes_no_part_reads_and_writes_nothing() {
    let mut it = Switches::new("me", "off", "");
    it.here = vec![Here { chosen: true, ..plugin("spam", true) }];
    it.switched("spam", true, None, NOW);
    it.sync(NOW);
    it.front(NOW + HOUR);
    it.tick(NOW + HOUR);
    it.look_again(NOW);
    assert!(turns(&mut it).is_empty() && it.wake().is_none() && !it.is_on());
    it.set_on(true, NOW);
    assert_eq!(turns(&mut it), ["keep plugins_sync_on", "keep plugins_sync", "read"]);
    assert_eq!(it.lines().iter().map(|(id, line)| format!("{id} {}", line.mark())).collect::<Vec<_>>(), ["spam 2+"]);
    // Nor does it go on with what it was at.
    it.here = vec![plugin("polls", false), plugin("later", false)];
    it.read(Ok(Some(lines(json!({"polls": json!({"on": true, "at": 5}), "later": json!({"on": true, "at": 5})})))), NOW);
    it.set_on(false, NOW);
    it.done("polls", true, NOW);
    assert_eq!(turns(&mut it).iter().filter(|it| it.starts_with("turn")).count(), 1);
}

#[test]
fn a_list_of_another_account_is_not_carried_into_this_one() {
    let list = |account: &str| json!({"v": 1, "list": json!({"spam": json!({"on": true, "at": 5})}), "account": account, "seeded": true}).to_string();
    for (account, many) in [("me", 1), ("", 1), ("someone", 0)] {
        assert_eq!(Switches::new("me", "", &list(account)).lines().len(), many, "{account}");
    }
}

#[test]
fn switches_of_a_newer_app_survive() {
    let mut it = Switches::new("me", "", "");
    it.switched("spam", true, None, NOW);
    it.sync(NOW);
    let list = json!({"spam": json!({"on": false, "at": 5, "why": 1}), "a new kind": json!({"on": 1})});
    let entries = json!({"slack": slack("a", 5)});
    it.read(Ok(Some(json!({"v": 1, "entries": entries.clone(), "plugins": json!({"v": 1, "list": list, "z": 3})}))), NOW);
    let Some(switches::Do::Write(whole)) = it.todo().pop() else { panic!() };
    let list = json!({"spam": json!({"on": true, "at": NOW}), "a new kind": json!({"on": 1})});
    assert_eq!(whole, json!({"v": 1, "entries": entries, "plugins": json!({"v": 1, "list": list, "z": 3})}));
    // A list of another version, or a record of one, is not written over.
    for whole in [json!({"v": 1, "plugins": json!({"v": 2})}), json!({"v": 3})] {
        it.written(Ok(()), NOW);
        it.sync(NOW);
        it.todo();
        it.read(Ok(Some(whole)), NOW);
        assert!(it.todo().is_empty());
    }
}

// Letting a phone in to Telegram.

/// The words said, and what else is to be done.
fn lets_in(it: &mut Approval) -> Vec<String> {
    let said = |it| match it {
        LetIn::Say(body) | LetIn::SayLink(body) => body.to_string(),
        LetIn::Begin => "begin".into(),
        LetIn::AskLink => "ask for a link".into(),
        LetIn::Approve(link) => format!("approve {link}"),
        LetIn::Keep(name, word) => format!("{name}={word}"),
    };
    it.todo().into_iter().map(said).collect()
}
fn phone_wants() -> Approval {
    let mut it = Approval::new("", "");
    it.telegram = Telegram { can: true, on: Some(NOW), ..Telegram::default() };
    it
}

#[test]
fn a_phone_is_let_in_by_the_one_device_that_answered() {
    let (mut phone, mut mac, mut pc) = (phone_wants(), Approval::new("", ""), Approval::new("", ""));
    for it in [&mut mac, &mut pc] {
        it.telegram = Telegram { ready: true, on: Some(NOW), ..Telegram::default() };
    }
    phone.say();
    assert_eq!(lets_in(&mut phone), [r#"{"dir":"who"}"#]);
    mac.heard(&json!({"dir": "who"}));
    let Some(LetIn::Say(here)) = mac.todo().pop() else { panic!() };
    phone.heard(&here);
    // Another that says so too is not asked as well.
    phone.heard(&json!({"dir": "here", "from": "another"}));
    assert_eq!(lets_in(&mut phone), ["begin"]);
    phone.begun(NOW);
    (phone.telegram.signing_in, phone.telegram.asks) = (true, Asks::Number);
    phone.changed();
    assert_eq!(lets_in(&mut phone), ["ask for a link"]);
    phone.link(Some("tg://login?token=AbC-_1="));
    let Some(LetIn::SayLink(link)) = phone.todo().pop() else { panic!() };
    mac.heard(&link);
    pc.heard(&link);
    assert_eq!((lets_in(&mut mac), lets_in(&mut pc).len()), (vec!["approve tg://login?token=AbC-_1=".to_string()], 0));
    // Signed in, it says so, and keeps that it was under the names of older apps.
    phone.telegram = Telegram { ready: true, on: Some(NOW), ..phone.telegram };
    phone.changed();
    assert_eq!(lets_in(&mut phone)[..2], ["tg_was_in=on".to_string(), format!("tg_in_on={NOW}")]);
    // Signed out of here it stays so, until they sign in to it or switch it on somewhere again.
    phone.telegram.ready = false;
    phone.changed();
    phone.say();
    assert!(lets_in(&mut phone).is_empty());
    phone.telegram.on = Some(NOW + 1);
    phone.read();
    assert_eq!(lets_in(&mut phone), [r#"{"dir":"who"}"#]);
}

#[test]
fn a_phone_asks_by_itself_only_where_the_person_wants_it() {
    let telegram = |on, off_by_hand| Telegram { can: true, on, off_by_hand, ..Telegram::default() };
    let seeded = Some(Switches::SEED_ON);
    // On before the list of switches began is enough, but not over a switch that they moved themselves.
    for (telegram, asks) in [
        (telegram(seeded, false), true),
        (telegram(seeded, true), false),
        (telegram(Some(NOW), true), true),
        (telegram(Some(0), false), false),
        (telegram(None, false), false),
        (Telegram { can: false, ..telegram(Some(NOW), false) }, false),
    ] {
        let mut phone = Approval::new("", "");
        phone.telegram = telegram;
        phone.read();
        assert_eq!(!lets_in(&mut phone).is_empty(), asks, "{telegram:?}");
    }
}

#[test]
fn a_link_that_comes_as_the_person_gives_a_code_goes_nowhere() {
    for (asks, says) in [(Asks::Elsewhere, 1), (Asks::More, 0)] {
        let mut phone = phone_wants();
        phone.heard(&json!({"dir": "here", "from": "a"}));
        (phone.telegram.signing_in, phone.telegram.asks) = (true, Asks::Number);
        phone.begun(NOW);
        phone.todo();
        phone.telegram.asks = asks;
        phone.link(Some("tg://login?token=a"));
        assert_eq!(phone.todo().len(), says);
        // Nor does one that was not asked for.
        phone.link(Some("tg://login?token=a"));
        assert!(phone.todo().is_empty());
    }
}

#[test]
fn only_a_login_link_is_approved() {
    let mut mac = Approval::new("", "");
    mac.telegram.ready = true;
    mac.say();
    let Some(LetIn::Say(here)) = mac.todo().pop() else { panic!() };
    let me = here.get("from").unwrap();
    for link in
        ["", "tg://login?token=", "https://t.me/x", "tg://login?token=a&b=c", "tg://login?token=a b", "tg://resolve?domain=x", "tg://join?invite=a"]
    {
        mac.heard(&json!({"dir": "link", "to": me.clone(), "link": link}));
        assert!(lets_in(&mut mac).is_empty(), "{link}");
    }
    mac.heard(&json!({"dir": "link", "to": me.clone(), "link": "tg://login?token=a"}));
    assert_eq!(lets_in(&mut mac).len(), 1);
    // Nor by one that is signed out itself.
    mac.telegram.ready = false;
    mac.heard(&json!({"dir": "link", "to": me.clone(), "link": "tg://login?token=a"}));
    assert!(lets_in(&mut mac).is_empty());
}

#[test]
fn a_phone_that_reaches_nobody_asks_for_two_minutes() {
    let (mut phone, mut now, mut asked) = (phone_wants(), NOW, 0);
    phone.say();
    while !lets_in(&mut phone).is_empty() {
        asked += 1;
        phone.sent(false, now);
        assert_eq!(phone.wake(), (asked <= 24).then_some(now + 5 * SECOND));
        now += 5 * SECOND;
        phone.tick(now);
    }
    assert_eq!(asked, 25);
}

#[test]
fn telegram_has_twenty_seconds_to_ask_who_this_is() {
    let mut phone = phone_wants();
    phone.heard(&json!({"dir": "here", "from": "mac"}));
    phone.telegram.signing_in = true;
    phone.begun(NOW);
    assert_eq!(phone.wake(), Some(NOW + 20 * SECOND));
    phone.tick(NOW + 20 * SECOND);
    phone.telegram.asks = Asks::Number;
    phone.changed();
    assert_eq!(lets_in(&mut phone), ["begin"]);
    // And no link is asked for while the person gives it a code themselves.
    phone.heard(&json!({"dir": "here", "from": "mac"}));
    phone.telegram.asks = Asks::Nothing;
    phone.begun(NOW);
    phone.telegram.asks = Asks::More;
    phone.changed();
    assert_eq!(lets_in(&mut phone), ["begin"]);
}

// A code on the person's computer.

fn says(it: &mut Codes) -> Vec<Json> {
    it.todo().into_iter().filter_map(|it| if let Show::Ask(body) | Show::Say(body) = it { Some(body) } else { None }).collect()
}
const CODE: &str = "sgnl://linkdevice?uuid=1";

#[test]
fn a_code_is_drawn_while_it_is_renewed_and_put_away_for_good() {
    let (mut phone, mut mac) = (Codes::new(false, "Phone"), Codes::new(true, "Mac"));
    phone.show("signal", CODE, NOW);
    let said = says(&mut phone).remove(0);
    let id = said.get("id").unwrap().clone();
    assert_eq!(said, json!({"dir": "show", "id": id.clone(), "service": "signal", "code": CODE, "from": "Phone"}));
    mac.heard(&said, NOW);
    assert_eq!((mac.shown().unwrap().code.as_str(), mac.wake()), (CODE, Some(NOW + 3 * MINUTE)));
    let shown = says(&mut mac).remove(0);
    assert_eq!(shown, json!({"dir": "shown", "id": id.clone(), "name": "Mac"}));
    phone.heard(&shown, NOW);
    assert_eq!((phone.on(), phone.asking(), phone.wake()), (Some("Mac"), false, None));
    // Renewed, it is drawn for as long again, and the computer says nothing more.
    phone.refresh("sgnl://linkdevice?uuid=2");
    let renewed = says(&mut phone).remove(0);
    mac.heard(&renewed, NOW + MINUTE);
    assert_eq!((mac.wake(), says(&mut mac).len()), (Some(NOW + 4 * MINUTE), 0));
    mac.put_away();
    let closed = says(&mut mac).remove(0);
    assert_eq!(closed, json!({"dir": "closed", "id": id}));
    mac.heard(&renewed, NOW + MINUTE);
    assert!(mac.shown().is_none());
    phone.heard(&closed, NOW + MINUTE);
    phone.refresh("sgnl://linkdevice?uuid=3");
    assert!(phone.on().is_none() && says(&mut phone).is_empty());
    // They ask for it once more, which is another linking.
    phone.show("signal", CODE, NOW + MINUTE);
    mac.heard(&says(&mut phone)[0], NOW + MINUTE);
    assert!(mac.shown().is_some());
    phone.end();
    mac.heard(&says(&mut phone)[0], NOW + MINUTE);
    assert!(mac.shown().is_none());
}

#[test]
fn only_the_codes_of_those_services_are_drawn_and_only_by_a_computer() {
    let show = |service: &str, code: &str| json!({"dir": "show", "id": "a", "service": service, "code": code});
    let long = format!("{CODE}{}", "x".repeat(1024));
    for (service, code) in [("signal", "https://evil.example"), ("whatsapp", CODE), ("telegram", CODE), ("signal", &long), ("signal", "")] {
        let mut mac = Codes::new(true, "Mac");
        mac.heard(&show(service, code), NOW);
        assert!(mac.shown().is_none(), "{service} {code}");
    }
    let (mut mac, mut phone) = (Codes::new(true, "Mac"), Codes::new(false, "Phone"));
    for it in [&mut mac, &mut phone] {
        it.heard(&show("whatsapp", "https://wa.me/settings/linked_devices#1"), NOW);
    }
    assert!(mac.shown().is_some() && phone.shown().is_none());
    mac.tick(NOW + 3 * MINUTE);
    assert!(mac.shown().is_none());
    // Of those that were closed the last 32 are remembered.
    let show = |id: i64| json!({"dir": "show", "id": id.to_string(), "service": "signal", "code": CODE});
    for id in 0..33 {
        mac.heard(&show(id), NOW);
        mac.put_away();
    }
    for (id, drawn) in [(1, false), (0, true)] {
        mac.heard(&show(id), NOW);
        assert_eq!(mac.shown().is_some(), drawn);
    }
}

#[test]
fn a_computer_has_six_seconds_and_may_answer_late() {
    let mut phone = Codes::new(false, "Phone");
    phone.show("signal", CODE, NOW);
    let id = says(&mut phone)[0].get("id").unwrap().clone();
    // Pressed again meanwhile, it is the same asking.
    phone.show("signal", CODE, NOW + 1);
    assert!(says(&mut phone).is_empty());
    assert_eq!(phone.wake(), Some(NOW + 6 * SECOND));
    phone.tick(NOW + 6 * SECOND);
    assert!(!phone.asking() && phone.on().is_none());
    phone.heard(&json!({"dir": "shown", "id": id, "name": "Mac"}), NOW + 9 * SECOND);
    assert_eq!(phone.on(), Some("Mac"));
}

// Whether each still answers.

fn asks(checks: &mut Checks) -> Vec<(u32, bool)> {
    checks.todo().into_iter().filter_map(|it| if let Check::Ask { number, by_hand, .. } = it { Some((number, by_hand)) } else { None }).collect()
}
fn begins(checks: &mut Checks) -> bool {
    checks.todo().iter().any(|it| matches!(it, Check::Begin(_)))
}
fn answer(connected: bool, answered: bool) -> Option<Answer> {
    Some(Answer { connected, answered, heard: answered.then_some(NOW), ..Answer::default() })
}
/// One network, asked for the first time and up.
fn up() -> Checks {
    let mut it = Checks::default();
    it.online = true;
    it.signed_in(&["a".into()], NOW);
    let number = asks(&mut it)[0].0;
    it.answered(number, answer(true, true), NOW);
    it.todo();
    it
}

#[test]
fn with_no_network_nothing_is_looked_at() {
    let mut it = Checks::default();
    it.seen(false, NOW);
    it.seen(true, NOW);
    assert_eq!(it.wake(), None);
}
/// Every minute it is due it is asked, and says it is down. When it was begun afresh, in minutes.
fn down_for(it: &mut Checks, minutes: i64, held: bool) -> Vec<i64> {
    let mut out = vec![];
    for minute in 1..=minutes {
        let now = NOW + minute * MINUTE;
        it.tick(now);
        for (number, _) in asks(it) {
            it.answered(number, Some(Answer { held: held.then(|| "paused".into()), ..Answer::default() }), now);
        }
        if begins(it) {
            it.begun("a", now);
            out.push(minute);
        }
    }
    out
}

#[test]
fn a_network_is_asked_every_five_minutes_and_every_fifteen_unseen() {
    for (seen, look, minutes) in [(true, 1, [5, 10, 15]), (false, 5, [15, 30, 45])] {
        let mut it = up();
        it.seen(seen, NOW);
        assert_eq!(it.wake(), Some(NOW + look * MINUTE));
        let mut asked = vec![];
        for minute in 1..50 {
            it.tick(NOW + minute * MINUTE);
            for (number, _) in asks(&mut it) {
                asked.push(minute);
                it.answered(number, answer(true, true), NOW + minute * MINUTE);
            }
        }
        assert_eq!(asked[..3], minutes);
    }
    // With no network, nothing ticks.
    let mut it = up();
    it.signed_in(&[], NOW);
    assert_eq!((it.wake(), it.stands("a", NOW)), (None, Stands::Nowhere));
}

#[test]
fn one_that_is_down_is_begun_afresh_after_ten_minutes_then_thirty_then_every_hour() {
    // It was asked after five, and has been down since. Begun afresh while it was up does not count.
    let mut it = up();
    it.begun("a", NOW);
    assert_eq!(down_for(&mut it, 180, false), [15, 45, 105, 165]);
}

#[test]
fn one_is_never_begun_afresh_while_paused_or_offline() {
    assert!(down_for(&mut up(), 180, true).is_empty());
    let mut it = up();
    it.online = false;
    assert!(down_for(&mut it, 60, false).is_empty());
    assert_eq!(it.stands("a", NOW + HOUR), Stands::Offline);
    // Down since the network came back, and not since it went.
    it.online = true;
    let mut minutes = vec![];
    for minute in 61..80 {
        it.look(NOW + minute * MINUTE);
        let number = asks(&mut it)[0].0;
        it.answered(number, answer(false, false), NOW + minute * MINUTE);
        if begins(&mut it) {
            minutes.push(minute);
            break;
        }
    }
    assert_eq!(minutes, [70]);
}

#[test]
fn how_a_connection_stands() {
    let mut it = up();
    assert_eq!(it.stands("a", NOW), Stands::Up);
    it.said("a", false, NOW);
    assert_eq!((it.stands("a", NOW), it.stands("a", NOW + 3 * MINUTE)), (Stands::Lost, Stands::Down));
    it.said("a", true, NOW + 3 * MINUTE);
    assert_eq!(it.stands("a", NOW + 3 * MINUTE), Stands::Up);
    it.check("a", true, NOW + 3 * MINUTE);
    let number = asks(&mut it)[0].0;
    it.answered(number, answer(true, false), NOW + 3 * MINUTE);
    assert_eq!(it.stands("a", NOW + 3 * MINUTE), Stands::Silent);
    // An answer to a question from before is none.
    it.answered(number, answer(false, false), NOW + 3 * MINUTE);
    assert_eq!(it.stands("a", NOW + 3 * MINUTE), Stands::Silent);
}

#[test]
fn an_answer_has_45_seconds_and_a_second_press_waits_ten() {
    let mut it = up();
    it.check("a", true, NOW);
    it.check("a", true, NOW + 11 * SECOND);
    assert_eq!(asks(&mut it).iter().map(|it| it.1).collect::<Vec<_>>(), [true]);
    assert_eq!(it.wake(), Some(NOW + 45 * SECOND));
    it.tick(NOW + 45 * SECOND);
    assert!(!it.asking("a"));
    // It is still known when the service was heard last.
    assert_eq!(it.answer("a").map(|it| (it.0.connected, it.0.heard)), Some((false, Some(NOW))));
    it.todo();
    for (after, by_hand, asked) in [(9, true, 0), (10, true, 1)] {
        let mut it = up();
        it.check("a", true, NOW);
        let number = asks(&mut it)[0].0;
        it.answered(number, answer(true, true), NOW);
        it.check("a", by_hand, NOW + after * SECOND);
        assert_eq!(asks(&mut it).len(), asked);
        // As a page opens: not within a minute.
        let mut it = up();
        it.check("a", false, NOW + 50 * SECOND + after * SECOND);
        assert_eq!(asks(&mut it).len(), asked);
    }
}

#[test]
fn after_sleep_every_network_is_told_and_asked() {
    let mut it = up();
    it.look(NOW + 3 * MINUTE);
    assert!(!it.todo().contains(&Check::Slept("a".into())));
    // Nor is coming back to the app, which was looked at less often meanwhile.
    it.seen(false, NOW + 3 * MINUTE);
    it.seen(true, NOW + 9 * MINUTE);
    let todo = it.todo();
    assert!(!todo.contains(&Check::Slept("a".into())));
    let Some(Check::Ask { number, .. }) = todo.into_iter().find(|it| matches!(it, Check::Ask { .. })) else { panic!() };
    it.answered(number, answer(true, true), NOW + 9 * MINUTE);
    it.look(NOW + 12 * MINUTE + 1);
    let todo = it.todo();
    assert!(todo.contains(&Check::Slept("a".into())) && todo.iter().any(|it| matches!(it, Check::Ask { .. })));
}

#[test]
fn a_helper_that_ends_is_started_again_later_each_time() {
    let mut it = Helper::default();
    let (mut now, mut waits) = (NOW, vec![]);
    for ends in 1..=12 {
        it.up(now);
        it.ended(true, now);
        let at = it.wake().unwrap();
        waits.push((at - now) / SECOND);
        assert_eq!(it.troubled(), ends >= 3);
        assert!(!it.start(at - 1));
        assert!(it.start(at) && !it.start(at) && it.wake().is_none());
        now = at;
    }
    assert_eq!(waits, [1, 2, 4, 8, 16, 32, 60, 60, 60, 60, 600, 600]);
    // Five minutes up, and it counts from the beginning.
    it.up(now);
    it.ended(true, now + 5 * MINUTE);
    assert_eq!((it.wake(), it.troubled()), (Some(now + 5 * MINUTE + SECOND), false));
    it.ended(false, now);
    assert_eq!(it.wake(), None);
}

#[test]
fn a_sign_out_no_helper_heard_is_kept_for_the_next() {
    let mut it = Helper::new("waits");
    assert!(it.sign_out_waits);
    it.asked();
    it.ended(true, NOW);
    assert_eq!(it.sign_out(), "waits");
    it.sign_out_waits = false;
    assert_eq!((it.sign_out(), Helper::new("").sign_out_waits), ("", false));
}

// What nobody can upset.

/// Something like what is kept or said, and something unlike it.
fn any(dice: &mut Dice, deep: u32) -> Json {
    const WORDS: [&str; 24] = [
        "slack",
        "netslack",
        "xmoon",
        "discord",
        "",
        "a",
        "who",
        "here",
        "link",
        "show",
        "shown",
        "closed",
        "end",
        "signal",
        CODE,
        "1.2.0",
        "1..",
        "999999.0.0",
        "tg://login?token=a",
        "x:1:2",
        "\u{1f600}\u{0}",
        "ms",
        "\"",
        "2",
    ];
    const KEYS: [&str; 30] = [
        "v",
        "entries",
        "plugins",
        "list",
        "slack",
        "discord",
        "netslack",
        "xmoon",
        "cookies",
        "token",
        "at",
        "gone",
        "others",
        "agent",
        "site",
        "from",
        "on",
        "ver",
        "dir",
        "id",
        "service",
        "code",
        "to",
        "link",
        "what",
        "held",
        "workspaces",
        "connected",
        "heard",
        "account",
    ];
    const NUMBERS: [i64; 9] = [0, 1, 2, -1, NOW, NOW + 5, i64::MAX, i64::MIN, 5_000];
    match dice.below(if deep == 0 { 5 } else { 11 }) {
        0 => Json::Null,
        1 => dice.often(5).into(),
        2 => (*dice.one(&NUMBERS)).into(),
        3 => (*dice.one(&[1e300, f64::NAN, -0.0, 1.0, 1.5])).into(),
        4 => (*dice.one(&WORDS)).into(),
        5 => (0..dice.below(4)).map(|_| any(dice, deep - 1)).collect::<Vec<_>>().into(),
        _ => Map((0..dice.below(7)).map(|_| ((*dice.one(&KEYS)).into(), any(dice, deep - 1))).collect()).into(),
    }
}
/// A record with the outer parts right as a rule, so that what is inside is looked at.
fn odd(dice: &mut Dice) -> Json {
    if dice.often(2) {
        return any(dice, 4);
    }
    let of = |dice: &mut Dice, ids: [&str; 3]| Map(ids.map(|id| (id.into(), any(dice, 3))).into());
    let (entries, list) = (of(dice, ["slack", "discord", "mars"]), of(dice, ["netslack", "xmoon", "spam"]));
    json!({"v": 1, "entries": entries, "plugins": json!({"v": 1, "list": list})})
}

#[test]
fn nothing_said_or_kept_upsets_a_device() {
    let mut dice = Dice(7);
    for _ in 0..3_000 {
        let mut world = World::new(true, NOW);
        let kept = [("curl_gone", 0), ("curl_mine_slack", 1), ("curl_failed_slack", 2), ("curl_applied_slack", 1), ("plugins_sync", 3)];
        for (name, _) in kept {
            let word = any(&mut dice, 2).text().map_or_else(|| any(&mut dice, 3).to_string(), Into::into);
            world.devices[PHONE].kept.insert(name.into(), word);
        }
        world.devices[PHONE].restart();
        for _ in 0..4 {
            world.record = Some(odd(&mut dice));
            let i = dice.below(3) as usize;
            world.now += dice.below(1_000_000) as i64;
            match dice.below(4) {
                0 => world.signs_in(i, "slack", sign_in("a", "")),
                1 => world.signs_out(i, "slack"),
                _ => world.pull(i),
            }
            let phone = &mut world.devices[PHONE];
            phone.ins.asked(&any(&mut dice, 4), &phone.switches, world.now);
            phone.ins.phone_said(Some(&any(&mut dice, 4)), &phone.switches, world.now);
            world.settle(PHONE);
        }
        let (mut approval, mut codes, mut checks) = (phone_wants(), Codes::new(dice.often(5), "Mac"), up());
        for _ in 0..6 {
            let body = any(&mut dice, 2);
            approval.heard(&body);
            approval.begun(NOW);
            codes.heard(&body, NOW);
            checks.check("a", true, NOW + HOUR);
            let number = asks(&mut checks).first().map_or(0, |it| it.0);
            checks.answered(number, Some(Answer::read(&body, dice.often(5))), NOW + HOUR);
        }
        let _ = (lets_in(&mut approval), says(&mut codes), checks.stands("a", NOW));
        Approval::new("on", any(&mut dice, 0).text().unwrap_or_default().as_ref()).say();
    }
}

#[test]
fn of_two_switches_the_newer_counts_then_the_one_on_then_the_higher_version() {
    let line = |on, at, version: Option<&str>| switches::Line { on, at, version: version.map(Into::into) };
    let order = [
        line(true, 1, Some("9.0.0")),
        line(false, 2, Some("9.0.0")),
        line(true, 2, None),
        line(true, 2, Some("1.9.0")),
        line(true, 2, Some("1.10.0")),
        line(false, 3, None),
    ];
    for (at, one) in order.iter().enumerate() {
        assert!(order.iter().enumerate().all(|(other_at, other)| one.wins(other) == (at > other_at)));
    }
    let is_told = |id: &str| switches::has_line(id);
    assert!(is_told("xbills") && !is_told("performance") && !is_told("Bills") && !is_told(&"x".repeat(41)));
}
