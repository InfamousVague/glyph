//! The queue and the store: what goes to a person's other devices as it was recorded, and each rule on its own.
use super::asked::Kind;
use super::kept::{Choices, Do, Kept, Sentence, Why};
use super::tests::{recorded, s, spelled, yes};
use crate::json;
use crate::json::Json;
use crate::time::{DAY, HOUR, MINUTE};

const NOW: i64 = 1_800_000_000_000;
const CHAT: &str = "Maya: Can we meet?\nYou: Yes";

fn choices() -> Choices {
    Choices { summaries: true, maps: true, shared: true, rests: true, language: Default::default() }
}

fn device(desktop: bool) -> Kept {
    let mut it = Kept::new(desktop, "account", choices(), Vec::new());
    it.set_model("system", true, NOW);
    it
}

fn day(texts: &[&str]) -> Vec<(Kind, String)> {
    texts.iter().map(|text| (Kind::Day, format!("Ana: {text}"))).collect()
}

/// What is asked now, by its number and words.
fn asked(it: &mut Kept) -> Vec<(u64, String)> {
    let ask = |one| if let Do::Ask { ticket, text, .. } = one { Some((ticket, text)) } else { None };
    it.todo().into_iter().filter_map(ask).collect()
}

fn sent(it: &mut Kept) -> Vec<Json> {
    it.todo().into_iter().filter_map(|one| if let Do::Send(body) = one { Some(body) } else { None }).collect()
}

/// Has the one thing asked answered at once.
fn answer(it: &mut Kept, said: Option<&str>, now: i64) -> String {
    let [(ticket, text)] = &asked(it)[..] else { panic!("one is asked") };
    it.answered(*ticket, said, now);
    text.clone()
}

#[test]
fn a_computer_shares_what_it_did() {
    for one in recorded("kept", "shared") {
        let mut it = Kept::new(true, "account", choices(), Vec::new());
        it.set_model(one.get("model").unwrap().str().unwrap_or("system"), true, NOW);
        let mut bodies = Vec::new();
        let mut now = NOW;
        for said in one.get("said").unwrap().list().unwrap() {
            let [kind, text, said] = said.list().unwrap() else { panic!() };
            it.want("all", Why::Pressed, vec![(Kind::of(s(kind)).unwrap(), s(text).into())], now);
            // An answer is taken for what it is worth, which the recording was not asked about.
            for (ticket, _) in asked(&mut it) {
                it.answered(ticket, Some(&if s(kind) == "actions" { "1, 2".into() } else { spelled(said) }), now);
            }
        }
        for _ in 0..3 {
            now += 3_000;
            it.go_on(now);
            for body in sent(&mut it) {
                bodies.push(body.to_string().replace(&format!(",{NOW}]"), ",0]"));
                it.sent(true, now);
            }
        }
        let was = one.get("sent").unwrap().list().unwrap();
        assert!(was.iter().all(|one| s(one.get("kind").unwrap()) == "summary-batch" && !yes(one.get("ack").unwrap())));
        // What stood for the numbers of messages then was no list of them, and is not shared now.
        let as_now = |one: &Json| s(one.get("body").unwrap()).replace("They said \\\\ \\\"4\\\" 👍🏽.", "1, 2");
        assert_eq!(bodies, was.iter().map(as_now).collect::<Vec<_>>());
    }
}

#[test]
fn a_phone_takes_what_it_did() {
    for one in recorded("kept", "taken") {
        let [mine, maps, row, age, held] = one.list().unwrap() else { panic!() };
        let mut it = Kept::new(false, "account", Choices { maps: yes(maps), ..choices() }, Vec::new());
        it.set_model(mine.str().unwrap_or("system"), true, NOW);
        let [kind, name, text, model] = row.list().unwrap() else { panic!() };
        let name = spelled(name);
        let fields = json!([s(kind), name.as_str(), spelled(text), s(model), NOW - age.int().unwrap()]);
        it.heard("account", &json!({"v": 1, "rows": vec![fields]}), NOW);
        assert_eq!(it.said(Why::Day, &name, NOW).is_some(), yes(held), "{one}");
    }
}

