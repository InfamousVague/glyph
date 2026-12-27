use super::given::{reaction_given, reactions_offered};
use super::going::{Asks, Chat, GiveBack, NoWay, SendStep, Sender, What, give_back, send_on, send_to_people, way};
use super::later::{Away, Do, Later, PLANNED, PutAway, SNOOZED, ScheduledMessage, chat_of};
use super::rows::{ChatKind, News, Reaction, Row, RowStatus, Rows, Said, Stage};
use super::words::{self, Forms, Quote, ScreenEffect};
use crate::json;
use crate::json::Json;
use crate::time::{Ahead, Calendar};
use std::sync::LazyLock;

/// The reactions the app offers first.
const OFFERED: [&str; 11] = ["❤️", "👍", "👎", "😂", "‼️", "❓", "😮", "😢", "🙏", "🎉", "🔥"];

/// What the Dart answered that did this before.
static RECORDED: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../vectors/open_chat_v1.json")).unwrap());

fn recorded(name: &str) -> &'static [Json] {
    RECORDED.get(name).unwrap().list().unwrap()
}
fn text(it: &Json) -> &str {
    it.str().unwrap()
}
fn int(it: &Json) -> i64 {
    it.int().unwrap()
}
fn list<'a>(it: &'a Json, key: &str) -> &'a [Json] {
    it.get(key).map_or(&[], |it| it.list().unwrap())
}

#[test]
fn words_are_read_and_said_as_before() {
    for it in recorded("words") {
        let body = it.get_str("s").unwrap();
        let mut now = json!({"s": body});
        let mut put = |key: &str, one: Option<Json>| {
            if let (Some(one), Json::Map(now)) = (one, &mut now) {
                now.set(key, one);
            }
        };
        put("r", words::read_reaction(body).map(|it| json!([it.emoji, it.quote, i64::from(it.removed)])));
        put("n", words::reaction_line(body).map(Json::from));
        let named = |name: String| name[..1].to_lowercase() + &name[1..];
        let sent = words::sent_with(body);
        let effect = sent.screen.map(|it| format!("{it:?}")).or(sent.bubble.map(|it| format!("{it:?}")));
        put("w", effect.map(|it| json!([sent.text, named(it)])));
        put("e", words::effect_for(body).map(|it| named(format!("{it:?}")).into()));
        put("d", words::read_answer(body).map(|it| json!([it.quote, it.text])));
        put("q", Some(words::answer_quote(body).into()));
        put("v", Some(words::message_line(body)).filter(|it| *it != body).map(Json::from));
        put("t", words::read_tip(body).map(|it| json!([i64::from(it.amount), it.quote, it.id])));
        put("x", Some(words::reaction_text("❤️", body, false, false).into()));
        assert_eq!(now.to_string(), it.to_string());
    }
}

#[test]
fn quotes_name_the_messages_they_did() {
    for it in recorded("quotes") {
        let [quote, body, named] = it.list().unwrap() else { panic!() };
        assert_eq!(Forms::of(text(body)).named_by(&Quote::of(text(quote))), int(named) == 1, "{it}");
    }
    for it in recorded("reaction_texts") {
        let [emoji, off, body, video, said] = it.list().unwrap() else { panic!() };
        assert_eq!(words::reaction_text(text(emoji), text(body), int(video) == 1, int(off) == 1), text(said));
    }
    for it in recorded("tip_texts") {
        let [amount, body, id, said] = it.list().unwrap() else { panic!() };
        assert_eq!(words::tip_text(int(amount) as u32, text(body), text(id)), text(said));
    }
    for it in recorded("effects_of") {
        let [emoji, effect] = it.list().unwrap() else { panic!() };
        assert_eq!(words::reacted_effect(text(emoji)), effect.str().map(|it| ScreenEffect::named(it).unwrap()), "{emoji}");
    }
}

/// A message as the recording has it.
fn said(it: &Json) -> Said {
    let [key, at, who, body, about, kept @ ..] = it.list().unwrap() else { panic!() };
    let [marks, stage, via] = text(about).split('/').collect::<Vec<_>>()[..] else { panic!() };
    let at = int(at);
    let reaction = |it: &Json| Reaction { emoji: text(it).into(), by: "?".into(), at, count: 1 };
    Said {
        key: text(key).into(),
        at,
        who: text(who).into(),
        via: via.into(),
        flat: matches!(via, "net" | "x"),
        stage: if stage == "received" { Stage::Came } else { Stage::named(stage).unwrap() },
        words: text(body).into(),
        files: marks.contains('f'),
        line: marks.contains('l'),
        read: !marks.contains('u'),
        edited: marks.contains('e'),
        reactions: kept.first().map_or(vec![], |it| it.list().unwrap().iter().map(reaction).collect()),
    }
}

