//! What must hold of a linked account, a rule at a time.
use super::account::Account;
use super::database::Shelved;
use super::shelf::{Memory, Shelf};
use super::workspaces::message_page;
use super::*;
use crate::blocks::Block;
use crate::database::Database;
use crate::json;
use crate::time::DAY;

const NOW: i64 = 20_000 * DAY;

fn account(service: LinkedService) -> Account {
    on(service, Box::new(Memory::from(service.id(), &[]).unwrap()))
}
/// An account that is signed in, with its lists answered.
fn on(service: LinkedService, shelf: Box<dyn Shelf>) -> Account {
    let mut it = Account::on(service, shelf);
    signs_in(&mut it, "me");
    it
}
fn signs_in(it: &mut Account, me: &str) {
    let workspaces = match it.service {
        LinkedService::Slack => json!([
            json!({"id": "T1", "name": "Acme", "domain": "acme", "me": "U1"}),
            json!({"id": "T2", "name": "Beta", "domain": "beta", "me": "U2"}),
        ]),
        LinkedService::Discord => json!([json!({"id": "5", "name": "Five", "me": me}), json!({"id": "6", "name": "Six", "me": me})]),
        _ => json!([]),
    };
    it.heard(NOW, &json!({"ev": "linked", "me": me, "handle": "jo", "conversation_v2": true, "thread_actions": true, "workspaces": workspaces}));
    it.asks.clear();
}

fn said(chat: &str, id: &str, at: i64, text: &str) -> Json {
    json!({"ev": "message", "chat": chat, "id": id, "ts": NOW + at, "from": "ann", "name": "Ann", "text": text})
}
/// The most that is kept of a chat of the network these are tried on.
const MOST: usize = 400;

fn words(text: &str) -> LinkedWords {
    LinkedWords { text: text.into(), target: None, thread: None, mentions: Vec::new(), notify: false, broadcast: false }
}
/// A chat's messages, by their words.
fn shows(it: &Account, chat: &str) -> Vec<String> {
    it.messages(chat).into_iter().map(|it| it.text).collect()
}
fn line(it: &Account, chat: &str) -> LinkedChat {
    it.row(NOW, chat).unwrap()
}
/// The page of a message, where the person may see it.
pub(super) fn link_to(it: &Account, chat: &str, id: &str) -> Option<String> {
    message_page(&it.page_of(chat)?, id)
}
/// What the helper was asked, and the ticket of it.
fn asked(it: &mut Account, op: &str) -> Vec<(i64, Json)> {
    let all = it.asks.extract_if(.., |it| it.op == op);
    all.map(|it| (it.ticket, it.args.into())).collect()
}

// --- what is said

#[test]
fn a_message_said_twice_is_one_and_counted_once() {
    let mut it = account(LinkedService::Messenger);
    for _ in 0..2 {
        it.heard(NOW, &said("t", "1", 0, "hi"));
    }
    assert_eq!((shows(&it, "t"), line(&it, "t").unread), (vec!["hi".to_owned()], 1));
    assert_eq!(it.messages("t")[0].name, "Ann");
}

#[test]
fn messages_stand_in_the_order_of_their_time() {
    let mut it = account(LinkedService::Discord);
    for (id, at) in [("3", 30), ("1", 10), ("2", 20), ("4", 30)] {
        it.heard(NOW, &said("t", id, at, id));
    }
    assert_eq!(shows(&it, "t"), ["1", "2", "3", "4"]);
    assert_eq!((line(&it, "t").said.as_str(), line(&it, "t").at), ("4", NOW + 30));
}

#[test]
fn what_comes_in_the_chat_on_screen_is_not_unread_but_is_told_as_read() {
    let mut it = account(LinkedService::Twitter);
    it.watching = Some("t".into());
    it.heard(NOW, &said("t", "1", 0, "hi"));
    assert_eq!(line(&it, "t").unread, 0);
    it.read("t");
    assert_eq!(asked(&mut it, "read"), [(2, json!({"to": "t", "upto": "1"}))]);
    it.read("t");
    assert_eq!(asked(&mut it, "read"), [], "once is enough");
}

/// Where the service counts itself, what came to a chat on screen is told as read too, and so is a thread's reply.
#[test]
fn a_chat_is_told_as_read_as_far_as_its_newest_message_wherever_that_stands() {
    let mut it = account(LinkedService::Matrix);
    it.watching = Some("7".into());
    it.heard(NOW, &said("7", "a", 0, "hi"));
    let Json::Map(mut reply) = said("7", "b", 1, "in the thread") else { unreachable!() };
    reply.set("thread", "a");
    it.heard(NOW, &reply.into());
    it.read("7");
    assert_eq!(asked(&mut it, "read"), [(2, json!({"to": "7", "upto": "b"}))]);
}

/// Matrix and Telegram say only when asked what came while the account was away.
#[test]
fn the_newest_messages_are_brought_each_time_where_some_may_be_missing() {
    for (service, is_brought) in [(LinkedService::Matrix, true), (LinkedService::Telegram, true), (LinkedService::Twitter, false)] {
        let mut it = account(service);
        (1..=20).for_each(|at| it.heard(NOW, &said("7", &at.to_string(), at, "hi")));
        assert_eq!(it.load("7", false).is_some(), is_brought, "{service:?}");
    }
}

#[test]
fn a_number_stands_in_for_a_name_until_a_message_says_one() {
    let mut it = account(LinkedService::WhatsApp);
    it.heard(NOW, &json!({"ev": "name", "id": "ann", "handle": "+15550102"}));
    assert_eq!(it.someone("ann").name, "+15550102");
    it.heard(NOW, &said("7", "1", 0, "hi"));
    assert_eq!(it.someone("ann").name, "Ann");
}

