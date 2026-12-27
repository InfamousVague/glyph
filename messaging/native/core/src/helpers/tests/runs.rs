//! Whole accounts as they went before: each step has what the person did or the helper said, what was asked of it and
//! answered, and what the screens then showed. The same steps are taken here, and are to come to the same.
use super::matrix::Matrix;
use super::signal::Signal;
use super::whatsapp::WhatsApp;
use super::*;
use crate::linked::file_number;
use crate::linked::runs::Files;
use std::collections::{BTreeMap, BTreeSet};

fn recorded() -> Json {
    Json::read(include_str!("../../../vectors/helpers_v1.json")).unwrap()
}

impl Json {
    pub(super) fn all_of(&self, place: usize) -> &[Self] {
        self.at(place).list().unwrap()
    }
}

/// What it was before had words in place of nothing at all.
fn kind_word(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Photo => "Photo",
        MediaKind::Sticker => "Sticker",
        MediaKind::Video => "Video",
        MediaKind::Audio => "Voice message",
        MediaKind::File => "File",
        MediaKind::Locked => "Encrypted message",
    }
}
fn id(id: &str) -> Json {
    if id.starts_with("local-") { "local".into() } else { id.into() }
}
fn at(at: i64) -> Json {
    if at >= NOW { "now".into() } else { at.into() }
}

fn row(it: &LinkedChat, stand_in: [&str; 2]) -> Json {
    let title = if it.title.is_empty() { stand_in[usize::from(it.group)].into() } else { it.title.clone() };
    let said = match it.invite {
        true => if it.group { "Invited you to this room" } else { "Wants to chat with you" }.into(),
        false => it.kind.map_or(it.said.clone(), |it| kind_word(it).into()),
    };
    json!([it.id.clone(), title, at(it.at), said, i64::from(it.unread), it.group, it.picture.clone(), it.from_me])
}
fn message(m: &LinkedMessage) -> Json {
    let media = m.media.iter().map(|a| {
        let kind = if a.kind == MediaKind::Audio { "audio".into() } else { kind_word(a.kind).to_lowercase() };
        // The number of a file that only this device has is of its place on it.
        let is_ours = a.file == file_number(&json!({"local": a.path.clone()}));
        json!([kind, if is_ours { 0 } else { i64::from(a.file) }, a.path.is_some(), a.name.clone(), a.size, a.width, a.height])
    });
    let filled = |it: &str| Some(it.to_owned()).filter(|it| !it.is_empty());
    let quote = m.quote.as_ref().map(|q| json!([id(&q.id), q.said.clone(), if q.mine { filled("You") } else { filled(&q.name) }]));
    let state = if m.sending {
        "sending"
    } else if m.failed {
        "failed"
    } else {
        "sent"
    };
    let text = if m.locked { "This message is encrypted and this device has no key for it yet.".into() } else { m.text.clone() };
    let reactions: Vec<_> = m.reactions.iter().map(|r| json!([r.emoji.clone(), i64::from(r.count), r.mine])).collect();
    let mentions: Vec<_> = m.mentions.iter().map(|it| json!([i64::from(it.start), i64::from(it.length), it.user.clone()])).collect();
    let (media, versions) = (media.collect::<Vec<_>>(), m.versions.clone());
    let (id, at, from, name) = (id(&m.id), at(m.at), m.from.clone(), m.name.clone());
    let mut is = json!([id, text, from, at, m.mine, name, state, media, reactions, quote, mentions, m.edited, versions]);
    if let (Json::List(is), Some(thread)) = (&mut is, &m.thread) {
        is.push(thread.as_str().into());
    }
    is
}

/// A message that was recorded, as one line.
fn line_of(m: &Json) -> String {
    let text = units::trim(m.says(1));
    match m.at(7).list().unwrap().first().filter(|_| text.is_empty()).map(|it| it.says(0)) {
        _ if text.starts_with("This message is encrypted") => "Encrypted message".into(),
        Some("photo" | "sticker") => "Photo".into(),
        Some("audio") => "Voice message".into(),
        Some(_) => "File".into(),
        None => text.into(),
    }
}

