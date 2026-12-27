//! The list's rules, each in its own words.
use super::people::{Way, key_of, merge, way};
use super::*;
use crate::time::{DAY, HOUR, MINUTE};

/// Some moment. Rows are so many minutes older than it.
const NOW: i64 = 1_000 * DAY;

fn row(key: &str, minutes: i64) -> Row {
    let address = key.strip_prefix("n:").unwrap_or_default().into();
    Row { key: key.into(), address, title: format!("Chat {key}"), at: NOW - minutes * MINUTE, ..Row::default() }
}
fn unread(key: &str, minutes: i64) -> Row {
    Row { unread: 1, ..row(key, minutes) }
}
/// A conversation of the phone's texts with one number.
fn text(id: i64, minutes: i64) -> Row {
    Row { address: format!("text:+1555{id}"), phone: true, ..row(&format!("t:{id}"), minutes) }
}

fn list(rows: impl IntoIterator<Item = Row>) -> List {
    let mut it = List::default();
    it.watch(true, NOW);
    rows.into_iter().for_each(|row| assert!(it.put(row, NOW)));
    it
}
fn order(it: &List) -> String {
    of(it, &Tab::Messages)
}
fn of(it: &List, tab: &Tab) -> String {
    it.keys(tab, "").join(" ")
}
fn section(id: &str) -> Section {
    Section { id: id.into(), ..Section::default() }
}
fn tagged(row: Row, tags: &[&str]) -> Row {
    Row { tags: tags.iter().map(|&it| it.into()).collect(), ..row }
}
fn tab(id: &str) -> Tab {
    Tab::Section(id.into())
}
fn count(it: &List, tab: &Tab) -> (u32, u32) {
    let Count { chats, unread } = it.count(tab);
    (chats, unread)
}

// The order.

#[test]
fn the_pinned_come_first_then_the_unread_then_the_newest_and_ties_go_by_key() {
    let pinned = |row| Row { pinned: true, ..row };
    let rows = [row("t:1", 1), unread("t:2", 50), row("s:b", 3), row("s:a", 3), pinned(row("t:3", 90)), pinned(unread("t:4", 99)), row("n:x:1", 2)];
    let it = list(rows.clone());
    assert_eq!(order(&it), "t:4 t:3 t:2 t:1 n:x:1 s:a s:b");
    assert_eq!(order(&list(rows.into_iter().rev())), order(&it), "however they came");
    assert_eq!(it.window(&Tab::Messages, "", 0, 9).pinned, (0, 2));
    // By UTF-16, as every version of the app sorts them.
    assert_eq!(order(&list([row("s:\u{ff5e}", 0), row("s:🚀", 0)])), "s:🚀 s:\u{ff5e}");
}

#[test]
fn a_muted_chat_is_not_brought_up() {
    let it = list([row("t:1", 1), Row { muted: true, ..unread("t:2", 5) }]);
    assert_eq!(order(&it), "t:1 t:2");
    assert_eq!(it.count(&Tab::Messages).unread, 1, "but counted");
}

#[test]
fn a_space_with_someone_in_its_call_is_the_newest() {
    let mut it = list([row("t:1", 0), Row { live: true, ..row("s:a", 900) }, unread("t:2", 9)]);
    assert_eq!(order(&it), "t:2 s:a t:1");
    it.put(row("s:a", 900), NOW);
    assert_eq!(order(&it), "t:2 t:1 s:a");
}

#[test]
fn a_chat_that_is_open_in_front_of_the_person_stands_as_read() {
    let mut it = list([row("t:1", 1), row("t:2", 5)]);
    let revision = it.rev();
    it.open(Some("t:1"), NOW);
    it.open(Some("t:2"), NOW);
    assert_eq!(it.rev(), revision, "switching between read chats needs no list update");
    it.put(unread("t:2", 4), NOW);
    assert_eq!(order(&it), "t:1 t:2");
    it.watch(false, NOW);
    assert_eq!(order(&it), "t:2 t:1", "nobody is looking");
    it.watch(true, NOW);
    it.open(None, NOW);
    assert_eq!(order(&it), "t:2 t:1");
}

#[test]
fn a_change_gives_its_row_another_number_and_no_other() {
    let mut it = list([row("t:1", 1), row("t:2", 5), row("t:3", 9)]);
    let revs = |it: &List| it.window(&Tab::Messages, "", 0, 9).rows.iter().map(|it| (it.row.key.clone(), it.rev)).collect::<BTreeMap<_, _>>();
    let (before, rev) = (revs(&it), it.rev());
    assert!(!it.put(row("t:3", 9), NOW), "nothing new");
    assert_eq!((revs(&it), it.rev()), (before.clone(), rev));
    assert!(it.put(unread("t:3", 0), NOW));
    let after = revs(&it);
    assert_eq!((after["t:1"], after["t:2"]), (before["t:1"], before["t:2"]));
    assert!(before.values().all(|it| *it != after["t:3"]) && it.rev() != rev);
    it.remove("t:3", NOW);
    it.put(row("t:3", 9), NOW);
    assert!(before.values().chain(after.values()).all(|rev| *rev != revs(&it)["t:3"]), "nor one that came back");
}

