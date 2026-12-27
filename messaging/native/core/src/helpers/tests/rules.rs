//! What must hold of the helpers, a rule at a time.
use super::accounts::{Accounts, missing};
use super::line::{MOST_ASKED, MOST_HEARD};
use super::matrix::{Matrix, is_plain};
use super::phone::phone_number;
use super::signal::Signal;
use super::whatsapp::WhatsApp;
use super::*;

// --- a line

/// What came of some bytes, in words.
fn told(line: &mut Line<&'static str>, bytes: &[u8]) -> Vec<String> {
    let one = |it: Said<&'static str>| match it {
        Said::Answer(then, answer) => format!("{then}: {answer:?}"),
        Said::Event(m) => Json::Map(m).to_string(),
    };
    line.came(bytes).into_iter().map(one).collect()
}

#[test]
fn a_request_is_named_by_the_line_and_never_by_its_arguments() {
    let mut line = Line::new(Form::Numbered);
    let asked = line.ask("send", json!({"id": 99, "op": "unlink", "text": "hi"}).into_map(), NOW, "a").unwrap();
    assert_eq!(Json::read(&asked).unwrap().sorted(), json!({"id": 1, "op": "send", "text": "hi"}));
    assert!(asked.ends_with("}\n"));
    let mut line = Line::new(Form::Tagged);
    let asked = line.ask("sendMessage", json!({"@extra": "q9", "@type": "logOut"}).into_map(), NOW, "a").unwrap();
    assert_eq!(*asked, "{\"@extra\":\"q1\",\"@type\":\"sendMessage\"}\n");
}

#[test]
fn answers_come_in_any_order_and_in_any_pieces() {
    let mut line = Line::new(Form::Numbered);
    for then in ["a", "b", "c"] {
        line.ask("x", Map::default(), NOW, then).unwrap();
    }
    let bytes = "{\"id\":2,\"ok\":true,\"result\":\"é\"}\r\n{\"ev\":\"up\"}\n\n{\"id\":1,\"ok\":false,\"error\":\"no\"}\n".as_bytes();
    let all: Vec<String> = bytes.iter().flat_map(|one| told(&mut line, &[*one])).collect();
    assert_eq!(all, ["b: Ok(Text(\"é\"))", "{\"ev\":\"up\"}", "a: Err(Told(\"no\", 0))"]);
    // An answer is told once, and one to nothing is for nothing.
    assert!(told(&mut line, bytes).iter().all(|it| it == "{\"ev\":\"up\"}"));
    assert!(line.is_busy());
}

#[test]
fn a_broken_line_or_one_that_is_too_long_is_left_out_and_the_next_is_read() {
    let mut line: Line<&str> = Line::new(Form::Numbered);
    assert!(told(&mut line, b"{\"ev\":\n5\n[1]\n\xff\xfe{}\nwords\n").is_empty());
    let long = [&b"{\"ev\":\""[..], &vec![b'x'; MOST_HEARD], b"\"}\n{\"ev\":\"next\"}\n"].concat();
    assert_eq!(told(&mut line, &long), ["{\"ev\":\"next\"}"]);
    // The same where it comes a little at a time.
    assert!(told(&mut line, b"{\"ev\":\"").is_empty());
    let piece = vec![b'x'; MOST_HEARD / 8];
    assert!((0..9).all(|_| told(&mut line, &piece).is_empty()));
    assert_eq!(told(&mut line, b"\"}\n{\"ev\":\"next\"}\n"), ["{\"ev\":\"next\"}"]);
}

#[test]
fn what_is_not_answered_in_time_is_given_up() {
    let mut line = Line::new(Form::Numbered);
    line.ask("x", Map::default(), NOW + 30, "a").unwrap();
    line.ask("x", Map::default(), NOW + 10, "b").unwrap();
    assert_eq!(line.wake(), Some(NOW + 10));
    assert_eq!((line.late(NOW + 9), line.late(NOW + 10)), (vec![], vec!["b"]));
    assert!(told(&mut line, b"{\"id\":2,\"ok\":true}\n").is_empty(), "it came after all");
    assert_eq!(line.wake(), Some(NOW + 30));
}

#[test]
fn a_request_that_is_more_than_a_helper_takes_is_not_said() {
    let mut line = Line::new(Form::Numbered);
    let ask = |line: &mut Line<_>, long: usize| line.ask("x", json!({"text": "x".repeat(long)}).into_map(), NOW, "a").is_ok();
    let around = "{\"text\":\"\",\"id\":1,\"op\":\"x\"}\n".len();
    assert!(!ask(&mut line, MOST_ASKED - around + 1));
    assert!(!line.is_busy());
    assert!(ask(&mut line, MOST_ASKED - around));
}

#[test]
fn half_a_line_of_a_helper_that_ended_is_not_joined_to_the_next_one_s() {
    let mut line = Line::new(Form::Numbered);
    line.ask("ping", Map::default(), NOW, "a").unwrap();
    assert!(!line.is_busy(), "asking how things stand is no work");
    line.ask("send", Map::default(), NOW, "b").unwrap();
    assert!(told(&mut line, b"{\"id\":1,").is_empty());
    assert_eq!(line.give_up(), ["a", "b"]);
    line.ended();
    assert_eq!(told(&mut line, b"{\"ev\":\"up\"}\n"), ["{\"ev\":\"up\"}"]);
}

// --- signing out

#[test]
fn a_sign_out_no_helper_heard_goes_before_all_else_but_the_key() {
    let mut on = Play::new(Signal::default(), LinkedService::Signal, "waits");
    on.it.started(NOW, Some(&[7; 32]));
    let first: Vec<String> = on.it.lines().iter().map(|it| it.to_string()).collect();
    assert_eq!(first, [format!("{{\"op\":\"seal_key\",\"key\":\"{}\"}}\n", base64::encode(&[7; 32])), "{\"id\":1,\"op\":\"unlink\"}\n".into()]);
    // Nothing it says of the account is taken until it was told.
    on.says(json!({"ev": "linked", "aci": "me", "number": "+15550100"}));
    on.says(json!({"ev": "message", "chat": "jo", "from": "jo", "ts": NOW, "text": "hi"}));
    assert!(!on.it.account.is_ready() && on.it.account.chat_ids().is_empty() && on.ops().is_empty());
    on.says(json!({"id": 1, "ok": true}));
    assert_eq!((on.it.program.sign_out(), on.ops()), ("", vec!["status".into()]));
}

