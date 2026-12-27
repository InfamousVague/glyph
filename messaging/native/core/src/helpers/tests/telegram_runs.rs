//! Whole accounts on Telegram as they went before, taken step by step as in [`super::runs`]. The library is in the
//! recording: what it was asked, what it said before it answered, and its answer.
use super::content::pointer;
use super::runs::{change, details, person_was};
use super::telegram::{LinkedClient, LinkedCodeWay, LinkedRough, LinkedSeen, LinkedStep, Telegram};
use super::*;
use crate::linked::file_number;
use crate::linked::runs::Files;
use std::collections::BTreeMap;

/// What a kind of file was called where a message has no words. Some had several names.
fn is_kind(kind: MediaKind, was: &str) -> bool {
    match kind {
        MediaKind::Photo => was == "Photo",
        MediaKind::Video => ["Video", "GIF", "Video message"].contains(&was),
        MediaKind::Audio => ["Audio", "Voice message"].contains(&was),
        MediaKind::File => was == "File",
        MediaKind::Sticker => was.ends_with("Sticker"),
        MediaKind::Locked => false,
    }
}
/// Someone with no name, but maybe a number.
fn someone(name: &str) -> Json {
    if name.is_empty() || name.starts_with('+') { "Someone".into() } else { name.into() }
}

fn row(it: &LinkedChat, was: &Json) -> Json {
    // Someone with a number and no name was called as the network is.
    let title = if it.title.is_empty() || it.title.starts_with('+') { "Telegram" } else { &it.title };
    let old = units::trim(was.says(3));
    let is_same = it.kind.map_or(old == units::trim(&it.said) || old.ends_with(&format!(": {}", it.said)), |kind| is_kind(kind, old));
    let said = if is_same { was.says(3) } else { &it.said };
    let mark = it.flag.as_ref().map(|it| format!("Telegram marks this account as a {it}"));
    json!([
        it.id.clone(),
        title,
        it.at,
        said,
        i64::from(it.unread),
        it.group,
        it.picture.clone(),
        it.from_me,
        it.pinned,
        it.archived,
        it.stranger,
        it.cold,
        mark,
        it.muted,
        it.service,
    ])
}

/// What was asked, however its parts stand. Those of one second were told as read the wrong way round.
fn request(op: &Json, mut args: Map) -> Json {
    if let Some(Json::List(ids)) = args.0.iter_mut().find(|it| it.0 == "message_ids").map(|it| &mut it.1) {
        ids.sort_by_key(Json::int);
    }
    json!([op.clone(), Json::Map(args).sorted()])
}

struct Run {
    it: Helper<Telegram>,
    now: i64,
    step: String,
    rows: BTreeMap<String, Json>,
    messages: BTreeMap<String, Vec<Json>>,
    files: BTreeMap<i64, Files>,
}

impl Run {
    fn hear(&mut self, line: &Json) {
        self.it.came(self.now, format!("{line}\n").as_bytes());
    }
    fn state(&mut self, state: &str) {
        self.hear(&json!({"@type": "updateAuthorizationState", "authorization_state": json!({"@type": format!("authorizationState{state}")})}));
    }