/// The service counts what was read here until it is told, and may count it still as it connects again.
#[test]
fn what_was_read_here_stays_read() {
    let mut it = account(LinkedService::Messenger);
    let counts = |last: i64| json!({"ev": "chat", "id": "t", "last": NOW + last, "unread": 1});
    it.heard(NOW, &said("t", "1", 5, "hi"));
    it.read("t");
    it.asks.clear();
    it.heard(NOW, &counts(5));
    assert_eq!((line(&it, "t").unread, asked(&mut it, "read").len()), (0, 1), "it is told again");
    it.heard(NOW, &counts(5));
    assert_eq!((line(&it, "t").unread, asked(&mut it, "read").len()), (0, 0), "but once");
    it.heard(NOW, &counts(6));
    assert_eq!(line(&it, "t").unread, 1);
}

#[test]
fn a_late_receipt_does_not_read_what_came_after_it() {
    let mut it = account(LinkedService::Slack);
    it.heard(NOW, &said("T1-D1", "2.0", 20, "hi"));
    let receipt = |at: i64| json!({"ev": "receipt", "chat": "T1-D1", "from": "U1", "id": "1.0", "ts": NOW + at, "kind": "read"});
    it.heard(NOW, &receipt(10));
    assert_eq!(line(&it, "T1-D1").unread, 1);
    it.heard(NOW, &receipt(20));
    assert_eq!(line(&it, "T1-D1").unread, 0);
}

#[test]
fn a_thread_that_is_gone_is_heard_of_no_more_until_it_is_back() {
    let mut it = account(LinkedService::Discord);
    let thread =
        |member: bool| json!({"ev": "chat", "id": "guild:5:70", "kind": "channel", "thread": true, "parent": "guild:5:50", "member": member});
    it.heard(NOW, &thread(true));
    let ticket = it.send(NOW, "guild:5:70", &words("hi")).unwrap();
    it.heard(NOW, &json!({"ev": "thread_sync", "team": "5", "active": json!([])}));
    assert_eq!((it.ended[0].ticket, it.ended[0].refusal), (ticket, Some(LinkedRefusal::ChatGone)));
    it.heard(NOW, &said("guild:5:70", "1", 0, "late"));
    it.heard(NOW, &thread(false));
    assert_eq!(it.list(NOW), []);
    it.heard(NOW, &thread(true));
    it.heard(NOW, &said("guild:5:70", "2", 0, "back"));
    assert_eq!(shows(&it, "guild:5:70"), ["back"]);
}

#[test]
fn a_thread_is_made_once_and_taken_as_it_was_asked_for() {
    let channel = |member: bool| json!({"ev": "chat", "id": "guild:5:50", "kind": "channel", "member": member, "can_start_thread": true});
    let made = |parent: &str| {
        json!({
            "id": "guild:5:70", "team": "5", "parent": parent, "kind": "channel", "thread": true, "member": true, "archived": false,
        })
    };
    for (parent, leaves, took) in [("guild:5:50", false, true), ("guild:5:51", false, false), ("guild:5:50", true, false)] {
        let mut it = account(LinkedService::Discord);
        it.heard(NOW, &channel(true));
        assert_eq!(it.start_thread("guild:5:50", " ", None, false), Err(LinkedRefusal::Unfit));
        let ticket = it.start_thread("guild:5:50", "plans", None, false).unwrap();
        assert_eq!(it.start_thread("guild:5:50", "plans", None, false), Err(LinkedRefusal::Already));
        it.heard(NOW, &channel(!leaves));
        it.answered(NOW, ticket, Ok(&made(parent)));
        assert_eq!(it.ended[0].chat.is_some(), took);
        assert_eq!((it.ended[0].refusal.is_none(), it.row(NOW, "guild:5:70").is_some()), (took, took));
    }
}

#[test]
fn someone_writes_for_a_few_seconds() {
    let mut it = account(LinkedService::Twitter);
    it.heard(NOW, &said("t", "1", 0, "hi"));
    let typing = |who: &str| json!({"ev": "typing", "chat": "t", "from": who});
    it.heard(NOW, &typing("me"));
    assert_eq!((it.typing_in("t").len(), it.wake_at()), (0, None));
    it.heard(NOW, &typing("ann"));
    assert_eq!((it.typing_in("t"), it.wake_at()), (vec!["Ann"], Some(NOW + 5001)));
    it.wake(NOW + 5001);
    assert!(it.typing_in("t").is_empty());
    it.writing("t");
    assert_eq!(asked(&mut it, "typing").len(), 1);
}

#[test]
fn what_is_sent_while_the_helper_is_away_shows_as_failed() {
    let mut it = account(LinkedService::Messenger);
    it.heard(NOW, &said("t", "1", 0, "hi"));
    it.lost();
    assert_eq!(it.send(NOW, "t", &words("yes")), Err(LinkedRefusal::Away));
    assert_eq!((it.messages("t")[1].text.as_str(), it.messages("t")[1].failed), ("yes", true));
}

#[test]
fn a_page_of_older_messages_is_not_news() {
    let mut it = account(LinkedService::Instagram);
    it.heard(NOW, &said("t", "9", 0, "newest"));
    it.read("t");
    let ticket = it.load("t", true).unwrap();
    assert_eq!(it.load("t", true), Some(ticket), "the page that is on its way is the one");
    assert_eq!(asked(&mut it, "history")[0].1, json!({"chat": "t", "before": "9", "before_ts": NOW}));
    let page = json!({"messages": json!([json!({"id": "8", "ts": NOW - 5, "from": "ann", "text": "older"}), Json::from("nonsense")]), "more": false});
    it.answered(NOW, ticket, Ok(&page));
    assert_eq!((shows(&it, "t"), line(&it, "t").unread), (vec!["older".to_owned(), "newest".to_owned()], 0));
    assert_eq!((it.has_older("t"), it.load("t", true)), (false, None));
}