#[test]
fn nothing_from_before_a_sign_out_lands_after_it() {
    let mut on = signal();
    on.send("jo", "hi");
    on.it.group_details(NOW, "g").unwrap();
    let asked = [on.next("send"), on.next("group_info")];
    on.it.sign_out(NOW);
    assert_eq!((on.it.program.sign_out(), on.it.account.standing), ("waits", LinkedStanding::SignedOut));
    on.answer(&asked[0], Ok(json!({"ts": NOW})));
    on.answer(&asked[1], Ok(json!({"id": "g", "title": "The group"})));
    on.does("unlink", Json::Null);
    assert!(on.it.account.chat_ids().is_empty() && on.it.account.contacts().is_empty() && !on.it.account.is_ready());
    assert_eq!(on.it.program.sign_out(), "");
}

#[test]
fn nobody_signs_in_while_the_last_sign_out_is_untold() {
    let mut on = signal();
    on.it.sign_out(NOW);
    on.refuses("unlink", "not now");
    assert_eq!(on.it.program.sign_out(), "waits");
    on.it.sign_in(NOW);
    on.refuses("unlink", "not now");
    assert_eq!((on.it.trouble, on.it.signing.is_some(), on.ops().len()), (Some(LinkedTrouble::StillOut), false, 0));
    // It goes on by itself once it was told, but not where the person left it meanwhile.
    on.it.sign_in(NOW);
    on.does("unlink", Json::Null);
    assert_eq!((on.it.trouble, on.does("link", Json::Null)), (None, json!({"name": "Uplink"})));
    on.it.sign_out(NOW);
    on.it.sign_in(NOW);
    on.it.signing = None;
    on.does("unlink", Json::Null);
    assert!(on.ops().is_empty());
}

#[test]
fn a_helper_that_ended_leaves_nothing_waiting() {
    let mut on = signal();
    on.send("jo", "hi");
    let ticket = on.it.group_details(NOW, "g").unwrap();
    on.it.ended(NOW, true);
    assert_eq!(on.end(ticket).refusal, Some(LinkedRefusal::Away));
    assert!(on.last("jo").failed && !on.it.is_busy());
    assert_eq!((on.it.up, on.it.wake()), (Some(false), on.it.program.wake()));
    assert!(on.it.program.wake().is_some(), "it is to be started again");
}

#[test]
fn a_helper_that_does_not_know_a_ping_is_asked_for_its_status() {
    let mut on = signal();
    on.it.ping(NOW, 4, false);
    on.refuses("ping", "unknown op \"ping\"");
    on.does("status", json!({"linked": true, "connected": true}));
    on.it.ping(NOW, 5, true);
    assert_eq!(on.does("ping", json!({"connected": true, "answered": true})), json!({"now": true}));
    on.it.ping(NOW, 6, false);
    on.does("ping", Json::Null);
    on.does("status", json!({"linked": true, "connected": false}));
    on.it.ping(NOW, 7, true);
    on.later(30 * SECOND);
    let is_answer: Vec<_> = on.it.pinged.iter().map(|it| (it.0, it.1.as_ref().map(|it| it.connected))).collect();
    assert_eq!(is_answer, [(4, Some(true)), (5, Some(true)), (6, Some(false)), (7, None)]);
}

// --- Signal

/// An account on Signal that knows Jo, and is in a group.
fn signal() -> Play<Signal> {
    let mut on = Play::started(Signal::default(), LinkedService::Signal);
    on.does("status", json!({"linked": true, "aci": "me", "number": "15550100"}));
    on.does("contacts", json!([json!({"aci": "jo", "name": "Jo", "number": "15550101"})]));
    on.does("groups", json!([json!({"id": "g", "title": "The group"})]));
    on
}
fn from(who: &str, at: i64, text: &str) -> Json {
    json!({"ev": "message", "chat": "g", "group": true, "from": who, "name": who, "ts": NOW + at, "text": text})
}

#[test]
fn a_message_on_signal_is_known_by_its_time_and_who_wrote_it() {
    let mut on = signal();
    on.says(from("jo", 5, "one"));
    on.says(from("sam", 5, "two"));
    // Another of the same writer and moment does not take its place. Only an edit changes it, and leaves what it was.
    on.says(with(from("jo", 5, "in its place"), "edited", true));
    on.says(with(from("sam", 5, "in its place"), "edited", true));
    let id = (NOW + 5).to_string();
    let second = format!("{id}-sam");
    assert_eq!(on.shows("g"), all(&[(&id, "one"), (&second, "two")]));
    on.says(json!({"ev": "edited", "chat": "g", "target_ts": NOW + 5, "text": "once more"}));
    let first = on.it.account.messages("g").remove(0);
    assert_eq!((first.text.as_str(), first.edited, first.versions), ("once more", true, vec!["one".into()]));
}

#[test]
fn a_reaction_on_signal_is_taken_back_only_by_what_it_was() {
    let mut on = signal();
    on.says(from("jo", 5, "one"));
    let reacts =
        |emoji: &str, remove: bool| json!({"ev": "reaction", "chat": "g", "target_ts": NOW + 5, "from": "sam", "emoji": emoji, "remove": remove});
    on.says(reacts("👍", false));
    on.says(reacts("🎉", false));
    on.says(reacts("👍", true));
    assert_eq!(on.last("g").reactions.iter().map(|it| it.emoji.as_str()).collect::<Vec<_>>(), ["🎉"]);
    on.says(reacts("🎉", true));
    assert!(on.last("g").reactions.is_empty());
}