    /// Answers what is asked as it was answered then. Gives what was asked then and is not now.
    fn talk<'a>(&mut self, mut asked: Vec<&'a Json>) -> Vec<&'a Json> {
        loop {
            let lines = self.it.lines();
            if lines.is_empty() {
                return asked;
            }
            for line in lines {
                let Some(Json::Map(mut m)) = Json::read(&line) else { panic!("{}: no line: {}", self.step, *line) };
                let (extra, op) = (m.remove("@extra").unwrap(), m.remove("@type").unwrap());
                let request = request(&op, m);
                let mut answer = json!({"@type": "error", "message": "nobody"});
                if let Some(place) = asked.iter().position(|it| self::request(it.at(0), it.at(1).map().unwrap().clone()) == request) {
                    let was = asked.remove(place);
                    was.list().unwrap().get(3).and_then(Json::list).unwrap_or_default().iter().for_each(|line| self.hear(line));
                    answer = was.at(2).clone();
                } else {
                    // Someone who was not found is looked for again. That they weren't was held on to for a while.
                    assert!(
                        self.step.contains("profile"),
                        "{}: asked {request}, not of {}",
                        self.step,
                        Json::from(asked.into_iter().cloned().collect::<Vec<_>>())
                    );
                }
                self.hear(&with(answer, "@extra", extra));
                Files::go_on(&mut self.files, &mut self.it.account);
                self.it.settle();
            }
        }
    }

    /// A message as it is, in the way the one before was written. `all` are those of its chat, as they were.
    fn message(&mut self, m: &LinkedMessage, was: &Json, all: &[Json]) -> Json {
        let path = |it: &Option<String>, was: &Json| {
            // A file sent from here is on this device from the start.
            if it.as_ref().is_some_and(|it| it.starts_with("/kept/ours")) { was.clone() } else { it.clone().into() }
        };
        let of = was.at(7).list().unwrap_or_default();
        let media = m.media.iter().enumerate().map(|(place, a)| {
            let old = of.get(place).cloned().unwrap_or(json!([0, 0, Json::Null, Json::Null, 0, 0, 0, 0, Json::Null, Json::Null]));
            let kind = format!("{:?}", a.kind).to_lowercase();
            let number = |old: &Json, now: Option<u32>| {
                let same = old.int().map(|it| file_number(&pointer(it))) == now;
                if same { old.clone() } else { json!({"another": now.map(i64::from)}) }
            };
            // Its name is that of the file that was sent.
            let name = if m.mine && old.at(3).is_null() { Json::Null } else { a.name.clone().into() };
            json!([
                kind,
                number(old.at(1), Some(a.file)),
                path(&a.path, old.at(2)),
                name,
                a.size,
                a.width,
                a.height,
                a.seconds,
                number(old.at(8), a.still),
                a.still_path.clone(),
            ])
        });
        let media: Vec<Json> = media.collect();
        let reactions: Vec<_> = m.reactions.iter().map(|r| json!([r.emoji.clone(), i64::from(r.count), r.mine])).collect();
        let mentions: Vec<_> = m.mentions.iter().map(|it| json!([i64::from(it.start), i64::from(it.length), it.user.clone()])).collect();
        let quote = m.quote.as_ref().map(|q| {
            // What was quoted is shown as it reads now, where it is held.
            let old = was.at(9);
            let there = all.iter().find(|it| it.says(0) == q.id);
            let part = "part";
            let now = there.map_or("", |it| units::trim(it.says(1)));
            let is_same = match q.kind {
                Some(_) => now.is_empty(),
                None => q.said == if old.list().is_some_and(|it| it[1].str() == Some(part)) { part } else { now },
            };
            let who = if q.mine { "You" } else { &q.name };
            let old_who = there.map_or("", |it| if it.is(4) { "You" } else { it.says(5) });
            let is_same = is_same && someone(who) == someone(old_who);
            // One that is gone since is quoted with what the answer itself has of it.
            if is_same || there.is_none() { old.clone() } else { json!([q.id.clone(), q.said.clone(), who]) }
        });
        let state = if m.sending {
            "sending"
        } else if m.failed {
            "failed"
        } else {
            "sent"
        };
        // One on its way has yet to get the id that it keeps.
        let is_going = was.says(6) == "sending";
        let lasts = if is_going { was.is(15) } else { m.stays };
        let is_for_all = if is_going { was.is(14) } else { m.unsends };
        let name = if was.says(5) == "Someone" { someone(&m.name) } else { m.name.clone().into() };
        // The account's own had its name on it.
        let name = if m.mine { was.at(5).clone() } else { name };
        // A group that writes itself is who it is from.
        let from = if m.from.starts_with('-') { "" } else { &m.from };
        json!([
            m.id.clone(),
            m.text.clone(),
            from,
            m.at,
            m.mine,
            name,
            state,
            media,
            reactions,
            quote,
            mentions,
            m.edited,
            m.versions.clone(),
            m.event,
            is_for_all,
            lasts,
        ])
    }

    /// What the screens show is what they showed then.
    fn compare(&mut self, step: &Json) {
        for it in step.all_of(4) {
            self.rows.insert(it.says(0).into(), it.clone());
        }
        for chat in step.all_of(5) {
            self.rows.remove(chat.str().unwrap());
            self.messages.remove(chat.str().unwrap());
        }
        for (chat, it) in step.at(6).members() {
            let all = self.messages.entry(chat.clone()).or_default();
            all.resize(it.number(0) as usize, Json::Null);
            it.all_of(1).iter().for_each(|it| all[it.number(0) as usize] = it.at(1).clone());
        }
        let shown = self.it.account.list(self.now);
        assert_eq!(shown.len(), self.rows.len(), "{}", self.step);
        for it in &shown {
            let mut was = self.rows[&it.id].clone();
            // One that did not go stands last in its chat, where it was not shown before.
            if let (Json::List(was), Some(true)) = (&mut was, self.it.account.messages(&it.id).last().map(|it| it.failed)) {
                (was[2], was[3], was[7]) = (it.at.into(), it.said.as_str().into(), true.into());
            }
            assert_eq!(row(it, &was).to_string(), was.to_string(), "{}: the row", self.step);
        }
        for (chat, was) in self.messages.clone() {
            // One that did not go had lost what was in it, or was not even shown.
            let mut was: Vec<Json> = was.iter().filter(|it| it.says(6) != "failed").cloned().collect();
            // Those of one second stood the wrong way round where they came in a page.
            was.sort_by_key(|it| (it.number(3), it.says(0).parse::<i64>().unwrap()));
            let is: Vec<_> = self.it.account.messages(&chat).into_iter().filter(|it| !it.failed).collect();
            let ids = |all: Vec<&str>| all.join(" ");
            assert_eq!(ids(is.iter().map(|it| it.id.as_str()).collect()), ids(was.iter().map(|it| it.says(0)).collect()), "{}: in {chat}", self.step);
            for (is, old) in is.iter().zip(&was) {
                let is = self.message(is, old, &was);
                assert_eq!(is.to_string(), old.to_string(), "{}: in {chat}", self.step);
            }
        }
    }

    /// Where a sign-in stands.
    fn compare_state(&self, what: &str, was: &Json) {
        let (it, network) = (&self.it, &self.it.network);
        let state = match it.account.standing {
            LinkedStanding::Ready => "ready",
            _ if it.signing.is_some() => "signingIn",
            _ => "signedOut",
        };
        assert_eq!(json!([state, it.account.name.clone()]), json!([was.at(0).clone(), was.at(1).clone()]), "{}", self.step);
        assert_eq!(network.step.map_or("none".into(), |it| format!("{it:?}").to_lowercase()), was.says(3), "{}", self.step);
        let link = it.signing.as_ref().map(|it| it.link.as_str()).unwrap_or_default();
        match network.step {
            Some(LinkedStep::Code) => {
                let by = match network.code_by {
                    Some(LinkedCodeWay::App) => "your Telegram app on another device".into(),
                    Some(LinkedCodeWay::Text) => format!("a text to {}", network.code_to),
                    Some(LinkedCodeWay::Call) => "a phone call".into(),
                    Some(LinkedCodeWay::Fragment) => "Fragment".into(),
                    _ => "Telegram".into(),
                };
                assert_eq!(by, was.says(4), "{}", self.step);
            }
            Some(LinkedStep::Password) => assert_eq!(network.hint, was.says(5), "{}", self.step),
            Some(LinkedStep::Elsewhere) => assert_eq!(link, was.says(6), "{}", self.step),
            _ => {}
        }
        if ["phone", "code", "password"].contains(&what) {
            assert_eq!((it.trouble.is_some(), it.account.trouble.is_some()), (was.is(2), was.is(2)), "{}", self.step);
        }
    }

    fn take(&mut self, seed: i64, step: &Json) {
        self.now += 1000;
        let (what, given, now, asked) = (step.says(0), step.at(1), self.now, step.all_of(2).iter().collect::<Vec<_>>());
        let chat = given.list().unwrap().first().and_then(Json::str).unwrap_or_default().to_owned();
        let it = &mut self.it;
        let went = match what {
            "begin" => {
                it.sign_in(now);
                it.started(now, None);
                Ok(0)
            }
            "hear" => {
                given.list().unwrap().iter().for_each(|line| self.hear(line));
                Ok(0)
            }
            "link" => {
                it.ask_link(now);
                Ok(0)
            }
            "phone" | "phone_again" => {
                it.send_phone(now, &chat);
                Ok(0)
            }
            "code" => {
                it.send_code(now, &chat);
                Ok(0)
            }
            "password" => {
                it.send_password(now, &chat);
                Ok(0)
            }
            "contacts" => {
                it.account.contacts().iter().for_each(|who| it.face(now, &who.id));
                Ok(0)
            }
            "watch" => {
                it.watch(now, Some(&chat));
                Ok(0)
            }
            "read" => {
                it.account.read(&chat);
                Ok(0)
            }
            "load" => {
                it.account.load(&chat, given.is(1));
                Ok(0)
            }
            "sign_out" => {
                it.sign_out(now);
                Ok(0)
            }
            "seen" => Ok(0),
            "send" => it.account.send(now, &chat, &words(given.says(1))),
            "reply" => it.account.send(now, &chat, &LinkedWords { target: Some(given.says(1).into()), ..words(given.says(2)) }),
            "react" => it.account.react(&chat, given.says(1), given.says(2), given.is(3)),
            "delete" => it.account.delete(&chat, given.says(1)),
            "delete_here" => it.delete_here(now, &chat, given.says(1)),
            "files" => {
                let file = |(place, name): (usize, &Json)| LinkedFile {
                    path: format!("/made/telegram{seed}/{}", name.str().unwrap()),
                    kept: format!("/kept/ours-{now}-{place}"),
                    name: name.str().unwrap().into(),
                    voice: given.is(3),
                };
                let files = given.all_of(1).iter().enumerate().map(file).collect();
                let mut files = Files { chat: chat.clone(), files, words: words(given.says(2)), is_sticker: given.is(4) };
                files.send(&mut it.account).inspect(|ticket| _ = self.files.insert(*ticket, files))
            }
            "approve" => it.approve(now, &chat),
            "look_up" => it.look_up(now, &chat),
            "open" => it.open_chat(now, &chat),
            "blocked" => it.blocked(now),
            "block" => it.block(now, &chat, given.is(1)),
            "profile" => it.profile(now, &chat, given.says(1)),
            "details" => it.group_details(now, &chat),
            "change" => it.change_group(now, &chat, &change(given)),
            "pin" => it.pin(now, &chat, given.is(1)),
            "archive" => it.archive(now, &chat, given.is(1)),
            "delete_chat" => it.delete_chat(now, &chat),
            what => panic!("{what}"),
        };
        self.it.settle();
        let mut left = self.talk(asked);
        if what == "phone_again" {
            self.state("Closed");
            assert!(self.it.network.is_closed, "{}", self.step);
            self.it.started(now, None);
            left = self.talk(left);
            for state in ["WaitTdlibParameters", "WaitPhoneNumber"] {
                self.state(state);
                left = self.talk(left);
            }
        }
        if what == "link" {
            let link = step.at(3).clone();
            let state = json!({"@type": "authorizationStateWaitOtherDeviceConfirmation", "link": link});
            self.hear(&json!({"@type": "updateAuthorizationState", "authorization_state": state}));
        }
        // It was told again of what was read already, and asked for more from one that only seemed to be the oldest.
        left.retain(|it| !["viewMessages", "getChatHistory"].contains(&it.says(0)));
        assert!(left.is_empty(), "{}: not asked: {}", self.step, Json::from(left.into_iter().cloned().collect::<Vec<_>>()));
        self.compare(step);
        self.compare_state(what, step.at(7));

        let (ends, came) = (std::mem::take(&mut self.it.account.ended), step.at(3));
        let end = ends.last();
        let is_refused = went.is_err() || end.is_some_and(|it| it.refusal.is_some());
        if came.get("error").is_some() {
            return assert!(is_refused, "{}: {ends:?}", self.step);
        }
        let people = |all: &[LinkedPerson]| Json::List(all.iter().map(person_was).collect());
        let is: Json = match what {
            "look_up" => end.map_or(Json::List(Vec::new()), |it| people(&it.people)),
            "open" => end.and_then(|it| it.chat.clone()).into(),
            "approve" => return assert_eq!(is_refused, !came.is_null(), "{}: {ends:?}", self.step),
            "seen" => {
                let rough = |it: LinkedRough| match it {
                    LinkedRough::Recently => "recently",
                    LinkedRough::Week => "within a week",
                    LinkedRough::Month => "within a month",
                };
                let it = self.it.network.seen().into_iter().find(|it| it.who == chat);
                let is_here = |it: &LinkedSeen| it.online && it.at.is_none_or(|until| until > self.now);
                it.map(|it| json!([is_here(&it), it.at.filter(|_| !is_here(&it)), it.rough.map(rough)])).into()
            }
            "contacts" => {
                let all: Vec<_> = self.it.account.contacts().iter().map(|it| self.it.person(&it.id)).collect();
                people(&all)
            }
            "profile" => {
                let bare = |it: &str| it.trim_start_matches('@').to_owned();
                let one = |p: &LinkedPerson| {
                    json!([p.id.clone(), p.name.clone(), bare(&p.handle), p.status.clone(), p.status_emoji.clone(), p.phone.clone(), p.bot])
                };
                end.and_then(|it| it.people.first()).map(one).into()
            }
            "details" | "change" => {
                let mut group = end.and_then(|it| it.group.clone());
                group.iter_mut().flat_map(|it| &mut it.people).filter(|it| it.name.starts_with('+')).for_each(|it| it.name.clear());
                group.map(|it| details(&it, "Telegram group")).into()
            }
            _ => return,
        };
        assert_eq!(is.to_string(), came.to_string().replace("\"Someone\"", "\"Someone on Telegram\""), "{}", self.step);
    }
}

#[test]
fn whole_accounts_on_telegram_go_as_before() {
    let recorded = Json::read(include_str!("../../../vectors/telegram_v1.json")).unwrap();
    for run in recorded.all("runs") {
        let seed = run.get("seed").unwrap().int().unwrap();
        let named = |it: &str| it.to_owned();
        let setup = LinkedClient {
            folder: named("/kept"),
            api_id: 1,
            api_hash: named("made-up"),
            device: named("Mac"),
            system: named("1"),
            app: named("Uplink"),
        };
        let account = Account::on(LinkedService::Telegram, Box::new(Memory::default()));
        let it = Helper::new(Telegram::new(Some(setup)), account, "");
        let mut run_now = Run { it, now: NOW, step: String::new(), rows: BTreeMap::new(), messages: BTreeMap::new(), files: BTreeMap::new() };
        for (place, step) in run.all("steps").iter().enumerate() {
            let given: String = step.at(1).to_string().chars().take(300).collect();
            run_now.step = format!("{seed}, step {place}: {} {given}", step.says(0));
            run_now.take(seed, step);
        }
    }
}