fn drawn(row: &Row) -> Json {
    let look = &row.look;
    let marks = [(look.day, "d"), (look.first, "a"), (look.last, "z"), (look.new_from, "n"), (look.corrected, "c")];
    let marks: String = marks.iter().filter(|it| it.0).map(|it| it.1).collect();
    let status = match look.status {
        None => "",
        Some(RowStatus::Time) => "t",
        Some(RowStatus::Stage) => "s",
        Some(RowStatus::Waiting) => "w",
        Some(RowStatus::Failed) => "f",
    };
    let mut all = vec![Json::from(row.key.as_str()), format!("{marks}/{status}").into()];
    if !look.reactions.is_empty() {
        all.push(look.reactions.iter().map(|it| format!("{}|{}|{}", it.emoji, it.by, it.at)).collect::<Vec<_>>().into());
    }
    if !look.tips.is_empty() {
        all.push(look.tips.iter().map(|it| format!("{}|{}|{}", &it.id[..4], it.by, it.amount)).collect::<Vec<_>>().into());
    }
    all.into()
}

#[test]
fn rows_are_made_as_before() {
    for (i, chat) in recorded("rows").iter().enumerate() {
        let kind = match chat.get_str("kind").unwrap() {
            "texts" if chat.get("name").unwrap().is_one() => ChatKind::Friend,
            other => ChatKind::named(other).unwrap(),
        };
        let folds = chat.get("fold").unwrap().is_one();
        // The recording begins at 15:06:40 by the calendar it was made with.
        let calendar = Calendar(vec![Ahead { from: 0, by: 54_400_000 }]);
        let mut rows = Rows::new(kind, folds, calendar);
        // Where reactions stay texts, the Dart left out those kept with a message too.
        let said = |it: &Json| Said { reactions: if folds { said(it).reactions } else { vec![] }, ..said(it) };
        // Every message there is, and whether what the Dart took for the first new one had a row: it could be one that was put on
        // another, and the line was over none.
        let mut held: Vec<Said> = Vec::new();
        let mut first_new: Option<bool> = None;
        for (j, step) in list(chat, "steps").iter().enumerate() {
            let now = int(step.get("now").unwrap());
            list(step, "send").iter().for_each(|it| rows.send(said(it)));
            let gone: Vec<&str> = list(step, "gone").iter().map(text).collect();
            let news = rows.change(list(step, "put").iter().map(&said).collect(), &gone, now);
            for one in list(step, "put").iter().map(&said) {
                held.retain(|it| it.key != one.key);
                held.push(one);
            }
            held.retain(|it| !gone.contains(&it.key.as_str()));
            if step.get("read").unwrap().is_one() {
                rows.read();
                first_new.get_or_insert_with(|| {
                    let new = held.iter().filter(|it| it.stage == Stage::Came && !it.read).min_by_key(|it| it.at);
                    new.is_none_or(|new| rows.rows().any(|it| it.said.key == new.key))
                });
            }
            let mut drawn: Vec<String> = rows.rows().map(|it| drawn(it).to_string()).collect();
            let mut was: Vec<String> = list(step, "rows").iter().map(Json::to_string).collect();
            if first_new == Some(false) {
                drawn.iter_mut().chain(&mut was).for_each(|it| *it = it.replace("n/", "/"));
            }
            for (now, was) in drawn.iter().zip(&was) {
                assert_eq!(now, was, "chat {i}, step {j}, {}", chat.get("kind").unwrap());
            }
            assert_eq!(drawn.len(), list(step, "rows").len());
            told(&news, list(step, "told"), &rows, &format!("chat {i}, step {j}"));
        }
    }
}

