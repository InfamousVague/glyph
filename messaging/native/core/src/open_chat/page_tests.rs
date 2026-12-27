//! The chats that are open in a core that runs, as the pages that show them have them.
use super::later::*;
use super::rows::{Reaction, Row};
use super::*;
use crate::calls::Outcome;
use crate::chats::*;
use crate::running::QUESTIONS;
use crate::running::tests::Device;
use crate::time::MINUTE;
use crate::wire::{In, Put, Take};

const NOW: i64 = 1_800_000_000_000;

/// A page as it draws its rows, who is told only what changed: how each is known, and its words where the core has them.
struct Page {
    device: Device,
    rows: Vec<OpenRow>,
    /// How many rows it was told of so far, and everything else.
    told: usize,
    news: Vec<OpenNews>,
}

fn page(open: impl FnOnce(&mut Device)) -> Page {
    let mut device = Device::new([]);
    device.now = NOW;
    device.feed(1, |core, first, _, out| {
        if let Some(news) = open_chat_rows(core, first, 1) {
            news.put(out);
        }
        Outcome::Done
    });
    open(&mut device);
    let mut page = Page { device, rows: Vec::new(), told: 0, news: Vec::new() };
    page.look();
    page
}

impl Page {
    fn turn<T>(&mut self, what: impl FnOnce(&mut Core) -> T) -> T {
        let said = self.device.turn(what);
        self.look();
        said
    }
    fn look(&mut self) {
        for seen in std::mem::take(&mut self.device.seen) {
            let news = OpenNews::take(&mut In::new(&seen.what)).unwrap();
            self.told += news.rows.len();
            self.rows.retain(|it| !news.gone.contains(&it.key) && news.rows.iter().all(|new| new.key != it.key));
            news.rows.iter().for_each(|it| self.rows.insert(it.index as usize, it.clone()));
            self.news.push(news);
        }
        let Some(page) = self.device.core.open_chats.of(1) else { return };
        let drawn = |it: &Row| (it.key.clone(), it.said.key.clone(), it.look.clone());
        let rows: Vec<_> = page.rows.rows().filter(|_| page.known).map(drawn).collect();
        assert_eq!(self.rows.iter().map(|it| (it.key.clone(), it.message.clone(), it.look.clone())).collect::<Vec<_>>(), rows);
    }
    /// The words shown, the newest first.
    fn words(&self) -> Vec<&str> {
        self.rows.iter().map(|it| it.own.as_ref().map_or(it.key.as_str(), |own| own.body.as_str())).collect()
    }
    /// How many rows a turn told of.
    fn tells(&mut self, what: impl FnOnce(&mut Core)) -> usize {
        self.told = 0;
        self.turn(what);
        self.told
    }
}

/// A conversation with this many messages, one each hour before now, and its page open on the newest `most`.
fn with_maya(messages: i64, most: u32) -> (Page, i64) {
    let mut thread = 0;
    let page = page(|device| {
        thread = device.turn(|core| {
            for n in 0..messages {
                chat_in(core, "@maya", &n.to_string(), NOW - (messages - n) * 60 * MINUTE, false, Some(&format!("m{n}")));
            }
            chat_with(core, "@maya")
        });
        device.turn(|core| open_chat(core, 1, Some(thread), ChatKind::Friend, true, most, vec![]));
    });
    (page, thread)
}

/// A message of a chat that the core does not have.
fn said(key: &str, at: i64, words: &str) -> Said {
    let (key, who, words) = (key.into(), "+1555".into(), words.into());
    let (via, reactions) = (String::new(), Vec::new());
    Said { key, at, who, via, flat: false, stage: Stage::Came, words, files: false, line: false, read: false, edited: false, reactions }
}
fn sends(at: i64, words: &str) -> Said {
    Said { stage: Stage::Sending, ..said("sending", at, words) }
}

#[test]
fn a_conversation_is_read_back_from_its_newest_end() {
    let (mut page, thread) = with_maya(30, 10);
    assert_eq!((page.told, page.rows.len(), page.words()[0], page.words()[9]), (10, 10, "29", "20"));
    assert!(page.news[0].older && page.news[0].fresh.is_none() && page.news[0].play.is_empty());
    page.turn(|core| open_chat_older(core, 1, 15));
    // The one that was the oldest is no longer the first of its day, maybe, nor of what was said in one go.
    assert_eq!((page.rows.len(), page.words()[24]), (25, "5"));
    assert!(page.told <= 26);
    page.turn(|core| open_chat_older(core, 1, 15));
    assert_eq!((page.rows.len(), page.words()[29]), (30, "0"));
    assert!(!page.news.last().unwrap().older);
    page.turn(|core| open_chat_older(core, 1, 15));
    assert_eq!(page.rows.len(), 30);
    page.turn(|core| chats_delete(core, vec![thread]));
    assert_eq!(page.words(), [""; 0]);
}

