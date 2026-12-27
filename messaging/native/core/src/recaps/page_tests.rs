//! Each rule of the day, the week, the page and the widgets that a recording does not show, and what a stranger may send.
use super::ahead::{self, Ahead, Closed, Do, parts};
use super::day::{self, Card, Chat, Day, File, Line, Of, Said};
use super::day_tests::chat;
use super::layout::{KEY, Layout, Options};
use super::shown::{self, Filter, Item};
use super::week::{History, Pages, Week, may_ask};
use super::widgets::{self, Around, Call, Changed, Draft, Later, Room, Space};
use super::{front, names_in, sections};
use crate::json;
use crate::json::Json;
use crate::text::units;
use crate::time::{DAY, HOUR, MINUTE};
use std::collections::{BTreeSet, HashMap};

const NOW: i64 = 1_772_720_000_000;

fn line(id: &str, ago: i64, who: &str, text: &str) -> Line {
    Line { id: Some(id.into()), at: NOW - ago, mine: who == "You", who: who.into(), text: text.into(), ..Line::default() }
}
fn said(id: &str, ago: i64, who: &str, text: &str) -> Said {
    Said { line: line(id, ago, who, text), ..Said::default() }
}
fn tagged(it: Said) -> Said {
    Said { line: Line { tagged: true, ..it.line }, ..it }
}
fn with(source: &str, unread: usize) -> Chat {
    Chat { unread, at: NOW, ..chat(source.into(), "Garden") }
}
/// The one card of a chat with nothing special about it.
fn card(source: &str, unread: usize, lines: &[Said]) -> Card {
    day::linked(&with(source, unread), lines, false, NOW - DAY).remove(0)
}
fn ids(card: &Card) -> Vec<&str> {
    card.lines.iter().map(|it| it.id.as_deref().unwrap_or("-")).collect()
}

#[test]
fn a_chat_is_read_again_once_it_rests_and_when_something_in_it_is_a_day_old() {
    let mut it = Day::default();
    assert_eq!((it.wake(), it.due(NOW)), (None, vec![]));
    it.touch("text:7", 0);
    it.touch("text:7", 500);
    assert_eq!((it.wake(), it.due(1_099)), (Some(1_100), vec![]));
    // One that never rests is read all the same.
    (1..=5).for_each(|i| it.touch("text:8", 500 + i * 300));
    assert_eq!(it.wake(), Some(2_000));
    assert_eq!((it.due(2_000), it.wake()), (vec!["text:7".to_owned(), "text:8".into()], None));

    let mut it = Day::default();
    let made = vec![card("text:7", 0, &[said("1", 30, "Jo", "Hello"), said("2", 20, "Jo", "There")])];
    assert!(it.put("text:7", made.clone(), NOW) && !it.put("text:7", made, NOW) && !it.put("text:8", vec![], NOW));
    let old = NOW - 30 + DAY;
    assert!(it.wake().is_some_and(|at| at > old && at <= old + MINUTE));
    assert_eq!((it.due(old), it.due(old + 1)), (vec![], vec!["text:7".to_owned()]));
    assert!(it.put("text:7", vec![], old + 1) && it.cards().is_empty() && it.wake().is_none());
}

#[test]
fn what_was_missed_is_shown_however_old_it_is_and_what_was_read_goes_with_the_day() {
    let all: Vec<Said> = (0..90).map(|i| said(&i.to_string(), 3 * DAY - i, if i % 3 == 0 { "You" } else { "Jo" }, "Hello")).collect();
    assert!(day::linked(&with("inbox:signal:a", 0), &all, false, NOW - DAY).is_empty());
    let missed = card("inbox:signal:a", 3, &all);
    assert_eq!((ids(&missed), missed.count, missed.unread), (vec!["86", "88", "89"], 3, 3));
    assert_eq!(card("inbox:signal:a", 500, &all).lines.len(), 20);
    // With the day's own, the older are left where they are.
    let mut all = all;
    all.push(said("new", 5, "Jo", "Now"));
    assert_eq!(ids(&card("inbox:signal:a", 3, &all)), ["new"]);
}

#[test]
fn what_someone_blocked_wrote_is_nowhere() {
    let blocked = |id: &str, ago: i64| Said { blocked: true, ..tagged(said(id, ago, "Bo", "Look here")) };
    let row = Some(line("9", 1, "Bo", "Look here"));
    for source in ["inbox:slack:100-C", "text:7", "space:100"] {
        let chat = Chat { row: row.clone(), unread: 1, ..with(source, 1) };
        let make = |all: &[Said]| match source {
            "text:7" => day::text(&chat, all, NOW - DAY),
            "space:100" => day::space(&chat, all, NOW - DAY),
            _ => day::linked(&chat, all, true, NOW - DAY).pop(),
        };
        // Its row may have those very words.
        assert_eq!(make(&[blocked("1", 1)]), None, "{source}");
        let made = make(&[said("0", 9, "Jo", "Hello"), blocked("1", 1)]).unwrap();
        assert!(ids(&made) == ["0"] && made.unread <= 1 && !made.mentioned && !format!("{made:?}").contains("Look here\", bare"), "{source}");
    }
}

#[test]
fn what_is_unread_by_itself_is_counted_without_those_blocked() {
    let unread = |id: &str, blocked: bool| Said { unread: true, blocked, ..said(id, 5, "Jo", "Hello") };
    let made = day::text(&with("text:7", 3), &[unread("1", false), unread("2", true), unread("3", false)], NOW - DAY).unwrap();
    assert_eq!((made.unread, ids(&made)), (2, vec!["1", "3"]));
    // A thread whose answers have nothing to show is not told by the last words of its chat.
    let chat = Chat { row: Some(line("9", 1, "Jo", "Elsewhere")), ..with("inbox:slack:100-C", 1) };
    let reply = Said { line: Line { thread: Some("1".into()), ..line("2", 5, "Jo", "") }, unread: true, blocked: false };
    assert_eq!(day::linked(&chat, &[reply], true, NOW - DAY).iter().map(Card::key).collect::<Vec<_>>(), ["inbox:slack:100-C"]);
}