#[test]
fn a_model_rests_as_long_as_it_did() {
    for one in recorded("kept", "rests") {
        let [work, seen, unseen] = one.list().unwrap() else { panic!() };
        for (why, rest) in [(Why::Unread, seen), (Why::Reading, seen), (Why::Day, unseen), (Why::Ahead, unseen), (Why::Week, unseen)] {
            let mut it = device(true);
            it.want("first", why, day(&["one", "two"]), NOW);
            let now = NOW + work.int().unwrap();
            assert_eq!(answer(&mut it, Some("Yes."), now), "Ana: one");
            let rest = rest.int().unwrap();
            assert_eq!(it.wake(), Some(now + if rest == 0 { 3_000 } else { rest.min(3_000) }));
            it.go_on(now + rest - 1);
            assert_eq!(asked(&mut it).len(), usize::from(rest == 0));
            it.go_on(now + rest);
            assert_eq!(asked(&mut it).len(), usize::from(rest != 0));
        }
    }
}

#[test]
fn one_is_asked_at_a_time_and_what_the_person_waits_for_first() {
    let mut it = device(true);
    it.want("day", Why::Day, day(&["one", "two"]), NOW);
    it.want("week", Why::Week, day(&["old"]), NOW);
    it.want("map a", Why::Reading, day(&["a"]), NOW);
    it.want("map b", Why::Reading, day(&["b1", "b2"]), NOW);
    it.want("row", Why::Unread, day(&["row"]), NOW);
    it.want("menu", Why::Pressed, day(&["pressed"]), NOW);
    let (mut order, mut now) = (Vec::new(), NOW);
    while !it.waits("") && it.progress().0.is_some() {
        order.push(answer(&mut it, Some("Yes."), now));
        now += MINUTE;
        it.go_on(now);
    }
    assert_eq!(order.join(" ").replace("Ana: ", ""), "one pressed b1 b2 a row two old");
    // A rest is not kept from someone who pressed for something, and is not lost by it either.
    let mut it = device(true);
    it.want("day", Why::Day, day(&["one", "two"]), NOW);
    answer(&mut it, Some("Yes."), NOW + 9_000);
    it.want("menu", Why::Pressed, day(&["pressed"]), NOW + 10_000);
    assert_eq!(answer(&mut it, Some("Yes."), NOW + 11_000), "Ana: pressed");
    it.go_on(NOW + 26_999);
    assert_eq!(asked(&mut it), []);
    it.go_on(NOW + 27_000);
    assert_eq!(asked(&mut it), []);
    // The manual second did not pay down the seventeen seconds left at t=10.
    it.go_on(NOW + 27_999);
    assert_eq!(asked(&mut it), []);
    it.go_on(NOW + 28_000);
    assert_eq!(asked(&mut it).len(), 1);
}

#[test]
fn what_nobody_wants_any_more_is_stopped_at_once() {
    let mut it = device(true);
    it.want("map a", Why::Reading, day(&["same", "a"]), NOW);
    it.want("map b", Why::Reading, day(&["same"]), NOW);
    it.todo();
    // Somebody else still waits for it.
    it.want("map a", Why::Reading, vec![], NOW);
    assert_eq!(it.todo(), []);
    it.want("map b", Why::Reading, day(&["b"]), NOW);
    assert!(matches!(&it.todo()[..], [Do::Stop(1), Do::Ask { ticket: 2, text, .. }] if text == "Ana: b"));
    // What it says after all is not heard.
    it.answered(1, Some("Late."), NOW);
    assert_eq!((it.todo(), it.progress().0), (vec![], Some(it.name(Kind::Day, "Ana: b").as_str())));
    // Nor is it under another language.
    let german = Choices { language: ("de".into(), "Deutsch".into()), ..choices() };
    it.choose(german, NOW);
    assert_eq!((it.todo(), it.progress()), (vec![Do::Stop(2)], (None, 0)));
    it.want("map b", Why::Reading, day(&["b"]), NOW);
    assert!(matches!(&it.todo()[..], [Do::Ask { told: Some(told), language, .. }] if told.ends_with("in Deutsch (de).") && language == "de"));
}