/// Holds the news to what was told of it: of a reaction's effect, of the message that just came, and of those settled.
fn told(news: &News, was: &[Json], rows: &Rows, at: &str) {
    let mut play = Vec::new();
    if let Some([effect, words]) = was[0].list() {
        play.push((ScreenEffect::named(text(effect)).unwrap(), text(words).to_string()));
    }
    let mut fresh = None;
    if let Some([key, effect, words, was_here]) = was[1].list() {
        let row = rows.rows().find(|it| it.said.key == text(key)).unwrap();
        // The Dart took the one before a deleted message for one that just came, and a line for a message.
        if !was_here.is_one() && !row.said.line {
            fresh = Some(row.key.clone());
            play.extend(effect.str().map(|it| (ScreenEffect::named(it).unwrap(), text(words).to_string())));
        }
    }
    let settled: Vec<&str> = was[2].list().unwrap().iter().map(text).collect();
    assert_eq!((&news.play, &news.fresh, news.settled.iter().map(String::as_str).collect()), (&play, &fresh, settled), "{at}");
}

const N: &str = "+15550100199";
const O: &str = "+15550100177";
const M: &str = "@maya";

/// Sends a message to its end, where the app's own ways take it or not, and answers what was tried in order.
fn send(asks: Asks, chat: Chat, what: What, from: Sender, takes: bool) -> (String, Result<(), NoWay>) {
    let mut tried = Vec::new();
    let mut going = way(asks, chat, what, from);
    while let Some(step) = going.step {
        tried.push(format!("{step:?}"));
        let took = takes || !matches!(step, SendStep::Friend | SendStep::FriendGroup | SendStep::Files);
        going = send_on(going, Some(took), true);
    }
    (tried.join(" "), going.why.map_or(Ok(()), Err))
}

#[test]
fn retry_keeps_the_original_until_another_copy_went() {
    let book = Json::read(include_str!("../../vectors/chat_retries.json")).unwrap();
    for case in book.get("cases").unwrap().list().unwrap() {
        let to = case.get("people").unwrap().list().unwrap().iter().map(text).collect();
        let mms = case.get_str("kind") == Some("mms");
        let refused = case.get("refusal").unwrap().bool().unwrap();
        let mut plan = send_to_people(Asks::Again, to, false, true, mms, Sender::Own);
        let mut tried = vec![];
        while let Some(step) = plan.step {
            tried.push(format!("{step:?}"));
            let accepted = !(step == SendStep::Text && refused);
            plan = send_on(plan, accepted.then_some(true), true);
        }
        assert_eq!(Json::from(tried), *case.get("steps").unwrap(), "{case:?}");
    }
}