// The hold. Its longer days are in `recorded`.

#[test]
fn what_was_pressed_and_read_here_stays_for_a_while() {
    let mut it = list([row("t:1", 1), unread("t:2", 900)]);
    it.press("t:2", NOW);
    it.put(row("t:2", 900), NOW + 1000);
    assert_eq!((order(&it).as_str(), it.wake()), ("t:2 t:1", Some(NOW + 2 * MINUTE)));
    it.touch(NOW + MINUTE);
    it.finger(true, NOW + 2 * MINUTE);
    assert_eq!(it.wake(), None, "a finger is on it");
    it.finger(false, NOW + HOUR);
    it.tick(NOW + HOUR + 2 * MINUTE - 1);
    assert_eq!(order(&it), "t:2 t:1");
    it.tick(NOW + HOUR + 2 * MINUTE);
    assert_eq!((order(&it).as_str(), it.wake()), ("t:1 t:2", None));
}

#[test]
fn what_was_read_elsewhere_goes_to_its_place() {
    let mut it = list([row("t:1", 1), unread("t:2", 900), unread("t:3", 901)]);
    it.put(row("t:2", 900), NOW);
    assert_eq!(order(&it), "t:3 t:1 t:2");
    it.press("t:3", NOW);
    it.put(row("t:3", 901), NOW + 31_000);
    assert_eq!(order(&it), "t:1 t:2 t:3", "pressed too long ago");
}

#[test]
fn another_tab_or_a_search_ends_the_hold_and_a_chat_that_leaves_the_tab_does_so_alone() {
    let held = || {
        let mut it = list([row("t:1", 1), unread("t:2", 900)]);
        it.press("t:2", NOW);
        it.put(row("t:2", 900), NOW);
        assert_eq!(order(&it), "t:2 t:1");
        it
    };
    for (tab, finding) in [(Tab::Archive, false), (Tab::Messages, true)] {
        let mut it = held();
        it.look(Tab::Messages, false, NOW);
        assert_eq!(order(&it), "t:2 t:1", "as before");
        it.look(tab, finding, NOW);
        assert_eq!(order(&it), "t:1 t:2");
    }
    let mut it = held();
    it.put(Row { archived: true, ..row("t:2", 900) }, NOW);
    it.put(row("t:2", 900), NOW);
    assert_eq!(order(&it), "t:1 t:2");
}

#[test]
fn what_took_a_message_among_the_held_goes_to_its_place_with_the_last_of_them() {
    let mut it = list([unread("t:1", 5), unread("t:2", 900), row("t:3", 9)]);
    it.press("t:2", NOW);
    it.put(row("t:2", 900), NOW);
    it.put(row("t:3", 0), NOW);
    assert_eq!(order(&it), "t:3 t:1 t:2", "it is newer, and not under what is held");
    it.put(unread("t:2", 1), NOW);
    assert_eq!(order(&it), "t:2 t:1 t:3");
}

// What is snoozed, and what waits.

#[test]
fn a_snoozed_chat_is_away_until_its_time_and_then_at_the_top_until_it_is_opened() {
    let mut it = list([Row { pinned: true, ..row("t:1", 1) }, unread("t:2", 2)]);
    it.put(Row { snoozed: Some(NOW + HOUR), ..unread("t:3", 9) }, NOW);
    assert_eq!((order(&it).as_str(), it.wake()), ("t:1 t:2", Some(NOW + HOUR)));
    assert_eq!(it.keys(&Tab::Messages, "chat"), ["t:1", "t:2", "t:3"], "found all the same");
    assert_eq!(it.count(&Tab::Messages).unread, 2);
    let rev = |it: &List| it.line("t:3").unwrap().rev;
    let before = rev(&it);
    it.tick(NOW + HOUR);
    assert!(rev(&it) != before, "it says no longer when it comes back");
    assert_eq!((order(&it).as_str(), it.wake()), ("t:3 t:1 t:2", None));
    it.put(row("t:3", 9), NOW + HOUR);
    assert_eq!(order(&it), "t:1 t:2 t:3");
    // The Archive knows nothing of it.
    let away = |minutes| Row { snoozed: Some(NOW + HOUR), archived: true, ..row("t:5", minutes) };
    let mut it = list([away(9), Row { archived: true, ..row("t:4", 1) }]);
    assert_eq!((of(&it, &Tab::Archive).as_str(), it.wake()), ("t:4 t:5", None));
    it.remove("t:5", NOW);
    assert_eq!(of(&it, &Tab::Archive), "t:4");
}