#[test]
fn nothing_is_asked_twice_or_in_vain() {
    let mut it = device(true);
    // Nothing said, reactions alone, and what is switched off.
    it.want("day", Why::Day, day(&["", "hahaha", "👍"]), NOW);
    it.choose(Choices { maps: false, ..choices() }, NOW);
    it.want("map", Why::Reading, vec![(Kind::Section, CHAT.into())], NOW);
    assert_eq!(it.progress(), (None, 0));
    it.choose(choices(), NOW);
    it.want("map", Why::Reading, vec![(Kind::Section, CHAT.into())], NOW);
    // An answer that is not to be shown is one all the same.
    answer(&mut it, Some("They meet at 9:45."), NOW);
    let name = it.name(Kind::Section, CHAT);
    assert_eq!((it.said(Why::Reading, &name, NOW), it.waits(&name)), (None, false));
    it.want("map", Why::Reading, vec![(Kind::Section, CHAT.into())], NOW + HOUR);
    assert_eq!(it.progress(), (None, 0));
    // One that was let go of is asked again, and a lesser model's is not another's.
    it.forget(std::slice::from_ref(&name));
    it.want("map", Why::Reading, vec![(Kind::Section, CHAT.into())], NOW + HOUR);
    answer(&mut it, Some("Summary: they  meet."), NOW + HOUR);
    assert_eq!(it.said(Why::Reading, &name, NOW), Some("They meet."));
    it.set_model("qwen35Two", true, NOW + HOUR);
    assert_eq!(it.said(Why::Reading, &name, NOW), None);
    // With the app put away or no model there, only what is wanted is known.
    let mut it = device(false);
    it.set_front(false, NOW);
    it.want("row", Why::Unread, day(&["one"]), NOW);
    it.go_on(NOW + HOUR);
    assert_eq!((it.todo(), it.wake()), (vec![], None));
    it.want("menu", Why::Pressed, day(&["two"]), NOW + HOUR);
    assert_eq!(answer(&mut it, None, NOW + HOUR), "Ana: two");
    it.set_front(true, NOW + HOUR);
    assert_eq!(asked(&mut it).len(), 1);
}

#[test]
fn backgrounding_while_ending_the_desktop_wait_does_not_start_a_model() {
    let mut phone = device(false);
    phone.want("row", Why::Unread, day(&["one"]), NOW);
    assert!(asked(&mut phone).is_empty());
    phone.configure(Choices { shared: false, ..choices() }, false, NOW + 1);
    assert!(asked(&mut phone).is_empty());
    phone.set_front(true, NOW + 2);
    assert_eq!(asked(&mut phone).len(), 1);
}

#[test]
fn what_fails_is_asked_again_only_when_it_is_wanted_again_and_later_each_time() {
    let mut it = device(true);
    let mut now = NOW;
    for pause in [30, 60, 120, 240, 300, 300] {
        it.want("row", Why::Unread, day(&["one"]), now);
        answer(&mut it, None, now);
        assert_eq!((it.todo(), it.wake()), (vec![Do::Said(it.name(Kind::Day, "Ana: one"))], None));
        it.want("row", Why::Unread, day(&["one"]), now + pause * 1000 - 1);
        assert_eq!(it.progress(), (None, 0));
        now += pause * 1000;
    }
    // The person may press for it at any time.
    it.want("menu", Why::Pressed, day(&["one"]), now - 1);
    assert!(it.progress().0.is_some());
}

#[test]
fn only_so_many_failures_are_remembered() {
    let mut it = device(true);
    let choices = Choices { rests: false, ..choices() };
    it.choose(choices, NOW);
    for i in 0..257 {
        it.want("row", Why::Unread, day(&[&i.to_string()]), NOW + i);
        answer(&mut it, None, NOW + i);
    }
    let mut asks = |text: &str| {
        it.want("row", Why::Unread, day(&[text]), NOW + 300);
        it.progress().0.is_some()
    };
    assert_eq!([asks("1"), asks("0")], [false, true]);
}