/// One account as it goes, with what the recording had by now.
struct Run<N: Network> {
    it: Helper<N>,
    now: i64,
    /// What it is told apart by where a step comes to something else.
    step: String,
    rows: BTreeMap<String, Json>,
    messages: BTreeMap<String, Vec<Json>>,
    /// The latest a chat was ever at.
    latest: BTreeMap<String, i64>,
    files: BTreeMap<i64, Files>,
    /// What the network calls a person and a group it has no name for.
    stand_in: [&'static str; 2],
}

impl<N: Network> Run<N> {
    fn new(network: N, service: LinkedService, stand_in: [&'static str; 2]) -> Self {
        let account = Account::on(service, Box::new(Memory::default()));
        let it = Helper::new(network, account, "");
        let (rows, messages, latest, files) = (BTreeMap::new(), BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
        Self { it, now: NOW, step: String::new(), rows, messages, latest, files, stand_in }
    }

    /// Answers what was asked as it was answered then. Whatever was asked then is to be asked now, in any order.
    fn talk(&mut self, asked: &[Json]) {
        let mut asked: Vec<&Json> = asked.iter().collect();
        loop {
            let lines = self.it.lines();
            if lines.is_empty() {
                break;
            }
            for line in lines {
                let Some(Json::Map(mut m)) = Json::read(&line) else { panic!("{}: no line: {}", self.step, *line) };
                let (id, op) = (m.remove("id").unwrap(), m.remove("op").unwrap());
                let request = json!([op.clone(), Json::Map(m).sorted()]);
                let is_it = |it: &&Json| json!([it.at(0).clone(), it.at(1).sorted()]) == request;
                // Someone is asked about where Dart asked about them before, or had their number to go by.
                let is_who = op.str() == Some("who");
                // A page with nothing new in it was the end of it. Now the next is asked for.
                let is_page = op.str() == Some("messages");
                let Some(place) = asked.iter().position(is_it) else {
                    assert!(is_who || is_page, "{}: asked {request}, not of {}", self.step, Json::List(asked.into_iter().cloned().collect()));
                    self.it.came(self.now, format!("{}\n", json!({"id": id, "ok": is_who, "result": Json::Null})).as_bytes());
                    continue;
                };
                let was = asked.remove(place);
                was.list().unwrap().get(4).and_then(Json::list).unwrap_or_default().iter().for_each(|line| self.hear(line));
                let (key, is_done) = (if was.is(2) { "result" } else { "error" }, was.is(2));
                let answer = with(json!({"id": id, "ok": is_done}), key, was.at(3).clone());
                self.it.came(self.now, format!("{answer}\n").as_bytes());
                Files::go_on(&mut self.files, &mut self.it.account);
                self.it.settle();
            }
        }
        asked.retain(|it| it.says(0) != "who");
        assert!(asked.is_empty(), "{}: not asked: {}", self.step, Json::List(asked.into_iter().cloned().collect()));
    }

    fn hear(&mut self, line: &Json) {
        self.it.came(self.now, format!("{line}\n").as_bytes());
    }
    fn ends(&mut self) -> Vec<LinkedEnd> {
        std::mem::take(&mut self.it.account.ended)
    }

    /// What the screens show is what they showed then.
    fn compare(&mut self, step: &Json) {
        for it in step.all_of(4) {
            let latest = self.latest.entry(it.says(0).into()).or_default();
            *latest = (*latest).max(it.at(2).int().unwrap_or(NOW));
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
        let shown: BTreeMap<_, _> = self.it.account.list(self.now).iter().map(|it| (it.id.clone(), row(it, self.stand_in))).collect();
        assert_eq!(shown.keys().collect::<Vec<_>>(), self.rows.keys().collect::<Vec<_>>(), "{}", self.step);
        let mut moved = BTreeSet::new();
        for (chat, was) in &self.messages {
            // They stood as they were sent, until one came between. They stand by their times now.
            let mut sorted = was.clone();
            sorted.sort_by_key(|it| it.at(3).int().unwrap_or(NOW));
            if sorted != *was {
                moved.insert(chat);
            }
            let was = &sorted;
            let is: Vec<_> = self.it.account.messages(chat).iter().map(message).collect();
            let ids = |all: &[Json]| Json::List(all.iter().map(|it| it.at(0).clone()).collect()).to_string();
            assert_eq!(ids(&is), ids(was), "{}: the messages of {chat}", self.step);
            let all = was;
            for (is, was) in is.iter().zip(was) {
                // What a quote came without is that of the message it is of, and who wrote that is known by itself.
                let mut was = was.clone();
                if let (Json::List(was), Some([_, said, name])) = (&mut was, is.at(9).list())
                    && let Json::List(quote) = &mut was[9]
                {
                    let text = units::trim(quote[1].str().unwrap_or_default()).to_owned();
                    quote[1] = if text.is_empty() || said.str() == Some("put otherwise") { said.clone() } else { text.into() };
                    if quote[2].is_null() || all.iter().any(|it| it.at(0) == &quote[0]) {
                        quote[2] = name.clone();
                    }
                }
                // The words of a page took the place of what they were changed to.
                if let (Json::List(was), "put otherwise") = (&mut was, is.says(1)) {
                    was[1] = is.at(1).clone();
                }
                // A message that was changed was not said to be, but on Signal.
                if let (Json::List(was), true, true) = (&mut was, is.is(11), self.it.account.service != LinkedService::Signal) {
                    was[11] = true.into();
                }
                // A page of history does not know that a picture was sent as a sticker.
                if is.is(4) && is.at(7).list().and_then(|it| it.first()).is_some_and(|it| it.says(0) == "sticker") {
                    was = Json::read(&was.to_string().replace("[[\"photo\",", "[[\"sticker\",")).unwrap();
                }
                // An answer in a thread, told before it was answered, seemed to quote the one before it.
                if let (Json::List(was), true, true) = (&mut was, is.is(4) && is.at(9).is_null(), is.list().unwrap().len() == 14) {
                    was[9] = Json::Null;
                }
                // One changed to the words it had is no older version of itself.
                if let Json::List(was) = &mut was
                    && was[12].list().is_some_and(|it| it.last() == Some(&was[1]))
                {
                    was[12] = is.at(12).clone();
                }
                assert_eq!(is.to_string(), was.to_string(), "{}: in {chat}", self.step);
            }
        }
        for (chat, was) in &self.rows {
            // A message that was long on its way took a chat back to its own time, which it does no longer.
            let mut was = was.clone();
            let is = shown[chat].at(2).int().unwrap_or(NOW);
            if let Json::List(was) = &mut was
                && is > was[2].int().unwrap_or(NOW)
                && self.latest.get(chat) >= Some(&is)
            {
                was[2] = at(is);
            }
            let newest = self.messages.get(chat).and_then(|it| it.iter().rfind(|it| it.list().unwrap().len() == 13));
            // A line went with its message, and nothing stands there until the service says another.
            let mut is_other = moved.contains(chat) || self.messages.get(chat).is_some_and(Vec::is_empty);
            if let (Json::List(was), Some(newest), LinkedService::Matrix) = (&mut was, newest, self.it.account.service) {
                // Matrix's rows were as the server last said, and are now of a message sent or changed from here as well.
                let sent = newest.at(3).int().unwrap_or(NOW);
                is_other = sent < was[2].int().unwrap_or(NOW);
                if is_other {
                    was[2] = shown[chat].at(2).clone();
                } else {
                    (was[2], was[3], was[7]) = (at(sent), line_of(newest).into(), newest.at(4).clone());
                }
            }
            if let (Json::List(was), true) = (&mut was, is_other) {
                (was[3], was[7]) = (shown[chat].at(3).clone(), shown[chat].at(7).clone());
            }
            // A message with nothing to say leaves the line that was there, and words that were changed stay so.
            let is_ours = was.says(3).is_empty() || ["", "put otherwise"].contains(&shown[chat].says(3));
            if let (Json::List(was), true) = (&mut was, is_ours) {
                (was[3], was[7]) = (shown[chat].at(3).clone(), shown[chat].at(7).clone());
            }
            assert_eq!(shown[chat].to_string(), was.to_string(), "{}: the row", self.step);
        }
    }
}

pub fn person_was(it: &LinkedPerson) -> Json {
    let filled = |it: &str| Some(it.to_owned()).filter(|it| !it.is_empty());
    json!([it.id.clone(), it.name.clone(), filled(&it.handle), filled(&it.phone), it.picture.clone()])
}

impl<N: Network> Run<N> {
    /// Takes every step of a run. `own` does what is this network's.
    fn go(mut self, run: &Json, number: usize, own: fn(&mut Helper<N>, i64, (&str, &str, &Json))) {
        for (place, step) in run.all("steps").iter().enumerate() {
            self.now += 1000;
            let (what, given, now) = (step.says(0), step.at(1), self.now);
            self.step = format!("{number}, step {place}: {what} {given}");
            let chat = given.list().unwrap().first().and_then(Json::str).unwrap_or_default().to_owned();
            let it = &mut self.it;
            match what {
                "start" => it.started(now, None),
                "hear" => given.list().unwrap().iter().for_each(|line| self.hear(line)),
                "send" => _ = it.account.send(now, &chat, &words(given.says(1))),
                "reply" => _ = it.account.send(now, &chat, &LinkedWords { target: Some(given.says(1).into()), ..words(given.says(2)) }),
                "react" => _ = it.account.react(&chat, given.says(1), given.says(2), given.is(3)),
                "thread" => _ = it.account.send(now, &chat, &LinkedWords { thread: Some(given.says(1).into()), ..words(given.says(2)) }),
                "load" => _ = it.account.load(&chat, given.is(1)),
                "read" => it.account.read(&chat),
                "delete" => _ = it.account.delete(&chat, given.says(1)),
                "files" => {
                    let file = |(place, name): (usize, &Json)| LinkedFile {
                        path: format!("/made/{}{}/{}", run.get_str("of").unwrap(), run.get("seed").unwrap(), name.str().unwrap()),
                        kept: format!("/kept/ours-{now}-{place}"),
                        name: name.str().unwrap().into(),
                        voice: given.is(3),
                    };
                    let files = given.all_of(1).iter().enumerate().map(file).collect();
                    let mut files = Files { chat: chat.clone(), files, words: words(given.says(2)), is_sticker: given.is(4) };
                    if let Ok(ticket) = files.send(&mut it.account) {
                        self.files.insert(ticket, files);
                    }
                }
                "contacts" => {}
                "sign_out" => _ = it.sign_out(now),
                what => own(it, now, (what, &chat, given)),
            }
            self.it.settle();
            self.talk(step.all_of(2));
            if what == "delete" && !step.all_of(2)[0].is(2) && self.it.account.service != LinkedService::Matrix {
                // One that could not be taken back went from this device all the same. It stays now.
                assert!(self.it.account.held(&chat, given.says(1)).is_some(), "{}", self.step);
                self.it.account.delete_here(&chat, given.says(1));
            }
            let ends = self.ends();
            self.compare(step);
            let came = step.at(3);
            let people = |all: &[LinkedPerson]| Json::List(all.iter().map(person_was).collect());
            let end = ends.last();
            if came.get("error").is_some() {
                assert!(end.is_none_or(|it| it.refusal.is_some()), "{}: {ends:?}", self.step);
                continue;
            }
            match what {
                "look_up" => assert_eq!(end.map_or(Json::List(Vec::new()), |it| people(&it.people)), *came, "{}", self.step),
                "contacts" => {
                    let mut all = self.it.account.contacts();
                    all.iter_mut().filter(|it| it.name.is_empty()).for_each(|it| it.name = self.stand_in[0].into());
                    all.sort_by_key(|it| it.name.to_lowercase());
                    assert_eq!(people(&all), *came, "{}", self.step);
                }
                "profile" => {
                    let was = end.and_then(|it| it.people.first()).map(|it| {
                        json!([it.id.clone(), it.name.clone(), it.status.clone(), it.status_emoji.clone(), it.picture.clone(), it.phone.clone()])
                    });
                    assert_eq!(Json::from(was), *came, "{}", self.step);
                }
                "open" => assert_eq!(Json::from(end.and_then(|it| it.chat.clone())), *came, "{}", self.step),
                "details" | "change" => {
                    // The account itself was "You" until its name came by.
                    let named = |it: &Json| it.to_string().replace("\"@me:made.example\",\"You\"", "\"@me:made.example\",\"Mara\"");
                    let is = Json::from(end.and_then(|it| it.group.as_ref()).map(|it| details(it, self.stand_in[1])));
                    assert_eq!(named(&is), named(came), "{}", self.step);
                }
                _ => {}
            }
            let state = match self.it.account.standing {
                LinkedStanding::Ready => "ready",
                _ if self.it.signing.is_some() => "signingIn",
                _ => "signedOut",
            };
            assert_eq!(json!([state, self.it.account.name.clone()]), json!([step.at(7).at(0).clone(), step.at(7).at(1).clone()]), "{}", self.step);
        }
    }
}

/// What a step has a phone's network do.
fn phone_does<N: phone::Phone>(it: &mut Helper<N>, now: i64, (what, chat, given): (&str, &str, &Json)) {
    _ = match what {
        "look_up" => it.look_up(now, chat),
        "details" => it.group_details(now, chat),
        "blocked" => it.blocked(now),
        "block" => it.block(now, chat, given.is(1)),
        what => panic!("{what}"),
    };
}
/// What is to become of a group, from how a step has it.
pub fn change(given: &Json) -> LinkedGroupChange {
    let text = |place: usize| given.at(place).str().map(Into::into);
    let all = |place: usize| given.all_of(place).iter().filter_map(|it| Some(it.str()?.into())).collect();
    let is = |place: usize| given.at(place).bool();
    let (title, description, picture, timer) = (text(1), text(2), text(3), given.at(4).int());
    let (add, remove, admin, unadmin) = (all(5), all(6), all(7), all(8));
    let (admins_write, admins_edit, admins_add, leave) = (is(9), is(10), is(11), given.is(12));
    LinkedGroupChange { title, description, picture, timer, add, remove, admin, unadmin, admins_write, admins_edit, admins_add, leave }
}
fn signal_does(it: &mut Helper<Signal>, now: i64, (what, chat, given): (&str, &str, &Json)) {
    _ = match what {
        "profile" => it.profile(now, chat),
        "change" => it.change_group(now, chat, &change(given)),
        _ => return phone_does(it, now, (what, chat, given)),
    };
}
fn matrix_does(it: &mut Helper<Matrix>, now: i64, (what, chat, given): (&str, &str, &Json)) {
    _ = match what {
        "look_up" => it.look_up(now, chat),
        "details" => it.group_details(chat),
        "open" => it.open_chat(now, chat, given.says(1)),
        "accept" => it.accept(now, chat),
        "unlock" => it.unlock(now, " the key "),
        "leave" => it.leave(now, chat),
        what => panic!("{what}"),
    };
}

pub fn details(it: &LinkedGroup, stand_in: &str) -> Json {
    let person = |p: &LinkedPerson| {
        let name = if p.name.is_empty() { format!("Someone on {}", stand_in.replace(" group", "")) } else { p.name.clone() };
        json!([p.id.clone(), name, Some(p.phone.clone()).filter(|it| !it.is_empty()), p.admin, p.id == it.me, p.owner])
    };
    let people = |all: &[LinkedPerson]| Json::List(all.iter().map(person).collect());
    let title = if it.title.is_empty() { stand_in.into() } else { it.title.clone() };
    let changes = if it.changes == LinkedChanges::All { 12 } else { i64::from(it.changes == LinkedChanges::Leaving) };
    json!([
        title,
        it.description.clone(),
        it.picture.clone(),
        it.timer,
        people(&it.people),
        people(&it.pending),
        people(&it.requesting),
        it.admin,
        it.admins_edit,
        it.admins_add,
        it.admins_write,
        it.invite_link.clone(),
        changes,
        it.can_edit,
        it.can_add,
        it.can_remove,
        it.can_set_admins,
        it.can_set_rules,
        it.members.map(i64::from),
    ])
}

#[test]
fn whole_accounts_go_as_before() {
    for (number, run) in recorded().all("runs").iter().enumerate() {
        match run.get_str("of") {
            Some("signal") => Run::new(Signal::default(), LinkedService::Signal, ["Signal contact", "Signal group"]).go(run, number, signal_does),
            Some("whatsapp") => {
                Run::new(WhatsApp::default(), LinkedService::WhatsApp, ["WhatsApp contact", "WhatsApp group"]).go(run, number, phone_does)
            }
            Some("matrix") => Run::new(Matrix::default(), LinkedService::Matrix, ["Matrix room", "Matrix room"]).go(run, number, matrix_does),
            of => panic!("{of:?}"),
        }
    }
}
