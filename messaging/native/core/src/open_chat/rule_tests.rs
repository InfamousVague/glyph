//! What has to stay so, each in a few words, and what a hostile text or an odd clock must not do.
use super::given::{reaction_given, reactions_offered};
use super::going::{Asks, GiveBack, Going, NoWay, SendStep, Sender, give_back, send_on, send_to_people};
use super::later::{Do, Later, PLANNED, PutAway};
use super::rows::{ChatKind, News, Reaction, Row, RowStatus, Rows, Said, Stage};
use super::words::{self, Forms, Quote, ScreenEffect};
use crate::time::{Ahead, Calendar, DAY, HOUR, MINUTE};

const NOW: i64 = 1_750_000_000_000;

/// A friend's message, as many seconds after [`NOW`] as its number.
fn theirs(number: i64, words: &str) -> Said {
    let at = NOW + number * 1000;
    Said {
        key: number.to_string(),
        at,
        who: "@maya".into(),
        via: String::new(),
        flat: false,
        stage: Stage::Came,
        words: words.into(),
        files: false,
        line: false,
        read: true,
        edited: false,
        reactions: vec![],
    }
}
fn mine(number: i64, words: &str) -> Said {
    Said { stage: Stage::Sent, ..theirs(number, words) }
}
fn chat(all: Vec<Said>) -> Rows {
    let mut rows = Rows::new(ChatKind::Friend, true, Calendar::default());
    rows.change(all, &[], NOW + DAY);
    rows
}
fn keys(rows: &Rows) -> Vec<&str> {
    rows.rows().map(|it| it.key.as_str()).collect()
}
fn row<'a>(rows: &'a Rows, key: &str) -> &'a Row {
    rows.rows().find(|it| it.key == key).unwrap()
}

#[test]
fn a_row_keeps_its_key_when_its_message_was_sent() {
    let mut rows = chat(vec![theirs(1, "Hi")]);
    let sending = |number, words| Said { key: format!("sending {number}"), stage: Stage::Sending, ..mine(number, words) };
    rows.send(sending(10, "Yes"));
    rows.send(sending(11, "Yes"));
    assert_eq!(keys(&rows), ["sending 11", "sending 10", "1"]);
    assert_eq!(row(&rows, "sending 11").look.status, Some(RowStatus::Time));
    let news = rows.change(vec![mine(12, "Yes"), mine(13, "Yes")], &[], NOW + 13_000);
    assert_eq!(news.settled, ["sending 10", "sending 11"]);
    assert_eq!(keys(&rows), ["sending 11", "sending 10", "1"]);
    assert_eq!(rows.rows().map(|it| it.said.key.as_str()).collect::<Vec<_>>(), ["13", "12", "1"]);
    // It keeps it when more is told of it, and when it is dated anew.
    rows.change(vec![Said { stage: Stage::Read, ..mine(12, "Yes") }, Said { at: NOW + 14_000, ..mine(13, "Yes") }], &[], NOW);
    assert_eq!(keys(&rows), ["sending 11", "sending 10", "1"]);
}

#[test]
fn what_was_written_is_found_by_its_words_and_its_time() {
    for (came, is_it) in [(theirs(11, "Yes"), false), (mine(-51, "Yes"), false), (mine(11, "Yes!"), false), (mine(-50, " Yes "), true)] {
        let mut rows = chat(vec![]);
        rows.send(Said { key: "sending".into(), stage: Stage::Sending, ..mine(10, "Yes") });
        assert_eq!(rows.change(vec![came], &[], NOW).settled.len(), usize::from(is_it));
    }
}