#[test]
fn only_so_many_answers_wait_to_be_shared() {
    let mut it = device(true);
    it.choose(Choices { rests: false, ..choices() }, NOW);
    for i in 0..170 {
        it.want("row", Why::Unread, day(&[&i.to_string()]), NOW);
        answer(&mut it, Some("Said."), NOW);
    }
    it.todo();
    let (mut now, mut shared) = (NOW, 0);
    while let Some(at) = it.wake() {
        now = at;
        it.go_on(now);
        shared += sent(&mut it).iter().map(|body| body.get("rows").unwrap().list().unwrap().len()).sum::<usize>();
        it.sent(true, now);
    }
    assert_eq!((shared, now), (160, NOW + 20 * 3_000));
}

#[test]
fn a_busy_computer_is_waited_for_and_not_for_ever() {
    let mut it = device(true);
    it.want("day", Why::Day, day(&["one"]), NOW);
    let first = asked(&mut it)[0].0;
    it.put_off(first, NOW + HOUR, NOW);
    assert_eq!((it.todo(), it.wake()), (vec![], Some(NOW + MINUTE)));
    it.answered(first, Some("Late."), NOW);
    it.go_on(NOW + MINUTE);
    assert_eq!(asked(&mut it), [(2, "Ana: one".into())]);
}

#[test]
fn a_phone_gives_the_computer_ten_seconds_once() {
    let mut it = device(false);
    it.want("day", Why::Day, day(&["one", "two"]), NOW);
    it.want("map", Why::Reading, day(&["map"]), NOW + 9_000);
    assert_eq!((it.todo(), it.wake()), (vec![], Some(NOW + 10_000)));
    assert_eq!(it.local_progress(NOW + 9_999), (None, 0));
    assert_eq!(it.local_progress(NOW + 10_000), (None, 3));
    // What comes meanwhile is not asked.
    let row = |text: &str, said: &str, at: i64| json!(["tldr", super::asked::name(Kind::Day, text, ""), said, "system", at]);
    let body = |rows: Vec<Json>| json!({"v": 1, "rows": rows});
    it.heard("account", &body(vec![row("Ana: one", "First.", NOW)]), NOW + 9_500);
    let one = it.name(Kind::Day, "Ana: one");
    assert!(matches!(&it.todo()[..], [Do::Keep(kept, Some(it)), Do::Said(said)] if it.came && *kept == one && *said == one));
    it.go_on(NOW + 10_000);
    assert_eq!(answer(&mut it, Some("Mine."), NOW + 10_010), "Ana: map");
    assert_eq!(asked(&mut it).len(), 1);
    // Not what is older than what came, nor of anybody else, nor more at once than a computer sends.
    it.heard("account", &body(vec![row("Ana: one", "Older.", NOW - 1)]), NOW + 11_000);
    it.heard("another", &body(vec![row("Ana: one", "Not yours.", NOW + 1)]), NOW + 11_000);
    it.heard("account", &body(vec![row("Ana: one", "Many.", NOW + 1); 9]), NOW + 11_000);
    it.heard("account", &json!({"v": 2, "rows": vec![row("Ana: one", "New form.", NOW + 1)]}), NOW + 11_000);
    assert_eq!(it.said(Why::Day, &one, NOW + 11_000), Some("First."));
    it.heard("account", &body(vec![row("Ana: one", "Newer.", NOW + 1), row("Ana: two", "In time.", NOW)]), NOW + 11_000);
    assert_eq!(it.said(Why::Day, &one, NOW + 11_000), Some("Newer."));
    // The one that was just asked is answered by it.
    assert!(it.todo().contains(&Do::Stop(2)));
    // After a pause the computer has another start, and after a week its answers are old.
    it.want("row", Why::Unread, day(&["row"]), NOW + 40_000);
    assert_eq!(it.wake(), Some(NOW + 50_000));
    assert_eq!(it.said(Why::Day, &one, NOW + 7 * DAY + 1), None);
    // Switched off, what came is gone.
    it.choose(Choices { shared: false, ..choices() }, NOW + 40_000);
    assert!(it.todo().contains(&Do::Keep(one.clone(), None)));
    it.choose(choices(), NOW + 40_000);
    assert_eq!(it.said(Why::Day, &one, NOW + 40_000), None);
}