#[test]
fn what_changes_in_a_conversation_is_told_and_nothing_else() {
    let (mut page, thread) = with_maya(30, 10);
    let id = |page: &Page, words: &str| page.rows.iter().find_map(|it| it.own.clone().filter(|it| it.body == words)).unwrap().id;
    assert_eq!(page.tells(|core| _ = chat_in(core, "@ben", "Hi", NOW, true, None)), 0);
    let told = page.tells(|core| _ = chat_in(core, "@maya", "wow", NOW, true, None));
    assert_eq!((told, page.words()[0]), (1, "wow"), "nobody had just said something");
    let news = page.news.last().unwrap();
    assert_eq!((news.fresh.as_ref(), news.play.len()), (Some(&page.rows[0].key), 1));
    // A reaction, and what an older device passes on, which is before all that is shown.
    let told = page.tells(|core| _ = chat_in(core, "@maya", "Loved “25”", NOW + 1, true, None));
    assert_eq!((told, page.rows.len(), page.rows[5].look.reactions.len()), (1, 11, 1));
    assert_eq!(page.tells(|core| _ = chat_in(core, "@maya", "older", NOW - 1000 * 60 * MINUTE, false, Some("x"))), 0);
    // One that is written here, on its way, sent and read; and one that is deleted.
    page.turn(|core| _ = chat_out(core, "@maya", "Yes", None, Some("y"), None));
    let yes = id(&page, "Yes");
    assert_eq!(page.tells(|core| chat_state(core, yes, ChatState::Delivered)), 1);
    assert_eq!((page.words()[0], page.rows[0].look.status), ("Yes", Some(rows::RowStatus::Stage)));
    let gone = id(&page, "27");
    page.turn(|core| _ = chat_delete_row(core, gone));
    assert_eq!(page.words()[..5], ["Yes", "wow", "29", "28", "26"]);
    // Drafts and marks are none of its rows.
    assert_eq!(page.tells(|core| chat_draft(core, thread, "maybe")), 0);
    page.turn(|core| open_chat_end(core, 1));
    assert_eq!(page.tells(|core| _ = chat_in(core, "@maya", "Bye", NOW + 2, true, None)), 0);
}

#[test]
fn rows_that_are_put_in_another_order_are_shown_in_it() {
    let (mut page, _) = with_maya(5, 3);
    // More between two than there are places, so that others have to move.
    for n in 0..40 {
        page.turn(|core| _ = chat_in(core, "@maya", &format!("between {n}"), NOW - 90 * MINUTE + n, false, Some(&format!("b{n}"))));
    }
    assert_eq!((page.words()[0], page.words()[1], page.words()[40], page.rows.len()), ("4", "between 39", "between 0", 43));
}

#[test]
fn a_message_keeps_its_row_from_the_box_to_the_other_side() {
    let (mut page, _) = with_maya(3, 10);
    page.turn(|core| open_chat_sends(core, 1, sends(NOW, "Yes")));
    let row = page.rows[0].clone();
    assert_eq!((row.key.as_str(), row.own, page.device.wake), ("sending", None, Some(NOW + 2 * MINUTE + 1)));
    page.turn(|core| _ = chat_out(core, "@maya", "Yes", None, Some("y"), None));
    assert_eq!((page.rows[0].key.as_str(), page.words()[0], page.rows.len()), ("sending", "Yes", 4));
    assert_eq!((&page.news.last().unwrap().settled, page.device.wake), (&vec!["sending".to_string()], None));
    // One that is never heard of goes by itself.
    page.turn(|core| open_chat_sends(core, 1, Said { key: "lost".into(), ..sends(NOW, "No") }));
    page.device.wait(3 * MINUTE, |_| {});
    page.look();
    assert_eq!((page.rows.len(), &page.news.last().unwrap().settled), (4, &vec!["lost".to_string()]));
}