#[test]
fn what_is_done_with_a_message_names_who_wrote_it() {
    let mut on = signal();
    on.says(from("jo", 5, "one"));
    let theirs = (NOW + 5).to_string();
    on.it.account.send(NOW, "g", &LinkedWords { target: Some(theirs.clone()), ..words("yes") }).unwrap();
    on.it.settle();
    let asked = on.does("send", json!({"ts": NOW + 9}));
    assert_eq!(asked.sorted(), json!({"to": "g", "text": "yes", "quote": json!({"ts": NOW + 5, "author": "jo"})}).sorted());
    let ours = on.last("g").id;
    assert_eq!(ours, (NOW + 9).to_string());
    for (id, author) in [(&theirs, "jo"), (&ours, "me")] {
        on.it.account.react("g", id, "👍", false).unwrap();
        on.it.settle();
        assert_eq!(on.does("react", Json::Null).get_str("author"), Some(author));
    }
    on.it.account.delete("g", &ours).unwrap();
    on.it.settle();
    assert_eq!(on.does("delete", Json::Null), json!({"to": "g", "ts": NOW + 9}));
    assert_eq!(on.shows("g"), all(&[(&theirs, "one")]));
}

#[test]
fn the_newest_twenty_are_told_as_read_to_whoever_wrote_them() {
    let mut on = signal();
    (0..30).for_each(|at| on.says(from(if at % 10 == 0 { "sam" } else { "jo" }, at, "hi")));
    on.it.account.read("g");
    on.it.settle();
    let told = [on.refuses("read", "not now"), on.does("read", Json::Null)];
    let counts = told.map(|it| (it.get_str("author").unwrap().to_owned(), it.all("ts").len()));
    assert_eq!(counts, [("jo".into(), 18), ("sam".into(), 2)]);
    assert!(!on.ops().contains(&"read".into()));
}

#[test]
fn whoever_has_no_name_is_asked_about_once() {
    let mut on = signal();
    let line = |who: &str, at: i64| json!({"ev": "message", "chat": who, "from": who, "ts": NOW + at, "text": "hi"});
    for at in 0..3 {
        on.says(line("ny", at));
        on.says(line("jo", at));
        on.says(line("me", at));
    }
    on.says(line("kim", 0));
    assert_eq!(on.does("who", json!({"aci": "ny", "name": "Nye"})), json!({"aci": "ny"}), "one after another");
    assert_eq!(on.refuses("who", "unknown"), json!({"aci": "kim"}));
    on.says(line("kim", 5));
    assert_eq!((on.it.account.someone("ny").name.as_str(), on.ops().len()), ("Nye", 0));
}

#[test]
fn a_profile_is_good_for_five_minutes_but_for_the_account_s_own() {
    let mut on = signal();
    for (who, asks_again) in [("jo", false), ("me", true)] {
        let ticket = on.it.profile(on.now, who).unwrap();
        on.does("who", json!({"aci": who, "name": "A name", "about": " here ", "aboutEmoji": "🌱"}));
        let person = on.end(ticket).people.remove(0);
        assert_eq!((person.status.as_str(), person.status_emoji.as_str()), ("here", "🌱"));
        on.it.profile(on.now + 5 * MINUTE - 1, who).unwrap();
        assert_eq!(!on.ops().is_empty(), asks_again);
    }
    on.it.profile(on.now + 5 * MINUTE, "jo").unwrap();
    assert_eq!(on.ops(), ["who", "who"]);
}

#[test]
fn a_group_on_signal_says_what_the_account_may_do_and_goes_as_it_is_left() {
    let mut on = signal();
    let said = |admin: bool| {
        let people = json!([
            json!({"aci": "me", "me": true, "name": "Mara"}),
            json!({"aci": "jo", "admin": true}),
            json!({"aci": "ny", "number": "15550102"})
        ]);
        json!({"id": "g", "title": " The group ", "admin": admin, "edit_info": "admins", "add_members": "members", "people": people})
    };
    let may = |it: &LinkedGroup| [it.can_edit, it.can_add, it.can_remove, it.can_set_admins, it.can_set_rules];
    let ticket = on.it.group_details(NOW, "g").unwrap();
    on.does("group_info", said(false));
    let group = on.end(ticket).group.unwrap();
    assert_eq!((may(&group), group.title.as_str(), group.me.as_str()), ([false, true, false, false, false], "The group", "me"));
    assert_eq!(group.people.iter().map(|it| it.name.as_str()).collect::<Vec<_>>(), ["Mara", "Jo", "+15550102"]);

    let change = LinkedGroupChange { title: Some("Another".into()), admins_write: Some(true), ..nothing() };
    let ticket = on.it.change_group(NOW, "g", &change).unwrap();
    let asked = on.does("group_update", said(true));
    assert_eq!(asked, json!({"to": "g", "change": json!({"title": "Another", "announcements_only": true})}));
    assert_eq!(may(&on.end(ticket).group.unwrap()), [true; 5]);

    on.says(from("jo", 5, "one"));
    let ticket = on.it.change_group(NOW, "g", &LinkedGroupChange { leave: true, ..nothing() }).unwrap();
    on.does("group_update", Json::Null);
    assert!(on.end(ticket).group.is_none() && on.it.account.chat("g").is_none());
}

#[test]
fn a_topic_is_made_only_of_what_is_known_to_stay() {
    let mut on = signal();
    for (chat, stays) in [("jo", true), ("g", false)] {
        on.send(chat, "hi");
        on.does("send", json!({"ts": NOW + 9}));
        let id = on.last(chat).id;
        assert_eq!(on.stays(chat, &id), stays);
    }
    on.says(with(from("jo", 5, "one"), "durable_text", true));
    on.says(from("jo", 6, "two"));
    assert_eq!([5, 6].map(|at| on.stays("g", &(NOW + at).to_string())), [true, false]);
}

#[test]
fn a_number_is_one_with_its_country_code() {
    for (written, number) in [
        (" +1 (555) 010-0123 ", Some("+15550100123")),
        ("+49.170.1234567", Some("+491701234567")),
        ("15550100123", None),
        ("+0555010", None),
        ("+123456", None),
        ("+1234567890123456", None),
        ("+1555010012a", None),
        ("", None),
    ] {
        assert_eq!(phone_number(written).as_deref(), number, "{written}");
    }
    let mut on = signal();
    let fits = ["+1 555 010 0123", "jo_park.42", "@joy.1234"].map(|it| on.it.look_up(NOW, it).is_ok());
    let not = ["jo", "jo.1", "j.42", "jo park.42", "jo.42x", ""].map(|it| on.it.look_up(NOW, it).is_ok());
    assert_eq!((fits, not), ([true; 3], [false; 6]));
}

