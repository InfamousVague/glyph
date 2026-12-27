//! What a helper says is whatever a service lets others write. Nothing of it brings an account down or keeps it waiting.
use super::accounts::Accounts;
use super::matrix::Matrix;
use super::signal::Signal;
use super::telegram::Telegram;
use super::whatsapp::WhatsApp;
use super::*;

/// A small generator, so that a failure can be found again.
struct Dice(u64);
impl Dice {
    fn below(&mut self, most: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) % most.max(1) as u64) as usize
    }
    fn odd(&mut self) -> Json {
        match self.below(12) {
            0 => Json::Null,
            1 => "".into(),
            2 => i64::MAX.into(),
            3 => i64::MIN.into(),
            4 => Json::Real(1e300),
            5 => Json::Real(-0.5),
            6 => json!([]),
            7 => json!([Json::Null, json!([json!({})]), 5]),
            8 => json!({}),
            9 => "\u{202e}\u{0}🚀 é\u{301}".into(),
            10 => "x".repeat(400).into(),
            _ => true.into(),
        }
    }
    /// The same with a few things in it that are something else.
    fn bent(&mut self, it: &Json, often: usize) -> Json {
        if self.below(often) == 0 {
            return self.odd();
        }
        match it {
            Json::List(all) => Json::List(all.iter().map(|it| self.bent(it, often)).collect()),
            Json::Map(m) => {
                let kept: Vec<_> = m.0.iter().filter(|_| self.below(often) > 0).cloned().collect();
                Json::Map(Map(kept.into_iter().map(|(key, it)| (key, self.bent(&it, often))).collect()))
            }
            it => it.clone(),
        }
    }
}

/// What the helpers said and answered in the accounts that were recorded.
struct Heard {
    /// What it says once it runs, for an account to be signed in.
    first: Vec<Json>,
    lines: Vec<Json>,
    answers: Vec<(String, Json)>,
}
fn heard(recorded: &Json, of: &str) -> Heard {
    let mut it = Heard { first: Vec::new(), lines: Vec::new(), answers: Vec::new() };
    for step in recorded.all("runs").iter().filter(|run| run.get_str("of").is_none_or(|it| it == of)).flat_map(|run| run.all("steps")) {
        if step.says(0) == "hear" {
            it.lines.extend(step.at(1).list().unwrap().iter().cloned());
        }
        for asked in step.at(2).list().unwrap() {
            it.answers.push((asked.says(0).into(), asked.at(if of == "telegram" { 2 } else { 3 }).clone()));
        }
    }
    it
}

/// Does one of the things a network can be asked for, by a number, in a chat or with a message of it.
type Does<N> = fn(&mut Helper<N>, i64, usize, &str, &str) -> Result<i64, LinkedRefusal>;