#[test]
fn a_chat_waits_while_older_texts_are_still_being_read() {
    let mut it = list([row("n:x:1", 5), row("n:x:2", 50), unread("n:x:3", 60), Row { pinned: true, ..row("n:x:4", 70) }, row("s:a", 80)]);
    it.read_begin();
    it.read_lot(vec![text(1, 1), text(2, 90)], NOW - 20 * MINUTE, NOW);
    assert_eq!(order(&it), "n:x:4 n:x:3 t:1 n:x:1 t:2", "but for those that head the list, and the phone's own");
    it.read_lot(vec![text(3, 55)], NOW - 55 * MINUTE, NOW);
    assert_eq!(order(&it), "n:x:4 n:x:3 t:1 n:x:1 n:x:2 t:3 t:2");
    it.read_end(true, NOW);
    assert_eq!(order(&it), "n:x:4 n:x:3 t:1 n:x:1 n:x:2 t:3 s:a t:2");
    it.read_begin();
    it.read_lot(vec![text(1, 1)], NOW - MINUTE, NOW);
    assert_eq!(it.keys(&Tab::Messages, "").len(), 8, "all are here already");
}

#[test]
fn what_changed_since_a_reading_began_is_not_put_back_and_what_it_lacks_is_gone() {
    let mut it = list([row("t:900", 7), text(9, 8)]);
    it.read_begin();
    it.put(Row { said: "new".into(), ..text(1, 0) }, NOW);
    it.read_lot(vec![Row { said: "old".into(), ..text(1, 3) }, text(2, 4)], NOW - 4 * MINUTE, NOW);
    let said = |it: &List| it.line("t:1").unwrap().row.said.clone();
    assert_eq!(said(&it), "new");
    it.read_end(false, NOW);
    assert_eq!(order(&it), "t:1 t:2 t:900 t:9", "it broke off");
    it.read_begin();
    it.read_lot(vec![Row { said: "old".into(), ..text(1, 3) }], NOW - 4 * MINUTE, NOW);
    it.read_end(true, NOW);
    assert_eq!((said(&it).as_str(), order(&it).as_str()), ("old", "t:1 t:900"), "the newest was deleted; a friend's is none of the phone's");
}

// Windows and searches.

#[test]
fn a_text_longer_than_anyone_reads_is_cut() {
    let long = "🚀".repeat(1_000_000);
    let it = list([Row { title: long.clone(), said: long.clone(), draft: long.clone(), names: vec![long], ..row("t:1", 1) }]);
    let line = it.line("t:1").unwrap();
    assert!([&line.row.title, &line.row.said, &line.row.draft, &line.row.names[0]].iter().all(|it| units::length(it) == LONGEST));
}

#[test]
fn a_window_is_a_part_of_a_tab_and_says_how_many_there_are() {
    let it = list((0..9).map(|n| row(&format!("t:{n}"), n)));
    let some = it.window(&Tab::Messages, "", 7, 5);
    assert_eq!((some.total, some.rows.len(), some.rows[0].row.key.as_str()), (9, 2, "t:7"));
    assert_eq!(it.window(&Tab::Messages, "", 40, usize::MAX).rows, []);
    assert_eq!((it.position(&Tab::Messages, "", "t:7"), it.position(&Tab::Archive, "", "t:7")), (Some(7), None));
}

#[test]
fn a_chat_is_found_by_its_names_its_words_its_draft_and_its_numbers() {
    let mia =
        Row { title: "Mia, Jo".into(), names: vec!["Mia Çelik".into()], numbers: vec!["+1 (555) 010-7788".into(), "@jo".into()], ..row("t:1", 1) };
    let it = list([Row { said: "It’s LATE".into(), draft: "on my way".into(), ..mia }, row("t:2", 2)]);
    for find in ["mia, jo", " ÇELIK ", "it's late", "MY WAY", "0107788", "(555) 01"] {
        assert_eq!(it.keys(&Tab::Messages, find), ["t:1"], "{find}");
    }
    for find in ["late on", "88", "7788555", "jo mia"] {
        assert_eq!(it.keys(&Tab::Messages, find), [""; 0], "{find}");
    }
    assert_eq!(it.keys(&Tab::Messages, " \n ").len(), 2, "nothing is looked for");
}

#[test]
fn a_workspaces_channel_is_in_its_networks_tab_and_found() {
    let it = list([Row { workspace: true, ..unread("n:slack:c", 1) }, row("n:slack:dm", 2)]);
    assert_eq!((order(&it).as_str(), of(&it, &Tab::Others).as_str()), ("n:slack:dm", "n:slack:dm"));
    assert_eq!(it.keys(&Tab::Messages, "chat"), ["n:slack:c", "n:slack:dm"]);
    let slack = Tab::Network("slack".into());
    assert_eq!(of(&it, &slack), "n:slack:c n:slack:dm");
    assert_eq!((count(&it, &slack), count(&it, &Tab::Messages)), ((2, 1), (1, 0)));
}