#[test]
fn messages_from_elsewhere_are_handed_over_once() {
    let mut page = page(|device| device.turn(|core| open_chat(core, 1, None, ChatKind::Texts, true, 0, vec![])));
    page.turn(|core| open_chat_sends(core, 1, sends(NOW, "Too soon")));
    page.turn(|core| open_chat_put(core, 1, vec![], vec!["sending"], None));
    assert!(!page.turn(|core| open_chat_read(core, 1)));
    assert_eq!(page.news, [], "nothing is known yet, which is not that there is nothing");
    page.turn(|core| open_chat_put(core, 1, vec![], vec![], Some(false)));
    assert_eq!((page.news.len(), page.news[0].whole, page.rows.len()), (1, true, 0));
    page.turn(|core| open_chat_put(core, 1, vec![said("1", NOW, "Hi"), said("2", NOW + 60 * MINUTE, "Bye")], vec![], Some(true)));
    assert_eq!((page.words(), page.rows[1].own.clone(), page.news[1].older), (vec!["2", "1"], None, true));
    assert_eq!(page.tells(|core| open_chat_put(core, 1, vec![said("1", NOW, "Hi")], vec![], Some(true))), 0);
    let by = |emoji: &str| vec![Reaction { emoji: emoji.into(), by: "?".into(), at: NOW, count: 1 }];
    assert_eq!(page.tells(|core| open_chat_put(core, 1, vec![Said { reactions: by("❤️"), ..said("1", NOW, "Hi") }], vec!["2"], Some(true))), 1);
    assert_eq!((page.words(), page.rows[0].look.reactions.len()), (vec!["1"], 1));
    // Which are new is noted once, before they are read.
    assert!(page.turn(|core| open_chat_read(core, 1)));
    assert!(page.rows[0].look.new_from);
}

#[test]
fn a_chat_that_is_found_to_be_another_kind_keeps_its_rows() {
    let mut page = page(|device| {
        device.turn(|core| open_chat(core, 1, None, ChatKind::Texts, false, 0, vec![]));
        let all = vec![said("1", NOW, "Hi"), said("2", NOW + MINUTE, "Loved “Hi”")];
        device.turn(|core| open_chat_put(core, 1, all, vec![], Some(false)));
    });
    assert_eq!(page.words(), ["2", "1"]);
    page.turn(|core| open_chat_as(core, 1, ChatKind::Texts, true));
    assert_eq!((page.words(), page.rows[0].look.reactions.len()), (vec!["1"], 1));
    assert_eq!(page.tells(|core| open_chat_as(core, 1, ChatKind::Friend, true)), 0);
    page.turn(|core| open_chat_as(core, 1, ChatKind::Friend, false));
    assert_eq!(page.words(), ["2", "1"]);
}

#[test]
fn a_line_stands_among_the_messages_of_its_time() {
    let line = |key: &str, at| Said { line: true, ..said(key, at, "a new device") };
    let (mut page, _) = with_maya(30, 5);
    let hours = |ago: i64| NOW - ago * 60 * MINUTE + 1;
    page.turn(|core| open_chat_lines(core, 1, vec![line("new", hours(3)), line("old", hours(8)), line("oldest", hours(80))]));
    assert_eq!(page.words(), ["29", "28", "new", "27", "26", "25"]);
    page.turn(|core| open_chat_older(core, 1, 5));
    assert_eq!(page.words()[6..], ["24", "23", "old", "22", "21", "20"]);
    page.turn(|core| open_chat_older(core, 1, 50));
    assert_eq!((page.rows.len(), page.words()[32]), (33, "oldest"));
    page.turn(|core| open_chat_lines(core, 1, vec![line("old", hours(8))]));
    assert_eq!(page.rows.len(), 31);
    // Where there is no message yet it is before the first.
    let (mut page, _) = with_maya(0, 5);
    page.turn(|core| open_chat_lines(core, 1, vec![line("new", hours(3))]));
    page.turn(|core| _ = chat_in(core, "@maya", "Hi", NOW, true, None));
    assert_eq!(page.words(), ["Hi", "new"]);
}

/// What the app is asked for since it was last looked: which question it is, and the text it begins with.
fn asked(device: &mut Device) -> Vec<(&'static str, String)> {
    let first = |given: &[u8]| String::take(&mut In::new(given)).unwrap();
    std::mem::take(&mut device.asked).iter().map(|it| (QUESTIONS[it.question as usize].name, first(&it.given))).collect()
}

#[test]
fn what_waits_is_done_when_its_time_comes() {
    let mut device = Device::new([]);
    device.now = NOW;
    device.turn(later_begin);
    let id = device.turn(|core| schedule(core, "text", "+15550100199", "Maya", "Happy birthday!", NOW + 90 * MINUTE));
    device.turn(|core| snooze(core, "text:7", NOW + 100 * MINUTE, "Owls", ""));
    device.wait(90 * MINUTE - 1, |_| {});
    assert_eq!(asked(&mut device), []);
    device.wait(1, |_| {});
    assert_eq!(asked(&mut device), [("planned_due", id.clone())]);
    // The app was closed while it was sent, and nobody said how that went: it is asked again.
    device.open_again();
    device.turn(later_begin);
    assert_eq!(asked(&mut device), [("planned_due", id.clone())]);
    device.turn(|core| schedule_went(core, &id, None));
    assert_eq!(device.kept(PLANNED), "[]");
    // Of a computer that slept no timer went off: what is due is done at the next look.
    device.now += 60 * MINUTE;
    device.turn(|_| {});
    assert_eq!((asked(&mut device), device.wake), (vec![("snooze_over", "text:7".into())], None));
}