#[test]
fn one_that_is_not_heard_of_is_given_up() {
    let mut rows = chat(vec![mine(0, "Yes")]);
    rows.send(Said { key: "words".into(), stage: Stage::Sending, ..mine(1, "Yes") });
    rows.send(Said { key: "files".into(), stage: Stage::Sending, files: true, ..mine(2, "Yes") });
    // One that was here before is none that was sent now, nor is one without the files.
    assert_eq!(rows.wake(), Some(NOW + 1000 + 2 * MINUTE + 1));
    assert_eq!(rows.change(vec![], &[], NOW + 1000 + 2 * MINUTE), News::default());
    assert_eq!(rows.change(vec![], &[], NOW + 1001 + 2 * MINUTE).settled, ["words"]);
    assert_eq!(rows.wake(), Some(NOW + 2001 + 5 * MINUTE));
    assert_eq!(rows.change(vec![mine(3, "Yes")], &[], NOW + 3 * MINUTE).settled, Vec::<String>::new());
    assert_eq!(rows.change(vec![], &["files"], NOW + 3 * MINUTE), News::default());
    assert_eq!((keys(&rows), rows.wake()), (vec!["3", "0"], None));
}

#[test]
fn only_rows_that_changed_are_told_again() {
    let mut rows = chat((0..50).map(|it| theirs(it * 600, &format!("Message {it}"))).collect());
    rows.settle();
    let mut after = |put: Vec<Said>, gone: &[&str]| {
        rows.change(put, gone, NOW);
        let changed: Vec<_> = rows.changed(false).0.into_iter().map(|(index, it)| (index, it.key.clone(), it.look.reactions.len())).collect();
        rows.settle();
        changed
    };
    let row = |index, key: &str, reactions| (index, key.to_string(), reactions);
    assert_eq!(after(vec![theirs(600, "Message 1")], &[]), []);
    // One more, a reaction to an old one, and one that is gone touch the rows they are about and those beside them.
    assert_eq!(after(vec![theirs(49 * 600 + 1, "One more")], &[]), [row(0, "29401", 0), row(1, "29400", 0)]);
    assert_eq!(after(vec![mine(40_000, "Loved “Message 7”")], &[]), [row(43, "4200", 1)]);
    assert_eq!(after(vec![], &["40000"]), [row(43, "4200", 0)]);
    assert_eq!(after(vec![Said { read: false, ..theirs(1200, "Message 2") }], &[]), [row(48, "1200", 0)]);
}

#[test]
fn what_is_put_on_a_message_is_nowhere_else() {
    let tip = |on: &str| words::tip_text(5, on, &"a".repeat(32));
    let edited = Said { edited: true, ..mine(1, "At eight") };
    let rows = chat(vec![edited, mine(2, "Correction: At eight"), theirs(3, "Liked “At eight”"), theirs(4, &tip("At eight"))]);
    let look = &row(&rows, "1").look;
    assert_eq!((keys(&rows), look.corrected, look.reactions.len(), look.tips.len()), (vec!["1"], true, 1, 1));
    // What it is about is not here, or is itself put on another: each stays to be read.
    let rows =
        chat(vec![theirs(1, "Hi"), mine(2, "Loved “Hi”"), theirs(3, &tip("Loved “Hi”")), theirs(4, "Loved “Bye”"), mine(5, "Correction: Bye")]);
    assert_eq!(keys(&rows), ["5", "4", "3", "1"]);
    // A correction is one only of a message that the person edited.
    let edited = Said { edited: true, ..theirs(4, "Hi") };
    let rows = chat(vec![mine(1, "Bye"), mine(2, "Correction: Bye"), mine(3, "Correction: Correction: Bye"), edited, mine(5, "Correction: Hi")]);
    assert_eq!(rows.rows().count(), 5);
    // One paid tip counts once, however often it is said.
    let rows = chat(vec![theirs(1, "Hi"), theirs(2, "Bye"), theirs(3, &tip("Hi")), theirs(4, &tip("Bye"))]);
    assert_eq!((row(&rows, "1").look.tips.len(), row(&rows, "2").look.tips.len(), rows.rows().count()), (1, 0, 2));
    // A tip's words under a picture are a message; only a friend by username is tipped.
    let rows = chat(vec![theirs(1, "Hi"), Said { files: true, ..theirs(2, &tip("Hi")) }]);
    assert_eq!(keys(&rows), ["2", "1"]);
    let mut rows = Rows::new(ChatKind::Texts, true, Calendar::default());
    rows.change(vec![theirs(1, "Hi"), theirs(2, &tip("Hi"))], &[], NOW);
    assert_eq!(keys(&rows), ["2", "1"]);
    // In a chat of a network, and where the person wants no reactions put on messages, a text is a text.
    for (kind, folds) in [(ChatKind::Network, true), (ChatKind::Space, true), (ChatKind::Thread, true), (ChatKind::Friend, false)] {
        let mut rows = Rows::new(kind, folds, Calendar::default());
        rows.change(vec![theirs(1, "Hi"), theirs(2, "Loved “Hi”")], &[], NOW);
        assert_eq!(rows.rows().count(), 2);
    }
}