#[test]
fn a_chat_that_waits_for_the_human_check_is_nowhere_but_where_the_person_put_it_away() {
    let mut it = list([Row { held: true, ..unread("n:x:1", 1) }]);
    for tab in [Tab::Messages, Tab::Others, Tab::Archive, Tab::Network("x".into())] {
        assert_eq!((it.keys(&tab, "").len(), it.keys(&tab, "chat").len(), count(&it, &tab)), (0, 0, (0, 0)), "{tab:?}");
    }
    it.put(Row { held: true, archived: true, ..unread("n:x:1", 1) }, NOW);
    assert_eq!(count(&it, &Tab::Archive), (1, 1));
}

#[test]
fn archived_here_alone_stays_on_the_network_but_is_counted_only_in_the_archive() {
    let local = |held| Row { archived: true, local_archive: true, held, ..unread("n:x:here", 1) };
    let remote = Row { archived: true, ..unread("n:x:there", 2) };
    let mut it = list([local(false), remote]);
    let network = Tab::Network("x".into());
    assert_eq!(order(&it), "");
    assert_eq!(of(&it, &network), "n:x:here");
    assert_eq!(count(&it, &network), (1, 0));
    assert_eq!(count(&it, &Tab::Archive), (2, 2));
    it.put(local(true), NOW);
    assert_eq!(of(&it, &network), "");
    assert_eq!(count(&it, &Tab::Archive), (2, 2));
}

#[test]
fn the_archive_has_its_own_and_counts_no_space() {
    let away = |row| Row { archived: true, ..row };
    let it = list([away(unread("t:1", 9)), away(row("n:x:1", 1)), away(unread("s:a", 2)), row("t:2", 3)]);
    assert_eq!((order(&it).as_str(), of(&it, &Tab::Archive).as_str()), ("t:2", "s:a t:1 n:x:1"));
    assert_eq!((count(&it, &Tab::Archive), of(&it, &Tab::Network("x".into())).as_str()), ((3, 1), ""));
}

// Sections.

#[test]
fn a_section_takes_its_chats_out_of_messages_and_has_them_newest_first() {
    let mut it = list([]);
    it.set_sections(vec![section("codes")], true, "", NOW);
    let pinned = Row { pinned: true, ..row("t:1", 9) };
    for row in [pinned, row("t:2", 3), unread("t:3", 50)] {
        it.put(tagged(row, &["codes", "no such section"]), NOW);
    }
    it.put(row("t:4", 5), NOW);
    assert_eq!((order(&it).as_str(), of(&it, &tab("codes")).as_str()), ("t:4", "t:3 t:2 t:1"));
    assert_eq!((count(&it, &tab("codes")), count(&it, &Tab::Messages), count(&it, &Tab::Hidden)), ((3, 1), (1, 0), (0, 0)));
    assert_eq!(it.keys(&Tab::Messages, "chat").len(), 4, "a search looks through all");
    assert_eq!(it.keys(&tab("codes"), "chat t:4"), [""; 0]);
    it.set_sections(vec![], true, "", NOW);
    assert_eq!((order(&it).as_str(), count(&it, &tab("codes"))), ("t:1 t:3 t:2 t:4", (0, 0)));
}

#[test]
fn the_filter_hides_kinds_and_what_has_none() {
    let promo = |shown| Section { filter: true, shown, ..section("promo") };
    let mut it = list([tagged(unread("t:1", 1), &["promo"]), unread("t:2", 2), tagged(unread("n:x:1", 3), &["promo"]), unread("s:a", 4)]);
    it.set_sections(vec![promo(false)], true, "", NOW);
    assert_eq!((order(&it).as_str(), of(&it, &Tab::Hidden).as_str(), of(&it, &Tab::Network("x".into())).as_str()), ("t:2 s:a", "t:1 n:x:1", ""));
    assert_eq!(it.count(&Tab::Messages).unread, 3, "another app's is counted, as Mark all read reads it");
    it.set_sections(vec![promo(true)], false, "", NOW);
    assert_eq!((order(&it).as_str(), of(&it, &Tab::Hidden).as_str()), ("t:1 n:x:1 s:a", "t:2"), "a space is never hidden");
}