/// Every case of the four ways to send there were: the box of a chat, a message sent again (with a reaction and a correction),
/// one that was to go later, and the box of one person's chats shown together. `Friend` is the app's own way, `Text` texting.
#[test]
fn each_message_goes_where_it_went() {
    use Asks::{Again, Later, Together, Written};
    use Sender::{Own, Paired, PairedWithAccount as Account};
    let words = What { words: true, files: false };
    let files = What { words: false, files: true };
    let both = What { words: true, files: true };
    let [number, name, numbers, mixed, nobody]: [&[&str]; 5] = [&[N], &[M], &[N, O], &[N, M], &[]];
    let taken = [
        // Who asks, to whom, what, on which devices, what is tried where the app's own way takes it.
        (Written, number, words, &[Own][..], "Friend"),
        (Written, number, words, &[Paired, Account], "Text"),
        (Written, number, both, &[Own, Paired, Account], "Text"),
        (Written, name, words, &[Own, Account], "Friend"),
        (Written, name, files, &[Own, Account], "Files"),
        (Written, name, both, &[Own, Account], "Files Friend"),
        (Written, numbers, words, &[Own, Paired, Account], "Text"),
        (Written, numbers, both, &[Own, Paired, Account], "Text"),
        // Sent again, a number's words are texted at once: the way they first went is not tried.
        (Again, number, words, &[Own, Paired, Account], "Text DeleteOld"),
        (Again, name, words, &[Own, Account], "Friend DeleteOld"),
        (Again, numbers, words, &[Own, Paired, Account], "Text DeleteOld"),
        (Again, number, both, &[Own, Paired, Account], "Resend"),
        (Again, name, both, &[Own, Paired, Account], "Resend"),
        (Again, mixed, both, &[Own, Paired, Account], "Resend"),
        (Later, number, words, &[Own], "Friend"),
        (Later, number, words, &[Paired, Account], "Text"),
        (Later, name, words, &[Own, Account], "Friend"),
        (Later, numbers, words, &[Own, Paired, Account], "Text"),
        // Together, what the device is counts for nothing, and whether they are a friend for everything.
        (Together, number, words, &[Own, Paired, Account], "Friend"),
        (Together, number, both, &[Own, Paired, Account], "Text"),
        (Together, name, words, &[Own, Paired, Account], "Friend"),
        (Together, name, both, &[Own, Paired, Account], "Files Friend"),
    ];
    for (asks, to, what, devices, tried) in taken {
        for device in devices {
            let went = send(asks, Chat::People { to, friend: true }, what, *device, true);
            assert_eq!(went, (tried.into(), Ok(())), "{asks:?} {to:?} {device:?}");
        }
    }
    let refused = [
        (Written, name, words, &[Own, Account][..], "Friend", NoWay::NoRoute),
        (Written, name, words, &[Paired], "", NoWay::FromPhone),
        (Written, name, files, &[Paired], "", NoWay::FilesFromPhone),
        (Written, name, files, &[Own, Account], "Files", NoWay::Refused),
        (Written, mixed, words, &[Own], "", NoWay::NoRoute),
        (Written, mixed, words, &[Paired, Account], "", NoWay::FromPhone),
        (Written, mixed, both, &[Own, Paired, Account], "", NoWay::FilesFromPhone),
        (Written, nobody, words, &[Own, Paired, Account], "", NoWay::Nobody),
        (Again, name, words, &[Own, Account], "Friend", NoWay::NoRoute),
        (Again, name, words, &[Paired], "", NoWay::FromPhone),
        (Again, mixed, words, &[Own, Paired, Account], "", NoWay::FromPhone),
        (Later, name, words, &[Own, Account], "Friend", NoWay::NoRoute),
        (Later, name, words, &[Paired], "", NoWay::FromPhone),
        (Later, mixed, words, &[Own, Paired, Account], "", NoWay::FromPhone),
        (Later, nobody, words, &[Own], "", NoWay::Nobody),
        (Together, name, words, &[Own, Paired, Account], "Friend", NoWay::NoRoute),
    ];
    for (asks, to, what, devices, tried, why) in refused {
        for device in devices {
            let went = send(asks, Chat::People { to, friend: true }, what, *device, false);
            assert_eq!(went, (tried.into(), Err(why)), "{asks:?} {to:?} {device:?}");
        }
    }
    // Where the app's own way does not take what is to a number, it is texted.
    for (asks, device) in [(Written, Own), (Later, Own), (Together, Own), (Together, Paired)] {
        assert_eq!(send(asks, Chat::People { to: number, friend: true }, words, device, false), ("Friend Text".into(), Ok(())));
    }
    let stranger = |to| send(Together, Chat::People { to, friend: false }, words, Own, true);
    assert_eq!((stranger(number), stranger(name)), (("Text".into(), Ok(())), (String::new(), Err(NoWay::NotAFriend))));

    let group = |closed| Chat::FriendGroup { closed };
    let google = |known| Chat::GoogleGroup { known };
    let others = [
        (Written, google(true), words, Ok("GoogleGroup")),
        (Written, google(true), both, Ok("GoogleGroup")),
        (Written, google(false), words, Err(NoWay::Unverified)),
        (Again, google(true), words, Ok("GoogleGroup DeleteOld")),
        (Again, google(true), both, Err(NoWay::Unverified)),
        (Again, google(false), words, Err(NoWay::Unverified)),
        (Later, google(true), words, Err(NoWay::Unverified)),
        (Written, group(false), words, Ok("FriendGroup")),
        (Written, group(false), both, Err(NoWay::NoFiles)),
        (Written, group(true), words, Err(NoWay::Closed)),
        (Again, group(false), words, Ok("FriendGroup DeleteOld")),
        (Again, group(false), both, Err(NoWay::NoFiles)),
        (Again, group(true), words, Err(NoWay::Closed)),
        (Later, group(true), words, Ok("FriendGroup")),
        (Written, group(false), What { words: false, files: false }, Err(NoWay::Empty)),
    ];
    for (asks, chat, what, then) in others {
        let went = send(asks, chat, what, Own, true);
        assert_eq!(went, then.map_or_else(|why| (String::new(), Err(why)), |it| (it.to_string(), Ok(()))), "{asks:?} {chat:?} {what:?}");
    }
    assert_eq!(send(Later, group(true), words, Own, false), ("FriendGroup".into(), Err(NoWay::NoRoute)));
}