#[test]
fn what_could_not_be_sent_waits_longer_each_time_and_goes_once() {
    let mut it = device(true);
    it.want("day", Why::Day, day(&["one"]), NOW);
    answer(&mut it, Some("Yes."), NOW);
    let mut now = NOW + 3_000;
    for wait in [10, 20, 40, 80, 160, 320, 320] {
        it.go_on(now - 1);
        assert_eq!(sent(&mut it), []);
        it.go_on(now);
        assert_eq!(sent(&mut it).len(), 1);
        it.sent(false, now);
        now += wait * 1000;
    }
    // Another device of the person's is there.
    it.hello(now - 200_000);
    it.go_on(now - 197_000);
    assert_eq!(sent(&mut it).len(), 1);
    it.sent(true, now);
    // It is not sent again for a week, and then only where it is wanted.
    let again = |it: &mut Kept, at: i64| {
        it.want("day", Why::Day, day(&["one"]), at);
        it.go_on(at + 3_000);
        sent(it).len()
    };
    assert_eq!((again(&mut it, now + 6 * DAY), again(&mut it, now + 8 * DAY)), (0, 1));
    // Nor does what one message says, or anything where the person did not choose to share.
    it.want("menu", Why::Pressed, vec![(Kind::Message, "Bring it".into())], now + 8 * DAY);
    it.sent(true, now + 8 * DAY);
    answer(&mut it, Some("A cable."), now + 8 * DAY);
    assert!(it.todo().iter().all(|one| !matches!(one, Do::Keep(..))) && it.wake().is_none());
    it.choose(Choices { shared: false, ..choices() }, now + 8 * DAY);
    it.want("day", Why::Day, day(&["two"]), now + 9 * DAY);
    answer(&mut it, Some("Yes."), now + 9 * DAY);
    assert_eq!(it.wake(), None);
}

#[test]
fn an_answer_of_no_use_is_not_kept_as_one() {
    let mut it = device(true);
    let mut taken = |kind: Kind, said: &str| {
        it.want("menu", Why::Pressed, vec![(kind, "Ana: one".into())], NOW);
        answer(&mut it, Some(said), NOW);
        let name = it.name(kind, "Ana: one");
        let kept = it.said(Why::Pressed, &name, NOW).map(str::to_owned);
        it.forget(&[name]);
        kept
    };
    assert_eq!(taken(Kind::Day, "**Recap:** They\nmeet."), Some("They meet.".into()));
    assert_eq!(taken(Kind::Unread, " Recap: They\nmeet. "), Some("Recap: They\nmeet.".into()));
    assert_eq!(taken(Kind::Actions, "3, 1"), Some("3, 1".into()));
    // A model that writes something else than numbers may be quoting someone.
    assert_eq!(taken(Kind::Actions, "3: Ana buys the tickets"), None);
    assert_eq!((taken(Kind::Day, "Summary:"), taken(Kind::Day, &"x".repeat(2049))), (None, None));
}

#[test]
fn answers_are_kept_for_their_account_and_the_oldest_go() {
    let file = crate::database::Database::open(None, 0, false).unwrap();
    let mut it = device(true);
    it.want("day", Why::Day, day(&["one", "two"]), NOW);
    answer(&mut it, Some("Yes."), NOW);
    for one in it.todo() {
        if let Do::Keep(name, said) = one {
            super::database::keep(&file, "account", &name, said.as_ref());
        }
    }
    let kept = super::database::open(&file, "account");
    let again = Kept::new(true, "account", choices(), kept);
    assert_eq!(again.said(Why::Day, &again.name(Kind::Day, "Ana: one"), NOW), Some("Yes."));
    assert_eq!(super::database::open(&file, "another"), []);
    assert_eq!(super::database::open(&file, "account"), []);
    // What a phone had from its computer before is taken over.
    let mut it = device(false);
    it.take_over(&json!({"rows": vec![json!(["tldr", "ab".repeat(32), "Said.", "system", NOW])], "sent": 7}).to_string(), NOW);
    it.take_over("{", NOW);
    assert_eq!(it.said(Why::Day, &"ab".repeat(32), NOW), Some("Said."));

    let old = |at: i64| (format!("{at}"), Sentence { kind: Kind::Day, text: "Old.".into(), model: "system".into(), at, came: false, sent: None });
    let mut it = Kept::new(true, "account", choices(), (0..2000).map(old).collect());
    it.set_model("system", true, NOW);
    it.want("day", Why::Day, day(&["one"]), NOW);
    answer(&mut it, Some("Yes."), NOW);
    assert_eq!((it.said(Why::Day, "0", NOW), it.said(Why::Day, "1", NOW)), (None, Some("Old.")));
    assert!(it.todo().contains(&Do::Keep("0".into(), None)));
}