#[test]
fn a_thread_on_slack_is_apart_from_its_channel() {
    let mut it = account(LinkedService::Slack);
    it.heard(NOW, &said("T1-C1", "1.0", 0, "first"));
    let reply = |id: &str, at: i64, broadcast: bool| {
        json!({
            "ev": "message", "chat": "T1-C1", "id": id, "ts": NOW + at, "from": "bo", "text": id, "thread": "1.0", "broadcast": broadcast,
        })
    };
    it.heard(NOW, &reply("2.0", 10, false));
    let row = line(&it, "T1-C1");
    assert_eq!((row.said.as_str(), row.unread), ("first", 2), "a reply counts, but is not the channel's line");
    assert_eq!((row.at, it.chats["T1-C1"].number("last")), (NOW, NOW));
    it.heard(NOW, &reply("3.0", 20, true));
    assert_eq!(line(&it, "T1-C1").said, "3.0", "one that is said in the channel too is");
    let first = &it.messages("T1-C1")[0];
    assert_eq!((first.replies, first.last_reply), (2, Some(NOW + 20)));
    it.read_thread("T1-C1", "1.0", "2.0");
    assert!(it.messages("T1-C1").iter().all(|it| !it.unread || it.id == "3.0"));
}

#[test]
fn an_answer_in_a_thread_goes_to_the_message_it_hangs_from() {
    let mut it = account(LinkedService::Slack);
    it.heard(NOW, &said("T1-C1", "1.0", 0, "first"));
    it.heard(NOW, &json!({"ev": "message", "chat": "T1-C1", "id": "2.0", "ts": NOW, "from": "bo", "text": "x", "thread": "1.0"}));
    it.send(NOW, "T1-C1", &LinkedWords { target: Some("2.0".into()), ..words("yes") }).unwrap();
    assert_eq!(asked(&mut it, "send")[0].1.get("quote").unwrap().get("id").unwrap().str(), Some("1.0"));
}

/// Services differ in whether they write the mark that asks for an emoji in colour.
#[test]
fn an_emoji_is_one_reaction_with_its_colour_mark_or_without() {
    let mut it = account(LinkedService::Slack);
    it.heard(NOW, &said("T1-C1", "1.0", 0, "hi"));
    let react = |who: &str, emoji: &str, remove: bool| {
        json!({
            "ev": "reaction", "chat": "T1-C1", "target": "1.0", "from": who, "emoji": emoji, "remove": remove,
        })
    };
    it.heard(NOW, &react("U1", "\u{1f44d}", false));
    it.heard(NOW, &react("bo", "\u{1f44d}\u{fe0f}", false));
    it.heard(NOW, &react("U1", "\u{1f44d}\u{fe0f}", false));
    let given = |it: &Account| it.messages("T1-C1")[0].reactions.iter().map(|it| (it.count, it.mine)).collect::<Vec<_>>();
    assert_eq!(given(&it), [(2, true)]);
    it.heard(NOW, &react("U1", "\u{1f44d}\u{fe0f}", true));
    assert_eq!(given(&it), [(1, false)]);
}

// --- what is sent

#[test]
fn a_message_shows_at_once_and_takes_its_id_from_the_answer() {
    for service in LinkedService::ALL.iter().copied() {
        let chat = if service == LinkedService::Slack { "T1-D1" } else { "7" };
        let mut it = account(service);
        let ticket = it.send(NOW, chat, &words(" hi ")).unwrap();
        let row = it.messages(chat).remove(0);
        assert_eq!((row.text.as_str(), row.sending, row.mine), ("hi", true, true), "{service:?}");
        it.answered(NOW, ticket, Ok(&json!({"id": "8", "ts": NOW + 3})));
        let sent = it.messages(chat).remove(0);
        assert_eq!((sent.id.as_str(), sent.at, sent.sending, sent.failed), ("8", NOW + 3, false, false));
        assert_eq!(sent.row, row.row, "its row stays the one it was");
        assert_eq!(it.ended[0], LinkedEnd::of(ticket));
    }
}

#[test]
fn those_of_one_second_on_telegram_stand_by_its_own_numbers() {
    let mut it = account(LinkedService::Telegram);
    for (id, at) in [("20", 5), ("9", 5), ("100", 5), ("300", 1)] {
        it.heard(NOW, &said("7", id, at, id));
    }
    assert_eq!(shows(&it, "7"), ["300", "9", "20", "100"]);
}

#[test]
fn a_sticker_that_is_said_back_before_it_is_answered_is_one() {
    let mut it = account(LinkedService::Matrix);
    let file = LinkedFile { path: "/tmp/a.webp".into(), kept: "/kept/a.webp".into(), name: "a.webp".into(), voice: false };
    let ticket = it.send_file("7", file, &words(" "), true).unwrap();
    assert_eq!(asked(&mut it, "send_media")[0].1.get_str("text"), Some(""), "gaps are no words");
    let media = json!([json!({"mime": "image/webp", "pointer": json!({"mxc": "made"})})]);
    it.heard(NOW, &json!({"ev": "message", "chat": "7", "id": "1", "ts": NOW, "from": "me", "mine": true, "text": "", "media": media}));
    it.answered(NOW, ticket, Ok(&json!({"id": "1"})));
    let all = it.messages("7");
    assert_eq!((all.len(), all[0].media[0].kind), (1, MediaKind::Sticker));
}