/// What the screens of the app did, tapped through, and its other two ways to send.
#[test]
fn messages_go_as_the_app_sent_them() {
    let mut seen = 0;
    for it in recorded("ways") {
        let it = it.list().unwrap();
        let (asks, device, to) = (text(&it[0]), text(&it[1]), text(&it[2]));
        let device = Sender::ALL[["phone", "paired", "own"].iter().position(|it| *it == device).unwrap()];
        let friend = asks != "linked" || text(&it[3]) == "friend";
        let people: &[&str] = match to {
            "number" => &[N],
            "name" => &[M],
            "numbers" => &[N, O],
            "mixed" => &[N, M],
            _ => &[],
        };
        let closed = to == "group left" || asks == "again" && device != Sender::Own;
        let chat = match to {
            "google" | "google unknown" => Chat::GoogleGroup { known: to == "google" },
            "group" | "group left" => Chat::FriendGroup { closed },
            // Nothing in the core knows a chat that is not there.
            "nowhere" => continue,
            _ => Chat::People { to: people, friend },
        };
        let what = What { words: text(&it[3]) != "files", files: ["files", "both", "again files"].contains(&text(&it[3])) };
        if to.starts_with("group") && what.files && !closed {
            // The app sent the words again without the files, and took both away.
            continue;
        }
        let (asks, [takes, tried, rest @ ..]) = (
            Asks::named(match asks {
                "compose" => "written",
                "linked" => "together",
                other => other,
            })
            .unwrap(),
            &it[4..],
        ) else {
            panic!()
        };
        let (steps, went) = send(asks, chat, what, device, takes.is_one());
        let named = steps.split(' ').filter(|it| !it.is_empty()).map(|it| match it {
            "Friend" => format!("route {}", people[0]),
            "Text" => format!("text {}{}", people.join(","), if what.files { " files" } else { "" }),
            "GoogleGroup" => format!("google{}", if what.files { " files" } else { "" }),
            "FriendGroup" => "group".into(),
            "DeleteOld" => "delete".into(),
            other => other.to_lowercase(),
        });
        assert_eq!(Json::from(named.collect::<Vec<_>>()), *tried, "{it:?}");
        match rest {
            [said, left] => {
                assert_eq!(went.err().map_or(String::new(), |it| format!("{it:?}")), text(said), "{it:?}");
                let put = went.err().filter(|_| asks == Asks::Written && what.words).map(|why| give_back("Dinner?", why, "", true, false));
                assert_eq!(put == Some(GiveBack::All), text(left) == "Dinner?", "{it:?}");
            }
            [ok] => assert_eq!(went.is_ok(), ok.is_one(), "{it:?}"),
            _ => panic!(),
        }
        seen += 1;
    }
    assert!(seen > 150);
}

/// When the recording of what waits for later begins.
const BASE: i64 = 1_750_000_000_000;

#[test]
fn messages_go_later_as_before() {
    for all in recorded("scheduled") {
        let mut later = Later::new("", "");
        let mut now = BASE;
        let mut names: Vec<(String, String)> = Vec::new();
        let mut kept = String::new();
        for step in all.list().unwrap() {
            let [op, sent, answers, was] = step.list().unwrap() else { panic!() };
            let op = op.list().unwrap();
            let id = |at: usize| names.iter().find(|it| it.1 == text(&op[at])).unwrap().0.clone();
            match text(&op[0]) {
                "add" => {
                    let made = later.plan((text(&op[1]), text(&op[2]), text(&op[3])), text(&op[4]), BASE + int(&op[5]), now);
                    names.push((made, text(&op[6]).into()));
                }
                "cancel" => later.cancel(&id(1)),
                "move" => {
                    let old = id(1);
                    let had: Vec<String> = later.planned.iter().map(|it| text(it.get("id").unwrap()).into()).collect();
                    assert!(later.move_to(&old, BASE + int(&op[2]), now));
                    let made = later.planned.iter().map(|it| text(it.get("id").unwrap()).to_string()).find(|it| !had.contains(it)).unwrap();
                    names.push((made, text(&op[3]).into()));
                }
                "now" => later.send_now(&id(1)),
                _ => {
                    now = BASE + int(&op[1]);
                    later.tick(now);
                }
            }
            let mut left = sent.list().unwrap().iter().zip(answers.list().unwrap());
            let mut todo = later.todo();
            while !todo.is_empty() {
                for one in std::mem::take(&mut todo) {
                    match one {
                        Do::Keep(PLANNED, text) => kept = text,
                        Do::Send(ScheduledMessage { id, kind, target, text: words, .. }) => {
                            let (was, answer) = left.next().unwrap();
                            let name = names.iter().find(|it| it.0 == id).unwrap().1.clone();
                            assert_eq!(Json::from(vec![name, kind, target, words]), *was);
                            let failed = match text(answer) {
                                "yes" => None,
                                "no" => Some("Couldn't reach them just now."),
                                why => Some(why),
                            };
                            later.went(&id, failed, now);
                        }
                        other => panic!("{other:?}"),
                    }
                }
                todo = later.todo();
            }
            assert_eq!(left.next(), None);
            let named = names.iter().fold(kept.clone(), |text, (id, name)| text.replace(&format!("{id:?}"), &format!("{name:?}")));
            assert_eq!(named, text(was));
            // What was kept is read back as it was.
            Later::new(&kept, "").planned.iter().zip(&later.planned).for_each(|(a, b)| assert_eq!(a, b));
        }
    }
}

