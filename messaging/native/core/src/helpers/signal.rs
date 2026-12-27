//! Signal. A message has no id there: it is known by its time and who wrote it, and here by its time (`1700000000000`).
use super::phone::{Book, Phone, phone_number};
use super::*;
use crate::linked::whole;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub struct Signal {
    book: Book,
    /// Those the helper was asked about. Each is asked about once.
    asked: HashSet<String>,
    to_ask: VecDeque<String>,
    is_asking: bool,
    profiles: HashMap<String, (i64, LinkedPerson)>,
}

impl Network for Signal {
    fn limit(op: &str) -> i64 {
        SECOND
            * match op {
                "download" | "send_media" | "group_update" => 190,
                "send" | "react" | "delete" | "read" | "groups" | "group_info" => 75,
                _ => 30,
            }
    }
    fn begin(it: &mut Helper<Self>) {
        it.ask_who_is_in();
    }
    fn heard(it: &mut Helper<Self>, m: &Map) {
        let ev = word(m.get("ev"));
        if it.heard_alike(&ev, m) {
            return;
        }
        let chat = word(m.get("chat"));
        // Which message it is about.
        let target = whole(m.get("target_ts")).map(|at| at.to_string()).unwrap_or_default();
        match ev.as_str() {
            "message" => it.message(&chat, m),
            "reaction" => it.reaction_came(&chat, &target, m),
            "deleted" => it.hear(json!({"ev": "deleted", "chat": chat, "target": target})),
            "edited" => {
                let entities = names(m.get("mentions"));
                entities.iter().filter_map(|it| it.get("user")?.str()).for_each(|who| it.ask_who(who));
                let text = m.get("text").cloned();
                it.hear(json!({"ev": "edited", "chat": chat, "target": target, "text": text, "entities": entities, "was": true}));
            }
            // A receipt names no chat, and no screen tells one that was read from one that was sent.
            _ => {}
        }
    }
    fn asked(it: &mut Helper<Self>, ask: Ask) {
        let Ask { ticket, op, mut args } = ask;
        let chat = word(args.get("to"));
        match op {
            "chats" => it.list(ticket, |it| it.account.chat_ids().iter().for_each(|chat| it.ask_who(chat))),
            "history" => it.answer(ticket, Ok(json!({"messages": Json::List(Vec::new())}))),
            "read" => it.tell_read(ticket, chat),
            "download" => it.bring(ticket, args),
            "send_media" => it.send_file(ticket, args, Self::sent),
            "send" => {
                it.mark_group(&chat);
                if let Some(quote) = args.remove("quote") {
                    args.set("quote", json!({"ts": quote.get("ts").cloned(), "author": quote.get("author").cloned()}));
                }
                it.ask("send", args.into(), move |it, answer| {
                    let answer = answer.map(|said| Self::sent(it, &chat, said));
                    it.answer(ticket, answer);
                });
            }
            "react" => match it.reaction(&args) {
                Some((mut line, target)) => {
                    let me = it.account.me_in("").unwrap_or_default();
                    line.set("author", if target.mine() { me } else { target.from() });
                    line.set("ts", target.at);
                    it.pass(ticket, "react", line.into());
                }
                None => it.account.refused(ticket, LinkedRefusal::MessageGone, ""),
            },
            "delete" => match it.account.held(&chat, &word(args.get("target"))).map(|it| it.at) {
                Some(at) => it.pass(ticket, "delete", json!({"to": chat, "ts": at})),
                None => it.account.refused(ticket, LinkedRefusal::MessageGone, ""),
            },
            // It is not told that somebody writes.
            "typing" => it.answer(ticket, Ok(Json::Null)),
            _ => it.account.refused(ticket, LinkedRefusal::Unknown, ""),
        }
    }
    fn forget(&mut self) {
        *self = Self::default();
    }
}

impl Phone for Signal {
    const WHO: &'static str = "aci";
    const FILE_KEY: &'static str = "key";