#[test]
fn a_name_changes_only_its_row_and_goes_when_the_words_change() {
    let mut page = page(|device| {
        device.turn(|core| open_chat(core, 1, None, ChatKind::Network, false, 10, vec![]));
        device.turn(|core| open_chat_put(core, 1, vec![said("a", 0, "**@Ada** (sent with Slam effect)"), said("b", 1, "Hi")], vec![], Some(false)));
    });
    let names = || vec![RowNames { message: "a".into(), names: vec![Named { start: 2, length: 4, id: "ada".into() }] }];
    assert_eq!(page.tells(|core| open_chat_names(core, 1, names())), 1);
    let shown = page.rows[1].formatted.as_ref().unwrap();
    assert_eq!(shown.named[0].id, "ada");
    assert_eq!(shown.spans.last().unwrap().end, 8);
    assert_eq!(page.tells(|core| open_chat_names(core, 1, names())), 0);
    page.turn(|core| open_chat_put(core, 1, vec![said("a", 0, "**@Bob**")], vec![], None));
    assert!(page.rows[1].formatted.as_ref().unwrap().named.is_empty());
}

#[test]
fn deleting_waits_for_acceptance_and_allows_retry_after_refusal() {
    use crate::json::Json;
    let cases = Json::read(include_str!("../../vectors/chat_delete.json")).unwrap();
    for case in cases.get("cases").unwrap().list().unwrap() {
        let [accepted, count, wanted, told] = case.list().unwrap() else { panic!() };
        let mut p = page(|device| {
            device.turn(|core| {
                open_chat(core, 1, None, ChatKind::Texts, false, 10, vec![]);
                open_chat_put(core, 1, vec![said("b", NOW - 1, "other"), said("a", NOW, "hello")], vec![], Some(false));
            });
        });
        let start = |core: &mut Core| open_chat_delete(core, 1, "a", NOW, "hello");
        let first = p.turn(start);
        let duplicate = p.turn(start);
        assert!(duplicate.busy);
        assert_eq!([&first, &duplicate].iter().filter(|it| it.ticket.is_some()).count() as i64, count.int().unwrap());
        assert_eq!(p.words(), ["a", "b"]);
        let ok = accepted.bool().unwrap();
        let removed = p.turn(|core| open_chat_deleted(core, 1, first.ticket.unwrap(), ok));
        assert_eq!(!removed, told.bool().unwrap());
        assert_eq!(Json::from(p.words()), *wanted);
        assert_eq!(p.turn(start).ticket.is_some(), !ok);
    }
}

#[test]
fn a_late_deletion_never_discards_an_edit_or_the_next_sessions_row() {
    let open = |core: &mut Core| {
        open_chat(core, 1, None, ChatKind::Texts, false, 10, vec![]);
        open_chat_put(core, 1, vec![said("a", NOW, "old")], vec![], Some(false));
    };
    let mut p = page(|device| device.turn(open));
    let begin = |core: &mut Core| open_chat_delete(core, 1, "a", NOW, "old");
    let ticket = p.turn(begin).ticket.unwrap();
    p.turn(|core| open_chat_put(core, 1, vec![said("a", NOW, "edited")], vec![], None));
    assert!(!p.turn(|core| open_chat_deleted(core, 1, ticket, true)));
    assert_eq!(p.words(), ["a"]);
    assert!(p.turn(begin).ticket.is_none());
    let previous = p.turn(|core| open_chat_delete(core, 1, "a", NOW, "edited")).ticket.unwrap();
    p.turn(|core| {
        open_chat_end(core, 1);
        open(core);
    });
    let current = p.turn(begin).ticket.unwrap();
    assert!(!p.turn(|core| open_chat_deleted(core, 1, previous, true)));
    assert_eq!(p.words(), ["a"]);
    assert!(p.turn(|core| open_chat_deleted(core, 1, current, true)));
    assert!(p.rows.is_empty());
}

#[test]
fn a_refused_deletion_in_a_core_owned_chat_needs_no_phone_read() {
    let (mut p, _) = with_maya(2, 2);
    let name = p.rows[0].message.clone();
    let ticket = p.turn(|core| open_chat_delete(core, 1, &name, NOW - 60 * MINUTE, "1")).ticket.unwrap();
    assert!(!p.turn(|core| open_chat_deleted(core, 1, ticket, false)));
    assert_eq!(p.words(), ["1", "0"]);
}
