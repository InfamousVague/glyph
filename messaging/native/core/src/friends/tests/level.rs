use super::*;

/// What was said in a conversation, the same on every device that has it: words, time and whose.
fn is_level(world: &mut World, nodes: &[usize], address: &str) -> Vec<String> {
    let all = world.words(nodes[0], address);
    for &node in &nodes[1..] {
        let other = world.words(node, address);
        assert_eq!(all.len(), other.len(), "{} rows here and {} there", all.len(), other.len());
        assert_eq!(all, other);
    }
    all.into_iter().map(|it| it.0).collect()
}
fn answers(world: &World, node: usize) -> Vec<i64> {
    world.said(node, since::END).iter().map(|(_, it)| number(it.body.get("e")).unwrap()).collect()
}

#[test]
fn a_device_that_was_off_for_two_weeks_comes_level_and_so_does_the_other() {
    let (mut world, maya, mac, sam) = World::of_three();
    let sams_mac = world.add("sam", "mac", &["@maya"]);
    world.open(sams_mac);
    world.wait(MINUTE);
    world.write(mac, "@sam", "before");
    world.wait(MINUTE);
    world.close(mac);
    for day in 0..14 {
        world.write(maya, "@sam", &format!("day {day}"));
        world.wait(HOUR);
        let from = if day % 2 == 0 { sam } else { sams_mac };
        world.write(from, "@maya", &format!("answer {day}"));
        world.wait(HOUR);
        if day < 10 {
            world.read(maya, "@sam");
        }
        world.wait(22 * HOUR);
    }
    // The relay kept none of it for a device that was away for so long.
    world.letters.retain(|it| it.to != mac);
    world.open(mac);
    world.wait(5 * MINUTE);
    let all = is_level(&mut world, &[maya, mac], "@sam");
    assert_eq!(all.len(), 29);
    assert_eq!(is_level(&mut world, &[sam, sams_mac], "@maya"), all);
    let marks = |world: &mut World, node| world.core(node).chats.read_marks().map(|(who, at)| (who.to_owned(), at)).collect::<Vec<_>>();
    assert_eq!(marks(&mut world, mac), marks(&mut world, maya));
    assert!(world.unread(mac, "@sam") && world.unread(maya, "@sam"));
    // None of it is told of: it is not news.
    assert!(world.all[mac].told.iter().all(|it| !it.starts_with("notice day") && !it.starts_with("notice answer")));

    // From then on each asks only for what is newer than the last answer.
    let asked = world.said(mac, since::ASK).len();
    world.wait(HOUR);
    world.go(mac, false);
    world.wait(HOUR);
    world.write(sam, "@maya", "while it was away");
    world.wait(1000);
    world.letters.retain(|it| it.to != mac);
    world.go(mac, true);
    world.wait(5 * MINUTE);
    assert_eq!(is_level(&mut world, &[maya, mac], "@sam").len(), 30);
    let last = world.said(mac, since::ASK).pop().unwrap().1.clone();
    assert!(world.said(mac, since::ASK).len() > asked);
    let from = number(last.body.get("by").and_then(|by| by.get("phone"))).unwrap();
    assert!(world.now - from < 3 * HOUR, "{}", world.now - from);
    let parts: Vec<_> = world.said(maya, history::PAST).iter().filter_map(|(_, it)| Some(it.body.get("r")?.list()?.len())).collect();
    assert_eq!(*parts.last().unwrap(), 1, "{parts:?}");
}

#[test]
fn clocks_that_are_a_day_out_keep_nothing_from_coming() {
    for (phone, computer) in [(DAY, 0), (-DAY, 0), (0, DAY), (0, -DAY), (DAY, -DAY)] {
        let (mut world, maya, mac, sam) = World::of_three();
        for (node, ahead) in [(maya, phone), (mac, computer)] {
            world.close(node);
            world.all[node].ahead = ahead;
            world.open(node);
        }
        world.wait(MINUTE);
        let mut n = 0;
        for away in [mac, maya, mac] {
            let here = if away == mac { maya } else { mac };
            world.go(away, false);
            for _ in 0..3 {
                n += 1;
                world.write(here, "@sam", &format!("{n}"));
                world.wait(20 * MINUTE);
                world.write(sam, "@maya", &format!("to {n}"));
                world.wait(20 * MINUTE);
            }
            world.letters.retain(|it| it.to != away);
            world.go(away, true);
            world.wait(15 * MINUTE);
            let mut all: Vec<_> = world.words(maya, "@sam").into_iter().map(|it| it.0).collect();
            let mut there: Vec<_> = world.words(mac, "@sam").into_iter().map(|it| it.0).collect();
            all.sort();
            there.sort();
            assert_eq!(all.len(), 2 * n);
            assert_eq!(all, there, "{phone} {computer}");
        }
    }
}