#[test]
fn a_message_is_looked_for_among_the_400_before() {
    let far = |between: i64| {
        let more = (2..between + 2).map(|it| theirs(it, "More"));
        chat([theirs(1, "Hi")].into_iter().chain(more).chain([theirs(between + 2, "Loved “Hi”")]).collect()).rows().count() as i64 - between
    };
    assert_eq!((far(399), far(400)), (1, 2));
}

#[test]
fn a_person_has_one_reaction_of_a_kind() {
    let from = |number, who: &str, words: &str| Said { who: who.into(), ..theirs(number, words) };
    let given = |all: Vec<Said>| {
        let rows = chat([theirs(1, "Hi")].into_iter().chain(all).collect());
        rows.rows().last().unwrap().look.reactions.iter().map(|it| format!("{} {}", it.emoji, it.by)).collect::<Vec<_>>()
    };
    assert_eq!(given(vec![from(2, "+15550100199", "Loved “Hi”"), from(3, "555 010 0199", "Loved “Hi”")]), ["❤️ 555 010 0199"]);
    assert_eq!(given(vec![from(2, "+15550100199", "Loved “Hi”"), from(3, "5550100199", "Removed a heart from “Hi”")]), Vec::<String>::new());
    // Names with the same digits are two people.
    assert_eq!(given(vec![from(2, "@ann24", "Loved “Hi”"), from(3, "@ben24", "Loved “Hi”")]), ["❤️ @ann24", "❤️ @ben24"]);
    assert_eq!(given(vec![from(2, "@ann", "Loved “Hi”"), mine(3, "Loved “Hi”"), mine(4, "Liked “Hi”")]), ["❤️ @ann", "❤️ ", "👍 "]);
}

#[test]
fn an_effect_plays_once() {
    let opened = |all| {
        let mut rows = Rows::new(ChatKind::Friend, true, Calendar::default());
        let news = rows.change(all, &[], NOW + 5000);
        (rows, news)
    };
    // As the chat is opened only a reaction plays that just came, and no message.
    let (mut rows, news) = opened(vec![theirs(1, "Congrats"), theirs(2, "Reacted 🎈 to “Congrats”")]);
    assert_eq!((news.play, news.fresh), (vec![(ScreenEffect::Balloons, "Congrats".into())], None));
    assert_eq!(rows.change(vec![theirs(3, "Removed 🎈 from “Congrats”")], &[], NOW + 5000), News::default());
    assert_eq!(rows.change(vec![theirs(4, "Reacted 🎈 to “Congrats”")], &[], NOW + 5000), News::default());
    let news = rows.change(vec![mine(5, "wow (sent with Slam effect)")], &[], NOW + 5000);
    assert_eq!((news.play, news.fresh), (vec![(ScreenEffect::Wow, "wow".into())], Some("5".into())));
    // Not again for the one before a message that is deleted, for one that failed, or for a line that is none.
    assert_eq!(rows.change(vec![theirs(6, "Hi")], &[], NOW).fresh, Some("6".into()));
    assert_eq!(rows.change(vec![], &["6"], NOW), News::default());
    assert_eq!(rows.change(vec![Said { stage: Stage::Failed, ..mine(7, "wow") }], &[], NOW), News::default());
    assert_eq!(rows.change(vec![Said { line: true, ..theirs(8, "Ann called the group wow") }], &[], NOW), News::default());
    // An older one read in later, and a reaction of a while ago, play nothing.
    assert_eq!(rows.change(vec![theirs(0, "Boo")], &[], NOW), News::default());
    let (_, news) = opened(vec![theirs(1, "Hi"), theirs(-41, "Hi"), theirs(-40, "Reacted 🎈 to “Hi”")]);
    assert_eq!(news.play, [(ScreenEffect::Balloons, "Hi".into())]);
    let (_, news) = opened(vec![theirs(-42, "Hi"), theirs(-41, "Reacted 🎈 to “Hi”")]);
    assert_eq!(news.play, []);
}