    fn book(&mut self) -> &mut Book {
        &mut self.book
    }
    /// A number, or a whole username, as `name.12`.
    fn sought(query: &str) -> Option<String> {
        let query = units::trim(query);
        let is_username = || {
            let (name, number) = query.strip_prefix('@').unwrap_or(query).rsplit_once('.')?;
            let fits = (3..=32).contains(&name.len()) && name.bytes().all(|it| it.is_ascii_alphanumeric() || it == b'_');
            (fits && (2..=9).contains(&number.len()) && number.bytes().all(|it| it.is_ascii_digit())).then(|| query.to_owned())
        };
        phone_number(query).or_else(is_username)
    }
    fn read(all: &[&Message]) -> (&'static str, Json) {
        ("ts", Json::List(all.iter().map(|it| it.at.into()).collect()))
    }
    /// Only an admin takes people out, makes admins and sets the rules.
    fn may_change(group: &mut LinkedGroup) {
        let admin = group.admin;
        group.changes = LinkedChanges::All;
        group.can_edit = admin || !group.admins_edit;
        group.can_add = admin || !group.admins_add;
        (group.can_remove, group.can_set_admins, group.can_set_rules) = (admin, admin, admin);
    }
}

impl Signal {
    /// What a send came to, with the id of the message.
    fn sent(it: &mut Helper<Self>, chat: &str, said: Json) -> Json {
        let me = it.account.me_in("").unwrap_or_default().to_owned();
        match whole(said.get("ts")) {
            Some(at) => with(said, "id", it.id_at(chat, at, &me)),
            None => said,
        }
    }
}

impl Helper<Signal> {
    /// The id of a message by its time and who wrote it. It is the time alone, but for the second of two people who wrote
    /// at one moment.
    fn id_at(&mut self, chat: &str, at: i64, from: &str) -> String {
        let (id, me) = (at.to_string(), self.account.me_in("").map(str::to_owned));
        let is_theirs = |it: &Message| it.from() == from || (it.mine() && (from.is_empty() || me.as_deref() == Some(from)));
        if self.account.held(chat, &id).is_none_or(is_theirs) { id } else { format!("{id}-{from}") }
    }

    fn message(&mut self, chat: &str, m: &Map) {
        let (from, name, mine) = (word(m.get("from")), units::trim(&word(m.get("name"))).to_owned(), flag(m.get("mine")));
        let is_group = flag(m.get("group"));
        // What people call themselves now, as they say with each message.
        if !mine || is_group {
            self.meet(if is_group { &from } else { chat }, &name);
        }
        let at = whole(m.get("ts")).unwrap_or(self.now);
        let id = self.id_at(chat, at, &from);
        // It is here already. Another of the same time does not take its place: a message is changed by an edit alone.
        if self.account.held(chat, &id).is_some() {
            if is_group {
                self.is_said_a_group(chat);
            }
            return;
        }
        let mut line = m.clone();
        ["name", "mentions", "quote"].iter().for_each(|key| _ = line.remove(key));
        // It counts as unread however long it was on its way.
        line.set("late", true);
        line.set("ts", at);
        line.set("id", id);
        if let Some(quote) = m.get("quote").filter(|it| it.map().is_some()) {
            let at = whole(quote.get("ts")).map(|at| at.to_string()).unwrap_or_default();
            let second = format!("{at}-{}", word(quote.get("author")));
            let id = if self.account.held(chat, &second).is_some() { second } else { at };
            line.set("quote", with(quote.clone(), "id", id));
        }
        let entities = names(m.get("mentions"));
        entities.iter().filter_map(|it| it.get("user")?.str()).for_each(|who| self.ask_who(who));
        put(&mut line, "entities", Some(entities).filter(|it| !it.is_empty()));
        self.hear(line.into());
        self.ask_who(chat);
    }

    fn reaction_came(&mut self, chat: &str, target: &str, m: &Map) {
        let (from, emoji) = (word(m.get("from")), word(m.get("emoji")));
        // One is taken back by what it was: another may have been put there since.
        let had = self.account.held(chat, target).and_then(|it| it.is.get("reactions")?.get(&from)?.text().map(Into::into));
        if flag(m.get("remove")) && had != Some(emoji) {
            return;
        }
        let mut line = m.clone();
        line.set("target", target);
        self.hear(line.into());
    }

    // --- who they are