// --- WhatsApp

const JO: &str = "15550101@s.whatsapp.net";

fn whatsapp() -> Play<WhatsApp> {
    let mut on = Play::started(WhatsApp::default(), LinkedService::WhatsApp);
    on.does("status", json!({"linked": true, "jid": "15550100:3@s.whatsapp.net", "number": "15550100", "name": "Mara"}));
    on.does("contacts", json!([]));
    on.does("groups", json!([]));
    on
}

#[test]
fn a_code_to_type_is_good_for_its_own_round_of_linking() {
    let mut on = Play::started(WhatsApp::default(), LinkedService::WhatsApp);
    on.does("status", json!({"linked": false}));
    on.it.pair(NOW, "+1 555");
    assert_eq!((on.it.trouble, on.ops().len()), (Some(LinkedTrouble::NoNumber), 0));
    on.it.pair(NOW, "+1 555 0100");
    on.does("link", Json::Null);
    assert_eq!(on.does("pair_phone", json!({"code": "MADE-CODE"})), json!({"phone": "15550100"}));
    on.says(json!({"ev": "qr", "url": "made-1", "timeout": 20}));
    let shown = |on: &Play<WhatsApp>| on.it.signing.as_ref().map(|it| (it.code.clone(), it.link.clone())).unwrap();
    assert_eq!(shown(&on), ("MADE-CODE".into(), "made-1".into()));
    on.says(json!({"ev": "qr", "url": "made-2", "timeout": 60}));
    assert_eq!((shown(&on), on.it.trouble), ((String::new(), "made-2".into()), Some(LinkedTrouble::RanOut)));
}

#[test]
fn an_account_that_is_held_stays_signed_in() {
    let mut on = whatsapp();
    on.says(json!({"ev": "banned", "error": "for a day"}));
    assert_eq!((on.it.account.is_ready(), on.it.trouble), (true, Some(LinkedTrouble::Held)));
    assert_eq!(on.it.account.trouble.as_deref(), Some("for a day"));
}

#[test]
fn what_was_there_before_comes_a_chat_at_a_time_and_takes_no_place() {
    let mut on = whatsapp();
    let line = |id: &str, at: i64, text: &str| json!({"id": id, "from": JO, "ts": NOW + at, "text": text, "name": "jo p"});
    on.says(with(with(line("M2", 5, "new"), "ev", "message"), "chat", JO));
    let page = json!([line("M1", 1, "old"), with(line("M2", 1, "another"), "edited", true)]);
    on.says(json!({"ev": "history", "chat": JO, "unread": 7, "last": NOW + 5, "messages": page}));
    assert_eq!(on.shows(JO), all(&[("M1", "old"), ("M2", "new")]));
    let row = on.it.account.row(NOW, JO).unwrap();
    assert_eq!((row.title.as_str(), row.unread, row.at), ("jo p", 1, NOW + 5), "only what came since is counted");
    // One that comes with nothing here is as unread as the service has it.
    let sam = "15550102@s.whatsapp.net";
    on.says(json!({"ev": "history", "chat": sam, "unread": 7, "messages": json!([with(line("M3", 1, "old"), "from", sam)])}));
    assert_eq!(on.it.account.row(NOW, sam).unwrap().unread, 7);
}

#[test]
fn an_id_on_whatsapp_says_the_number() {
    let mut on = whatsapp();
    on.says(json!({"ev": "message", "chat": JO, "from": JO, "id": "M1", "ts": NOW, "text": "hi"}));
    assert_eq!(on.it.account.someone(JO).phone, "+15550101");
}

// --- Matrix

/// An account on Matrix, in a room with Jo and Sam.
fn matrix() -> Play<Matrix> {
    let mut on = Play::started(Matrix::default(), LinkedService::Matrix);
    on.does("status", json!({"logged_in": true, "user_id": "@me:made.example", "name": "Mara"}));
    on.does("rooms", json!([room()]));
    on
}
fn room() -> Json {
    json!({"id": "!r", "title": "The room", "members": json!(["@jo:made.example", "@sam:made.example"]), "is_direct": false})
}
fn event(id: &str, at: i64, text: &str) -> Json {
    json!({"ev": "message", "room": "!r", "id": id, "from": "@jo:made.example", "name": "Jo", "ts": NOW + at, "text": text})
}

#[test]
fn a_matrix_reply_can_name_an_event_outside_the_loaded_history() {
    // 0.16.6 lib/inbox/matrix.dart sends reply_to even without a local copy.
    let mut on = matrix();
    on.says(event("$2", 2, "newer"));
    on.it.account.send(NOW + 3, "!r", &LinkedWords { target: Some("$1".into()), ..words("yes") }).unwrap();
    on.it.settle();
    let asked = on.does("send", json!({"id": "$3"}));
    assert_eq!(asked.sorted(), json!({"room": "!r", "text": "yes", "reply_to": "$1"}).sorted());
    assert_eq!(on.last("!r").id, "$3");
}

#[test]
fn a_message_on_matrix_is_changed_only_by_its_own_writer() {
    let mut on = matrix();
    on.says(event("$1", 1, "one"));
    on.says(with(with(event("$2", 2, "not mine"), "replaces", "$1"), "from", "@sam:made.example"));
    on.says(with(with(event("$3", 3, ""), "replaces", "$1"), "undecryptable", true));
    assert_eq!(on.shows("!r"), all(&[("$1", "one")]));
    on.says(with(event("$4", 4, "once more"), "replaces", "$1"));
    assert_eq!((on.shows("!r"), on.last("!r").edited), (all(&[("$1", "once more")]), true));
}

#[test]
fn a_locked_message_is_replaced_once_it_can_be_read_and_never_the_other_way() {
    let mut on = matrix();
    let locked = with(event("$1", 1, ""), "undecryptable", true);
    on.says(locked.clone());
    assert!(on.last("!r").locked && !on.stays("!r", "$1"));
    on.says(event("$1", 1, "one"));
    assert_eq!((on.shows("!r"), on.last("!r").locked, on.stays("!r", "$1")), (all(&[("$1", "one")]), false, true));
    on.says(locked);
    assert!(!on.last("!r").locked);
}