#[test]
fn the_new_messages_begin_where_they_did_as_it_was_first_read() {
    let unread = |number, words: &str| Said { read: false, ..theirs(number, words) };
    let mut rows = Rows::new(ChatKind::Texts, true, Calendar::default());
    let line = Said { line: true, ..unread(2, "Missed call") };
    rows.change(vec![theirs(1, "Hi"), line, unread(3, "Loved “Hi”"), unread(4, "There?"), unread(5, "?")], &[], NOW);
    let new = |rows: &Rows| rows.rows().filter(|it| it.look.new_from).map(|it| it.key.clone()).collect::<Vec<_>>();
    assert_eq!(new(&rows), Vec::<String>::new());
    assert!(rows.read());
    assert_eq!(new(&rows), ["4"]);
    rows.change(vec![theirs(4, "There?"), theirs(5, "?"), unread(6, "Hey")], &[], NOW);
    assert!(rows.read());
    assert_eq!(new(&rows), ["4"]);
    let mut rows = Rows::new(ChatKind::Texts, true, Calendar::default());
    rows.change(vec![mine(1, "Hi")], &[], NOW);
    assert!(!rows.read());
    rows.change(vec![unread(2, "Hi")], &[], NOW);
    assert!(rows.read());
    assert_eq!(new(&rows), Vec::<String>::new());
}

#[test]
fn how_long_one_person_goes_on() {
    let goes_on = |kind, flat, after: i64, other_day: bool| {
        let first = Said { flat, ..theirs(0, "a") };
        let next = Said { flat, key: "next".into(), at: NOW + after, ..theirs(0, "b") };
        // Midnight is just before the second, or long before both.
        let calendar = Calendar(vec![Ahead { from: 0, by: if other_day { -next.at } else { HOUR - NOW } }]);
        let mut rows = Rows::new(kind, true, calendar);
        rows.change(vec![first, next], &[], NOW);
        !row(&rows, "next").look.first
    };
    let longest = [
        (ChatKind::Texts, false, 3 * MINUTE - 1, true),
        (ChatKind::Friend, true, 3 * MINUTE - 1, true),
        (ChatKind::Network, false, 11 * MINUTE - 1, false),
        (ChatKind::Network, true, 5 * MINUTE, true),
        (ChatKind::Thread, true, 5 * MINUTE - 1, false),
        (ChatKind::Space, true, 5 * MINUTE, true),
    ];
    for (kind, flat, most, one_day) in longest {
        assert_eq!((goes_on(kind, flat, most, false), goes_on(kind, flat, most + 1, false)), (true, false), "{kind:?} {flat}");
        assert_eq!(goes_on(kind, flat, 1, true), !one_day, "{kind:?} {flat}");
    }
}

/// The rows as whoever draws them has them, who is told only what changed.
fn draw(drawn: &mut Vec<Row>, rows: &mut Rows) {
    let (changed, gone) = rows.changed(false);
    drawn.retain(|it| !gone.contains(&it.key) && changed.iter().all(|(_, new)| new.key != it.key));
    changed.into_iter().for_each(|(index, it)| drawn.insert(index, it.clone()));
    rows.settle();
}