#[test]
fn what_the_person_filed_comes_before_every_rule() {
    let mut it = list([]);
    it.set_sections(vec![section("codes"), section("bills")], true, "", NOW);
    it.put(tagged(row("t:1", 1), &["bills", "codes"]), NOW);
    it.put(row("s:a", 1), NOW);
    let section = |it: &List| it.line("t:1").unwrap().section.clone().unwrap_or_default();
    assert_eq!(section(&it), "codes", "the first that takes it");
    for (to, filed) in [(Some("bills"), "1:bills"), (None, "1:"), (Some("codes"), "")] {
        assert_eq!((it.file("t:1", to, NOW).as_deref(), section(&it).as_str()), (Some(filed), to.unwrap_or_default()));
    }
    assert_eq!((it.file("s:a", None, NOW), it.file("t:9", None, NOW)), (None, None));
    it.set_sections(vec![super::Section { id: "codes".into(), ..Default::default() }], true, "1:gone,x:y,2", NOW);
    assert_eq!(section(&it), "codes", "that section isn't there");
}

#[test]
fn never_spam_comes_before_spam() {
    let scam = Row { scam: true, ..row("n:x:1", 1) };
    let mut it = list([scam.clone(), Row { trusted: true, ..scam.clone() }, tagged(Row { trusted: true, ..row("n:x:3", 1) }, &["spam"])]);
    let spam = Section { filter: true, quiet: true, ..section("spam") };
    it.set_sections(vec![section("codes"), spam], true, "", NOW);
    assert_eq!((order(&it).as_str(), of(&it, &Tab::Hidden).as_str()), ("n:x:1 n:x:3", ""));
    it.put(tagged(scam, &["codes"]), NOW);
    assert_eq!(of(&it, &tab("spam")), "n:x:1", "whatever else it is");
}

#[test]
fn another_developers_section_has_only_what_it_may_act_on() {
    let foreign = |id| Section { foreign: true, shown: true, ..section(id) };
    let kind = Section { filter: true, shown: true, ..section("news") };
    let all = |paused| vec![kind.clone(), foreign("parcels"), Section { paused, ..foreign("bills") }];
    let open = Row { packs: true, ..tagged(unread("t:1", 1), &["news", "parcels"]) };
    let mut it = list([open.clone()]);
    it.set_sections(all(false), true, "", NOW);
    assert_eq!([&Tab::Messages, &tab("news"), &tab("parcels")].map(|tab| of(&it, tab)), ["t:1"; 3], "shown there besides");
    assert_eq!((count(&it, &tab("news")), count(&it, &tab("parcels"))), ((1, 1), (1, 0)), "and counted once as unread");
    it.put(Row { packs: false, ..open.clone() }, NOW);
    assert_eq!(of(&it, &tab("parcels")), "");
    it.set_sections(vec![Section { quiet: true, ..kind.clone() }, foreign("parcels")], true, "", NOW);
    it.put(open.clone(), NOW);
    assert_eq!(of(&it, &tab("parcels")), "", "nor what the app hides unasked");

    it.set_sections(all(false), true, "1:bills", NOW);
    assert_eq!((of(&it, &tab("bills")), of(&it, &tab("parcels"))), ("t:1".into(), String::new()), "filed by hand it is in one");
    it.put(Row { packs: false, ..open.clone() }, NOW);
    assert_eq!(of(&it, &tab("news")), "t:1", "no longer its to have");
    it.put(open, NOW);
    it.set_sections(all(true), true, "1:bills", NOW);
    assert_eq!(of(&it, &tab("news")), "t:1", "stopped");
}

#[test]
fn a_filed_chat_makes_no_sound_where_the_filter_hides_it() {
    let mut it = list([]);
    let kind = |id, shown| Section { filter: true, shown, ..section(id) };
    it.set_sections(vec![section("codes"), kind("news", true), kind("spam", false)], true, "1:codes,2:news,-3:spam,4:,5:gone", NOW);
    let mut all = it.hushed();
    all.sort_unstable();
    assert_eq!(all, [(-3, true), (1, false), (2, false), (4, false)]);
}

// One person's chats.

/// Mia on two apps and by text, linked in that order.
fn mia() -> List {
    let mut it = list([unread("n:x:1", 30), unread("n:y:1", 10), text(1, 20), row("n:x:2", 5)]);
    let person = it.link("x:1", "y:1", NOW);
    assert_eq!(it.link("text:+15551", "x:1", NOW), person);
    it
}
fn person(it: &List) -> String {
    key_of(it.links().person_of("x:1").unwrap())
}