/// The service says a message back before it has answered. Telegram's is told from others by its id alone.
#[test]
fn an_echo_is_never_a_second_message() {
    for service in LinkedService::ALL.iter().copied().filter(|it| *it != LinkedService::Telegram) {
        let chat = if service == LinkedService::Slack { "T1-D1" } else { "7" };
        let mut it = account(service);
        let tickets = [0, 1].map(|at| it.send(NOW + at, chat, &words("hi")).unwrap());
        let echo =
            |id: &str| json!({"ev": "message", "chat": chat, "id": id, "ts": NOW + 5, "from": "me", "mine": true, "text": "hi", "pinned": true});
        it.heard(NOW, &echo("8"));
        assert_eq!(it.messages(chat).len(), 2, "{service:?}");
        it.answered(NOW, tickets[0], Ok(&json!({"id": "8", "ts": NOW + 5})));
        assert_eq!(it.messages(chat).len(), 2);
        it.answered(NOW, tickets[1], Ok(&json!({"id": "9", "ts": NOW + 6})));
        it.heard(NOW, &echo("9"));
        let all: Vec<_> = it.messages(chat).into_iter().map(|it| (it.id, it.sending)).collect();
        assert_eq!(all, [("8".to_owned(), false), ("9".to_owned(), false)], "{service:?}");
        assert_eq!(it.messages(chat)[0].pinned, service.has_workspaces(), "what came with the echo stays");
    }
}

#[test]
fn a_message_that_was_not_taken_is_marked_and_the_trouble_told() {
    let mut it = account(LinkedService::Messenger);
    let ticket = it.send(NOW, "t", &words("hi")).unwrap();
    it.answered(NOW, ticket, Err("too fast"));
    assert!(it.messages("t")[0].failed);
    assert_eq!((it.trouble.as_deref(), it.ended[0].refusal), (Some("too fast"), Some(LinkedRefusal::Told)));
    let ticket = it.send(NOW, "t", &words("again")).unwrap();
    it.answered(NOW, ticket, Ok(&json!({"id": "1"})));
    assert_eq!(it.trouble, None);
}

#[test]
fn nothing_stays_on_its_way_once_the_helper_is_gone() {
    let mut it = account(LinkedService::Messenger);
    let ticket = it.send(NOW, "t", &words("hi")).unwrap();
    it.lost();
    assert!(it.messages("t")[0].failed && it.asks.is_empty());
    let end = it.ended.iter().find(|it| it.ticket == ticket).unwrap();
    assert_eq!(end.refusal, Some(LinkedRefusal::Away));
    assert_eq!(it.send(NOW, "t", &words("hi")), Err(LinkedRefusal::Away));
}

#[test]
fn nothing_is_written_where_the_account_may_not() {
    let mut it = account(LinkedService::Discord);
    let chat = |said: Json| {
        let mut all =
            json!({"ev": "chat", "id": "guild:5:50", "kind": "channel", "name": "general", "member": true, "can_send": true, "archived": false});
        let Json::Map(map) = &mut all else { unreachable!() };
        said.map().unwrap().0.iter().for_each(|(key, one)| map.set(key, one.clone()));
        all
    };
    it.heard(NOW, &chat(json!({})));
    assert_eq!(it.may_write("guild:5:50", None), Ok(()));
    for no in [json!({"member": false}), json!({"can_send": false}), json!({"archived": true})] {
        it.heard(NOW, &chat(no.clone()));
        assert_eq!(it.send(NOW, "guild:5:50", &words("hi")), Err(LinkedRefusal::ChatGone), "{no}");
        it.heard(NOW, &chat(json!({})));
    }
    assert_eq!(it.may_write("guild:5:50", Some("local-1")), Err(LinkedRefusal::MessageGone));
    it.chosen(&["5"], &[]);
    assert_eq!(it.may_write("guild:5:50", None), Err(LinkedRefusal::ChatGone));
}

#[test]
fn uploads_keep_the_caption_and_the_recording_type() {
    // Recorded from the four sendFiles implementations in v0.16.6. The same
    // bytes can be an ordinary file or a recording. A changed voice stays MP3.
    use LinkedService::*;
    let (other, opus, mp4) = ("application/octet-stream", "audio/ogg; codecs=opus", "audio/mp4");
    for (name, voice, types) in [
        ("a.ogg", false, [other, "audio/ogg", other, "audio/ogg"]),
        ("a.ogg", true, [mp4, opus, mp4, "audio/ogg"]),
        ("clip.bin", false, [other; 4]),
        ("clip.bin", true, [mp4, opus, mp4, other]),
        ("a.m4a", false, [mp4; 4]),
        ("a.m4a", true, [mp4, opus, mp4, mp4]),
        ("clip.mp3", false, ["audio/mpeg"; 4]),
        ("clip.mp3", true, ["audio/mpeg"; 4]),
    ] {
        for (service, mime) in [Matrix, WhatsApp, Signal, Twitter].into_iter().zip(types) {
            let mut it = account(service);
            let file = LinkedFile { path: name.into(), kept: name.into(), name: name.into(), voice };
            let ticket = it.send_file("7", file, &words("  Jo!  "), false).unwrap();
            let args = &asked(&mut it, "send_media")[0].1;
            assert_eq!(args.get_str("text"), Some("  Jo!  "));
            assert_eq!(args.get_str("mime"), Some(mime));
            assert!(args.get("voice").is_none());
            it.answered(NOW, ticket, Ok(&json!({"id": "8"})));
            assert_eq!(it.messages("7")[0].media[0].mime, mime);
        }
    }
}