/// Whatever is told in whatever order, the rows are those of a chat that is opened with the same messages, and so they are
/// drawn.
#[test]
fn rows_changed_bit_by_bit_are_those_made_at_once() {
    let mut next = numbers(7);
    for round in 0..100 {
        let kind = [ChatKind::Friend, ChatKind::Friend, ChatKind::Network][round % 3];
        let mut rows = Rows::new(kind, true, Calendar::default());
        let mut all: Vec<Said> = Vec::new();
        let mut drawn = Vec::new();
        for _ in 0..25 {
            let mut put = Vec::new();
            for _ in 0..next(4) {
                let number = next(40) as i64;
                let at = NOW + [number, number, next(60) as i64][next(3)] * 7000;
                let to = ["one", "two", "“one”", "Loved “one”"][next(4)];
                let words = match next(9) {
                    0 | 1 => to.into(),
                    2 | 3 => words::reaction_text(["❤️", "🎈"][next(2)], to, false, next(3) == 0),
                    4 => words::tip_text(5, to, &["a", "b"][next(2)].repeat(32)),
                    5 => format!("Correction: {to}"),
                    6 => "Liked an image".into(),
                    7 => "Tipped ✦5 to a picture · tip ".to_string() + &"c".repeat(32),
                    _ => String::new(),
                };
                let stage = [Stage::Came, Stage::Came, Stage::Sent, Stage::Failed][next(4)];
                let who = ["@maya", "@ben"][next(2)].into();
                let one = Said {
                    at,
                    words,
                    stage,
                    who,
                    files: next(6) == 0,
                    edited: next(3) == 0,
                    line: next(12) == 0,
                    flat: next(5) == 0,
                    ..theirs(number, "")
                };
                all.retain(|it| it.key != one.key || it.at == one.at);
                match all.iter_mut().find(|it| it.key == one.key) {
                    Some(it) => *it = one.clone(),
                    None => all.push(one.clone()),
                }
                put.push(one);
            }
            let gone: Vec<String> = (0..next(3)).map(|_| next(40).to_string()).filter(|key| put.iter().all(|it| it.key != *key)).collect();
            all.retain(|it| !gone.contains(&it.key));
            rows.change(put, &gone.iter().map(String::as_str).collect::<Vec<_>>(), NOW);
            let mut whole = Rows::new(kind, true, Calendar::default());
            whole.change(all.clone(), &[], NOW);
            let look = |rows: &Rows| rows.rows().map(|it| (it.said.clone(), it.look.clone())).collect::<Vec<_>>();
            assert_eq!(look(&rows), look(&whole), "round {round}");
            draw(&mut drawn, &mut rows);
            assert!(drawn.iter().eq(rows.rows()), "round {round}");
        }
    }
}

/// The same numbers at every run.
fn numbers(seed: u64) -> impl FnMut(usize) -> usize {
    let mut state = seed;
    move |under| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((state >> 33) as usize) % under
    }
}

#[test]
fn no_text_and_no_time_is_too_odd() {
    let mut next = numbers(3);
    let parts = [
        "Loved ",
        "Reacted ",
        "Removed ",
        " to ",
        " from ",
        "a heart",
        "“",
        "”",
        "\"",
        "'",
        "…",
        "...",
        "🎈",
        "\u{fe0f}",
        "\u{200d}",
        "é",
        "İ",
        "ß",
        "\n",
        "\u{85}",
        "\u{feff}",
        "(sent with ",
        " effect",
        ")",
        "Lasers",
        "> ",
        "Tipped ✦",
        "5",
        " · tip ",
        "a",
        " ",
        "Correction: ",
        "an image",
        "\u{0}",
        "boo",
    ];
    let mut all = Vec::new();
    for i in 0..4000 {
        let text: String = (0..next(9)).map(|_| parts[next(parts.len())]).collect();
        let said = words::sent_with(&text).text;
        assert!(text.starts_with(said));
        let read = (words::read_reaction(&text), words::read_tip(&text), words::read_answer(&text), words::effect_for(&text));
        let made =
            (words::reaction_line(&text).is_some(), words::message_line(&text).len() <= text.len(), words::answer_quote(&text).chars().count() <= 80);
        assert_eq!(made, (read.0.is_some(), true, true));
        let at = [i64::MIN, i64::MAX, 0, NOW, next(1000) as i64][next(5)];
        all.push(Said { key: i.to_string(), at, files: next(9) == 0, edited: true, ..if next(2) == 0 { mine(0, &text) } else { theirs(0, &text) } });
    }
    let mut rows = Rows::new(ChatKind::Friend, true, Calendar::default());
    for some in all.chunks(500) {
        rows.change(some.to_vec(), &["3", "none"], [i64::MIN, i64::MAX, NOW][next(3)]);
        rows.send(Said { at: [i64::MIN, i64::MAX][next(2)], ..some[0].clone() });
        rows.wake();
        rows.read();
    }
    let gone: Vec<String> = (0..4000).map(|it| it.to_string()).collect();
    rows.change(vec![], &gone.iter().map(String::as_str).collect::<Vec<_>>(), NOW);
    assert_eq!(rows.rows().count(), 0);
}