/// Has an account hear lines that are bent, answers it with answers that are, and does all it can be asked for.
fn bends<N: Network>(make: fn() -> N, service: LinkedService, heard: &Heard, does: Does<N>) {
    for seed in 0..40 {
        let mut dice = Dice(seed * 1000 + service as u64);
        let mut on = Play::started(make(), service);
        heard.first.iter().for_each(|it| on.says(it.clone()));
        let mut tickets: Vec<i64> = Vec::new();
        for _ in 0..400 {
            let chats = on.it.account.chat_ids();
            let chat = chats.get(dice.below(chats.len())).cloned().unwrap_or("1".into());
            let all = on.it.account.messages(&chat);
            let id = all.get(dice.below(all.len())).map(|it| it.id.clone()).unwrap_or("1".into());
            match dice.below(10) {
                0..=5 => {
                    let line = &heard.lines[dice.below(heard.lines.len())];
                    let line = dice.bent(line, 30);
                    on.says(line);
                }
                6 => tickets.extend(does(&mut on.it, on.now, dice.below(16), &chat, &id)),
                7 => {
                    let account = &mut on.it.account;
                    let went = match dice.below(5) {
                        0 => account.send(on.now, &chat, &LinkedWords { target: Some(id), ..words("hi") }),
                        1 => account.react(&chat, &id, "👍", dice.below(2) == 0),
                        2 => account.delete(&chat, &id),
                        3 => Ok(account.load(&chat, dice.below(2) == 0).unwrap_or(-1)),
                        _ => {
                            account.read(&chat);
                            Ok(-1)
                        }
                    };
                    tickets.extend(went.ok().filter(|it| *it >= 0));
                    on.it.settle();
                }
                8 => on.later(20 * SECOND),
                _ if dice.below(40) == 0 => {
                    on.it.sign_out(on.now);
                    tickets.clear();
                }
                _ if dice.below(10) == 0 => {
                    on.it.ended(on.now, true);
                    on.asked.clear();
                    on.it.started(on.now, None);
                    heard.first.iter().for_each(|it| on.says(it.clone()));
                }
                _ => {}
            }
            // A few are left to run out of time.
            for op in on.ops() {
                let asked = on.next(&op);
                let known: Vec<_> = heard.answers.iter().filter(|it| it.0 == op).map(|it| &it.1).collect();
                let answer = known.get(dice.below(known.len())).map_or(Json::Null, |it| dice.bent(it, 30));
                match dice.below(12) {
                    0 => {}
                    1 => on.answer(&asked, Err("no")),
                    _ => on.answer(&asked, Ok(if N::FORM == Form::Tagged && answer.map().is_none() { json!({}) } else { answer })),
                }
            }
            _ = (on.it.account.list(on.now), on.it.account.contacts(), on.it.wake());
        }
        // Each thing that was asked for has come to an end, one way or another.
        for _ in 0..200 {
            on.hear().clear();
            on.later(400 * SECOND);
        }
        assert!(!on.it.is_busy(), "{service:?} {seed}");
        let ended: Vec<i64> = on.it.account.ended.iter().map(|it| it.ticket).collect();
        assert_eq!(tickets.iter().find(|it| !ended.contains(it)), None, "{service:?} {seed}");
        // Telegram's library says by itself what became of a message, however late.
        let is_going = |chat: &String| on.it.account.messages(chat).iter().any(|it| it.sending);
        assert!(service == LinkedService::Telegram || !on.it.account.chat_ids().iter().any(is_going), "{service:?} {seed}");
    }
}

/// What a phone's network can be asked for beside its chats.
fn phone_does<N: super::phone::Phone>(it: &mut Helper<N>, now: i64, which: usize, chat: &str) -> Result<i64, LinkedRefusal> {
    match which {
        0 => it.look_up(now, "+15550100"),
        1 => it.block(now, chat, true),
        2 => it.blocked(now),
        3 => it.open_chat(now, chat),
        _ => it.group_details(now, chat),
    }
}

#[test]
fn nothing_a_helper_says_brings_an_account_down() {
    let recorded = Json::read(include_str!("../../../vectors/helpers_v1.json")).unwrap();
    bends(Signal::default, LinkedService::Signal, &heard(&recorded, "signal"), |it, now, which, chat, _| match which {
        7 => it.profile(now, chat),
        8 => it.change_group(now, chat, &LinkedGroupChange { title: Some("New".into()), ..nothing() }),
        9 => it.change_group(now, chat, &LinkedGroupChange { leave: true, ..nothing() }),
        _ => phone_does(it, now, which, chat),
    });
    bends(WhatsApp::default, LinkedService::WhatsApp, &heard(&recorded, "whatsapp"), |it, now, which, chat, _| phone_does(it, now, which, chat));
    bends(Matrix::default, LinkedService::Matrix, &heard(&recorded, "matrix"), |it, now, which, chat, _| match which {
        0 => it.look_up(now, "jo"),
        1 => it.open_chat(now, "@new:made.example", "New"),
        2 => it.accept(now, chat),
        3 => it.leave(now, chat),
        4 => it.unlock(now, "made up"),
        _ => it.group_details(chat),
    });
}