#[test]
fn a_message_from_here_may_be_told_of_before_it_is_answered() {
    let mut on = matrix();
    on.send("!r", "hi");
    on.says(with(with(event("$1", 1, "hi"), "from", "@me:made.example"), "mine", true));
    assert_eq!(on.does("send", json!({"id": "$1"})).sorted(), json!({"room": "!r", "text": "hi"}).sorted());
    assert_eq!((on.shows("!r"), on.last("!r").sending), (all(&[("$1", "hi")]), false));
}

#[test]
fn a_reaction_on_matrix_is_taken_back_by_its_own_event() {
    let mut on = matrix();
    on.says(event("$1", 1, "one"));
    on.says(json!({"ev": "reaction", "room": "!r", "id": "$r1", "target": "$1", "from": "@jo:made.example", "emoji": "👍"}));
    on.it.account.react("!r", "$1", "👍", false).unwrap();
    on.it.settle();
    on.does("react", json!({"id": "$r2"}));
    on.it.account.react("!r", "$1", "👍", true).unwrap();
    on.it.settle();
    assert_eq!(on.does("redact", Json::Null), json!({"room": "!r", "event": "$r2"}));
    assert_eq!(on.last("!r").reactions.iter().map(|it| (it.count, it.mine)).collect::<Vec<_>>(), [(1, false)]);
    on.says(json!({"ev": "redacted", "room": "!r", "target": "$r1"}));
    assert_eq!((on.last("!r").reactions.len(), on.shows("!r").len()), (0, 1));
    on.says(json!({"ev": "redacted", "room": "!r", "target": "$1"}));
    assert!(on.shows("!r").is_empty());
}

#[test]
fn writing_where_one_was_invited_accepts_that_first() {
    let mut on = matrix();
    on.says(json!({"ev": "room", "id": "!new", "title": "New", "members": json!(["@ny:made.example"]), "invite": true, "ts": NOW}));
    let row = on.it.account.row(NOW, "!new").unwrap();
    assert_eq!((row.invite, row.unread), (true, 1));
    on.it.account.load("!new", false);
    on.it.settle();
    assert!(on.ops().is_empty(), "nothing in it can be read yet");
    on.send("!new", "hi");
    assert_eq!(on.ops(), ["join"]);
    on.does("join", Json::Null);
    assert_eq!(on.does("send", json!({"id": "$9"})).get_str("room"), Some("!new"));
    assert!(!on.it.account.row(NOW, "!new").unwrap().invite);
}

#[test]
fn older_messages_are_gone_through_until_some_are_not_here() {
    let mut on = matrix();
    let page = |from: i64, end: &str| {
        let messages: Vec<Json> = (from..from + 3).rev().map(|at| event(&format!("${at}"), at, "hi")).collect();
        json!({"messages": messages, "end": end})
    };
    (4..7).for_each(|at| on.says(event(&format!("${at}"), at, "hi")));
    on.it.account.load("!r", false);
    on.it.settle();
    assert_eq!(on.does("messages", page(4, "a")), json!({"room": "!r", "limit": 30}));
    on.it.account.load("!r", true);
    on.it.settle();
    assert_eq!(on.does("messages", page(4, "b")).get_str("from"), Some("a"));
    assert_eq!(on.does("messages", page(1, "c")).get_str("from"), Some("b"));
    assert_eq!((on.shows("!r").len(), on.it.account.has_older("!r"), on.ops().len()), (6, true, 0));
    // The server says there is always more: it is not asked for ever.
    on.it.account.load("!r", true);
    on.it.settle();
    let mut asked = 0;
    while !on.ops().is_empty() {
        on.does("messages", page(4, "again"));
        asked += 1;
    }
    assert_eq!(asked, 11);
}

#[test]
fn a_room_that_is_gone_goes_with_its_messages() {
    let mut on = matrix();
    on.says(event("$1", 1, "one"));
    on.says(json!({"ev": "synced"}));
    on.does("rooms", Json::Null);
    assert_eq!(on.shows("!r").len(), 1, "an answer that is no list says nothing");
    on.says(json!({"ev": "synced"}));
    on.does("rooms", json!([]));
    assert!(on.it.account.chat_ids().is_empty());
    on.says(json!({"ev": "room"}));
    on.says(json!({"ev": "logged_out", "error": "elsewhere"}));
    assert_eq!((on.it.trouble, on.it.account.is_ready()), (Some(LinkedTrouble::Removed), false));
    assert!(on.it.account.contacts().is_empty() && on.it.account.someone("@jo:made.example").name.is_empty());
}

#[test]
fn a_password_goes_nowhere_without_encryption_unless_the_person_says_so() {
    let mut on = Play::started(Matrix::default(), LinkedService::Matrix);
    on.does("status", json!({}));
    on.it.sign_in(NOW, " http://made.example ", "jo", "a made up password", false);
    assert_eq!((on.ops().len(), on.it.network.plain_server.as_deref()), (0, Some("http://made.example")));
    on.it.sign_in(NOW, "http://made.example", "jo", "a made up password", true);
    assert_eq!(on.it.network.plain_server, None);
    let asked = on.refuses("login_password", "wrong");
    assert_eq!((asked.get("insecure"), asked.get_str("password")), (Some(&Json::Bool(true)), Some("a made up password")));
    assert_eq!((on.it.trouble, on.it.account.trouble.as_deref()), (Some(LinkedTrouble::Refused), Some("wrong")));
    // A server's own records may lead there as well.
    on.it.sign_in(NOW, "made.example", "jo", "a made up password", false);
    assert_eq!(on.refuses("login_password", "insecure server http://far.example").get("insecure"), None);
    assert_eq!((on.it.trouble, on.it.network.plain_server.as_deref()), (None, Some("http://far.example")));
}

#[test]
fn only_a_server_that_others_could_read_on_the_way_to_is_plain() {
    let plain =
        ["http://made.example", "HTTP://10.0.0.1.made.example/x", "http://me@8.8.8.8:80", "http://localhost@far.example", "http://[2001:db8::1]"];
    let fine = [
        "made.example",
        "https://made.example",
        "http://localhost:8008",
        "http://a.localhost",
        "http://nas.local/",
        "http://127.0.0.1",
        "http://192.168.1.2:8008",
        "http://[::1]:8008",
        "http://[fd00::1]",
        "http://",
        "@jo:made.example",
        "",
    ];
    assert_eq!((plain.map(is_plain), fine.map(is_plain)), ([true; 5], [false; 12]));
}