#[test]
fn a_very_long_text_is_a_message_and_no_longer_quote_names_it() {
    let long = "é".repeat(3000);
    assert_eq!(words::read_reaction(&format!("Loved “{long}”")), None);
    assert_eq!(words::read_tip(&words::tip_text(5, "", &"a".repeat(32)).replace("a picture", &format!("“{long}”"))), None);
    let quote = |length| Quote::of(&"é".repeat(length));
    let whole = Forms::of(&"é".repeat(1990));
    assert_eq!((whole.named_by(&quote(1990)), whole.named_by(&quote(1989)), Forms::of(&long).named_by(&quote(2000))), (true, false, false));
    assert!(Forms::of(&long).named_by(&Quote::of(&("é".repeat(1990) + "…"))));
}

#[test]
fn a_username_is_never_handed_to_texting() {
    let people: [&[&str]; 4] = [&["@maya"], &["@maya", "@ben"], &["+15550100199", "@maya"], &["@maya", "+15550100199"]];
    let mut ways = 0;
    for to in people {
        for asks in Asks::ALL {
            for device in Sender::ALL {
                for bits in 0..64 {
                    let on = |bit: u32| bits >> bit & 1 == 1;
                    let mut going = send_to_people(*asks, to.to_vec(), on(2), on(0), on(1), *device);
                    ways += usize::from(going.step.is_some());
                    // Whether its ways take it or not, and whoever is signed in by then.
                    for bit in [3, 4] {
                        assert_ne!(going.step, Some(SendStep::Text), "{to:?} {asks:?} {device:?}");
                        going = send_on(going, Some(on(bit)), on(5));
                    }
                }
            }
        }
    }
    assert!(ways > 100);
}

/// The steps of a message that ends each as said, and why it did not go.
fn steps(mut going: Going, went: &[(Option<bool>, bool)]) -> (Vec<SendStep>, Option<NoWay>) {
    let mut done = Vec::new();
    for (went, same) in went {
        done.extend(going.step);
        going = send_on(going, *went, *same);
    }
    assert_eq!(going.step, None);
    (done, going.why)
}

#[test]
fn files_go_first_and_the_words_after_them() {
    use SendStep::{Files, Friend};
    let begin = || send_to_people(Asks::Written, vec!["@maya"], true, true, true, Sender::Own);
    let (yes, no) = ((Some(true), true), (Some(false), true));
    assert_eq!(steps(begin(), &[yes, yes]), (vec![Files, Friend], None));
    assert_eq!(steps(begin(), &[no]), (vec![Files], Some(NoWay::Refused)));
    // Once the files went, only the words are left to send, and not to another friend or as another account.
    assert_eq!(steps(begin(), &[yes, no]), (vec![Files, Friend], Some(NoWay::CaptionLeft)));
    assert_eq!(steps(begin(), &[yes, (None, true)]), (vec![Files, Friend], Some(NoWay::CaptionLeft)));
    assert_eq!(steps(begin(), &[(Some(true), false)]), (vec![Files], Some(NoWay::CaptionLeft)));
}