#[test]
fn linked_chats_are_one_row_in_messages_and_each_its_own_elsewhere() {
    let mut it = mia();
    let key = person(&it);
    assert_eq!(order(&it), format!("{key} n:x:2"));
    let shown = it.window(&Tab::Messages, "", 0, 1).rows.remove(0);
    assert_eq!((shown.row.title.as_str(), shown.row.at, shown.row.unread), ("Chat n:x:1", NOW - 10 * MINUTE, 2));
    assert_eq!(shown.chats, ["n:x:1", "n:y:1", "t:1"]);
    assert_eq!(it.count(&Tab::Messages).unread, 1, "counted once");
    assert_eq!(of(&it, &Tab::Network("x".into())), "n:x:2 n:x:1");
    assert_eq!(it.count(&Tab::Others).chats, 4);
    assert_eq!(it.keys(&Tab::Messages, "n:y:1"), [&key], "found by what any of them is called");
    // A message in one of them is one in the row.
    it.put(Row { said: "hi".into(), ..unread("n:x:1", 0) }, NOW);
    let shown = it.window(&Tab::Messages, "", 0, 1).rows.remove(0);
    assert_eq!((shown.row.said.as_str(), shown.row.at), ("hi", NOW));

    it.unlink("y:1", NOW);
    assert_eq!(order(&it), format!("{key} n:y:1 n:x:2"));
    it.unlink("x:1", NOW);
    assert_eq!(order(&it), "n:x:1 n:y:1 n:x:2 t:1", "one that would be alone is let go too");
}

#[test]
fn a_person_with_one_chat_here_is_that_chat() {
    let mut it = mia();
    let key = person(&it);
    it.remove("t:1", NOW);
    it.put(Row { held: true, ..unread("n:y:1", 10) }, NOW);
    assert_eq!(order(&it), "n:x:1 n:x:2");
    it.put(unread("n:y:1", 10), NOW);
    assert_eq!(order(&it), format!("{key} n:x:2"));
    it.read_links("", NOW);
    assert_eq!(order(&it), "n:y:1 n:x:1 n:x:2");
}

#[test]
fn a_person_is_archived_once_all_of_their_chats_are() {
    let mut it = mia();
    let key = person(&it);
    let away = |row| Row { archived: true, ..row };
    it.put(away(text(1, 20)), NOW);
    it.put(away(unread("n:y:1", 10)), NOW);
    let shown = it.window(&Tab::Messages, "", 0, 1).rows.remove(0);
    assert_eq!((&shown.row.key, shown.row.at, shown.row.unread), (&key, NOW - 30 * MINUTE, 1), "made of the one that isn't");
    assert_eq!(of(&it, &Tab::Archive), "");
    it.put(away(unread("n:x:1", 30)), NOW);
    assert_eq!((order(&it), of(&it, &Tab::Archive)), ("n:x:2".into(), key));
    assert_eq!(count(&it, &Tab::Archive), (1, 1));
}

#[test]
fn an_answer_goes_where_the_last_word_was_unless_another_was_chosen_since() {
    let mut it = mia();
    let id = it.links().person_of("x:1").unwrap().to_owned();
    assert_eq!((it.target(&id), it.target("nobody")), (Some("y:1"), None));
    assert!(!it.choose(&id, "y:1", NOW), "there already");
    assert!(it.choose(&id, "x:1", NOW));
    assert_eq!(it.target(&id), Some("x:1"));
    it.put(Row { at: NOW + 1, ..row("n:y:1", 0) }, NOW + 1);
    assert_eq!(it.target(&id), Some("y:1"), "something newer came there");
    assert!(it.choose(&id, "x:1", NOW + 1), "chosen again");
    assert_eq!(it.target(&id), Some("x:1"));
    it.remove("n:x:1", NOW + 1);
    assert_eq!(it.target(&id), Some("y:1"), "it is no longer here");
}

#[test]
fn a_username_is_never_sent_a_plain_text() {
    assert_eq!(way("text:@mia", true), Some(Way::Uplink { to: "@mia", or_text: false }));
    assert_eq!(way("text:@mia", false), Some(Way::Uplink { to: "@mia", or_text: false }), "nor when they are no friend any more");
    assert_eq!(way("text:+1555", true), Some(Way::Uplink { to: "+1555", or_text: true }));
    assert_eq!(way("text:+1555", false), Some(Way::Text("+1555")));
    assert_eq!((way("matrix:!a:b", false), way("+1555", true)), (Some(Way::App("matrix", "!a:b")), None));
}

#[test]
fn a_link_is_written_later_than_all_there_is() {
    let mut links = Links::default();
    links.read(&format!("{}\u{1e}m:x:1\u{1e}mia", i64::MAX));
    links.unlink("x:1", 5);
    assert_eq!(links.person_of("x:1"), None, "whatever another device's clock said");
    links.link("x:1", "y:1", 5);
    links.link("x:1", "x:1", 5);
    let mut links = Links::default();
    links.link("x:1", "y:1", 100);
    let first = links.text().to_owned();
    links.unlink("x:1", 5);
    assert_eq!(merge(links.text(), &first), merge(&first, links.text()));
    assert!(merge(links.text(), &first).starts_with("102\u{1e}m:x:1\u{1e}\u{1f}103"), "{:?}", links.text());
}