#[test]
fn a_browser_signs_in_to_matrix_even_after_a_sign_out_that_was_left_over() {
    let mut on = Play::new(Matrix::default(), LinkedService::Matrix, "waits");
    on.it.started(NOW, None);
    on.it.sign_in_by_browser(NOW, "made.example", "http://127.0.0.1:5/made", false);
    on.does("logout", Json::Null);
    on.does("sso_url", json!({"url": "https://made.example/sign-in"}));
    assert_eq!(on.it.signing.as_ref().unwrap().link, "https://made.example/sign-in");
    on.it.came_back(NOW, "made-up-token");
    on.does("login_token", json!({"user_id": "@me:made.example"}));
    assert!(on.it.account.is_ready() && on.it.signing.is_none());
    // The person's browser opens web pages alone.
    let mut on = Play::started(Matrix::default(), LinkedService::Matrix);
    on.it.sign_in_by_browser(NOW, "made.example", "http://127.0.0.1:5/made", false);
    on.does("sso_url", json!({"url": "file:///made/up"}));
    assert_eq!((on.it.trouble, on.it.signing.is_some()), (Some(LinkedTrouble::Refused), false));
    on.it.came_back(NOW, "made-up-token");
    assert_eq!(on.ops(), ["status"], "nobody waits for one");
}

#[test]
fn someone_has_one_chat_on_matrix() {
    let mut on = matrix();
    let direct = |id: &str, invite: bool| {
        let members = json!(["@ny:made.example"]);
        json!({"ev": "room", "id": id, "with": "@ny:made.example", "members": members, "is_direct": true, "invite": invite})
    };
    let ticket = on.it.open_chat(NOW, "@ny:made.example", "Nye").unwrap();
    assert_eq!(on.does("direct", json!({"id": "!d2"})), json!({"user": "@ny:made.example"}));
    assert_eq!((on.end(ticket).chat.as_deref(), on.it.account.row(NOW, "!d2").unwrap().title), (Some("!d2"), "Nye".into()));
    on.says(direct("!d1", false));
    let ticket = on.it.open_chat(NOW, "@ny:made.example", "Nye").unwrap();
    assert_eq!((on.end(ticket).chat.as_deref(), on.ops().len()), (Some("!d1"), 0));
    on.says(direct("!d3", true));
    assert_eq!(on.it.open_chat(NOW, "@ny:made.example", "Nye"), Err(LinkedRefusal::Unfit), "the invitation is to be answered first");
    assert_eq!(on.it.open_chat(NOW, "@me:made.example", ""), Err(LinkedRefusal::Unfit));
}

// --- those with an account helper

const TOKEN: &str = "made-up-token";

fn accounts(service: LinkedService) -> Play<Accounts> {
    let mut on = Play::started(Accounts::default(), service);
    on.does("status", json!({"linked": false}));
    on
}
fn cookies(all: &[&str]) -> Vec<(String, String)> {
    all.iter().map(|it| ((*it).to_owned(), TOKEN.to_owned())).collect()
}

#[test]
fn what_is_said_of_a_code_that_is_over_is_not_taken_for_the_next_one_s() {
    let mut on = accounts(LinkedService::Discord);
    let shown = |on: &Play<Accounts>| on.it.signing.as_ref().map(|it| (it.link.clone(), it.who.clone(), it.agreed));
    on.it.sign_in_by_code(NOW);
    assert_eq!(on.does("link", Json::Null), json!({"try": 1}));
    on.it.sign_in_by_code(NOW);
    assert_eq!(on.next("link").get("try"), Some(&2.into()));
    on.says(json!({"ev": "qr", "url": "made-1", "try": 1}));
    on.says(json!({"ev": "link_failed", "error": "over", "try": 1}));
    assert_eq!(shown(&on), Some((String::new(), String::new(), false)));
    on.says(json!({"ev": "qr", "url": "made-2", "try": 2}));
    assert_eq!(shown(&on), Some(("made-2".into(), String::new(), false)));
    on.says(json!({"ev": "link_scanned", "name": " jo ", "try": 2}));
    on.says(json!({"ev": "link_agreed", "try": 2}));
    assert_eq!(shown(&on), Some((String::new(), "jo".into(), true)));
    // Trying again would do harm.
    on.says(json!({"ev": "link_failed", "error": "over", "again": false, "try": 2}));
    assert_eq!((shown(&on), on.it.trouble), (None, Some(LinkedTrouble::Wait)));
}

#[test]
fn a_code_that_was_left_signs_in_only_whoever_had_agreed_to_it() {
    let mut on = accounts(LinkedService::Discord);
    on.it.sign_in_by_code(NOW);
    on.does("link", Json::Null);
    on.it.leave_code(NOW);
    on.does("link_cancel", Json::Null);
    on.says(json!({"ev": "qr", "url": "made-1", "try": 1}));
    assert!(on.it.signing.is_none() && !on.it.account.is_ready());
    on.says(json!({"ev": "linked", "me": "7", "name": "Mara", "own": true}));
    assert!(on.it.account.is_ready() && on.it.account.is_own);
}

#[test]
fn a_workspace_is_added_beside_those_there_are() {
    let mut on = accounts(LinkedService::Slack);
    assert_eq!(missing(LinkedService::Slack, &cookies(&["d"])), ["token"]);
    assert_eq!(on.it.sign_in(NOW, &cookies(&["d"]), "", ("", "")), Err(LinkedRefusal::Unfit));
    let sign_in = |on: &mut Play<Accounts>| on.it.sign_in(NOW, &cookies(&["d", "token"]), "", ("Made/1.0", "")).unwrap();
    sign_in(&mut on);
    let asked = on.does("sign_in", json!({"me": "U1", "name": "Mara"}));
    assert_eq!(asked.sorted(), json!({"cookies": json!({"d": TOKEN, "token": TOKEN}), "agent": "Made/1.0"}).sorted());
    assert!(on.it.account.is_ready());
    sign_in(&mut on);
    assert!(on.it.account.is_ready() && on.it.signing.is_some());
    on.refuses("sign_in", "not taken");
    assert!(on.it.signing.is_none());
    assert_eq!((on.it.account.is_ready(), on.it.trouble, on.it.account.trouble.as_deref()), (true, Some(LinkedTrouble::Refused), Some("not taken")));
}