#[test]
fn a_mention_counts_while_it_is_unread() {
    let all = [tagged(said("1", 9, "Jo", "You there?")), said("2", 8, "Ana", "No")];
    let has = |unread: usize| card("inbox:discord:guild:100:1", unread, &all).mention.map(|it| it.id.unwrap());
    assert_eq!((has(2), has(1), has(0)), (Some("1".into()), None, None));
    let own = Said { line: Line { mine: true, ..all[0].line.clone() }, ..Said::default() };
    assert!(card("inbox:signal:a", 1, &[own]).mention.is_none());

    // A network that only says how many: those in its threads are not the channel's.
    let reply = Said { unread: true, line: Line { thread: Some("1".into()), ..tagged(said("3", 1, "Jo", "And here")).line }, ..Said::default() };
    let chat = |mentions: usize| Chat { mentions, ..with("inbox:slack:100-C", 2) };
    let made = |mentions: usize| {
        let cards = day::linked(&chat(mentions), &[said("1", 9, "Jo", "Hello"), reply.clone()], true, NOW - DAY);
        cards.iter().map(|it| (it.key(), it.unread, it.mentioned)).collect::<Vec<_>>()
    };
    let thread = ("inbox:slack:100-C:thread:1".to_owned(), 1, true);
    assert_eq!(made(1), [("inbox:slack:100-C".to_owned(), 1, false), thread.clone()]);
    assert_eq!(made(2), [("inbox:slack:100-C".to_owned(), 1, true), thread]);
    // Elsewhere an answer in a thread is one more message of the chat.
    assert_eq!(day::linked(&chat(0), &[said("1", 9, "Jo", "Hello"), reply], false, NOW - DAY).len(), 1);
}

#[test]
fn a_model_is_asked_only_where_it_saves_reading() {
    let asks = |all: &[Said]| card("text:7", 0, all).asks();
    assert_eq!(asks(&[said("1", 5, "Jo", "Hello")]), None);
    assert!(asks(&[said("1", 5, "Jo", &"long ".repeat(40))]).is_some());
    let many: Vec<Said> = (0..30).map(|i| said(&i.to_string(), 99 - i, "Jo", &format!("No {i}"))).collect();
    let text = asks(&many).unwrap();
    assert!(text.starts_with("Jo: No 10\n") && text.lines().count() == 20);
    let cards = [card("text:7", 0, &many), card("text:8", 0, &many[..1])];
    assert_eq!(day::asks(&cards), [(super::asked::Kind::Day, text)]);
}