// Whatever comes.

/// A small generator, the same at every run.
struct Dice(u64);
impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % sides
    }
}

/// Every tab's counts and rows, worked out from nothing.
fn check(it: &List) {
    let sections = ["codes", "promo", "spam", "bills"].map(tab);
    let networks = ["x", "y"].map(|id| Tab::Network(id.into()));
    assert_eq!(it.lines.len(), it.places.len());
    for tab in [Tab::Messages, Tab::Others, Tab::Hidden, Tab::Archive].iter().chain(&sections).chain(&networks) {
        let all: Vec<_> = it.lines.values().filter(|line| it.is_in(tab, line, false)).collect();
        let is_counted = |it2: &&Line| it2.row.unread > 0 && it.counts_in(tab, it2);
        let counted = it.lines.values().filter(is_counted).count();
        assert_eq!(count(it, tab), (all.len() as u32, counted as u32), "{tab:?}");
        let window = it.window(tab, "", 0, 99);
        assert!(window.rows.len() == window.total && window.total <= all.len());
        assert!(window.rows.iter().all(|it| it.row.archived == (*tab == Tab::Archive) && !it.row.is_kept_back()));
    }
    // Each chat that can be seen is in Messages or the Archive once: by itself, or in its person's row.
    let (messages, archive) = (it.keys(&Tab::Messages, " "), it.keys(&Tab::Archive, ""));
    for line in it.lines.values().filter(|it| !it.row.is_kept_back() && it.chats.is_empty()) {
        let is_linked = it.addresses.get(&line.row.address) == Some(&line.row.key);
        let person = it.links.person_of(&line.row.address).map(key_of).filter(|key| is_linked && it.places.contains_key(key));
        assert_eq!(line.folded, person.is_some(), "{:?}", line.row);
        let key = person.unwrap_or(line.row.key.clone());
        let is_shown = messages.contains(&key.as_str()) || it.floor.is_some();
        let is_there = archive.contains(&key.as_str()) || is_shown || line.asleep || line.section.is_some() || line.row.workspace;
        assert!(is_there || !it.sections.shows(None), "{:?}", line.row);
    }
}

#[test]
fn whatever_comes_the_counts_are_those_of_the_rows_and_no_chat_is_lost() {
    let odd = ["", ":", "n:", "n:x", "t:x", "n::", "s:", "m:", "\u{1f}", "n:linked", "t:99999999999999999999", "🚀\u{1e}"];
    for seed in 0..60 {
        let mut dice = Dice(seed);
        let mut it = List::default();
        let mut now = NOW;
        for _ in 0..250 {
            now += dice.roll(40) as i64 * 1000;
            let keys = ["t:1", "t:2", "n:x:1", "n:x:2", "n:y:1", "n:y:2", "s:a", "t:3"];
            let key = if dice.roll(12) == 0 { odd[dice.roll(12) as usize] } else { keys[dice.roll(8) as usize] };
            let (one, other) = (keys[dice.roll(8) as usize], keys[dice.roll(8) as usize]);
            match dice.roll(16) {
                0..=6 => {
                    let mut yes = |of| dice.roll(of) == 0;
                    let tags = ["codes", "promo", "spam", "bills", "?"].into_iter().filter(|_| yes(5)).map(Into::into).collect();
                    let [pinned, muted, archived, held, workspace, scam, trusted, packs, live] = [5, 5, 4, 8, 9, 6, 6, 2, 9].map(&mut yes);
                    let snoozed = [now - 5000, now, now + 9000, i64::MAX].get(dice.roll(24) as usize).copied();
                    let at = [now - dice.roll(9000) as i64 * 1000, i64::MAX, i64::MIN][dice.roll(40).saturating_sub(37) as usize];
                    let unread = [0, 0, 1, u32::MAX][dice.roll(4) as usize];
                    let title = "é🚀".repeat([1, 2000][dice.roll(30).saturating_sub(28) as usize]);
                    let row = Row {
                        key: key.into(),
                        address: if dice.roll(9) == 0 { one } else { key }.into(),
                        title,
                        at,
                        unread,
                        pinned,
                        muted,
                        archived,
                        held,
                        workspace,
                        ..Row::default()
                    };
                    it.put(Row { snoozed, tags, scam, trusted, packs, live, phone: key.starts_with('t'), ..row }, now);
                }
                7 => it.remove(key, now),
                8 => _ = it.link(one, other, now),
                9 => it.unlink(one, now),
                10 => {
                    it.press(key, now);
                    it.finger(dice.roll(2) == 0, now);
                }
                11 => it.watch(dice.roll(3) > 0, now),
                12 => it.open(Some(key), now),
                13 => {
                    let all = ["codes", "promo", "spam", "bills"].into_iter().filter(|_| dice.roll(4) > 0).collect::<Vec<_>>();
                    let mut yes = || dice.roll(2) == 0;
                    let of = |id: &str| Section {
                        filter: id != "codes" && id != "bills",
                        shown: yes(),
                        quiet: yes(),
                        foreign: id == "bills",
                        paused: yes(),
                        id: id.into(),
                    };
                    let all = all.into_iter().map(of).collect();
                    it.set_sections(all, dice.roll(3) > 0, "1:codes,2:,:,3:3:3,-5:promo,9,,x:1", now);
                }
                14 => _ = it.file(key, ["codes", "?", ""].get(dice.roll(4) as usize).copied(), now),
                _ => {
                    it.read_begin();
                    it.read_lot(vec![text(1, 3), text(4, 9)], now - 5 * MINUTE, now);
                    if dice.roll(2) == 0 {
                        it.read_end(dice.roll(2) == 0, now);
                    }
                }
            }
            assert!(it.wake().is_none_or(|wake| wake > now), "or it would be woken for ever");
            check(&it);
        }
        let _ = it.window(&Tab::Messages, "é🚀é", 0, 5);
    }
}

