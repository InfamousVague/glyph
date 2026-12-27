//! Matrix. The server keeps every message, so a room is read a page at a time, and counts itself what is unread. A room
//! names what is in it by the ids of its events: a reaction has one too, and is taken back by it.
use super::*;
use crate::linked::whole;
use std::collections::HashMap;
use std::net::IpAddr;

/// How many messages a page has.
const PAGE: i64 = 30;
/// How many pages of what is here already are gone through to what is not: more than are kept of a room.
const MOST_PAGES: u32 = 10;
/// What the helper's refusal begins with where a server's own records send to an address anyone could read.
const PLAIN: &str = "insecure server ";

#[derive(Default)]
pub struct Matrix {
    /// Whether the person's recovery key has signed this device.
    pub verified: bool,
    /// The server a sign-in was about to go to without encryption, and did not: the person is asked first, and signs in
    /// again with `plain` where they go on.
    pub plain_server: Option<String>,
    rooms: HashMap<String, Room>,
    /// Where the messages before those that were brought begin. Empty once there are none.
    ends: HashMap<String, String>,
    /// The helper is signed in and has yet to reach the server: what it says of the rooms is not all of them.
    is_resuming: bool,
}

/// What is known of a room beside what the account holds.
#[derive(Default)]
struct Room {
    /// Everyone in it but the account itself.
    members: Vec<String>,
    /// Whom it is with, where it is a direct chat.
    with: Option<String>,
    is_direct: bool,
    /// The id of its newest message.
    last: Option<String>,
}

impl Network for Matrix {
    const SIGN_OUT: &'static str = "logout";