#[test]
fn x_asks_for_a_passcode_of_four_digits() {
    let mut on = accounts(LinkedService::Twitter);
    let cookies = cookies(LinkedService::Twitter.cookies().0);
    let went = ["", "123", "12345", "12a4", "１２３４"].map(|code| on.it.sign_in(NOW, &cookies, code, ("", "")).is_ok());
    assert_eq!((went, on.ops().len()), ([false; 5], 0));
    on.it.sign_in(NOW, &cookies, " 1234 ", ("", "")).unwrap();
    assert_eq!(on.refuses("sign_in", "no").get_str("passcode"), Some("1234"));
}

#[test]
fn what_the_account_has_no_part_in_is_handed_on() {
    let mut on = accounts(LinkedService::Slack);
    on.it.is_here(NOW, true);
    assert_eq!(on.it.ask_for(NOW, "voice_join", Map::default()), Err(LinkedRefusal::Away));
    on.says(json!({"ev": "linked", "me": "U1"}));
    assert_eq!(on.does("active", Json::Null), json!({"on": true}));
    on.it.is_here(NOW, false);
    assert_eq!(on.does("active", Json::Null), json!({"on": false}));
    let ticket = on.it.ask_for(NOW, "voice_join", json!({"channel": "5"}).into_map()).unwrap();
    assert_eq!(on.refuses("voice_join", "full"), json!({"channel": "5"}));
    assert_eq!(on.it.network.answers, [(ticket, Err("full".into()))]);
    on.says(json!({"ev": "voice_member", "person": json!({"id": "U2", "avatar": "/kept/2.png"})}));
    assert_eq!((on.it.network.other.len(), on.it.account.someone("U2").picture.as_deref()), (1, Some("/kept/2.png")));
}

#[test]
fn a_session_made_with_a_code_is_no_other_device_s() {
    let held = |own: bool| kept::sign_in(LinkedService::Discord, json!({"token": TOKEN, "own": own}).to_string().as_bytes(), "session.json", None);
    assert!(held(true).is_none());
    assert_eq!(held(false).unwrap().cookies.get("token").map(String::as_str), Some(TOKEN));
}

// --- the form before

#[test]
fn people_left_from_a_sign_out_go_once_nobody_is_signed_in() {
    let names = |text: &str, is_in: bool| {
        let mut on = Play::new(Signal::default(), LinkedService::Signal, "");
        assert!(on.it.account.read_old(text));
        on.it.started(NOW, None);
        on.says(json!({"id": 1, "ok": true, "result": json!({"linked": is_in, "aci": "me"})}));
        (on.it.account.someone("ann").name == "Ann", on.it.account.erased)
    };
    let left = r#"{"chats":{},"messages":{},"names":{"ann":"Ann"}}"#;
    assert_eq!((names(left, false), names(left, true)), ((false, true), (true, false)));
    let held = r#"{"chats":{"ann":{"unread":0,"last":7}},"messages":{},"names":{"ann":"Ann"}}"#;
    assert_eq!(names(held, false), (true, false), "what the service ended stays to be read");
}