#[test]
fn whatever_the_links_say_two_devices_end_with_the_same() {
    let pieces = ["\u{1f}", "\u{1e}", "m:x:1", "v:p", "p", "-9", "7", "9223372036854775807", "9999999999999999999999", "m:", "🚀", ""];
    for seed in 0..400 {
        let mut dice = Dice(seed);
        let mut some = || (0..dice.roll(40)).map(|_| pieces[dice.roll(12) as usize]).collect::<String>();
        let (a, b) = (some(), some());
        assert_eq!(merge(&a, &b), merge(&b, &a));
        assert_eq!(merge(&merge(&a, &b), &b), merge(&a, &b));
        let mut links = Links::default();
        links.read(&a);
        links.link("x:1", "y:1", 5);
        assert_eq!(links.person_of("x:1"), links.person_of("y:1"));
        let _ = (links.text(), way(&a, true));
    }
}

/// How long it takes with ten thousand chats: `cargo test --release --lib -- --ignored --nocapture ten_thousand_chats`.
#[test]
#[ignore = "it measures"]
fn ten_thousand_chats() {
    let words = ["see you at seven", "the parcel is on its way", "Жду тебя", "tea?", "don’t be late", "🚀 on my way"];
    let chat = |n: usize| {
        let key = ["t:", "n:telegram:", "n:discord:"][n % 3].to_owned() + &n.to_string();
        let title = format!("{} {n}", ["Maya Chen", "Zoë", "Ривера Ана", "Ben"][n % 4]);
        let packs = n.is_multiple_of(3);
        let tags = if n.is_multiple_of(11) { vec!["news".into()] } else { vec![] };
        let numbers = if packs { vec![format!("+1555{n:07}")] } else { vec![] };
        let address = if packs { format!("text:+1555{n:07}") } else { key[2..].into() };
        Row {
            address,
            title,
            numbers,
            packs,
            tags,
            said: words[n % 6].into(),
            unread: u32::from(n.is_multiple_of(40)),
            pinned: n.is_multiple_of(2500),
            ..row(&key, n as i64)
        }
    };
    let timed = |name: &str, times: usize, act: &mut dyn FnMut(usize)| {
        let best = (0..3).map(|_| {
            let from = std::time::Instant::now();
            (0..times).for_each(&mut *act);
            from.elapsed() / times as u32
        });
        println!("{name}: {:?}", best.min().unwrap());
    };
    let mut it = List::default();
    it.set_sections(vec![Section { filter: true, ..section("news") }, section("codes")], true, "", NOW);
    timed("all of them", 1, &mut |_| {
        it = List::default();
        (0..10_000).for_each(|n| _ = it.put(chat(n), NOW));
    });
    it.watch(true, NOW);
    timed("a window", 200, &mut |n| assert_eq!(it.window(&Tab::Messages, "", n, 30).rows.len(), 30));
    timed("a network's window", 200, &mut |n| assert_eq!(it.window(&Tab::Network("discord".into()), "", n, 30).rows.len(), 30));
    timed("a search", 200, &mut |_| assert!(it.window(&Tab::Messages, "parcel", 0, 30).total > 1_000));
    timed("a search that finds nothing", 200, &mut |_| assert_eq!(it.window(&Tab::Messages, "no such words", 0, 30).total, 0));
    let mut sent = 0;
    timed("a message in one", 5_000, &mut |_| {
        sent += 1;
        let row = Row { said: format!("new {sent}"), at: NOW + sent as i64, ..chat(sent * 7919 % 10_000) };
        assert!(it.put(row, NOW));
    });
}