    /// Has the helper look up someone nothing here names. One after another: each may have the service asked.
    fn ask_who(&mut self, who: &str) {
        if !who.is_empty()
            && !self.is_named(who)
            && self.account.me_in("") != Some(who)
            && !self.is_group(who)
            && self.network.asked.insert(who.into())
        {
            self.network.to_ask.push_back(who.into());
            self.next_who();
        }
    }
    fn next_who(&mut self) {
        if self.network.is_asking || !self.account.is_ready() {
            return;
        }
        let Some(who) = self.network.to_ask.pop_front() else { return };
        self.network.is_asking = true;
        self.ask("who", json!({"aci": who}), |it, answer| {
            it.network.is_asking = false;
            if let Ok(Json::Map(said)) = answer {
                it.take_person(&said, None);
            }
            it.next_who();
        });
    }

    /// Someone's profile, for a card of them. The account's own is always as it is now.
    pub fn profile(&mut self, now: i64, who: &str) -> Result<i64, LinkedRefusal> {
        self.may_ask(now)?;
        let ticket = self.account.ticket();
        let is_me = self.account.me_in("") == Some(who);
        let kept = self.network.profiles.get(who).filter(|it| !is_me && now.saturating_sub(it.0) < PROFILE_FOR);
        if let Some((_, kept)) = kept {
            self.account.ended.push(LinkedEnd { people: vec![kept.clone()], ..LinkedEnd::of(ticket) });
            return Ok(ticket);
        }
        let who = who.to_owned();
        self.ask("who", json!({"aci": who.clone(), "profile": true}), move |it, answer| {
            it.end(ticket, answer, |it, said, end| {
                if let Json::Map(said) = &said {
                    it.take_person(said, None);
                }
                let about = |key: &str| units::trim(&word(said.get(key))).to_owned();
                let known = it.account.someone(&who);
                let name = Some(known.name.clone()).filter(|_| it.is_named(&who)).unwrap_or_default();
                if said.map().is_none() && name.is_empty() && known.phone.is_empty() {
                    return;
                }
                let person = LinkedPerson { name, status: about("about"), status_emoji: about("aboutEmoji"), ..known };
                it.network.profiles.insert(who, (it.now, person.clone()));
                end.people.push(person);
            });
        });
        self.settle();
        Ok(ticket)
    }

    // --- groups

    /// Changes a group, which everyone in it sees. Its end has the group as it is then, or none where the account is no
    /// longer in it.
    pub fn change_group(&mut self, now: i64, chat: &str, change: &LinkedGroupChange) -> Result<i64, LinkedRefusal> {
        self.may_ask(now)?;
        let who = |only_admins: bool| if only_admins { "admins" } else { "members" };
        let ids = |all: &[String]| Some(Json::List(all.iter().map(|it| it.as_str().into()).collect())).filter(|_| !all.is_empty());
        let mut line = Map::default();
        put(&mut line, "title", change.title.clone());
        put(&mut line, "description", change.description.clone());
        put(&mut line, "avatar", change.picture.clone());
        put(&mut line, "timer", change.timer);
        for (key, all) in [("add", &change.add), ("remove", &change.remove), ("admin", &change.admin), ("unadmin", &change.unadmin)] {
            put(&mut line, key, ids(all));
        }
        put(&mut line, "announcements_only", change.admins_write);
        put(&mut line, "edit_info", change.admins_edit.map(who));
        put(&mut line, "add_members", change.admins_add.map(who));
        put(&mut line, "leave", Some(true).filter(|_| change.leave));
        if line.0.is_empty() {
            return self.group_details(now, chat);
        }
        let (ticket, chat, leaves) = (self.account.ticket(), chat.to_owned(), change.leave);
        self.ask("group_update", json!({"to": chat.clone(), "change": line}), move |it, answer| {
            it.end(ticket, answer, |it, said, end| {
                if leaves || said.is_null() || flag(said.get("left")) {
                    it.hear(json!({"ev": "gone", "chat": chat}));
                } else {
                    it.group_is(said, end);
                }
            });
        });
        self.settle();
        Ok(ticket)
    }
}

/// Those a message's words name, as [`Message::words`] has them.
pub fn names(raw: Option<&Json>) -> Vec<Json> {
    let one = |it: &Json| {
        let (start, length) = (whole(it.get("start"))?, whole(it.get("length"))?);
        let who = Some(word(it.get("aci"))).filter(|it| !it.is_empty())?;
        Some((start, json!({"start": start, "length": length, "user": who, "named": true})))
    };
    let mut all: Vec<_> = raw.and_then(Json::list).unwrap_or_default().iter().filter_map(one).collect();
    all.sort_by_key(|it| it.0);
    all.into_iter().map(|it| it.1).collect()
}