#[test]
fn what_is_put_away_comes_back_as_before() {
    for all in recorded("snoozed") {
        let mut later = Later::new("", "{}");
        let mut now = BASE;
        let mut kept = String::new();
        for step in all.list().unwrap() {
            let [op, woke, was, timers, reminders, follow_ups] = step.list().unwrap() else { panic!() };
            let op = op.list().unwrap();
            let of = |at: usize| text(&op[at]);
            let message = || format!("{}#{}", of(1), of(2));
            match of(0) {
                "snooze" => later.snooze(of(1), BASE + int(&op[2]), of(3), ""),
                "unsnooze" | "cancel" => later.unsnooze(of(1)),
                "opened" => later.opened(of(1)),
                "message" => later.snooze(&message(), BASE + int(&op[3]), of(4), of(5)),
                "unmessage" => later.unsnooze(&message()),
                "dismiss" => later.dismiss(&message()),
                "mirror" => {
                    let away: Vec<_> =
                        op[1].members().iter().map(|it| PutAway { key: it.0.clone(), at: BASE + int(&it.1), words: String::new() }).collect();
                    later.mirror(&away, now);
                }
                _ => {
                    now = BASE + int(&op[1]);
                    later.tick(now);
                }
            }
            let mut told = Vec::new();
            for one in later.todo() {
                match one {
                    Do::Keep(SNOOZED, text) => kept = text,
                    Do::Woke { chat, message: None, title } => told.push(json!([chat, title])),
                    Do::Woke { chat, message: Some((id, words)), title } => told.push(json!([chat, id, title, words])),
                    other => panic!("{other:?}"),
                }
            }
            assert_eq!((Json::from(told), kept.as_str()), (woke.clone(), text(was)), "{op:?}");
            let Away { chats, messages, mut back, .. } = later.snoozed.shown();
            let away: Vec<_> = chats.into_iter().chain(messages.clone()).collect();
            let timed: Vec<_> = away.iter().filter(|it| it.key.starts_with("space:")).map(|it| (it.key.clone(), Json::Int(it.at - BASE))).collect();
            assert_eq!(timed, timers.members());
            assert_eq!(messages.len() + back.len(), follow_ups.list().unwrap().len());
            let id = |key: &str| key[chat_of(key).len() + 1..].to_string();
            back.sort_by_key(|it| chat_of(&it.key).to_string());
            back.sort_by_key(|it| ["text:7", "space:aa", "space:bb"].iter().position(|chat| *chat == chat_of(&it.key)));
            let back = back.iter().map(|it| json!([chat_of(&it.key), id(&it.key), it.words.as_str(), it.at - BASE]));
            assert_eq!(Json::from(back.collect::<Vec<_>>()), *reminders);
        }
    }
}

#[test]
fn reactions_given_most_are_offered_first() {
    let mut kept = String::new();
    for it in recorded("given") {
        let [at, emoji, was @ ..] = it.list().unwrap() else { panic!() };
        kept = reaction_given(&kept, text(emoji), BASE + int(at) * 1000);
        let [text_was, whole, few, quick] = was else { continue };
        assert_eq!(kept, text(text_was));
        let offered = reactions_offered(&kept, OFFERED.to_vec(), true);
        assert_eq!((Json::from(offered[..3].to_vec()), Json::from(offered)), (quick.clone(), whole.clone()));
        assert_eq!(Json::from(reactions_offered(&kept, vec!["👍", "❤️", "🐀", "😂"], false)), *few);
    }
}