#[test]
fn a_file_shows_once_it_has_gone() {
    let mut it = account(LinkedService::Twitter);
    let file = |name: &str| LinkedFile { path: format!("/tmp/{name}"), kept: format!("/kept/{name}"), name: name.into(), voice: false };
    let ticket = it.send_file("t", file("a.png"), &words("see"), false).unwrap();
    let first = asked(&mut it, "send_media");
    assert_eq!(first, [(ticket, json!({"to": "t", "path": "/tmp/a.png", "mime": "image/png", "name": "a.png", "text": "see"}))]);
    assert!(it.messages("t").is_empty());
    it.answered(NOW, ticket, Ok(&json!({"id": "1", "ts": NOW})));
    assert_eq!((it.ended.pop().unwrap().refusal, it.messages("t")[0].media[0].path.as_deref()), (None, Some("/kept/a.png")));
    let ticket = it.send_file("t", file("b.pdf"), &words(""), false).unwrap();
    it.answered(NOW, ticket, Err("no"));
    assert_eq!((it.ended[0].refusal, it.trouble.as_deref(), it.messages("t").len()), (Some(LinkedRefusal::Told), Some("no"), 1));
}

#[test]
fn a_file_is_brought_down_once_and_only_where_it_is_not_here() {
    let mut it = account(LinkedService::Messenger);
    let media = |kind: &str, pointer: Json| json!([json!({"mime": kind, "name": "a.b/../c.tar", "pointer": pointer})]);
    let file = |it: &Account, at: usize| it.messages("t")[at].media[0].clone();
    for (id, media) in [("1", media("image/jpeg", json!({"url": "x"}))), ("2", media("x/y", json!({"local": "x"})))] {
        it.heard(NOW, &json!({"ev": "message", "chat": "t", "id": id, "ts": NOW, "from": "ann", "media": media}));
    }
    let [picture, other] = [file(&it, 0).file, file(&it, 1).file];
    let place = |name: String| Some(LinkedPlace { local: None, name, size: 0 });
    assert_eq!(it.file_place(picture), place(format!("{picture}.jpg")));
    assert_eq!(it.file_place(other), place(format!("{other}.tar")));
    assert_eq!((it.file_place(1), it.bring(1, "/1")), (None, None));
    assert_eq!(it.bring(other, "/2"), None, "it is a file of this device");
    let ticket = it.bring(picture, "/1").unwrap();
    assert_eq!(asked(&mut it, "download"), [(ticket, json!({"pointer": json!({"url": "x"}), "path": "/1"}))]);
    assert_eq!(it.bring(picture, "/1"), None, "it is on its way");
    it.answered(NOW, ticket, Err("gone"));
    let again = it.bring(picture, "/1").unwrap();
    it.answered(NOW, again, Ok(&json!({})));
    assert_eq!(file(&it, 0).path, None, "the host has yet to say so");
    it.file_is_here(picture, "/1");
    assert_eq!(file(&it, 0).path.as_deref(), Some("/1"));
    it.file_is_here(other, "/2");
    assert_eq!(file(&it, 1).path.as_deref(), Some("/2"));
}

#[test]
fn at_most_four_chats_are_told_as_read_at_once() {
    let mut it = account(LinkedService::Slack);
    let chats: Vec<_> = (0..9).map(|at| format!("T1-D{at}")).collect();
    chats.iter().for_each(|chat| it.heard(NOW, &said(chat, "1.0", 0, "hi")));
    it.read_whole(&chats.iter().map(String::as_str).collect::<Vec<_>>());
    let first = asked(&mut it, "read");
    assert_eq!(first.len(), 4);
    it.answered(NOW, first[0].0, Ok(&Json::Null));
    it.answered(NOW, first[1].0, Err("no"));
    let next = asked(&mut it, "read");
    assert_eq!(next.len(), 2);
    // None of those that wait is told once its workspace is gone.
    it.heard(NOW, &json!({"ev": "unlinked", "team": "T1"}));
    it.heard(NOW, &said("T2-D1", "1.0", 0, "hi"));
    it.read("T2-D1");
    assert_eq!(asked(&mut it, "read").len(), 1);
}

// --- what goes

#[test]
fn a_deleted_message_does_not_come_back() {
    for service in [LinkedService::Messenger, LinkedService::Discord] {
        let mut it = account(service);
        it.heard(NOW, &json!({"ev": "chat", "id": "7", "last": NOW + 1, "snippet": "take this back"}));
        it.heard(NOW, &said("7", "1", 1, "take this back"));
        it.heard(NOW, &json!({"ev": "deleted", "chat": "7", "target": "1"}));
        assert_eq!((shows(&it, "7"), line(&it, "7").said), (Vec::new(), String::new()), "{service:?}");
        let ticket = it.load("7", false).unwrap();
        it.answered(NOW, ticket, Ok(&json!({"messages": json!([json!({"id": "1", "ts": NOW, "from": "ann", "text": "take this back"})])})));
        assert_eq!(shows(&it, "7"), Vec::<String>::new());
        let kept: Vec<u8> = it.commit().into_iter().filter_map(|it| it.bytes).flatten().collect();
        assert!(!String::from_utf8_lossy(&kept).contains("take this back"));
    }
}