#[test]
fn what_signal_kept_before_is_read_and_written() {
    let old = r#"{"chats":{"ann":{"unread":2,"last":7},"g":{"unread":0,"last":5}},"messages":{"ann":[
        {"ts":5,"from":"","mine":true,"text":"hi","media":[],"state":"read","quote":null},
        {"ts":6,"from":"ann","mine":false,"text":"\ufffc yes","media":[{"pointer":{"key":"k"},"mime":"image/png","name":"a.png"}],"state":"received",
         "mentions":[{"aci":"sam","start":0,"length":1}],"quote":{"ts":5,"author":"me","text":"hi"},"reactions":{"":"+"},"edited":true,"versions":["y"]},
        {"ts":7,"from":"","mine":true,"text":"on its way","media":[],"state":"sending"}],
        "g":[{"ts":5,"from":"ann","text":"a","media":[]},{"ts":5,"from":"sam","text":"b","media":[]}]},
        "names":{"ann":"Ann","g":"Team","bo":"  "},"numbers":{"sam":"+1555"},"groups":["g"]}"#;
    let read = |text: &str| {
        let mut on = Play::new(Signal::default(), LinkedService::Signal, "");
        assert!(on.it.account.read_old(text));
        on
    };
    let on = read(old);
    let row = on.it.account.row(NOW, "ann").unwrap();
    assert_eq!((row.title.as_str(), row.unread, row.at, row.group), ("Ann", 2, 7, false));
    assert!(on.it.account.row(NOW, "g").unwrap().group);
    let all = on.it.account.messages("ann");
    assert_eq!((all[0].stays, all[2].failed, all[1].text.as_str(), all[1].mentions[0].user.as_str()), (true, true, "@+1555 yes", "sam"));
    assert_eq!((all[1].quote.as_ref().unwrap().id.as_str(), all[1].quote.as_ref().unwrap().mine, all[1].reactions[0].mine), ("5", true, true));
    assert_eq!(on.shows("g"), super::all(&[("5", "a"), ("5-sam", "b")]), "two may write at one moment");
    let ours = on.it.account.old_form(false);
    let again = read(&ours);
    assert_eq!((again.it.account.messages("ann"), again.it.account.messages("g")), (all, on.it.account.messages("g")));
    let kept = Json::read(&ours).unwrap();
    let second = kept.get("messages").unwrap().get("ann").unwrap().at(1).clone();
    assert_eq!(second.get("mentions").unwrap().at(0).to_string(), r#"{"aci":"sam","start":0,"length":1}"#, "as the version before reads it");
    assert_eq!((second.get("ts").and_then(Json::int), second.get("quote").unwrap().get("ts").and_then(Json::int)), (Some(6), Some(5)));
    assert_eq!((kept.get("groups").unwrap().to_string(), kept.get("numbers").unwrap().to_string()), (r#"["g"]"#.into(), r#"{"sam":"+1555"}"#.into()));
}

#[test]
fn what_matrix_kept_before_is_read_as_its_helper_said_it() {
    let old = r##"{"me":"@me:x","account":"Me (@me:x)","verified":true,"rooms":{"!a":{"id":"!a","title":"Den","is_direct":false,"members":["@jo:x"],
        "unread":3,"ts":9,"last":{"id":"$2","from":"@jo:x","text":"two","ts":9,"mine":false}},"!i":{"id":"!i","title":"In","invite":true,"ts":1}},
        "messages":{"!a":[{"id":"$1","room":"!a","from":"@me:x","mine":true,"ts":8,"text":"one","media":[],"state":"read",
        "reactions":{"$r":{"from":"@me:x","emoji":"+"}}},{"id":"$2","from":"@jo:x","name":"Jo","ts":9,"text":"two","reply_to":"$1","thread":"$1",
        "media":[{"mxc":"mxc://x/1","name":"a.png","mime":"image/png","duration":2500,"local":"/sent.png"}]},
        {"id":"local-9","from":"@me:x","mine":true,"ts":10,"text":"no","media":[],"state":"failed"}]},"end":{"!a":"t1","!i":""}}"##;
    let mut on = Play::new(Matrix::default(), LinkedService::Matrix, "");
    assert!(!on.it.read_old(NOW, "[]") && on.it.read_old(NOW, old));
    let row = on.it.account.row(NOW, "!a").unwrap();
    assert_eq!((row.title.as_str(), row.unread, row.group, on.it.account.row(NOW, "!i").unwrap().invite), ("Den", 3, true, true));
    let all = on.it.account.messages("!a");
    assert_eq!(on.shows("!a"), super::all(&[("$1", "one"), ("$2", "two"), ("local-9", "no")]));
    assert!(all[0].reactions[0].mine && all[2].failed && all[1].thread.as_deref() == Some("$1") && all[1].name == "Jo");
    assert_eq!((all[1].media[0].seconds, all[1].quote.as_ref().unwrap().said.as_str()), (2, "one"));
    // What is older goes on from where it was, and a reaction is taken back by the event it was.
    on.it.started(NOW, None);
    on.does("status", json!({"logged_in": true, "user_id": "@me:x"}));
    on.it.account.load("!a", true);
    on.it.settle();
    assert_eq!(on.does("messages", json!({"messages": Json::List(Vec::new())})).get("from").and_then(Json::str), Some("t1"));
    on.it.account.react("!a", "$1", "+", true).unwrap();
    on.it.settle();
    assert_eq!(on.does("redact", json!({})).get("event").and_then(Json::str), Some("$r"));
}

use super::store::{HelperFault, HelperTask, Store};
fn store() -> Store {
    Store::new(&format!("signal:signal-sidecar:0123456789ab:{}:10,Odd:x:0:0:5,,matrix:../matrix:0123456789ab:{}:5", "a".repeat(64), "b".repeat(64)))
}
fn tasks(it: &mut Store) -> Vec<HelperTask> {
    std::mem::take(&mut it.steps).into_iter().map(|it| it.task).collect()
}

#[test]
fn only_what_this_build_names_is_fetched() {
    let mut it = store();
    assert_eq!((it.pin("signal").unwrap().bytes, it.pin("matrix").is_none(), it.pin("Odd").is_none()), (10, true, true));
    it.want("matrix", None);
    assert_eq!((std::mem::take(&mut it.ready), it.steps.len()), (vec![("matrix".into(), None)], 0));
    it.want("signal", None);
    let step = it.steps.front().unwrap();
    assert_eq!((step.place.clone(), step.bytes), (format!("signal/{}/signal-sidecar", "a".repeat(64)), 10));
}

#[test]
fn a_helper_is_run_only_once_the_whole_of_it_was_checked() {
    let (mut it, sha) = (store(), "a".repeat(64));
    it.want("signal", Some(10));
    assert_eq!((tasks(&mut it), it.part("signal"), it.ready.len()), (vec![HelperTask::Check], None, 0));
    // One of the same size that is another is fetched anew, and then checked before it has its name.
    it.checked("signal", 10, &"c".repeat(64));
    assert_eq!(tasks(&mut it), [HelperTask::Drop, HelperTask::Fetch]);
    it.came("signal", 5);
    assert_eq!(it.part("signal"), Some(0.5));
    it.placed("signal", true);
    assert!(it.ready.is_empty(), "it is not there yet, whatever is said");
    it.fetched("signal", true);
    it.checked("signal", 9, &sha);
    assert_eq!(tasks(&mut it), [HelperTask::CheckPart, HelperTask::DropPart]);
    assert_eq!((it.fault("signal"), it.ready.pop()), (Some(HelperFault::WrongFile), Some(("signal".into(), None))));
    it.want("signal", None);
    assert_eq!(it.fault("signal"), None);
    it.fetched("signal", true);
    it.checked("signal", 10, &sha);
    it.placed("signal", true);
    assert_eq!(tasks(&mut it), [HelperTask::Fetch, HelperTask::CheckPart, HelperTask::Place, HelperTask::DropOthers]);
    assert_eq!(it.ready.pop(), Some(("signal".into(), it.place("signal"))));
}

#[test]
fn what_is_waited_for_no_longer_comes_to_nothing_and_may_be_wanted_again() {
    let mut it = store();
    it.want("signal", None);
    it.want("signal", None);
    assert_eq!((it.steps.len(), it.is_wanted("signal")), (1, true), "it is fetched once");
    it.cancel("signal");
    it.fetched("signal", true);
    assert_eq!((it.ready.clone(), it.steps.len(), it.is_wanted("signal")), (vec![("signal".into(), None)], 0, false));
    it.want("signal", None);
    it.fetched("signal", false);
    assert_eq!((it.fault("signal"), it.ready.len()), (Some(HelperFault::Unreached), 2));
    it.forget("signal");
    assert_eq!((it.fault("signal"), it.steps.pop_back().unwrap().place), (None, "signal".into()));
}