#[test]
fn nothing_telegram_says_brings_an_account_down() {
    let recorded = Json::read(include_str!("../../../vectors/telegram_v1.json")).unwrap();
    let mut heard = heard(&recorded, "telegram");
    // It is not signed out by every other line.
    let is_state = |it: &Json| it.get_str("@type") == Some("updateAuthorizationState");
    let mut states: Vec<Json> = heard.lines.extract_if(.., |it| is_state(it)).collect();
    heard.lines.push(states.remove(0));
    heard.first.push(json!({"@type": "updateAuthorizationState", "authorization_state": json!({"@type": "authorizationStateReady"})}));
    bends(Telegram::default, LinkedService::Telegram, &heard, |it, now, which, chat, id| match which {
        0 => it.look_up(now, "jo"),
        1 => it.look_up(now, "+15550100101"),
        2 => it.open_chat(now, chat),
        3 => it.block(now, chat, true),
        4 => it.blocked(now),
        5 => it.profile(now, chat, ""),
        6 => it.profile(now, "", "jopark"),
        7 => it.pin(now, chat, true),
        8 => it.archive(now, chat, true),
        9 => it.delete_chat(now, chat),
        10 => it.delete_here(now, chat, id),
        11 => it.change_group(now, chat, &LinkedGroupChange { admins_write: Some(true), add: vec!["11".into()], ..nothing() }),
        12 => {
            it.watch(now, Some(chat));
            it.face(now, chat);
            Err(LinkedRefusal::Unfit)
        }
        _ => it.group_details(now, chat),
    });
}

#[test]
fn nothing_an_account_helper_says_brings_an_account_down() {
    let recorded = Json::read(include_str!("../../../vectors/linked_v1.json")).unwrap();
    // Its events are told of with the account's own rules. Here are those of signing in, and of what is handed on.
    let line = |ev: &str| {
        let person = json!({"id": "7", "avatar": "/a"});
        json!({"ev": ev, "try": 1, "url": "made", "name": "jo", "id": "7", "me": "1", "person": person, "error": "no"})
    };
    let events = "linked qr link_scanned link_agreed link_check link_failed voice_avatar voice_member clone_wait unlinked";
    let mut lines: Vec<Json> = events.split(' ').map(line).collect();
    lines.extend(recorded.members().iter().filter_map(|it| it.1.list()).flatten().filter(|it| it.get("ev").is_some()).cloned());
    let answers =
        [("status", json!({"linked": true, "me": "1"})), ("sign_in", json!({"me": "1"})), ("chats", json!([json!({"id": "5", "title": "Jo"})]))];
    let heard = Heard { first: Vec::new(), lines, answers: answers.into_iter().map(|it| (it.0.into(), it.1)).collect() };
    for service in [LinkedService::Discord, LinkedService::Slack, LinkedService::Twitter] {
        bends(Accounts::default, service, &heard, |it, now, which, _, _| {
            match which {
                0..=3 => it.sign_in_by_code(now),
                4 => it.leave_code(now),
                5 => it.is_here(now, true),
                6 => return it.ask_for(now, "voice_join", Map::default()).map(|_| -1).and(Err(LinkedRefusal::Unfit)),
                _ => {
                    let cookies: Vec<_> = it.account.service.cookies().0.iter().map(|it| ((*it).to_owned(), "made-up".to_owned())).collect();
                    _ = it.sign_in(now, &cookies, "1234", ("", ""));
                }
            }
            Err(LinkedRefusal::Unfit)
        });
    }
}

#[test]
fn bytes_that_are_no_lines_come_to_nothing() {
    let mut dice = Dice(7);
    let mut on = Play::started(Signal::default(), LinkedService::Signal);
    let odd = b"{}[]\":,\\\n\r0e-.u\xff\xc3a \x00";
    for _ in 0..3000 {
        let bytes: Vec<u8> = (0..dice.below(60)).map(|_| odd[dice.below(odd.len())]).collect();
        on.it.came(NOW, &bytes);
    }
    assert!(on.it.account.chat_ids().is_empty() && !on.it.account.is_ready());
}