#[test]
fn whatever_comes_is_only_ever_taken_or_left() {
    let mut it = device(false);
    let odd = ["null", "7", "\"tldr\"", "[]", "{}", "[\"tldr\"]", "1e999", "\"\\ud800\"", "-9223372036854775808", "9223372036854775807"];
    let mut seed = 7_u64;
    let mut roll = |of: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % of
    };
    for _ in 0..2000 {
        let name = format!("\"{}\"", "ab".repeat(32));
        let at = NOW.to_string();
        let good = ["\"tldr\"", &name, "\"Said.\"", "\"system\"", &at];
        let fields = 3 + roll(4);
        let row: Vec<&str> = good.iter().take(fields).map(|good| if roll(4) == 0 { odd[roll(odd.len())] } else { good }).collect();
        let rows = if roll(9) == 0 { odd[roll(odd.len())].to_owned() } else { format!("[[{}],{}]", row.join(","), odd[roll(odd.len())]) };
        let body = format!("{{\"v\":{},\"rows\":{rows}}}", if roll(9) == 0 { "2" } else { "1" });
        if let Some(body) = Json::read(&body) {
            it.heard("account", &body, NOW);
        }
        it.take_over(&rows, i64::MIN);
    }
    assert_eq!(it.todo().iter().filter(|one| matches!(one, Do::Said(_))).count(), 1);
}

#[test]
fn only_pending_opted_in_answers_resume_after_reopening() {
    let mut writer = device(true);
    let key = writer.name(Kind::Day, "Ana: Hi");
    let private = writer.name(Kind::Day, "Ana: Private");
    writer.choose(Choices { shared: false, ..choices() }, NOW);
    writer.save(&private, Kind::Day, "Private", NOW);
    writer.choose(choices(), NOW);
    writer.save(&key, Kind::Day, "Ready", NOW);
    let persisted = || writer.said.clone().into_iter().collect();
    let mut resumed = Kept::new(true, "account", choices(), persisted());
    resumed.resume_posts(NOW + 1);
    resumed.flush(NOW + 1);
    let batch = sent(&mut resumed);
    assert_eq!(batch.len(), 1);
    let rows = batch[0].get("rows").unwrap().list().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].list().unwrap()[1].str(), Some(key.as_str()));
    let mut off = Kept::new(true, "account", Choices { shared: false, ..choices() }, persisted());
    off.resume_posts(NOW + 1);
    off.choose(choices(), NOW + 2);
    off.flush(NOW + 2);
    assert!(sent(&mut off).is_empty());
    assert_eq!(off.said[&key].sent, None);
}

#[test]
fn previous_desktop_outbox_keeps_order_and_original_dates_until_expiry() {
    let cases = Json::read(include_str!("../../vectors/recap_outbox_0166.json")).unwrap();
    for case in cases.list().unwrap() {
        let mut it = device(true);
        it.choose(Choices { maps: case.get("maps").unwrap().bool().unwrap(), ..choices() }, NOW);
        let old = it.take_over(case.get_str("before").unwrap(), NOW);
        assert_eq!(Json::read(&old).unwrap().get("sent"), case.get("sent"));
        assert_eq!(super::local::recap_mailbox("account", true, true, true).outbox.as_deref(), case.get_str("key"));
        it.flush(NOW);
        assert_eq!(sent(&mut it)[0].get("rows"), case.get("first"));
        it.sent(false, NOW);
        it.flush(NOW + 3000);
        assert_eq!(sent(&mut it)[0].get("rows"), case.get("later"));
        it.sent(true, NOW + 3000);
        let mut restored = device(true);
        restored.take_over(&old, NOW + 5000);
        restored.save(&"ab".repeat(32), Kind::Day, "Shared before", NOW + 5000);
        restored.flush(NOW + 5000);
        assert!(sent(&mut restored).is_empty());
    }
}