#[test]
fn an_account_has_its_own_chats_alone() {
    let mut it = account(LinkedService::Messenger);
    it.heard(NOW, &said("t", "1", 0, "hi"));
    it.heard(NOW, &json!({"ev": "unlinked", "error": "ended"}));
    assert_eq!((it.standing, shows(&it, "t").len()), (LinkedStanding::SignedOut, 1), "what is held can still be read");
    signs_in(&mut it, "me");
    assert_eq!(shows(&it, "t").len(), 1, "the same account carries on");
    let old = it.old_form(true);
    it.commit();
    signs_in(&mut it, "other");
    assert_eq!((it.list(NOW), it.is_ready()), (Vec::new(), true));
    assert!(!it.read_old(&old) && it.list(NOW).is_empty());
}

#[test]
fn an_answer_asked_for_before_a_sign_out_is_thrown_away() {
    let mut it = account(LinkedService::Messenger);
    let page = json!({"messages": json!([json!({"id": "1", "ts": NOW, "from": "ann", "text": "hi"})])});
    let tickets = [it.load("t", false).unwrap(), it.send(NOW, "t", &words("hi")).unwrap()];
    it.forget();
    signs_in(&mut it, "me");
    let before = it.ended.len();
    for ticket in tickets {
        assert_eq!(it.ended.iter().filter(|it| it.ticket == ticket).count(), 1);
        it.answered(NOW, ticket, Ok(&page));
    }
    assert_eq!((it.list(NOW), it.ended.len()), (Vec::new(), before));
    assert!(it.load("t", false).unwrap() > tickets[1], "no ticket is given twice");
}

#[test]
fn signing_out_leaves_nothing_kept() {
    let database = Database::open(None, 0, false).unwrap();
    let mut both = [on(LinkedService::Slack, Box::new(Shelved(database.clone(), "slack"))), account(LinkedService::Slack)];
    let mut beside = on(LinkedService::Discord, Box::new(Shelved(database.clone(), "discord")));
    beside.heard(NOW, &said("7", "1", 0, "stays"));
    beside.commit();
    for it in &mut both {
        it.heard(NOW, &said("T1-C1", "1.0", 0, "hi"));
        let written = it.commit();
        it.forget();
        assert_eq!((it.list(NOW), it.standing, it.workspaces(NOW, true)), (Vec::new(), LinkedStanding::SignedOut, Vec::new()));
        let gone = it.commit();
        assert!(gone.iter().all(|it| it.bytes.is_none()));
        assert!(written.iter().all(|had| gone.iter().any(|it| it.name == had.name)));
    }
    for table in ["linked_chats", "linked_messages", "linked_people", "linked_notes"] {
        let networks = database.find(&format!("SELECT DISTINCT network FROM {table}"), [], |row| row.get::<_, String>(0));
        assert_eq!(networks, ["discord"], "{table}");
    }
}

#[test]
fn a_workspace_that_went_takes_its_chats_along() {
    let mut it = account(LinkedService::Slack);
    it.heard(NOW, &said("T1-C1", "1.0", 0, "one"));
    it.heard(NOW, &said("T2-C1", "1.0", 0, "two"));
    let ticket = it.send(NOW, "T2-C1", &words("hi")).unwrap();
    it.heard(NOW, &json!({"ev": "unlinked", "team": "T2"}));
    it.heard(NOW, &said("T2-C1", "2.0", 0, "late"));
    let chats: Vec<_> = it.list(NOW).into_iter().map(|it| it.id).collect();
    assert_eq!((chats, it.is_ready()), (vec!["T1-C1".to_owned()], true));
    assert_eq!((it.ended[0].ticket, it.ended[0].refusal), (ticket, Some(LinkedRefusal::ChatGone)));
    // The person's own signing out is done by it.
    it.heard(NOW, &json!({"ev": "linked", "workspaces": json!([json!({"id": "T2", "me": "U2"})])}));
    let ticket = it.sign_out_of("T2").unwrap();
    it.heard(NOW, &json!({"ev": "unlinked", "team": "T2"}));
    assert_eq!(it.ended.iter().rfind(|it| it.ticket == ticket), Some(&LinkedEnd::of(ticket)));
    // Two accounts of one workspace have nothing in common.
    it.heard(NOW, &json!({"ev": "linked", "workspaces": json!([json!({"id": "T1", "me": "U9"})])}));
    assert_eq!(it.list(NOW), []);
}

// --- workspaces

#[test]
fn a_mute_for_a_while_ends() {
    let mut it = account(LinkedService::Discord);
    it.heard(
        NOW,
        &json!({"ev": "chat", "id": "guild:5:50", "kind": "channel", "name": "general", "unread": 2, "muted": true, "muted_until": NOW + 10}),
    );
    let waits = |it: &Account, now: i64| (it.row(now, "guild:5:50").unwrap().muted, it.waiting_in(now, |_| true).len());
    assert_eq!((waits(&it, NOW), waits(&it, NOW + 10)), ((true, 0), (false, 1)));
}