#[test]
fn a_message_sent_again_is_sent_before_the_old_one_is_deleted() {
    use SendStep::{DeleteOld, Friend, Text};
    let begin = |to| send_to_people(Asks::Again, vec![to], true, true, false, Sender::Own);
    let (yes, no) = ((Some(true), true), (Some(false), true));
    assert_eq!(steps(begin("+15550100199"), &[yes, no]), (vec![Text, DeleteOld], None));
    assert_eq!(steps(begin("+15550100199"), &[no]), (vec![Text], Some(NoWay::Refused)));
    assert_eq!(steps(begin("@maya"), &[no]), (vec![Friend], Some(NoWay::NoRoute)));
}

#[test]
fn what_may_have_gone_is_not_sent_another_way() {
    let begin = || send_to_people(Asks::Written, vec!["+15550100199"], true, true, false, Sender::Own);
    assert_eq!(steps(begin(), &[(Some(false), true), (Some(true), true)]), (vec![SendStep::Friend, SendStep::Text], None));
    assert_eq!(steps(begin(), &[(None, true)]), (vec![SendStep::Friend], Some(NoWay::Refused)));
}

#[test]
fn a_failure_never_writes_over_what_was_typed_since() {
    let back = |left, same_place, in_use| give_back("Dinner?", NoWay::Refused, left, same_place, in_use);
    assert_eq!((back("", true, false), give_back("Dinner?", NoWay::CaptionLeft, "", true, false)), (GiveBack::All, GiveBack::Words));
    assert_eq!((back("Or", true, false), back("", false, false), back("", true, true)), (GiveBack::Offer, GiveBack::Offer, GiveBack::Offer));
    assert_eq!((back(" Dinner?", true, false), give_back(" ", NoWay::Refused, "Or", true, false)), (GiveBack::Nothing, GiveBack::Nothing));
}

fn sends(later: &mut Later) -> Vec<String> {
    later.todo().into_iter().filter_map(|it| if let Do::Send(it) = it { Some(it.id) } else { None }).collect()
}

#[test]
fn a_message_that_waits_is_sent_once_and_kept_until_it_went() {
    let to = ("text", "@maya", "Maya");
    let mut later = Later::new("", "");
    let first = later.plan(to, "One", NOW + 5000, NOW);
    let second = later.plan(to, "Two", NOW + 5000, NOW);
    assert_ne!(first, second);
    assert_eq!(later.wake(), Some(NOW + 5000));
    later.tick(NOW + 4999);
    assert_eq!(sends(&mut later), Vec::<String>::new());
    // One after another, and not twice, whoever asks.
    later.tick(NOW + 5000);
    later.tick(NOW + 6000);
    later.send_now(&first);
    assert_eq!((later.move_to(&first, NOW, NOW), sends(&mut later), later.wake()), (false, vec![first.clone()], None));
    later.went(&first, None, NOW + 6000);
    assert_eq!(sends(&mut later), [second.as_str()]);
    // Three times by itself, and then when the person says.
    for at in [6000, 21_000, 36_000] {
        assert_eq!(later.planned.len(), 1);
        later.went(&second, Some("Offline"), NOW + at);
        assert_eq!((sends(&mut later), later.wake()), (vec![], Some(NOW + at + 15_000).filter(|_| at < 36_000)));
        later.tick(NOW + at + 15_000);
        assert_eq!(sends(&mut later).len(), usize::from(at < 36_000));
    }
    later.send_now(&second);
    assert_eq!(sends(&mut later), [second.as_str()]);
    // Cancelled on its way it stays gone, whatever is heard of it.
    later.cancel(&second);
    later.went(&second, Some("Offline"), NOW);
    assert_eq!((later.planned.len(), later.wake()), (0, None));
}

#[test]
fn one_that_went_is_not_sent_by_a_core_that_began_again_meanwhile() {
    let mut later = Later::new("", "");
    let id = later.plan(("text", "@maya", "Maya"), "One", NOW + 5000, NOW);
    let Some(Do::Keep(PLANNED, kept)) = later.todo().pop() else { panic!() };
    let mut later = Later::new(&kept, "");
    // That it did not go was told the one before, which tried it.
    later.went(&id, Some("Offline"), NOW);
    assert_eq!(later.planned, Later::new(&kept, "").planned);
    later.went(&id, None, NOW);
    assert_eq!((later.planned.len(), later.wake()), (0, None));
}