#[test]
fn a_new_device_is_handed_every_conversation_and_the_friends_are_not_told() {
    let mut world = World::new();
    let maya = world.add("maya", "phone", &["@sam", "@ann"]);
    let old: Vec<(String, i64, bool)> = (0..1500).map(|n| (format!("old {n}"), T0 - 90 * DAY + n * HOUR, n % 3 == 0)).collect();
    let old: Vec<_> = old.iter().map(|(words, at, out)| (words.as_str(), *at, *out)).collect();
    world.open(maya);
    world.turn(maya, |core| {
        hold(core, "@sam", &old);
        hold(core, "@ann", &old[..5]);
    });
    world.read(maya, "@ann");
    world.wait(MINUTE);
    let mac = world.add("maya", "mac", &["@sam", "@ann"]);
    world.open(mac);
    world.turn(mac, friends_now_of_account);
    world.wait(5 * MINUTE);
    // The last three hundred of each, and what was kept lately.
    is_level(&mut world, &[maya, mac], "@ann");
    let there = world.words(mac, "@sam");
    assert_eq!(there.last(), world.words(maya, "@sam").last());
    assert!(there.len() >= 300, "{}", there.len());
    assert!(world.unread(mac, "@sam") && !world.unread(mac, "@ann"));
    assert!(world.all[maya].told.contains(&"history to maya's mac".into()));
    assert_eq!(world.kept(mac, "history_done"), "on");
    assert!(world.kept(maya, "history_answered").contains(r#""got":true"#));
    // Asked again, it is not answered: that was done, and was had.
    world.all[mac].device.know("history_done", "");
    world.all[mac].device.know("history_last", "");
    world.all[maya].said.clear();
    world.open(mac);
    world.wait(MINUTE);
    assert!(world.said(maya, history::PAST).iter().all(|(_, it)| it.body.get("k").is_some()), "but for what it missed since");
}

#[test]
fn that_not_all_was_handed_over_is_said_each_time_a_device_says_so() {
    let mut world = World::new();
    let mac = world.add("maya", "mac", &["@sam"]);
    world.open(mac);
    for device in ["phone", "tablet"] {
        let end = json!({"n": world.kept(mac, "history_n"), "e": 2, "c": 12, "d": device});
        let end = envelope(world.core(mac), history::PAST, end).write();
        world.turn(mac, |core| friends_heard(core, "maya", true, Some("hub-maya-phone"), Some("hub"), &end));
        assert_eq!(world.kept(mac, "history_partial"), "on");
        // The person has read it.
        world.all[mac].device.know("history_partial", "off");
    }
}

#[test]
fn twenty_thousand_rows_are_handed_over_in_rounds() {
    let mut world = World::new();
    let maya = world.add("maya", "phone", &["@sam", "@ann", "@dan"]);
    world.on_disk(maya, "many-here");
    world.open(maya);
    let base = T0 - 20 * DAY;
    for (nth, address) in ["@sam", "@ann", "@dan"].iter().enumerate() {
        let rows: Vec<PastRow> = (0..6700)
            .map(|n| {
                let at = base + n * 200_000 + nth as i64;
                PastRow {
                    body: format!("{n}, said at some length so that it is like what people write"),
                    at,
                    out: n % 2 == 0,
                    mid: format!("{nth}-{n}"),
                    kept: 0,
                }
            })
            .collect();
        for some in rows.chunks(300) {
            // Kept a few at a time over the weeks.
            world.all[maya].device.now = some.last().unwrap().at;
            world.all[maya].device.turn(|core| chat_keep_history(core, address, some.to_vec(), None));
        }
    }
    let mac = world.add("maya", "mac", &["@sam", "@ann", "@dan"]);
    world.on_disk(mac, "many-there");
    world.all[mac].device.know("history_done", "on");
    world.open(mac);
    world.wait(20 * MINUTE);
    for address in ["@sam", "@ann", "@dan"] {
        assert_eq!(is_level(&mut world, &[maya, mac], address).len(), 6700);
    }
    let rounds = answers(&world, maya);
    assert!(rounds.len() >= 6, "{rounds:?}");
    assert!(rounds[..rounds.len() - 1].iter().all(|it| *it == 2) && *rounds.last().unwrap() == 1, "{rounds:?}");
    // No round is more than its limits, and no part more than a packet holds.
    let mut round = BTreeMap::<i64, (usize, usize, usize)>::new();
    for (_, part) in world.said(maya, history::PAST) {
        let rows = part.body.get("r").unwrap().list().unwrap();
        let bytes: usize = rows.iter().map(|it| it.to_string().len() + 1).sum();
        assert!(rows.len() <= 300 && bytes <= 40 * 1024 && part.write().len() < crate::packets::PACKET - 2048);
        let all = round.entry(number(part.body.get("k")).unwrap()).or_default();
        *all = (all.0 + rows.len(), all.1 + bytes, all.2 + 1);
    }
    assert!(round.values().all(|it| it.0 <= 3600 && it.1 <= 480 * 1024 && it.2 <= 64), "{round:?}");
    assert!(world.kept(mac, "since_by").contains("phone"));
}

#[test]
fn an_answer_that_lost_a_part_counts_for_nothing_and_is_asked_for_again() {
    let (mut world, maya, mac, _) = World::of_three();
    world.close(mac);
    world.wait(HOUR);
    world.turn(maya, |core| {
        for n in 0..5 {
            chat_in(core, "@sam", &format!("{n}"), core.now + n, true, Some(&format!("m{n}")));
        }
    });
    world.letters.clear();
    world.way = |letter| (!letter.is(history::PAST)).then_some(20);
    world.open(mac);
    world.wait(MINUTE);
    assert_eq!((world.said(maya, history::PAST).len(), answers(&world, maya).len()), (2, 2), "an empty answer before, and one part");
    assert!(world.words(mac, "@sam").is_empty());
    assert_eq!(world.kept(mac, "since_by"), "", "it is not taken to have been had");
    world.way = |_| Some(20);
    world.wait(5 * MINUTE);
    assert_eq!(is_level(&mut world, &[maya, mac], "@sam").len(), 5);
    assert!(world.kept(mac, "since_by").contains("phone"));
}

#[test]
fn an_answer_from_before_all_was_asked_for_again_does_not_stand_for_all() {
    let mut world = World::new();
    let mac = world.add("maya", "mac", &["@sam"]);
    world.open(mac);
    world.wait(MINUTE);
    world.turn(mac, friends_catch_up_again);
    let names: Vec<_> = world.said(mac, since::ASK).iter().map(|(_, it)| it.body.get("n").unwrap().clone()).collect();
    for (name, stands) in [(&names[0], false), (names.last().unwrap(), true)] {
        let end = json!({"n": name.clone(), "e": 1, "c": 0, "d": "phone", "t": T0, "k": 0});
        let end = envelope(world.core(mac), since::END, end).write();
        world.turn(mac, |core| friends_heard(core, "maya", true, Some("hub-maya-phone"), Some("hub"), &end));
        assert_eq!([world.kept(mac, "since_by").contains("phone"), !world.kept(mac, "since_last").is_empty()], [stands; 2]);
    }
}

#[test]
fn devices_on_two_relays_come_level_by_the_accounts_room() {
    let (mut world, maya, mac, sam) = World::of_three();
    world.all[mac].relay = "wss://two.test";
    world.routes_changed(mac);
    world.wait(MINUTE);
    world.write(maya, "@sam", "one");
    world.write(sam, "@maya", "two");
    world.wait(1000);
    is_level(&mut world, &[maya, mac], "@sam");
    world.read(mac, "@sam");
    world.wait(1000);
    assert!(!world.unread(maya, "@sam"));
    world.go(mac, false);
    world.wait(HOUR);
    world.write(sam, "@maya", "three");
    world.wait(HOUR);
    // The room keeps copies; without them the catching up brings what they had.
    world.letters.retain(|it| it.to != mac);
    world.go(mac, true);
    world.wait(12 * MINUTE);
    assert_eq!(is_level(&mut world, &[maya, mac], "@sam").len(), 3);
}

#[test]
fn an_asking_the_relay_kept_is_answered_whenever_the_other_comes() {
    let (mut world, maya, mac, sam) = World::of_three();
    world.wait(MINUTE);
    world.close(maya);
    for n in 0..3 {
        world.write(sam, "@maya", &format!("to the computer {n}"));
        world.wait(DAY);
    }
    // The phone was given none of them by the relay, and asks for them as it comes back.
    world.letters.retain(|it| it.to != maya || !it.is("text"));
    world.letters.retain(|it| it.to != maya || !it.is("mine"));
    world.all[maya].said.clear();
    world.open(maya);
    world.wait(5 * MINUTE);
    assert_eq!(is_level(&mut world, &[maya, mac], "@sam").len(), 3);
    // Of all that was asked while it was away one is answered, once.
    assert_eq!(answers(&world, maya).len(), 1);
}

#[test]
fn spaces_are_read_everywhere_too() {
    let (mut world, maya, mac, _) = World::of_three();
    world.wait(MINUTE);
    // Both before the rest is told, and in either order.
    for at in [T0 + 5, T0 + 3] {
        world.turn(maya, |core| friends_read(core, "s:garden", at));
    }
    world.wait(1000);
    assert_eq!(world.all[mac].spaces["garden"], T0 + 5);
    let far = envelope(world.core(maya), marks::MARKS, json!({"r": json!({"s:garden": T0 + 3 * DAY, "s:yard": T0 + DAY})})).write();
    world.turn(mac, |core| friends_heard(core, "maya", true, Some("hub-maya-phone"), Some("hub"), &far));
    assert_eq!(world.all[mac].spaces["garden"], T0 + 5, "no clock is so far out");
    assert_eq!(world.all[mac].spaces["yard"], T0 + DAY);
    world.close(mac);
    world.all[mac].spaces.clear();
    world.all[maya].spaces.insert("garden".into(), T0 + 9);
    world.letters.clear();
    world.wait(HOUR);
    world.open(mac);
    world.wait(MINUTE);
    assert_eq!(world.all[mac].spaces["garden"], T0 + 9, "a device that is back is told every mark");
}

#[test]
fn a_round_has_its_limits_and_divides_no_moment() {
    let rows = |all: usize, chats: usize, long: usize, kept: &dyn Fn(usize) -> i64| -> Vec<(String, PastRow)> {
        let row = |n: usize| PastRow { body: "x".repeat(long), at: T0 - n as i64, out: false, mid: String::new(), kept: kept(n) };
        (0..all).map(|n| (format!("@f{}", n % chats), row(n))).collect()
    };
    let round = |rows| {
        let (parts, before) = answers::round_of(rows);
        (parts.len(), before)
    };
    let each = |n: usize| T0 - n as i64;
    assert_eq!(round(Vec::new()), (0, None));
    assert_eq!(round(rows(64, 64, 1, &each)), (64, None));
    assert_eq!(round(rows(70, 70, 1, &each)), (64, Some(each(63))));
    assert_eq!(round(rows(3601, 1, 1, &each)), (12, Some(each(3599))));
    // 480 KB, of rows that are ten KB each: four to a part.
    assert_eq!(round(rows(100, 1, 10_000, &each)), (13, Some(each(48))));
    // The last taken and the first left out were kept in one moment, which waits for the next round.
    let some_at_once = |n: usize| if (60..70).contains(&n) { T0 - 60 } else { each(n) };
    assert_eq!(round(rows(80, 80, 1, &some_at_once)), (60, Some(each(59))));
    // Only where that moment alone is more than a round it goes as far as it goes.
    assert_eq!(round(rows(80, 80, 1, &|_| T0)), (64, Some(T0)));
}

#[test]
fn who_is_not_on_the_accounts_list_is_answered_nothing() {
    let (mut world, maya, mac, _) = World::of_three();
    world.wait(MINUTE);
    let said = world.all[maya].said.len();
    let ask = |core: &Core, kind: &str, n: &str, d: &str| envelope(core, kind, json!({"n": n, "d": d, "s": 0, "v": 2, "s0": 0, "b": 1})).write();
    for (hub, d) in [(Some("hub-other"), "mac"), (Some("hub-maya-mac"), "tablet"), (None, "mac"), (Some("hub-maya-mac"), "phone")] {
        for kind in [since::ASK, history::ASK] {
            let bytes = ask(world.core(mac), kind, "another", d);
            world.turn(maya, |core| friends_heard(core, "maya", true, hub, Some("hub"), &bytes));
        }
    }
    world.wait(5 * MINUTE);
    let kinds: Vec<_> = world.all[maya].said[said..].iter().map(|it| it.1.kind.as_str()).filter(|it| *it != since::ASK).collect();
    assert!(kinds.is_empty(), "{kinds:?}");
}

#[test]
fn signing_out_leaves_nothing_of_the_account() {
    let (mut world, maya, mac, _) = World::of_three();
    world.wait(MINUTE);
    world.close(mac);
    world.way = |_| None;
    world.write(maya, "@sam", "one");
    world.turn(maya, |core| friends_read(core, "@sam", T0));
    world.wait(1000);
    assert_ne!(world.kept(maya, "since_asks"), "");
    world.turn(maya, friends_forget);
    for name in OF_THE_ACCOUNT {
        assert_eq!(world.kept(maya, name), "", "{name}");
    }
}

#[test]
fn after_days_of_anything_every_device_has_the_same() {
    use super::hostile::Dice;
    for seed in 0..12 {
        let mut dice = Dice(1000 + seed);
        let mut world = World::new();
        let all = [("maya", "phone", "@sam"), ("maya", "mac", "@sam"), ("sam", "phone", "@maya"), ("sam", "mac", "@maya")]
            .map(|(id, number, friend)| world.add(id, number, &[friend]));
        for &node in &all {
            world.all[node].ahead = dice.of(&[0, 0, 3000, DAY, -DAY]);
            world.open(node);
        }
        let with = |node: usize| if node < 2 { "@sam" } else { "@maya" };
        let mut written = 0;
        for _ in 0..150 {
            let node = all[dice.below(4)];
            match dice.below(10) {
                0..=3 => {
                    if world.is_there(node) {
                        written += 1;
                        world.write(node, with(node), &format!("{written}"));
                    }
                }
                4 => world.read(node, with(node)),
                5 => {
                    let up = !world.all[node].up;
                    world.go(node, up);
                }
                6 => world.open(node),
                7 => {
                    world.close(node);
                    // The relay may have let go of what it kept for a device: of its messages only copies are made up for.
                    world.letters.retain(|it| it.to != node || it.is("text"));
                }
                8 => {
                    world.all[node].relay = dice.of(&["wss://one.test", "wss://two.test"]);
                    world.routes_changed(node);
                }
                _ => {
                    world.way = dice.of(&[|_: &Letter| Some(20), |it: &Letter| (!it.bytes.len().is_multiple_of(3)).then_some(700), |_: &Letter| None])
                }
            }
            world.wait(dice.of(&[10, 1000, MINUTE, HOUR]));
        }
        world.way = |_| Some(20);
        for &node in &all {
            world.all[node].up = true;
            world.all[node].relay = "wss://one.test";
            world.open(node);
        }
        world.wait(2 * HOUR);
        let sorted = |world: &mut World, node: usize| {
            let mut all: Vec<_> = world.words(node, with(node)).into_iter().map(|it| it.0.parse::<i32>().unwrap()).collect();
            all.sort_unstable();
            all
        };
        let there: Vec<_> = all.iter().map(|&node| sorted(&mut world, node)).collect();
        assert!(there.iter().all(|it| it.is_sorted_by(|a, b| a < b)), "none is there twice: {there:?}");
        assert_eq!(there[0], there[1], "seed {seed}");
        assert_eq!(there[2], there[3], "seed {seed}");
        // What did not fail is with the friend too.
        let failed: usize = all[..2].iter().map(|&node| world.shown(node, "@sam").iter().filter(|it| it.ends_with("Failed")).count()).sum();
        assert_eq!(failed, 0);
        assert_eq!(there[0], there[2], "seed {seed}");
        for &node in &all {
            let left = (world.kept(node, "friends_out").trim_matches(['[', ']']), world.kept(node, "copies_out"));
            assert_eq!(left, ("", ""), "seed {seed}");
        }
    }
}

#[test]
fn a_second_end_for_the_same_round_does_not_move_the_retry_time() {
    let mut world = World::new();
    let mac = world.add("maya", "mac", &["@sam"]);
    world.open(mac);
    world.wait(5000);
    let name = world.said(mac, since::ASK).last().unwrap().1.body.get("n").unwrap().clone();
    let end = envelope(world.core(mac), since::END, json!({"n": name, "e": 1, "c": 1, "d": "phone", "t": T0, "k": 0})).write();
    let received = |core: &mut Core| friends_heard(core, "maya", true, Some("hub-maya-phone"), Some("hub"), &end);
    assert!(world.turn(mac, received));
    let due = world.core(mac).friends.since.due();
    assert_eq!(due, Some(world.now + 150_000));
    world.wait(1000);
    assert!(world.turn(mac, received));
    assert_eq!(world.core(mac).friends.since.due(), due);
}