#[test]
fn a_pending_offer_is_rechecked_after_a_choice_or_answer_changes() {
    let mut it = device(true);
    let key = "12".repeat(32);
    it.save(&key, Kind::Section, "An answer", NOW);
    it.choose(Choices { maps: false, ..choices() }, NOW + 1);
    it.flush(NOW + 2);
    assert!(sent(&mut it).is_empty());
    it.choose(choices(), NOW + 3);
    it.save(&key, Kind::Section, "Old", NOW + 4);
    it.flush(NOW + 4);
    assert_eq!(sent(&mut it).len(), 1);
    it.save(&key, Kind::Section, "Replacement", NOW + 4);
    it.sent(true, NOW + 5);
    it.flush(NOW + 5);
    let batch = sent(&mut it);
    assert_eq!(batch[0].get("rows").unwrap().list().unwrap()[0].list().unwrap()[2].str(), Some("Replacement"));
    it.sent(false, NOW + 6);
    it.save(&key, Kind::Section, &"x".repeat(601), NOW + 7);
    it.flush(NOW + 8);
    assert!(sent(&mut it).is_empty());
}

#[test]
fn an_open_inbox_expires_without_another_packet() {
    let mut phone = device(false);
    let name = "12".repeat(32);
    phone.take_over(&json!({"rows":vec![json!(["tldr",name.as_str(),"Old","system", NOW])]}).to_string(), NOW);
    let deadline = NOW + 7 * DAY;
    assert_eq!(phone.next_expiry(), Some(deadline));
    phone.expire(deadline - 1);
    assert_eq!(phone.said(Why::Day, &name, deadline - 1), Some("Old"));
    phone.todo();
    phone.expire(deadline);
    assert_eq!(phone.todo(), [Do::Keep(name, None)]);
    assert_eq!(phone.next_expiry(), None);
}

#[test]
fn benchmark_trials_in_the_background_keep_the_rest_between_runs() {
    use super::engine::{RecapConfig, RecapTask, recap_answer, recap_open, recap_rows, recap_want};
    use crate::running::tests::Device;

    // SummaryPacer._pump allowed trials and manual work while backgrounded.
    // Only manual work interrupted a rest. A 400 ms trial earned 200 ms off.
    for (why, immediate, rested) in [("manual", true, true), ("trial", false, true), ("dashboard", false, false)] {
        let mut phone = Device::new([]);
        let config = RecapConfig {
            summaries: true,
            maps: true,
            shared: false,
            rests: true,
            code: String::new(),
            language: String::new(),
            model: "system".into(),
            front: false,
        };
        let task =
            |id, why: &str| RecapTask { session: 1, id, kind: "message".into(), text: format!("request {id}"), why: why.into(), refresh: true };
        let running = |phone: &Device| recap_rows(&phone.core, true).unwrap().working.is_some();
        phone.turn(|core| recap_open(core, 1, "", true, config, ""));
        phone.turn(|core| recap_want(core, task(1, "trial"))).unwrap();
        assert!(running(&phone));
        phone.wait(400, |_| {});
        phone.turn(|core| recap_answer(core, 1, 1, Some("Done"), None));
        phone.turn(|core| recap_want(core, task(2, why))).unwrap();
        assert_eq!(running(&phone), immediate, "{why}");
        phone.wait(199, |_| {});
        assert_eq!(running(&phone), immediate, "{why}");
        phone.wait(1, |_| {});
        assert_eq!(running(&phone), rested, "{why}");
    }
}