#[test]
fn what_is_asked_of_a_workspace_and_what_its_answer_brings() {
    let mut it = account(LinkedService::Slack);
    it.heard(NOW, &json!({"ev": "chat", "id": "T1-C1", "kind": "channel", "member": true}));
    let ticket = it.set_purpose("T1-C1", "plans").unwrap();
    it.answered(NOW, ticket, Ok(&json!({})));
    assert_eq!(it.channel(NOW, "T1-C1").unwrap().purpose, "plans");
    let ticket = it.channel_members("T1-C1", "").unwrap();
    it.answered(NOW, ticket, Ok(&json!({"members": json!([json!({"id": "U3", "name": " Kim ", "presence": "active"})]), "next": "p2"})));
    let end = it.ended.pop().unwrap();
    assert_eq!((end.people[0].name.as_str(), end.next.as_str(), it.presence_of("U3")), ("Kim", "p2", "active"));
    let ticket = it.profile("T1", "U3").unwrap();
    it.answered(NOW, ticket, Ok(&json!({"id": "U3", "handle": "kim"})));
    assert_eq!(it.ended.pop().unwrap().people[0].name, "kim");
    let ticket = it.ask_presence("T1", &["U3"; 60]).unwrap();
    assert_eq!(asked(&mut it, "presence")[0].1.get("who").unwrap().list().unwrap().len(), 50);
    it.answered(NOW, ticket, Ok(&json!({"U3": "away"})));
    assert_eq!(it.presence_of("U3"), "away");
    it.pin("T1-C1", "1.0", false).unwrap();
    assert_eq!(asked(&mut it, "pin")[0].1, json!({"to": "T1-C1", "target": "1.0", "remove": false}));
    it.heard(NOW, &json!({"ev": "chat", "id": "T1-C1", "kind": "channel", "member": false}));
    assert_eq!(it.pin("T1-C1", "1.0", false), Err(LinkedRefusal::ChatGone));
}

#[test]
fn channels_are_asked_for_again_after_two_minutes() {
    let mut it = account(LinkedService::Discord);
    assert_eq!(it.channels(NOW, "5", false), None);
    assert_eq!(it.channels(NOW, "5", false), None);
    let all = asked(&mut it, "channels");
    assert_eq!(all.len(), 1);
    it.answered(NOW, all[0].0, Ok(&json!([json!({"id": "guild:5:1", "member": true}), json!({"id": "guild:5:2"})])));
    assert_eq!(it.channels(NOW + 119_999, "5", false).unwrap().len(), 1);
    assert_eq!(it.channels(NOW, "5", true), None, "those the account isn't in were not asked for");
    it.asks.clear();
    assert_eq!((it.channels(NOW + 120_000, "5", false), it.asks.len()), (None, 0), "what is on its way is enough");
}

#[test]
fn a_link_leads_to_the_service_and_nowhere_else() {
    let mut slack = account(LinkedService::Slack);
    slack.heard(NOW, &said("T1-C1", "17.5", 0, "hi"));
    assert_eq!(link_to(&slack, "T1-C1", "17.5").as_deref(), Some("https://acme.slack.com/archives/C1/p175"));
    assert_eq!(link_to(&slack, "T1-C1", "local-1"), None);
    slack.heard(NOW, &json!({"ev": "linked", "workspaces": json!([json!({"id": "T1", "me": "U1", "domain": "evil.example/x?"})])}));
    assert_eq!(link_to(&slack, "T1-C1", "17.5"), None);
    let discord = account(LinkedService::Discord);
    assert_eq!(link_to(&discord, "7", "8").as_deref(), Some("https://discord.com/channels/@me/7/8"));
    assert_eq!((link_to(&discord, "7", "8/../9"), link_to(&discord, "guild:9:7", "8")), (None, None));
}

// --- what is kept

#[test]
fn the_newest_four_hundred_of_a_chat_are_kept() {
    let database = Database::open(None, 0, false).unwrap();
    let mut it = on(LinkedService::Twitter, Box::new(Shelved(database.clone(), "twitter")));
    for at in 0..MOST as i64 + 20 {
        it.heard(NOW, &said("t", &at.to_string(), at, &at.to_string()));
        if at % 50 == 0 {
            it.commit();
        }
    }
    it.commit();
    let again = Account::on(LinkedService::Twitter, Box::new(Shelved(database, "twitter")));
    let all = shows(&again, "t");
    assert_eq!((all.len(), all[0].as_str(), all[MOST - 1].as_str()), (MOST, "20", "419"));
    assert_eq!(line(&again, "t"), line(&it, "t"));
}

#[test]
fn one_that_was_on_its_way_as_the_app_closed_has_failed() {
    let database = Database::open(None, 0, false).unwrap();
    let mut it = on(LinkedService::Twitter, Box::new(Shelved(database.clone(), "twitter")));
    it.send(NOW, "t", &words("hi")).unwrap();
    it.commit();
    let again = Account::on(LinkedService::Twitter, Box::new(Shelved(database, "twitter")));
    assert!(again.messages("t")[0].failed);
}

#[test]
fn the_form_before_is_read_once_and_again_where_another_version_wrote_it() {
    let mut it = Account::on(LinkedService::Messenger, Box::new(Memory::from("messenger", &[]).unwrap()));
    let old = r#"{"chats":{"t":{"unread":2,"last":5,"later":{"x":[1]}},"bad":7},"localSources":[{"a":1}],
        "messages":{"t":[{"id":"1","ts":5,"from":"ann","text":"hi","new":true},3],"bad":{}},"names":{"ann":"Ann","bo":4}}"#;
    assert!(it.read_old(old));
    assert_eq!((shows(&it, "t"), line(&it, "t").unread, it.messages("t")[0].name.as_str()), (vec!["hi".to_owned()], 2, "Ann"));
    let ours = it.old_form(true);
    for kept in [r#""later":{"x":[1]}"#, r#""new":true"#, r#""localSources":[{"a":1}]"#] {
        assert!(ours.contains(kept), "{kept}");
    }
    signs_in(&mut it, "me");
    it.heard(NOW, &said("t", "2", 0, "newer"));
    assert!(!it.read_old(&ours) && shows(&it, "t").len() == 2, "what the core wrote itself tells it nothing");
    assert!(!it.read_old("[1]") && !it.read_old("{") && shows(&it, "t").len() == 2);
    assert!(it.read_old(old) && shows(&it, "t").len() == 1, "the version before ran since");
}