    fn limit(op: &str) -> i64 {
        SECOND
            * match op {
                "download" | "send_media" | "verify_recovery_key" => 190,
                "login_password" | "login_token" | "sso_url" | "send" | "react" | "redact" | "read" | "messages" | "join" | "leave" | "logout" => 75,
                _ => 30,
            }
    }
    fn begin(it: &mut Helper<Self>) {
        it.ask("status", json!({}), |it, answer| match answer {
            Ok(said) if flag(said.get("logged_in")) || flag(said.get("resuming")) => it.is_in(&said),
            none => it.nobody_is_in(&none),
        });
    }
    fn heard(it: &mut Helper<Self>, m: &Map) {
        let room = word(m.get("room"));
        match word(m.get("ev")).as_str() {
            "synced" => {
                it.network.is_resuming = false;
                it.hear(json!({"ev": "connected"}));
            }
            "room" => {
                let line = it.room(m);
                it.hear(line);
            }
            "connected" => it.up = Some(true),
            "disconnected" => it.up = Some(false),
            "room_gone" => it.gone(&room),
            "message" => it.message(&room, m),
            "reaction" => it.reaction(&room, m),
            "redacted" => it.redacted(&room, &word(m.get("target"))),
            "logged_out" => {
                it.let_go();
                it.not_in(LinkedTrouble::Removed, &word(m.get("error")));
            }
            // No screen tells a message that was read from one that was sent, so a receipt says nothing.
            _ => {}
        }
    }
    fn asked(it: &mut Helper<Self>, ask: Ask) {
        let Ask { ticket, op, args } = ask;
        let of = |key: &str| args.get(key).cloned().unwrap_or(Json::Null);
        let room = word(args.get("to").or(args.get("chat")));
        match op {
            "chats" => it.list(ticket),
            "history" if it.is_invited(&room) => it.account.refused(ticket, LinkedRefusal::Unfit, ""),
            "history" => it.page(ticket, room, args.get("before").is_some(), MOST_PAGES),
            "send" => it.once_in(ticket, &room, move |it, room| {
                let mut line = json!({"room": room, "text": args.get("text").cloned()}).into_map();
                let thread = Some(word(args.get("thread"))).filter(|it| !it.is_empty());
                // An app that shows no threads has one said in a thread hang from the newest there.
                let is_there = |it: &&Message| it.is_named() && it.is.get("thread").and_then(Json::str) == thread.as_deref();
                let all = it.account.messages_of(room);
                let newest = all.iter().rev().find(is_there).filter(|_| thread.is_some()).map(|it| it.id.as_str().into());
                put(&mut line, "reply_to", args.get("quote").and_then(|it| it.get("id")).cloned().or(newest));
                put(&mut line, "thread", thread);
                it.pass(ticket, "send", line.into());
            }),
            "send_media" => it.once_in(ticket, &room, move |it, room| {
                let mut line = with(args.into(), "room", room).into_map();
                ["to", "thread"].iter().for_each(|key| _ = line.remove(key));
                it.ask("send_media", line.into(), move |it, answer| {
                    let sent = |said: Json| {
                        let media = said.get("media").and_then(|it| media(it, false)).unwrap_or(Json::Null);
                        let pointer = media.get("pointer").cloned();
                        with(with(said, "media", media), "pointer", pointer)
                    };
                    it.answer(ticket, answer.map(sent));
                });
            }),
            "react" if flag(args.get("remove")) => match it.given(&room, &word(args.get("target")), &word(args.get("emoji"))) {
                Some(event) => it.pass(ticket, "redact", json!({"room": room, "event": event})),
                None => it.answer(ticket, Ok(Json::Null)),
            },
            "react" => it.ask("react", json!({"room": room, "event": of("target"), "emoji": of("emoji")}), move |it, answer| {
                it.answer(ticket, answer.map(|said| json!({"key": said.get("id").cloned()})));
            }),
            "delete" => it.pass(ticket, "redact", json!({"room": room, "event": of("target")})),
            "read" => {
                let mut line = json!({"room": room.as_str()}).into_map();
                let last = || it.network.rooms.get(&room)?.last.clone();
                put(&mut line, "event", args.get("upto").and_then(Json::str).map(Into::into).or_else(last));
                it.pass(ticket, "read", line.into());
            }
            "download" => match args.get("pointer").and_then(pointer) {
                Some(pointer) => it.pass(ticket, "download", with(pointer, "path", of("path"))),
                None => it.account.refused(ticket, LinkedRefusal::Unknown, ""),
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

impl Helper<Matrix> {
    /// Takes in what was kept before the core had it, in place of what is held: rooms and messages as the helper said
    /// them. False where it is no such text at all.
    pub fn read_old(&mut self, now: i64, text: &str) -> bool {
        let Some(all) = Json::read(text).filter(|it| Account::has_history(it, "rooms")) else { return false };
        self.now = now;
        self.account.forget();
        self.network.forget();
        self.account.is_of(&word(all.get("me")));
        let pairs = |key: &str| all.get(key).and_then(Json::map).map(|it| it.0.as_slice()).unwrap_or_default();
        for room in pairs("rooms").iter().filter_map(|it| it.1.map()) {
            let line = self.room(room);
            self.hear(line);
        }
        for (room, messages) in pairs("messages") {
            let one = |m: &Map| {
                let mut line = self.line(room, m).into_map();
                let given = m.get("reactions").and_then(Json::map).map(|it| it.0.as_slice()).unwrap_or_default();
                let given = given.iter().map(|(key, it)| with(it.clone(), "key", key.as_str()));
                line.set("reactions", given.collect::<Vec<_>>());
                put(&mut line, "edited", m.get("edited").cloned());
                put(&mut line, "state", m.get("state").and_then(Json::str).map(|it| if it == "sending" { "failed" } else { it }));
                Json::Map(line)
            };
            let lines: Vec<Json> = messages.list().unwrap_or_default().iter().filter_map(Json::map).map(one).collect();
            self.hear(json!({"ev": "page", "chat": room.as_str(), "messages": lines}));
        }
        self.network.ends = pairs("end").iter().map(|(room, end)| (room.clone(), word(Some(end)))).collect();
        true
    }

    // --- signing in

    /// The helper says who is signed in.
    fn is_in(&mut self, said: &Json) {
        let words = |key: &str| units::trim(&word(said.get(key))).to_owned();
        let (me, name) = (words("user_id"), words("name"));
        self.network.verified = flag(said.get("verified"));
        self.network.is_resuming = flag(said.get("resuming")) && !flag(said.get("logged_in"));
        let title = if name.is_empty() { me.clone() } else { format!("{name} ({me})") };
        self.signed_in(json!({"ev": "linked", "me": me.clone(), "name": title}), said);
        self.hear(json!({"ev": "name", "id": me, "name": name}));
    }

    /// Signs in with a password. `server` is a server's name or address, or a user id; empty is matrix.org. `plain`: the
    /// person was asked, and goes on without encryption.
    pub fn sign_in(&mut self, now: i64, server: &str, user: &str, password: &str, plain: bool) {
        let args = json!({"user": units::trim(user), "password": password});
        self.sign_in_by(now, server, plain, "login_password", args, |it, answer| match answer {
            Ok(said) => it.is_in(&said),
            Err(why) => it.refused(why),
        });
    }
    /// Signs in with the browser: what it is to open comes as [`LinkedSigning::link`], and it comes back to `redirect`, an
    /// address of this device's own that nobody else knows, with what [`Helper::came_back`] takes.
    pub fn sign_in_by_browser(&mut self, now: i64, server: &str, redirect: &str, plain: bool) {
        self.sign_in_by(now, server, plain, "sso_url", json!({"redirect": redirect}), |it, answer| {
            let link = answer.map(|said| Some(word(said.get("url"))).filter(|it| it.starts_with("https://") || it.starts_with("http://")));
            match (link, &mut it.signing) {
                (Ok(Some(link)), Some(signing)) => signing.link = link,
                (Ok(Some(_)), None) => {}
                (Ok(None), _) => it.not_in(LinkedTrouble::Refused, ""),
                (Err(why), _) => it.refused(why),
            }
        });
    }
    /// The browser came back with a token.
    pub fn came_back(&mut self, now: i64, token: &str) {
        self.now = now;
        if self.signing.as_ref().is_none_or(|it| it.link.is_empty()) {
            return;
        }
        self.ask("login_token", json!({"token": token}), |it, answer| match answer {
            Ok(said) => it.is_in(&said),
            Err(why) => it.refused(why),
        });
        self.settle();
    }
    /// The browser is waited for no longer.
    pub fn stop_signing_in(&mut self) {
        self.signing = None;
        self.account.news.list = true;
    }

    fn sign_in_by(&mut self, now: i64, server: &str, plain: bool, op: &'static str, args: Json, then: fn(&mut Self, Result<Json, Failure>)) {
        self.now = now;
        let server = units::trim(server);
        self.network.plain_server = Some(server.to_owned()).filter(|_| !plain && is_plain(server));
        if self.network.plain_server.is_some() {
            (self.trouble, self.account.trouble, self.signing) = (None, None, None);
            return self.stands(LinkedStanding::SignedOut);
        }
        let mut args = Zeroizing::new(with(args, "homeserver", server));
        if plain {
            *args = with(std::mem::replace(&mut *args, Json::Null), "insecure", true);
        }
        self.begin_signing(move |it| it.ask(op, std::mem::replace(&mut *args, Json::Null), then));
        self.settle();
    }
    fn refused(&mut self, why: Failure) {
        let words = why.refusal().1;
        match words.strip_prefix(PLAIN) {
            Some(server) => {
                self.network.plain_server = Some(units::trim(server).into());
                self.signing = None;
                self.stands(LinkedStanding::SignedOut);
            }
            None => self.not_in(LinkedTrouble::Refused, &words),
        }
    }

    /// Has the person's recovery key sign this device, so that others trust it and older messages can be read. Those that
    /// could not be are brought again.
    pub fn unlock(&mut self, now: i64, key: &str) -> Result<i64, LinkedRefusal> {
        self.may_ask(now)?;
        let ticket = self.account.ticket();
        self.ask("verify_recovery_key", json!({"key": units::trim(key)}), move |it, answer| {
            it.end(ticket, answer, |it, said, _| {
                it.network.verified = flag(said.get("verified"));
                for room in it.account.chat_ids() {
                    if it.account.messages_of(&room).iter().any(|it| flag(it.is.get("locked"))) {
                        it.account.load(&room, false);
                    }
                }
            });
        });
        self.settle();
        Ok(ticket)
    }

    // --- rooms

    /// Asks for the rooms as they are now. Those that are no longer there go with their messages.
    fn list(&mut self, ticket: i64) {
        if self.network.is_resuming {
            return self.answer(ticket, Ok(Json::Null));
        }
        self.ask("rooms", json!({}), move |it, answer| {
            let answer = answer.map(|said| {
                let Json::List(all) = said else { return Json::Null };
                it.network.rooms.clear();
                let lines: Vec<Json> = all.iter().filter_map(Json::map).map(|room| it.room(room)).collect();
                for room in it.account.chat_ids() {
                    if !it.network.rooms.contains_key(&room) {
                        it.gone(&room);
                    }
                }
                lines.into()
            });
            it.answer(ticket, answer);
        });
    }
    fn gone(&mut self, room: &str) {
        self.network.rooms.remove(room);
        self.network.ends.remove(room);
        self.hear(json!({"ev": "gone", "chat": room}));
    }

    /// A room as the account has a chat.
    fn room(&mut self, m: &Map) -> Json {
        let id = word(m.get("id"));
        let last = m.get("last").and_then(Json::map).cloned().unwrap_or_default();
        let members: Vec<String> = m.get("members").and_then(Json::list).unwrap_or_default().iter().filter_map(|it| Some(it.str()?.into())).collect();
        let (is_direct, is_invite) = (flag(m.get("is_direct")), flag(m.get("invite")));
        let with = m.get("with").and_then(Json::str).map(Into::into).or_else(|| members.first().cloned()).filter(|_| is_direct);
        let mut line = json!({"ev": "chat", "id": id.clone(), "group": !is_direct, "invite": is_invite, "last": whole(m.get("ts"))}).into_map();
        for key in ["title", "avatar"] {
            line.set(key, word(m.get(key)));
        }
        line.set("unread", whole(m.get("unread")).filter(|_| !is_invite).unwrap_or(0));
        // One that others are in too is with nobody alone.
        let alone = with.as_ref().filter(|_| members.len() <= 1).map(|it: &String| Json::List(vec![json!({"id": it.as_str()})]));
        put(&mut line, "members", alone);
        let kind = match () {
            () if flag(last.get("undecryptable")) => Some(MediaKind::Locked),
            () if flag(last.get("media")) && units::trim(&word(last.get("text"))).is_empty() => Some(MediaKind::File),
            () => None,
        };
        put(&mut line, "snippet_kind", kind.map(|it| format!("{it:?}")));
        put(&mut line, "snippet", last.get("text").filter(|_| kind.is_none() && !is_invite).cloned());
        line.set("snippet_mine", flag(last.get("mine")));
        let last = last.get("id").and_then(Json::str).map(Into::into);
        self.network.rooms.insert(id, Room { members, with, is_direct, last });
        line.into()
    }

    fn is_invited(&self, room: &str) -> bool {
        self.account.chat(room).is_some_and(|it| flag(it.get("invite")))
    }
    /// Does `then` in a room, once the account is in it: writing in one it was invited to accepts that.
    fn once_in(&mut self, ticket: i64, room: &str, then: impl FnOnce(&mut Self, &str) + Send + 'static) {
        if !self.is_invited(room) {
            return then(self, room);
        }
        let room = room.to_owned();
        self.join(room.clone(), move |it, answer| match answer {
            Ok(_) => then(it, &room),
            Err(_) => it.answer(ticket, answer),
        });
    }
    fn join(&mut self, room: String, then: impl FnOnce(&mut Self, Result<Json, Failure>) + Send + 'static) {
        self.ask("join", json!({"room": room.as_str()}), move |it, answer| {
            if answer.is_ok() {
                it.hear(json!({"ev": "chat", "id": room.as_str(), "invite": false}));
                it.account.load(&room, false);
            }
            then(it, answer);
        });
    }
    /// Accepts an invitation.
    pub fn accept(&mut self, now: i64, room: &str) -> Result<i64, LinkedRefusal> {
        self.may_ask(now)?;
        let ticket = self.account.ticket();
        self.join(room.into(), move |it, answer| it.end(ticket, answer, |_, _, _| {}));
        self.settle();
        Ok(ticket)
    }

    // --- people

    /// The room with someone alone. None in it where there is one that can't be written in as such.
    fn room_with(&self, who: &str) -> Option<Option<String>> {
        let is_it = |it: &(&String, &Room)| it.1.is_direct && it.1.with.as_deref() == Some(who);
        let all: Vec<_> = self.network.rooms.iter().filter(is_it).collect();
        let fits = |it: &(&String, &Room)| it.1.members.len() <= 1 && !self.is_invited(it.0);
        (!all.is_empty()).then(|| all.iter().filter(|_| all.iter().all(fits)).map(|it| it.0.clone()).min())
    }
    /// Looks up people by a name or a whole id. Those there is a chat with already are not among them.
    pub fn look_up(&mut self, now: i64, query: &str) -> Result<i64, LinkedRefusal> {
        self.now = now;
        if !(2..=100).contains(&units::length(units::trim(query))) {
            return Err(LinkedRefusal::Unfit);
        }
        self.search(json!({"query": units::trim(query)}), |it, who| who.id.starts_with('@') && it.room_with(&who.id).is_none())
    }
    /// Opens the chat with someone, called `name`, and makes it where there is none.
    pub fn open_chat(&mut self, now: i64, who: &str, name: &str) -> Result<i64, LinkedRefusal> {
        self.may_ask(now)?;
        if !who.starts_with('@') || self.account.me_in("") == Some(who) {
            return Err(LinkedRefusal::Unfit);
        }
        if let Some(room) = self.room_with(who) {
            return room.map(|it| self.opened(&it)).ok_or(LinkedRefusal::Unfit);
        }
        let (ticket, who, name) = (self.account.ticket(), who.to_owned(), name.to_owned());
        self.ask("direct", json!({"user": who.as_str()}), move |it, answer| {
            it.end(ticket, answer, |it, said, end| {
                let room = word(said.get("id"));
                if !room.starts_with('!') {
                    end.refusal = Some(LinkedRefusal::Unknown);
                    return;
                }
                if it.account.chat(&room).is_none() {
                    let line = it.room(json!({"id": room.as_str(), "title": name, "with": who, "is_direct": true}).map().unwrap_or(&Map::default()));
                    it.hear(line);
                }
                end.chat = Some(room);
            });
        });
        self.settle();
        Ok(ticket)
    }

    /// A room with everyone in it. All that can be done with it here is to leave it.
    pub fn group_details(&mut self, chat: &str) -> Result<i64, LinkedRefusal> {
        let room = self.network.rooms.get(chat).filter(|it| !it.is_direct).ok_or(LinkedRefusal::ChatGone)?;
        let me = self.account.me_in("").unwrap_or_default();
        // The app has a word for the person themself.
        let person = |who: &str| {
            let name = Some(self.account.someone(who).name).filter(|_| who != me);
            LinkedPerson { name: name.map(|it| if it.is_empty() { called(who).into() } else { it }).unwrap_or_default(), ..LinkedPerson::of(who) }
        };
        let mut group = LinkedGroup::read(self.account.chat(chat).unwrap_or(&Map::default()));
        group.people = [me].into_iter().filter(|it| !it.is_empty()).chain(room.members.iter().map(String::as_str)).map(person).collect();
        (group.me, group.changes) = (me.into(), LinkedChanges::Leaving);
        let ticket = self.account.ticket();
        self.account.ended.push(LinkedEnd { group: Some(group), ..LinkedEnd::of(ticket) });
        Ok(ticket)
    }
    pub fn leave(&mut self, now: i64, room: &str) -> Result<i64, LinkedRefusal> {
        self.may_ask(now)?;
        let (ticket, room) = (self.account.ticket(), room.to_owned());
        self.ask("leave", json!({"room": room.as_str()}), move |it, answer| it.end(ticket, answer, |it, _, _| it.gone(&room)));
        self.settle();
        Ok(ticket)
    }

    // --- messages

    fn message(&mut self, room: &str, m: &Map) {
        if m.get("replaces").and_then(Json::str).is_some() {
            return self.edited(room, m);
        }
        // What people call themselves now, as they say with each message.
        self.hear(json!({"ev": "name", "id": word(m.get("from")), "name": word(m.get("name"))}));
        let line = self.line(room, m);
        self.hear(line);
    }
    /// An edit, which is only its own writer's to make. One that can't be read says nothing.
    fn edited(&mut self, room: &str, m: &Map) {
        let target = word(m.get("replaces"));
        let is_own = self.account.held(room, &target).is_some_and(|it| it.from() == word(m.get("from")));
        if is_own && !flag(m.get("undecryptable")) {
            self.hear(json!({"ev": "edited", "chat": room, "target": target, "text": m.get("text").cloned()}));
        }
    }

    /// A message as the account has it.
    fn line(&mut self, room: &str, m: &Map) -> Json {
        let (id, from, name) = (word(m.get("id")), word(m.get("from")), units::trim(&word(m.get("name"))).to_owned());
        let had = self.account.held(room, &id).map(|it| (flag(it.is.get("locked")), word(it.is.get("thread"))));
        let of = |key: &str| m.get(key).cloned().unwrap_or(Json::Null);
        let name = if name.is_empty() { called(&from).into() } else { name };
        let mut line = json!({
            "ev": "message", "chat": room, "id": id, "from": from, "name": name, "mine": of("mine"), "ts": of("ts"), "text": of("text"),
            "group": true,
        })
        .into_map();
        let is_sticker = m.get("kind").and_then(Json::str) == Some("m.sticker");
        let media = m.get("media").and_then(Json::list).unwrap_or_default().iter().filter_map(|it| media(it, is_sticker));
        line.set("media", media.collect::<Vec<_>>());
        put(&mut line, "quote", m.get("reply_to").and_then(Json::str).map(|id| json!({"id": id})));
        // A reply that is in no thread says so, or it would be in that of the message it quotes.
        let thread = m.get("thread").and_then(Json::str).map(Into::into).or(had.as_ref().map(|it| it.1.clone()));
        line.set("thread", thread.unwrap_or_default());
        // Once it can be read, its words take the place of what stood there.
        line.set("locked", flag(m.get("undecryptable")) && had.as_ref().is_none_or(|it| it.0));
        if had.is_some_and(|it| it.0) {
            line.set("entities", Json::List(Vec::new()));
        }
        line.into()
    }

    fn reaction(&mut self, room: &str, m: &Map) {
        let of = |key: &str| m.get(key).cloned().unwrap_or(Json::Null);
        self.hear(json!({"ev": "reaction", "chat": room, "target": of("target"), "from": of("from"), "emoji": of("emoji"), "key": of("id")}));
    }
    /// The event by which the account gave a reaction.
    fn given(&mut self, room: &str, target: &str, emoji: &str) -> Option<String> {
        let me = self.account.me_in("")?.to_owned();
        let all = self.account.held(room, target)?.is.get("reactions")?.list()?;
        let same = |it: &&Json| word(it.get("from")) == me && crate::linked::bare(&word(it.get("emoji"))) == crate::linked::bare(emoji);
        all.iter().find(same)?.get_str("key").map(Into::into)
    }
    /// An event was taken away: a reaction, or else a message.
    fn redacted(&mut self, room: &str, target: &str) {
        let all = self.account.messages_of(room);
        let had = all.iter().find_map(|it| {
            let given = it.is.get("reactions")?.list()?.iter().find(|it| it.get_str("key") == Some(target))?;
            Some((it.id.clone(), word(given.get("from")), word(given.get("emoji"))))
        });
        self.hear(match had {
            Some((id, from, emoji)) => json!({"ev": "reaction", "chat": room, "target": id, "from": from, "emoji": emoji, "remove": true}),
            None => json!({"ev": "deleted", "chat": room, "target": target}),
        });
    }

    /// Brings a room's newest messages, or those before the ones that are here: page after page, until one has something
    /// that is not.
    fn page(&mut self, ticket: i64, room: String, older: bool, pages: u32) {
        let from = self.network.ends.get(&room).filter(|_| older).cloned();
        if from.as_deref() == Some("") {
            return self.answer(ticket, Ok(json!({"messages": Json::List(Vec::new())})));
        }
        let mut args = json!({"room": room.as_str(), "limit": PAGE}).into_map();
        put(&mut args, "from", from);
        self.ask("messages", args.into(), move |it, answer| {
            let Ok(said) = answer else { return it.answer(ticket, answer) };
            // The newest comes first.
            let rows = said.get("messages").and_then(Json::list).unwrap_or_default().iter().rev().filter_map(Json::map);
            let (edits, own): (Vec<&Map>, Vec<&Map>) = rows.partition(|m| m.get("replaces").and_then(Json::str).is_some());
            let end = word(said.get("end"));
            let is_news = own.iter().any(|m| it.account.held(&room, &word(m.get("id"))).is_none());
            if older || !it.network.ends.contains_key(&room) {
                it.network.ends.insert(room.clone(), end.clone());
            }
            let goes_on = older && !is_news && !end.is_empty() && pages > 0;
            let lines: Vec<Json> = own.iter().map(|m| it.line(&room, m)).collect();
            if goes_on {
                it.hear(json!({"ev": "page", "chat": room.as_str(), "messages": lines}));
            } else {
                it.answer(ticket, Ok(json!({"messages": lines, "more": !end.is_empty()})));
            }
            edits.iter().for_each(|m| it.edited(&room, m));
            let given = said.get("reactions").and_then(Json::list).unwrap_or_default().iter().filter_map(Json::map);
            given.for_each(|m| it.reaction(&room, m));
            if goes_on {
                it.page(ticket, room, older, pages - 1);
            }
        });
    }
}

/// What a file is brought down by: its address, and its key where it is encrypted.
fn pointer(it: &Json) -> Option<Json> {
    let mxc = it.get_str("mxc").filter(|it| !it.is_empty())?;
    Some(json!({"mxc": mxc, "file": it.get("file").cloned().unwrap_or(Json::Null)}))
}
fn media(it: &Json, is_sticker: bool) -> Option<Json> {
    let mut one = it.map()?.clone();
    ["mxc", "file", "duration"].iter().for_each(|key| _ = one.remove(key));
    one.set("pointer", pointer(it).unwrap_or(Json::Null));
    one.set("seconds", whole(it.get("duration")).unwrap_or(0) / SECOND);
    put(&mut one, "sticker", Some(true).filter(|_| is_sticker));
    Some(one.into())
}

/// What someone without a name is called: the name in their id, `@name:server`.
fn called(who: &str) -> &str {
    who.strip_prefix('@').and_then(|it| it.split_once(':')).map_or(who, |it| it.0)
}

/// Whether a server as it was typed is one that anyone on the way there could read: `http://` to somewhere that is neither
/// this device nor its own network.
pub fn is_plain(server: &str) -> bool {
    let server = units::trim(server).to_ascii_lowercase();
    let Some(rest) = server.strip_prefix("http://") else { return false };
    let place = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let place = place.rsplit('@').next().unwrap_or_default();
    let host = match place.strip_prefix('[') {
        Some(it) => it.split(']').next().unwrap_or_default(),
        None => place.split(':').next().unwrap_or_default(),
    };
    if host.is_empty() || host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local") {
        return false;
    }
    match host.parse() {
        Ok(IpAddr::V4(it)) => !(it.is_loopback() || it.is_link_local() || it.is_private()),
        Ok(IpAddr::V6(it)) => !(it.is_loopback() || it.is_unicast_link_local() || it.is_unique_local()),
        Err(_) => true,
    }
}