#[test]
fn a_page_leaves_out_what_the_person_did() {
    assert_eq!(day::page_keys("100"), ("tldr_dashboard:100".into(), "tldr_hidden_v1:100".into()));
    let kept = day::hide(r#"["text:9","text:7"]"#, "space:100", true);
    assert_eq!(kept, r#"["space:100","text:7","text:9"]"#);
    assert_eq!(day::hide(&kept, "text:7", false), r#"["space:100","text:9"]"#);
    for damaged in ["", "[", "{}", "null", "[7,null]"] {
        assert_eq!((names_in(damaged).len(), day::hide(damaged, "text:7", true)), (0, r#"["text:7"]"#.into()));
    }
}

#[test]
fn a_day_has_sixty_chats_and_those_with_something_missed_first() {
    let mut cards: Vec<Card> = (0..70).map(|i| card(&format!("text:{i}"), usize::from(i > 66), &[said("1", 99 - i, "Jo", "Hello")])).collect();
    cards.iter_mut().zip(0..).for_each(|(it, at)| it.last = at);
    cards[67].mentioned = true;
    day::order(&mut cards);
    let first: Vec<_> = cards.iter().take(4).map(|it| it.chat.source.as_str()).collect();
    assert_eq!((cards.len(), first), (60, vec!["text:67", "text:69", "text:68", "text:66"]));
}

#[test]
fn a_clock_that_is_wrong_holds_nothing_up() {
    let all = [said("1", 5, "Jo", "Hello"), said("2", 9, "Ana", "Hi")];
    assert_eq!(day::space(&with("space:100", 0), &all, NOW - DAY).unwrap().last, NOW - 5);
    let mut it = Day::default();
    it.put("space:100", vec![card("space:100", 0, &[said("1", -9 * DAY, "Jo", "Hello")])], NOW);
    assert!(it.wake().is_some_and(|at| at <= NOW + DAY + MINUTE));
}

#[test]
fn where_only_the_number_of_mentions_is_known_the_last_message_waits() {
    let mut it = card("inbox:slack:100-C", 2, &[said("1", 9, "Jo", "Hello"), said("2", 5, "Ana", "Over here")]);
    let waits = |it: &Card| {
        let cards = [it.clone()];
        shown::unanswered(&Filter::new(&Options::default(), NOW).of(&cards)).iter().map(|it| it.line.id.clone().unwrap()).collect::<Vec<_>>()
    };
    assert!(waits(&it).is_empty());
    it.mentioned = true;
    assert_eq!(waits(&it), ["2"]);
}

#[test]
fn a_question_is_no_decision() {
    let cards = [card("text:7", 0, &[said("1", 9, "Jo", "We will go"), said("2", 5, "Ana", "We'll go?"), said("3", 4, "Ana", "I agreed")])];
    let (items, text) = shown::decisions(&Filter::new(&Options::default(), NOW).of(&cards));
    assert!(text.starts_with("1. Garden · Jo: We will go\n2. "));
    let of = |answer: Option<&str>| shown::decided(&items, answer).iter().map(|it| it.line.id.clone().unwrap()).collect::<Vec<_>>().concat();
    assert_eq!([of(None), of(Some("2, 1, 9")), of(Some("NONE")), of(Some("The first."))], ["31", "21", "", "31"]);
}

#[test]
fn an_answer_in_a_circle_is_of_that_space_alone() {
    let space = |room: &str, all: &[Said]| day::space(&with(&format!("space:{room}"), 1), all, NOW - DAY).unwrap();
    let (one, two) = (space("100", &[tagged(said("1", 9, "Jo", "You in?"))]), space("200", &[said("2", 1, "You", "Yes")]));
    let cards = day::circles(vec![("circle:5".into(), "Club".into(), vec![one.clone(), two]), ("circle:6".into(), "Again".into(), vec![one])]);
    // What two circles share is told once.
    let [club] = &cards[..] else { panic!() };
    assert_eq!((club.opens.as_str(), club.unread, club.answered().count()), ("space:100", 2, 1));
    let items = Filter::new(&Options::default(), NOW).of(&cards);
    assert_eq!(shown::unanswered(&items).iter().map(|it| it.source()).collect::<Vec<_>>(), ["space:100"]);
}

#[test]
fn messages_that_answer_each_other_in_a_ring_end() {
    let of = |id: &str, ago: i64, to: &str| Line { reply_to: Some(to.into()), ..line(id, ago, "Jo", "Hello") };
    let mut it = card("inbox:signal:a", 0, &[said("0", 9, "Jo", "Hello")]);
    // At one moment, so that neither is the earlier.
    it.lines = vec![of("1", 5, "2"), of("2", 5, "1"), of("3", 4, "3"), of("4", 3, "5"), of("5", 2, "4"), of("6", 1, "gone")];
    let cards = [it];
    let trees = shown::trees(&Filter::new(&Options::default(), NOW).of(&cards));
    let ids = |it: &Item| it.line.id.clone().unwrap();
    assert_eq!(
        trees.iter().map(|it| (ids(&it.root), it.branches.concat().iter().map(ids).collect::<Vec<_>>())).collect::<Vec<_>>(),
        [("4".to_owned(), vec!["5".to_owned()])]
    );
}

#[test]
fn a_link_with_a_name_to_sign_in_as_is_none() {
    let text = "See https://example.org/a, https://jo@example.org/b https://jo:x@example.org https://:80/ https://example.org/(c))";
    let cards = ["inbox:signal:a", "inbox:signal:b"].map(|it| card(it, 0, &[said("1", 5, "Jo", text)]));
    let found = shown::links(&Filter::new(&Options::default(), NOW).of(&cards));
    assert_eq!(
        found.iter().map(|(it, all)| (it.as_str(), all.len())).collect::<Vec<_>>(),
        [("https://example.org/a", 2), ("https://example.org/(c)", 2)]
    );
}

#[test]
fn a_part_shows_no_more_than_was_chosen() {
    let cards = [
        Card {
            chat: Chat { network: "signal".into(), ..with("inbox:signal:a", 0) },
            ..card("inbox:signal:a", 0, &[said("1", 5, "Jo", "Tea at Noon"), said("2", 2 * HOUR, "Ana", "Tea")])
        },
        card("text:7", 0, &[said("3", 4, "Jo", "Coffee")]),
    ];
    let of = |options: Options| Filter::new(&options, NOW).of(&cards).iter().map(|it| it.line.id.clone().unwrap()).collect::<Vec<_>>().concat();
    assert_eq!(of(Options::default()), "312");
    assert_eq!(of(Options { hours: 1, ..Options::default() }), "31");
    assert_eq!(of(Options { networks: ["signal".to_owned()].into(), ..Options::default() }), "12");
    assert_eq!(of(Options { sources: ["text:7".to_owned()].into(), ..Options::default() }), "3");
    assert_eq!(of(Options { people: "ana، BO".into(), ..Options::default() }), "2");
    assert_eq!(of(Options { keywords: " tea ,".into(), exclude: "NOON".into(), ..Options::default() }), "2");
}

#[test]
fn a_layout_keeps_what_it_does_not_know_and_never_more_than_a_page_has() {
    assert_eq!(KEY, "tldr_layout_v1");
    let text = r#"[["feed-3",0,0,5,6,{"hours":6,"later":{"a":[1]}}]]"#;
    let page = Layout::read(text).unwrap();
    assert_eq!((page.written().as_str(), page.options("feed-3").hours, page.options("feed").hours), (text, 6, 0));
    let mut full = Layout(Vec::new());
    (0..20).for_each(|_| full.add("feed"));
    assert!(full.0.len() == 12 && !full.takes("feed") && full.takes("brief"));
    full.add("nothing");
    full.configure("nothing", Options::default());
    assert_eq!(full.0.len(), 12);
    for bad in [r#"[["brief",0,0,9223372036854775807,6]]"#, r#"[["brief",9223372036854775807,0,3,6]]"#, r#"[["feed--1",0,0,5,6]]"#] {
        assert_eq!(Layout::read(bad), None);
    }
    let wide = full.shift("feed", i64::MAX, i64::MIN).resize("feed", i64::MIN, i64::MAX, i64::MIN).reorder("feed", i64::MAX);
    assert_eq!(Layout::read(&wide.written()), Some(wide));
}

#[test]
fn a_stranger_a_code_or_a_link_never_leads() {
    let lead = |known: bool, text: &str| {
        let mut it = card("text:7", 0, &[said("1", 5, "Jo", text)]);
        it.chat.known = known;
        front::page(&[it], |_| None, NOW, "").first().map(|it| it.headline.clone())
    };
    assert_eq!(lead(true, "The boat leaves at nine"), Some("The boat leaves at nine".into()));
    assert_eq!(lead(false, "The boat leaves at nine"), None);
    let long = "The boat leaves at nine. ".repeat(9) + "Your login code is 482913";
    for text in [&long, "Your code is 123 456", "🔐 the boat leaves", "Use 48213 to sign in", "https://example.org/a-long-way", "👍👍👍", "ok"]
    {
        assert_eq!(lead(true, text), None, "{text}");
    }
}

#[test]
fn the_one_that_led_stays_while_it_is_among_the_first() {
    let of = |i: i64| card(&format!("text:{i}"), 0, &vec![said("1", i * HOUR, "Jo", "The boat leaves at nine"); 9 - i as usize]);
    let cards: Vec<Card> = (1..=8).map(of).collect();
    let page = |led: &str| front::page(&cards, |_| None, NOW, led).iter().map(|it| it.card.key().replace("text:", "")).collect::<String>();
    assert_eq!([page(""), page("text:3"), page("text:4")], ["1234567", "3124567", "1234567"]);
}

#[test]
fn a_plan_is_by_the_clock_where_it_is_read() {
    // A Thursday, 14:13 of the world's time. Here is two hours ahead, and one from the Sunday after at one o'clock.
    let change = (NOW.div_euclid(DAY) + 3) * DAY + HOUR;
    let here = |at: i64| if at < change { 2 * HOUR } else { HOUR };
    let plan = |text: &str, sent: i64| front::plan(text, sent, &here).map(|at| (at - NOW.div_euclid(DAY) * DAY) / MINUTE);
    assert_eq!(plan("Dinner tomorrow at 7 pm?", NOW), Some(24 * 60 + 17 * 60));
    assert_eq!(plan("Lunch sunday 12:30", NOW), Some(3 * 24 * 60 + 11 * 60 + 30));
    // It is the day after it was said, whenever it is read, and today is over late in the evening.
    assert_eq!(plan("tomorrow 19:30", NOW - DAY), Some(17 * 60 + 30));
    assert_eq!(plan("today 3 pm", NOW), None);
    // An hour that the clocks leave out is no time to meet.
    let spring = |at: i64| if at < change { HOUR } else { 2 * HOUR };
    assert_eq!(front::plan("sunday 2:30 am", NOW, &spring), None);
    assert!(front::plan("sunday 3:30 am", NOW, &spring).is_some());
}

/// Everything there is a widget for, each text as long as it comes and of the signs that take the most room.
fn widest(day: &[Card], quiet: &[Card], sign: &str) -> widgets::Sheet {
    let long = sign.repeat(300);
    let kinds = "unread chats people brief replies mentions drafts lounge space map followups next networks changes rewind other";
    let around = Around {
        owner: Some(&long),
        now: NOW,
        here: &|_| 0,
        layout: None,
        day,
        quiet,
        said: day.iter().map(|it| (it.key(), long.clone())).collect(),
        drafts: day.iter().map(|it| Draft { source: it.chat.source.clone(), space: Some(long.clone()), text: long.clone(), copy: None }).collect(),
        rooms: (0..200).map(|i| Room { id: i.to_string(), name: long.clone(), people: vec![long.clone(); 9] }).collect(),
        spaces: (0..200)
            .map(|i| Space { room: i.to_string(), name: long.clone(), unread: usize::MAX >> 8, source: format!("space:{i}"), place: long.clone() })
            .collect(),
        later: (0..50).map(|i| Later { id: i.to_string(), who: long.clone(), text: long.clone(), at: NOW + 1 }).collect(),
        follow_ups: (0..50).map(|i| (format!("space:{i}"), "1".into(), NOW)).collect(),
        changed: (0..50)
            .map(|i| Changed {
                topic: long.clone(),
                version: i.to_string(),
                before: (format!("space:{i}"), "1".into()),
                after: (format!("space:{i}"), "2".into()),
            })
            .collect(),
        calls: vec![Call {
            id: "1".into(),
            name: long.clone(),
            at: NOW,
            seconds: i64::MAX,
            mark: Some(5),
            lines: vec![(0, i64::MAX, long.clone(), long.clone()); 99],
        }],
        networks: (0..99).map(|i| (i.to_string(), long.clone())).collect(),
        words: (&long, &long),
    };
    widgets::sheet(&around, &kinds.split(' ').map(str::to_owned).collect())
}

#[test]
fn the_widgets_have_room_for_the_longest_of_everything() {
    // Signs that are written with six letters, with two for one, and as a pair.
    for (sign, least) in [("\u{1}", 50_000), ("\"", 250_000), ("😀", 250_000)] {
        let long = sign.repeat(300);
        let make = |i: usize| {
            let source = if i < 200 { format!("space:{i}") } else { format!("text:{}", i64::MAX - i as i64) };
            let all: Vec<Said> = (0..40).map(|k| tagged(said(&k.to_string(), 40 - k, &long, &long))).collect();
            let mut it = card(&source, 40, &all);
            it.chat = Chat {
                title: long.clone(),
                network: long.clone(),
                pinned: true,
                photo: Some(format!("content://com.android.contacts/{long}")),
                ..it.chat
            };
            it.chat.of = Of::Dm;
            it
        };
        let day: Vec<Card> = (0..260).map(make).collect();
        let quiet: Vec<Card> = (0..3_000).map(|i| Card::quiet(Chat { at: NOW, ..chat(format!("text:{}", i64::MAX - i), &long) })).collect();
        let sheet = widest(&day, &quiet, sign);
        // Android takes no more, and leaves the widgets as they are.
        let size = units::length(&sheet.written(i64::MAX));
        assert!((least..600_000).contains(&size), "{sign} {size}");
        let rows: Vec<_> = sheet.is.0.iter().map(|(kind, rows)| (kind.as_str(), rows.list().unwrap().len())).collect();
        let most = "brief 3 changes 12 chats 12 drafts 10 followups 8 lounge 64 map 48 mentions 8 networks 24 next 6 people 5 replies 12 rewind 1 \
                    space 64 unread 3 localUnread 1000";
        assert_eq!(rows.iter().map(|(kind, count)| format!("{kind} {count}")).collect::<Vec<_>>().join(" "), most);
    }
}

#[test]
fn a_widget_names_nothing_that_opens_a_chat() {
    let mut it = card("inbox:signal:secret-chat", 1, &[tagged(said("secret-id", 5, "Jo", "Tomorrow at 7 pm?"))]);
    it.chat.photo = Some("file:///data/user/0/app/secret-photo".into());
    it.chat.network = "signal".into();
    let around = |day: &[Card], owner: Option<&str>| {
        let around = Around {
            owner,
            now: NOW,
            here: &|_| 0,
            layout: None,
            day,
            quiet: &[],
            said: HashMap::new(),
            drafts: vec![Draft {
                source: "inbox:signal:secret-chat".into(),
                space: None,
                text: "Yes".into(),
                copy: Some(("secret-chat".into(), "secret-id".into())),
            }],
            rooms: vec![Room { id: "secret-room".into(), name: "Lounge".into(), people: vec!["Jo".into(), "Ana".into(), "Bo".into(), "Mia".into()] }],
            spaces: vec![],
            later: vec![Later { id: "secret-later".into(), who: String::new(), text: "Hi".into(), at: NOW + 5 }],
            follow_ups: vec![],
            changed: vec![],
            calls: vec![],
            networks: vec![("signal".into(), "Signal".into())],
            words: ("Scheduled message", "Open thread"),
        };
        widgets::sheet(&around, &"chats people replies mentions drafts lounge map next networks".split(' ').map(str::to_owned).collect())
    };
    let day = [it];
    let sheet = around(&day, Some("me"));
    let text = sheet.written(NOW);
    assert!(!text.contains("secret") && text.contains("Tomorrow at 7 pm?") && text.contains(&format!("\"generatedAt\":{NOW}")));
    // What each row opens is kept here, and no row is named the same on another device.
    let named = |sheet: &widgets::Sheet| sheet.opens.keys().cloned().collect::<BTreeSet<_>>();
    assert!(sheet.opens.values().any(|it| it.to_string() == r#"["event","inbox:signal:secret-chat","secret-id",1772719999995]"#));
    assert!(named(&sheet).is_disjoint(&named(&around(&day, Some("other")))));
    assert!(named(&sheet).iter().all(|tap| text.contains(tap)));
    let room = sheet.is.get("lounge").unwrap().list().unwrap()[0].to_string();
    assert!(room.contains(r#""count":4,"members":["Jo","Ana","Bo"]"#), "{room}");
    let next = sheet.is.get("next").unwrap().list().unwrap();
    assert_eq!(next.iter().map(|it| it.get_str("name").unwrap()).collect::<Vec<_>>(), ["Scheduled message", "Garden"]);
}

#[test]
fn what_changed_is_told_only_while_both_messages_are_there() {
    let day = [card("space:100", 0, &[said("1", 9, "Jo", "At six"), said("2", 5, "Ana", "At seven"), said("3", 4, "Jo", "Fine")])];
    let changed = |before: &str, after: &str| Changed {
        topic: "Dinner".into(),
        version: "v1".into(),
        before: ("space:100".into(), before.into()),
        after: ("space:100".into(), after.into()),
    };
    let lines = vec![(0, 2_000, "Jo".to_owned(), "Hello".to_owned()), (3_000, 4_000, "Ana".into(), "Later".into())];
    let call = |id: &str, at: i64, mark: Option<i64>| Call { id: id.into(), name: "Call".into(), at, seconds: 4, mark, lines: lines.clone() };
    let make = |mark: Option<i64>| {
        let around = Around {
            owner: None,
            now: NOW,
            here: &|_| 0,
            layout: None,
            day: &day,
            quiet: &[],
            said: HashMap::new(),
            drafts: vec![],
            rooms: vec![],
            spaces: vec![],
            later: vec![],
            follow_ups: vec![],
            changed: vec![changed("1", "2"), changed("0", "2"), changed("1", "9")],
            calls: vec![call("old", 1, None), call("new", 2, mark), Call { lines: vec![], ..call("empty", 3, None) }],
            networks: vec![],
            words: ("", ""),
        };
        widgets::sheet(&around, &["changes".to_owned(), "rewind".into()].into())
    };
    let sheet = make(Some(1_000));
    let rows = |sheet: &widgets::Sheet, kind: &str| sheet.is.get(kind).unwrap().list().unwrap().to_vec();
    let [row] = &rows(&sheet, "changes")[..] else { panic!() };
    assert_eq!(
        (row.get_str("name"), row.get_str("before"), row.get_str("text"), row.get_str("who")),
        (Some("Dinner"), Some("At six"), Some("At seven"), Some("Ana"))
    );
    // At the mark, or else at the end. Nobody spoke at two and a half seconds.
    let at = |mark: Option<i64>| {
        let sheet = make(mark);
        let row = rows(&sheet, "rewind")[0].clone();
        assert_eq!(row.get("levels").unwrap().list().unwrap().iter().filter(|it| it.int() == Some(1)).count(), 30);
        (row.get_str("who").unwrap().to_owned(), row.get("offset").unwrap().int().unwrap(), sheet.opens.values().last().unwrap().to_string())
    };
    assert_eq!(at(Some(1_000)).0, "Jo");
    assert_eq!((at(None).0, at(None).1, at(Some(2_500)).0), ("Ana".into(), 3, "Ana".into()));
}

#[test]
fn what_left_the_day_is_only_named_where_the_whole_day_is_shown() {
    let day = [card("text:7", 0, &[said("1", 9, "Jo", "At six")])];
    let rows = |hours: i64| {
        let mut layout = Layout(Vec::new());
        layout.add("followUps");
        layout.configure("followUps", Options { hours, ..Options::default() });
        let around = Around {
            owner: None,
            now: NOW,
            here: &|_| 0,
            layout: Some(&layout),
            day: &day,
            quiet: &[],
            said: HashMap::new(),
            drafts: vec![],
            rooms: vec![],
            spaces: vec![],
            later: vec![],
            follow_ups: vec![("text:7".into(), "gone".into(), NOW + 2), ("text:7".into(), "1".into(), NOW + 1), ("text:8".into(), "1".into(), NOW)],
            changed: vec![],
            calls: vec![],
            networks: vec![],
            words: ("", "Open thread"),
        };
        let sheet = widgets::sheet(&around, &["followups".to_owned()].into());
        sheet.is.get("followups").unwrap().list().unwrap().iter().map(|it| it.get_str("text").unwrap().to_owned()).collect::<Vec<_>>()
    };
    assert_eq!((rows(0), rows(6)), (vec!["At six".to_owned(), "Open thread".into()], vec!["At six".to_owned()]));
}

#[test]
fn a_draft_is_shown_once() {
    let day = [card("text:7", 0, &[said("1", 9, "Jo", "At six")])];
    let copy = |text: &str| Draft { source: "text:7".into(), space: None, text: text.into(), copy: Some(("sms:7".into(), "d1".into())) };
    let around = Around {
        owner: None,
        now: NOW,
        here: &|_| 0,
        layout: None,
        day: &day,
        quiet: &[],
        said: HashMap::new(),
        drafts: vec![Draft { copy: None, ..copy("Yes") }, copy("Yes"), copy("No"), copy("  ")],
        rooms: vec![],
        spaces: vec![],
        later: vec![],
        follow_ups: vec![],
        changed: vec![],
        calls: vec![],
        networks: vec![],
        words: ("", ""),
    };
    let sheet = widgets::sheet(&around, &["drafts".to_owned()].into());
    let rows = sheet.is.get("drafts").unwrap().list().unwrap();
    assert_eq!(rows.iter().map(|it| it.get_str("text").unwrap()).collect::<Vec<_>>(), ["Yes", "No"]);
}

#[test]
fn a_week_has_each_message_once_and_each_thread_by_itself() {
    let mut week = Week::new(NOW);
    let reply = |id: &str, ago: i64| Said { line: Line { thread: Some("1".into()), ..line(id, ago, "Ana", "In the thread") }, ..Said::default() };
    let blocked = Said { blocked: true, ..said("5", 5, "Bo", "Look") };
    let all = vec![said("2", 20, "Jo", "Then"), said("1", 30, "Jo", "First"), said("1", 30, "Jo", "First"), reply("3", 10), reply("4", 9), blocked];
    let outside = [said("6", 7 * DAY + 1, "Jo", "Old"), said("7", -1, "Jo", "Not yet"), said("8", 7 * DAY, "Jo", "Just")];
    week.add(&with("inbox:slack:100-C", 0), all.into_iter().chain(outside).collect());
    week.add(&with("text:7", 0), vec![]);
    let made: Vec<_> = week.chats.iter().map(|it| (it.card.key(), ids(&it.card).concat())).collect();
    assert_eq!(made, [("inbox:slack:100-C:thread:1".to_owned(), "34".to_owned()), ("inbox:slack:100-C".into(), "812".into())]);
    assert_eq!(
        week.asks().iter().map(|(_, text)| text.as_str()).collect::<Vec<_>>(),
        ["Ana: In the thread\nAna: In the thread", "Jo: Just\nJo: First\nJo: Then"]
    );
    assert_eq!((week.chats[1].summed_up(|_| true), week.chats[1].summed_up(|_| false)), (3, 0));
}

#[test]
fn a_message_in_several_parts_is_open_once() {
    let mut week = Week::new(NOW);
    week.add(&with("text:7", 0), vec![said("1", 9, "Jo", "Hello"), said("2", 8, "Jo", &"many words ".repeat(400)), said("3", 7, "Jo", "Bye")]);
    let it = &week.chats[0];
    assert!(it.parts.len() > 3);
    assert_eq!(it.summed_up(|_| false), 0);
    let first = it.parts[0].text.clone();
    let middle = it.parts[2].text.clone();
    assert_eq!((it.summed_up(|text| text == first), it.summed_up(|text| text != middle)), (1, 2));
}

#[test]
fn discord_is_asked_for_no_private_chat_that_has_been_quiet_since() {
    let from = NOW - 7 * DAY;
    let may = |network: &str, chat: &str, last: i64, held: bool| may_ask(network, chat, last, held, from);
    assert!(!may("discord", "dm:1", from - 1, false));
    assert!(may("discord", "dm:1", from, false) && may("discord", "dm:1", 0, false) && may("discord", "dm:1", from - 1, true));
    assert!(may("discord", "guild:100:1", from - 1, false) && may("slack", "100-D", from - 1, false));
}

#[test]
fn a_list_that_goes_round_or_on_for_ever_is_given_up() {
    let mut it = Pages::chats(Some("100"));
    assert_eq!(it.next().unwrap(), ("recap_chats", json!({ "team": "100" })));
    it.turn(&json!({ "next": "a" }));
    assert_eq!(it.next().unwrap().1.to_string(), r#"{"team":"100","cursor":"a"}"#);
    it.turn(&json!({ "next": "b" }));
    it.turn(&json!({ "next": "a" }));
    assert!(it.next().is_none() && it.broken);
    let mut it = Pages::threads("100", 5);
    it.turn(&json!({ "more": false }));
    assert!(it.next().is_none() && !it.broken);
    let mut it = Pages::chats(None);
    let asked = (0..10_000).take_while(|i| {
        it.turn(&json!({ "next": i.to_string() }));
        it.next().is_some()
    });
    assert_eq!((asked.count(), it.broken), (500, true));
}

fn there(key: &str, of: ahead::Of, network: &str, held: usize) -> ahead::Chat {
    ahead::Chat { key: key.into(), of, network: network.into(), closed: Closed::default(), at: NOW, joined: false, held, stamp: "1".into() }
}

#[test]
fn no_history_is_asked_for_ahead_of_time_where_it_could_harm() {
    let chats: Vec<_> = ["discord", "claude", "merged"].map(|it| there(it, ahead::Of::Linked, it, 0)).into();
    let mut it = Ahead::new(false);
    chats.iter().for_each(|chat| it.in_view(&chat.key));
    assert_eq!(it.look(&chats, NOW), (vec![], None));
    let mut phone = Ahead::new(true);
    phone.in_view("a");
    assert_eq!(phone.look(&[there("a", ahead::Of::Linked, "slack", 0)], NOW), (vec![], None));
}

#[test]
fn histories_come_a_second_apart_and_once() {
    let mut chats: Vec<_> = ["a", "b", "c"].map(|it| there(it, ahead::Of::Linked, "slack", 0)).into();
    chats[2].held = 12;
    let mut it = Ahead::new(false);
    assert_eq!(it.look(&chats, NOW), (vec![Do::Load("a".into()), Do::Read("c".into())], Some(NOW + 1_000)));
    assert_eq!(it.look(&chats, NOW + 999), (vec![], Some(NOW + 1_000)));
    assert_eq!(it.look(&chats, NOW + 1_000), (vec![Do::Load("b".into())], None));
    // What came is read, what did not is left, and nothing is read twice as it stood.
    (chats[0].held, chats[0].stamp) = (50, "2".into());
    assert_eq!(it.look(&chats, NOW + 5_000), (vec![Do::Read("a".into())], None));
    assert_eq!(it.look(&chats, NOW + 5_000), (vec![], None));
    it.forget();
    assert_eq!(it.look(&chats, NOW + 9_000).0.len(), 3);
}

#[test]
fn a_chat_that_is_closed_in_any_way_is_not_read_for_the_person() {
    let closed: [fn(&mut Closed); 10] = [
        |it| it.muted = true,
        |it| it.blocked = true,
        |it| it.archived = true,
        |it| it.snoozed = true,
        |it| it.deleted = true,
        |it| it.hidden = true,
        |it| it.held = true,
        |it| it.scam = true,
        |it| it.service = true,
        |it| it.away = true,
    ];
    for close in closed {
        let mut chat = there("a", ahead::Of::Texts, "text", 50);
        close(&mut chat.closed);
        let mut it = Ahead::new(false);
        it.in_view("a");
        assert!(!chat.closed.may_read() && it.look(&[chat], NOW).0.is_empty());
    }
}

#[test]
fn a_phone_reads_what_is_in_view_and_a_computer_what_may_be_next() {
    let chats: Vec<_> = [ahead::Of::Texts, ahead::Of::Linked, ahead::Of::Space]
        .into_iter()
        .flat_map(|of| {
            (0..30).map(move |i| ahead::Chat { at: NOW - i, ..there(&format!("{of:?} {i}"), of, if i % 2 == 0 { "slack" } else { "teams" }, 50) })
        })
        .collect();
    let count = |it: &mut Ahead| {
        let all = it.look(&chats, NOW).0;
        ["Texts", "Linked", "Space"].map(|of| all.iter().filter(|it| matches!(it, Do::Read(key) if key.starts_with(of))).count())
    };
    let (mut phone, mut computer) = (Ahead::new(true), Ahead::new(false));
    assert_eq!((count(&mut phone), count(&mut computer)), ([4, 0, 0], [12, 16, 8]));
    phone.in_view("Linked 29");
    phone.in_view("Space 3");
    assert_eq!(count(&mut phone), [0, 1, 1]);
    // A chat is one conversation and its two newest threads, where each has enough in it.
    let threads: Vec<Option<&str>> = (0..60).map(|i| [None, Some("a"), Some("b"), Some("c")][i % 4]).chain([Some("d"); 11]).collect();
    let found = parts(&threads);
    assert_eq!(
        found.iter().map(|(of, all)| (of.as_deref(), all.len(), all[0])).collect::<Vec<_>>(),
        [(None, 15, 0), (Some("c"), 15, 3), (Some("b"), 15, 2)]
    );
    assert_eq!(parts(&vec![None; 1_000])[0].1, (600..1_000).collect::<Vec<_>>());
}

#[test]
fn messages_closed_together_are_kept_whole_or_not_at_all() {
    let folds = vec![vec!["1".to_owned(), "2".into()], vec!["5".into(), "6".into(), "7".into()]];
    assert_eq!(sections::folds_written(&folds), r#"[["1","2"],["5","6","7"]]"#);
    assert_eq!(sections::folds(&sections::folds_written(&folds)), folds);
    assert_eq!(sections::folds_written(&[]), "");
    assert_eq!(sections::folds(r#"[["1"],["1",2],["1",""],["1","2"],7]"#), [["1", "2"]]);
    assert!(sections::folds("[[").is_empty() && sections::folds("").is_empty());
    assert_eq!(sections::thread_key("inbox:slack:100-C", "7"), r#"thread:["inbox:slack:100-C","7"]"#);
}

/// Numbers that look like chance and are the same each time.
struct Chance(u64);
impl Chance {
    fn below(&mut self, most: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % most
    }
    fn one<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[self.below(of.len())]
    }
    fn at(&mut self) -> i64 {
        [i64::MIN, 0, NOW - 8 * DAY, NOW - DAY, NOW - HOUR, NOW, NOW + 9, i64::MAX][self.below(8)].saturating_add(self.below(9) as i64)
    }
    fn json(&mut self, deep: usize) -> Json {
        const WORDS: [&str; 26] = [
            "",
            "id",
            "ts",
            "chat",
            "100-C",
            "thread",
            "messages",
            "more",
            "next",
            "before",
            "last_reply",
            "replies",
            "a",
            "b",
            "feed",
            "feed-2",
            "brief",
            "hours",
            "sources",
            "é😀",
            "\u{0}",
            "tomorrow at 7 pm",
            "https://a@b/?",
            "ＡＢ：：１２：６０",
            "12:60 am",
            "9223372036854775807",
        ];
        match self.below(if deep == 0 { 5 } else { 9 }) {
            0 => Json::Null,
            1 => Json::Bool(self.below(2) == 0),
            2 => self.at().into(),
            3 => (self.below(14) as i64 - 1).into(),
            4 | 5 => (*self.one(&WORDS)).into(),
            6 => Json::List((0..self.below(7)).map(|_| self.json(deep - 1)).collect()),
            _ => Json::Map(crate::json::Map((0..self.below(6)).map(|_| ((*self.one(&WORDS)).to_owned(), self.json(deep - 1))).collect())),
        }
    }
    fn text(&mut self) -> String {
        (0..self.below(6)).map(|_| self.json(0).str().unwrap_or("? ").to_owned() + *self.one(&[" ", ": ", "\n", ""])).collect()
    }
    fn said(&mut self) -> Said {
        let id = |chance: &mut Self| (chance.below(3) > 0).then(|| chance.below(6).to_string());
        let line = Line {
            id: id(self),
            at: self.at(),
            mine: self.below(3) == 0,
            who: (*self.one(&["", "Jo", "Ana", "أمل"])).into(),
            text: self.text(),
            bare: self.below(5) == 0,
            tagged: self.below(4) == 0,
            reply_to: id(self),
            thread: id(self),
            files: vec![File { kind: "photo".into(), name: self.text(), drawn: true }; self.below(3)],
            space: None,
        };
        Said { line, blocked: self.below(5) == 0, unread: self.below(3) == 0 }
    }
}

#[test]
fn whatever_a_network_sends_makes_a_day_a_week_and_widgets() {
    let mut chance = Chance(7);
    for round in 0..60 {
        let mut cards = Vec::new();
        for i in 0..3 {
            let all: Vec<Said> = (0..chance.below(12)).map(|_| chance.said()).collect();
            let of =
                Chat { at: chance.at(), row: Some(chance.said().line), mentions: chance.below(3), ..with(&format!("space:{i}"), chance.below(20)) };
            cards.extend(day::text(&of, &all, NOW - DAY));
            cards.extend(day::linked(&of, &all, true, NOW - DAY));
            let space = day::space(&of, &all, NOW - DAY);
            cards.extend(day::circles(vec![(format!("circle:{i}"), chance.text(), space.into_iter().collect())]));
            let mut week = Week::new(NOW);
            week.add(&of, all);
            week.asks();
        }
        let mut it = Day::default();
        let count = cards.len();
        it.put("space:1", cards, NOW);
        it.wake();
        it.due(NOW);
        let cards = it.cards();
        assert_eq!(cards.len(), count.min(60));
        let options = Options { hours: chance.below(3) as i64, keywords: chance.text(), exclude: chance.text(), ..Options::default() };
        for options in [options, Options::default()] {
            let items = Filter::new(&options, NOW).of(&cards);
            let trees = shown::trees(&items);
            assert!(trees.iter().map(|it| 1 + it.branches.iter().map(Vec::len).sum::<usize>()).sum::<usize>() <= items.len(), "{round}");
            shown::tides(&items, NOW, options.hours);
            shown::activity(&items, NOW, options.hours);
            shown::around(&shown::mentions(&items), usize::MAX / 4);
            shown::links(&items);
            shown::decisions(&items);
            shown::decided(&items, Some(&chance.text()));
        }
        let words = chance.text();
        front::page(&cards, |_| Some(words.clone()), NOW, &words);
        front::plan(&words, chance.at(), &|_| HOUR);
        assert!(Json::read(&widest(&cards, &[], &words).written(NOW)).is_some());
    }
}

#[test]
fn whatever_is_kept_of_a_page_or_sent_of_a_history_is_read_to_an_end() {
    let mut chance = Chance(11);
    let mut read = 0;
    for _ in 0..3_000 {
        let deep = chance.json(4);
        sections::folds(&deep.to_string());
        names_in(&deep.to_string());
        let slot = |chance: &mut Chance| {
            let place = [chance.below(9), chance.below(12), 2 + chance.below(5), 2 + chance.below(9)].map(|it| Json::from(it as i64));
            Json::List([Json::from(*chance.one(&["feed", "feed-2", "brief", "dms", "x"]))].into_iter().chain(place).chain([chance.json(2)]).collect())
        };
        let kept = Json::List((0..1 + chance.below(3)).map(|_| slot(&mut chance)).collect());
        if let Some(page) = Layout::read(&kept.to_string()) {
            read += 1;
            assert_eq!(Layout::read(&page.written()), Some(page));
        }
        let mut it = History::new("100-C", NOW - 7 * DAY, (chance.below(2) == 0).then(|| vec!["a".into(), "b".into()]));
        let mut pages = 0;
        while it.pages.next().is_some() {
            let rows = Json::List((0..chance.below(4)).map(|_| chance.json(2)).collect());
            let page = json!({ "messages": rows, "more": chance.json(0), "next": chance.json(0), "before": chance.json(0) });
            it.page(if chance.below(20) == 0 { &deep } else { &page });
            pages += 1;
        }
        assert!(pages < 100);
    }
    assert!(read > 50, "{read}");
}