// --- what others write

/// A small generator, so that a failure can be found again.
pub(super) struct Dice(pub u64);
impl Dice {
    pub fn below(&mut self, most: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) % most as u64) as usize
    }
    pub fn of<T: Copy>(&mut self, all: &[T]) -> T {
        all[self.below(all.len())]
    }

    pub fn json(&mut self, deep: u32) -> Json {
        const TEXTS: [&str; 16] = [
            "",
            " ",
            "t",
            "1",
            "1.0",
            "T1-C1",
            "T2-D1",
            "guild:5:50",
            "guild:5:",
            "local-1",
            "me",
            "👍",
            "#x",
            "https://a.b/\u{0}",
            "\u{1f}\u{1e}",
            "é\u{301}",
        ];
        const NUMBERS: [i64; 7] = [0, 1, -1, i64::MAX, i64::MIN, NOW, 4_294_967_296];
        match self.below(if deep == 0 { 6 } else { 9 }) {
            0 => Json::Null,
            1 => Json::Bool(self.below(2) == 0),
            2 => Json::Int(self.of(&NUMBERS)),
            3 => Json::Real([1e300, -0.5, 1e19][self.below(3)]),
            4 | 5 => self.of(&TEXTS).into(),
            6 => Json::List((0..self.below(4)).map(|_| self.json(deep - 1)).collect()),
            _ => self.map(deep).into(),
        }
    }
    pub fn map(&mut self, deep: u32) -> Map {
        const KEYS: [&str; 44] = [
            "id",
            "chat",
            "target",
            "from",
            "ts",
            "text",
            "mine",
            "media",
            "reactions",
            "quote",
            "thread",
            "broadcast",
            "replies",
            "reply_users",
            "last_reply",
            "mentions",
            "entities",
            "cards",
            "cards_only",
            "emoji",
            "remove",
            "count",
            "key",
            "team",
            "kind",
            "title",
            "name",
            "members",
            "unread",
            "last",
            "snippet",
            "muted",
            "muted_until",
            "member",
            "archived",
            "workspaces",
            "me",
            "handle",
            "start",
            "length",
            "user",
            "parent",
            "parents",
            "active",
        ];
        let mut out = Map::default();
        for _ in 0..self.below(12) {
            let key = self.of(&KEYS);
            out.set(key, self.json(deep.saturating_sub(1)));
        }
        out
    }
}

pub(super) const EVENTS: [&str; 18] = [
    "linked",
    "unlinked",
    "connected",
    "workspaces",
    "muted",
    "chat",
    "name",
    "message",
    "message",
    "message",
    "edited",
    "cards",
    "reaction",
    "receipt",
    "deleted",
    "typing",
    "thread_sync",
    "left",
];

#[test]
fn nothing_a_helper_or_a_kept_file_says_brings_it_down() {
    for service in LinkedService::ALL.iter().copied() {
        for seed in 0..60 {
            let mut dice = Dice(seed * 77 + service as u64);
            let mut it = account(service);
            for step in 0..120 {
                let now = NOW + step;
                let chat = dice.of(&["t", "T1-C1", "T2-D1", "guild:5:50", "1"]);
                match dice.below(12) {
                    0..=6 => {
                        let mut line = dice.map(3);
                        line.set("ev", dice.of(&EVENTS));
                        if dice.below(4) > 0 {
                            line.set("chat", chat);
                            line.set("id", dice.of(&["1", "2", "1.0", "T1-C1"]));
                        }
                        it.heard(now, &line.into());
                    }
                    7 => _ = it.send(now, chat, &LinkedWords { target: Some("1".into()).filter(|_| dice.below(2) == 0), ..words("hi") }),
                    8 => {
                        _ = (
                            it.load(chat, dice.below(2) == 0),
                            it.channels(now, "5", true),
                            it.load_thread(chat, "1", "", "").is_ok(),
                            it.pins(chat).is_ok(),
                        )
                    }
                    9 => {
                        _ = (
                            it.read(chat),
                            it.read_whole(&[chat]),
                            it.react(chat, "1", "👍", false).is_ok(),
                            it.start_thread("guild:5:50", "x", None, false).is_ok(),
                        )
                    }
                    _ => {
                        for ask in std::mem::take(&mut it.asks) {
                            let answer = dice.json(4);
                            it.answered(now, ask.ticket, if dice.below(5) == 0 { Err("no") } else { Ok(&answer) });
                        }
                    }
                }
                let _ = (
                    it.list(now),
                    it.messages(chat),
                    it.latest(chat),
                    it.channel(now, chat),
                    it.waiting_in(now, |_| true).len(),
                    link_to(&it, chat, "1"),
                    it.wake(now),
                );
            }
            // What is kept of it opens as it is, and so does its old form.
            let blocks: Vec<Block> = it.commit().into_iter().filter(|it| it.bytes.is_some()).collect();
            let again = Account::on(service, Box::new(Memory::from(service.id(), &blocks).unwrap()));
            assert_eq!(again.list(NOW).len(), it.chats.len(), "{service:?} {seed}");
            let mut old = Account::on(service, Box::new(Memory::from(service.id(), &[]).unwrap()));
            assert!(old.read_old(&it.old_form(true)));
            assert!(old.read_old(&Json::Map(dice.map(5)).to_string()));
            let mut kept = Map::default();
            for key in ["chats", "messages", "names", "handles", "avatars", "workspaces", "localSources"] {
                kept.set(key, dice.json(5));
            }
            assert!(old.read_old(&Json::Map(kept).to_string()));
            let _ = (old.list(NOW), old.old_form(true));
        }
    }
}