#[test]
fn what_was_kept_is_read_whatever_is_in_it() {
    let kept = r#"[{"id":"b","k":"text","t":"1","x":"Later","at":9,"w":7,"n":"no","p":[],"new":{"a":1}},7,{"id":"c"},
        {"id":"a","k":"poem","t":"","x":"Sooner","at":3}]"#;
    let mut later = Later::new(kept, "");
    // One field that can't be read loses nothing else, and what a later version added stays.
    assert!(later.move_to("b", 2, NOW));
    let Some(Do::Keep(PLANNED, text)) = later.todo().pop() else { panic!() };
    assert_eq!(
        text,
        format!(
            r#"[{{"id":"{}-1","k":"text","t":"1","x":"Later","at":2,"w":7,"new":{{"a":1}}}},{{"id":"a","k":"poem","t":"","x":"Sooner","at":3}}]"#,
            NOW * 1000
        )
    );
    for odd in [
        "",
        "7",
        "{}",
        "[[]]",
        "{\"u\":7,\"w\":{},\"m\":[1],\"r\":{\"a\":1,\"b\":{\"at\":\"x\"}},\"mirrored\":[1]}",
        "\u{1f}\u{1e}\u{1e}",
        "a\u{1e}-1\u{1e}5\u{1f}b\u{1e}99999999999999999999\u{1e}5",
    ] {
        let mut later = Later::new(odd, odd);
        later.tick(i64::MAX);
        later.tick(i64::MIN);
        assert_eq!((later.wake(), later.todo(), reactions_offered(odd, vec!["👍"], true)), (None, vec![], vec!["👍".to_string()]));
    }
    assert_eq!(reaction_given("", "a\u{1e}b", NOW), "");
}

#[test]
fn what_another_device_put_away_is_told_by_that_one() {
    let mut later = Later::new("", "");
    later.snooze("space:aa", NOW + 5, "Owls", "");
    let away = |key: &str, at| PutAway { key: key.into(), at, words: String::new() };
    later.mirror(&[away("space:bb", NOW + 5), away("text:7", NOW + 5), away("space:cc#1", NOW)], NOW);
    let keys = |of: Vec<PutAway>| of.into_iter().map(|it| it.key).collect::<Vec<_>>();
    assert_eq!((keys(later.snoozed.shown().chats), later.wake()), (vec!["space:aa".into(), "space:bb".into()], Some(NOW + 5)));
    later.todo();
    later.tick(NOW + 5);
    let told = later.todo();
    assert_eq!(told[..told.len() - 1], [Do::Woke { chat: "space:aa".into(), message: None, title: "Owls".into() }]);
    assert_eq!(later.snoozed.woken, ["space:aa", "space:bb"]);
    later.opened("space:bb");
    // A chat it puts a message of away in is no longer one that just came back.
    later.mirror(&[away("space:aa#1", NOW + 9)], NOW + 5);
    assert_eq!(later.snoozed.woken, [""; 0]);
}

#[test]
fn reactions_kept_with_a_message_stand_beside_those_sent_as_texts() {
    let kept = |emoji: &str, by: &str| Reaction { emoji: emoji.into(), by: by.into(), at: NOW, count: 1 };
    let one = Said { reactions: vec![kept("❤️", "?"), kept("👍", "?"), kept("❤️", "@ben"), kept("👍", "?")], ..theirs(1, "Hi") };
    let rows = chat(vec![one, theirs(2, "Loved “Hi”")]);
    let all: Vec<_> = row(&rows, "1").look.reactions.iter().map(|it| (it.emoji.as_str(), it.by.as_str())).collect();
    assert_eq!(all, [("❤️", "@maya"), ("👍", "?"), ("❤️", "@ben")]);
}
