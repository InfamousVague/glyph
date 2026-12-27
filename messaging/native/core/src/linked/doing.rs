//! What the person does in a chat of a linked account. Each thing is asked of the helper, and shows here at once where
//! that can be: a message as one on its way, a chat as read.
use super::account::{Account, Then, Waiting};
use super::chat::{Chat, in_thread};
use super::heard::found_message;
use super::message::{Message, mime_of, quote_of, root};
use super::shown::*;
use super::{flag, put, whole, word};
use crate::json;
use crate::json::{Json, Map};
use crate::text::units;
use std::collections::BTreeMap;

/// With this many messages held, a chat has enough to be opened with.
const ENOUGH: usize = 20;
/// How many chats and threads are told as read at once.
const AT_ONCE: usize = 4;

/// A file being sent, with what goes with it.
pub(super) struct Sending {
    file: LinkedFile,
    text: String,
    options: Map,
    quote: Option<Json>,
    is_sticker: bool,
}

type Went<T> = Result<T, LinkedRefusal>;

impl Account {
    /// Whether the person may write in a chat, and answer the message `target` in it.
    pub fn may_write(&self, chat: &str, target: Option<&str>) -> Went<()> {
        let it = self.chats.get(chat);
        if !self.is_ready() {
            return Err(LinkedRefusal::Away);
        }
        if !self.takes(chat) {
            return Err(LinkedRefusal::ChatGone);
        }
        let is_gone = |id: &str| !super::start::known(id) || it.is_some_and(|it| it.deleted.contains(id));
        if target.is_some_and(is_gone) { Err(LinkedRefusal::MessageGone) } else { Ok(()) }
    }

    /// Whether a chat takes messages from the account while that is connected.
    pub fn takes(&self, chat: &str) -> bool {
        !self.is_lost(chat) && (!self.service.has_workspaces() || self.is_open(chat))
    }

    /// Whether a chat of a workspace, or a direct message on Discord, takes messages from the account.
    fn is_open(&self, chat: &str) -> bool {
        let team = self.team_of(chat);
        let says_no = |it: &Chat| it.denies("can_send") || it.denies("member") || it.flag("archived");
        let is_connected = self.workspaces.is_empty() || self.workspace(team.as_deref()).is_some_and(|it| it.connected);
        !self.is_off(chat)
            && (team.is_none() || is_connected)
            && !self.chats.get(chat).is_some_and(says_no)
            && self.channel_of(chat).is_none_or(|it| it.member && it.can_send && !it.archived)
    }

    /// The message an answer to `id` is sent to: on Slack, the one its thread hangs from.
    pub fn answers(&self, chat: &str, id: &str) -> String {
        let held = self.chats.get(chat).filter(|_| self.service == LinkedService::Slack);
        let held = held.and_then(|it| it.all().iter().find(|it| it.id == id));
        held.and_then(|it| it.root()).unwrap_or(id).into()
    }

    /// What is sent along of the message that is answered. Slack, Discord, Matrix and Telegram know it by its id alone, and
    /// on Matrix it is always shown as it reads now.
    fn quote(&mut self, chat: &str, target: &str) -> Went<Json> {
        self.opened(chat);
        self.may_write(chat, Some(target))?;
        let root = self.answers(chat, target);
        self.may_write(chat, Some(&root))?;
        // Matrix relates events by ID even when the original is outside this page of history.
        if self.service == LinkedService::Matrix {
            return Ok(json!({"id": root}));
        }
        let me = self.me_in(chat).map(str::to_owned);
        match self.chats.get(chat).and_then(|it| it.all().iter().find(|it| it.id == root)) {
            Some(it) => Ok(quote_of(it, me.as_deref())),
            None if self.service.has_workspaces() || self.service == LinkedService::Telegram => Ok(json!({"id": root})),
            None => Err(LinkedRefusal::MessageGone),
        }
    }

    fn options(&self, words: &LinkedWords) -> Map {
        let is = |it: bool| Some(true).filter(|_| it);
        let mut it = Map::default();
        put(&mut it, "paged", is(self.service == LinkedService::Slack));
        put(&mut it, "entities", Some(entities(&words.mentions)).filter(|_| !words.mentions.is_empty()));
        put(&mut it, "notify_author", is(words.notify && self.service == LinkedService::Discord));
        put(&mut it, "broadcast", is(words.broadcast));
        put(&mut it, "thread", Some(words.thread.clone().unwrap_or_default()).filter(|_| self.service == LinkedService::Matrix));
        it
    }

    /// Sends words. They show at once as on their way, and then take the service's id and time, or are marked as failed: at
    /// once where the helper ended and is not back yet.
    pub fn send(&mut self, now: i64, chat: &str, words: &LinkedWords) -> Went<i64> {
        self.opened(chat);
        let is_away = self.standing == LinkedStanding::Away;
        if !is_away {
            self.may_write(chat, words.target.as_deref())?;
        }
        let supported = super::workspace_rules::linked_composition(self.knows_mentions, !words.mentions.is_empty(), words.notify, words.broadcast);
        let may_broadcast =
            super::workspace_rules::linked_can_broadcast(self.service.has_threads(), words.target.as_deref(), self.channel_of(chat).is_some());
        let may_thread = words.thread.is_none() || self.service == LinkedService::Matrix;
        if !supported || (words.broadcast && !may_broadcast) || !may_thread {
            return Err(LinkedRefusal::Unknown);
        }
        let quote = words.target.as_deref().filter(|_| !is_away).map(|target| self.quote(chat, target)).transpose()?;
        let text = units::trim(&words.text).to_owned();
        if text.is_empty() {
            return Err(LinkedRefusal::Unfit);
        }
        let options = self.options(words);
        let id = format!("local-{now}-{}", self.places + 1);
        let mut is = options.clone();
        is.set("local_id", id.clone());
        is.set("state", if is_away { "failed" } else { "sending" });
        let place = self.add_mine(chat, Message { id, at: now, is, place: 0, changed: true }, &text, quote.clone());
        if is_away {
            return Err(LinkedRefusal::Away);
        }
        let mut args = Map(vec![("to".into(), chat.into()), ("text".into(), text.into())]);
        put(&mut args, "quote", quote);
        args.0.extend(options.0);
        Ok(self.ask("send", args.into(), chat, Then::Sent(place)))
    }

    /// Puts a message of the account's own in its chat. Gives its place.
    fn add_mine(&mut self, chat: &str, mut it: Message, text: &str, quote: Option<Json>) -> i64 {
        it.is.set("from", self.me_in(chat).unwrap_or_default());
        it.is.set("mine", true);
        it.is.set("text", text);
        if it.is.get("media").is_none() {
            it.is.set("media", Json::List(Vec::new()));
        }
        put(&mut it.is, "quote", quote);
        self.places += 1;
        it.place = self.places;
        let (place, at, is_reply) = (it.place, it.at, in_thread(self.service, &it));
        let chats = self.made(chat);
        chats.place(it);
        if !is_reply {
            chats.set("last", at);
        }
        self.settle(chat);
        place
    }

    /// Sends a file, with the words that go with it. It shows once it has gone.
    pub fn send_file(&mut self, chat: &str, file: LinkedFile, words: &LinkedWords, is_sticker: bool) -> Went<i64> {
        self.opened(chat);
        self.may_write(chat, None)?;
        let supported = super::workspace_rules::linked_composition(self.knows_mentions, !words.mentions.is_empty(), words.notify, false);
        let is_answer = words.target.is_some() || words.thread.is_some();
        if !supported || (is_answer && !self.service.has_workspaces()) {
            return Err(LinkedRefusal::Unknown);
        }
        let quote = words.target.as_deref().map(|target| self.quote(chat, target)).transpose()?;
        let options = self.options(words);
        // A helper's mention spans refer to the original caption. Only Telegram trims
        // nonempty captions. Keep treating a blank sticker label as absent.
        let trimmed = units::trim(&words.text);
        let text = if self.service == LinkedService::Telegram || (is_sticker && trimmed.is_empty()) { trimmed } else { &words.text };
        let mut args = options.clone();
        for (key, one) in [("to", chat), ("path", &file.path), ("mime", mime_of(self.service, &file)), ("name", &file.name), ("text", text)] {
            args.set(key, one);
        }
        put(&mut args, "quote", quote.clone());
        // Only TDLib needs separate flags. Other helpers use the media type.
        let tells = self.service == LinkedService::Telegram;
        put(&mut args, "voice", Some(true).filter(|_| tells && file.voice));
        put(&mut args, "sticker", Some(true).filter(|_| tells && is_sticker));
        let sending = Sending { file, text: text.into(), options, quote, is_sticker };
        Ok(self.ask("send_media", args.into(), chat, Then::File(Box::new(sending))))
    }

    pub fn react(&mut self, chat: &str, id: &str, emoji: &str, takes: bool) -> Went<i64> {
        self.may_ask()?;
        let who = self.me_in(chat).unwrap_or_default();
        let event = json!({"chat": chat, "target": id, "from": who, "emoji": emoji, "remove": takes});
        Ok(self.ask("react", json!({"to": chat, "target": id, "emoji": emoji, "remove": takes}), chat, Then::Reacted(event)))
    }

    /// Changes the words of a message of the account's own.
    pub fn reword(&mut self, chat: &str, id: &str, text: &str, mentions: &[LinkedMention]) -> Went<i64> {
        self.may_ask()?;
        if !self.service.has_workspaces() {
            return Err(LinkedRefusal::Unknown);
        }
        self.may_write(chat, Some(id))?;
        let mut args = Map(vec![("to".into(), chat.into()), ("target".into(), id.into()), ("text".into(), text.into())]);
        put(&mut args, "entities", Some(entities(mentions)).filter(|_| !mentions.is_empty()));
        Ok(self.ask("edit", args.into(), chat, Then::Edited(id.into(), text.into(), entities(mentions))))
    }

    /// Takes back a message for everyone in the chat.
    pub fn delete(&mut self, chat: &str, id: &str) -> Went<i64> {
        self.may_ask()?;
        Ok(self.ask("delete", json!({"to": chat, "target": id}), chat, Then::Deleted(id.into())))
    }
    /// Lets go of a message here alone.
    pub fn delete_here(&mut self, chat: &str, id: &str) {
        self.deleted(chat, id);
    }
    /// Lets go of a chat here alone. One that its service lists stays without its messages, in the person's list of
    /// deleted ones.
    pub fn delete_chat(&mut self, chat: &str) {
        if matches!(self.service, LinkedService::Signal | LinkedService::WhatsApp) {
            return self.drop_chat(chat);
        }
        let Some(it) = self.opened(chat) else { return };
        it.gone.extend(it.messages.take().unwrap_or_default().iter().map(|it| it.place));
        it.messages = Some(Vec::new());
        self.erased = true;
        self.settle(chat);
    }

    fn goes_well(&mut self) {
        self.trouble = None;
    }
    pub(super) fn may_ask(&self) -> Went<()> {
        if self.is_ready() { Ok(()) } else { Err(LinkedRefusal::Away) }
    }

    /// Says that the person writes in a chat.
    pub fn writing(&mut self, chat: &str) {
        if self.is_ready() {
            self.ask("typing", json!({"to": chat}), chat, Then::Nothing);
        }
    }

    // --- bringing messages

    /// Has a chat's messages brought where few are held, or those before the oldest of them. None where there is nothing
    /// to bring. Asked for again while they are on their way, it is the same.
    pub fn load(&mut self, chat: &str, older: bool) -> Option<i64> {
        let is_it = |it: &(&i64, &Waiting)| it.1.chat == chat && matches!(it.1.then, Then::History(had) if had == older);
        if let Some(it) = self.waiting.iter().find(is_it) {
            return Some(*it.0);
        }
        if !self.is_ready() || self.is_lost(chat) {
            return None;
        }
        let (service, is_slack) = (self.service, self.service == LinkedService::Slack);
        let mut args = Map(vec![("chat".into(), chat.into())]);
        put(&mut args, "paged", Some(true).filter(|_| is_slack));
        if let Some(it) = self.opened(chat) {
            let own = || it.all().iter().filter(|it| !in_thread(service, it));
            // A count of unread messages, and none held that says how far: they are missing here.
            let misses = is_slack && it.number("unread") > 0 && !it.has_read_target();
            if if older { it.is_whole } else { !misses && !service.counts() && own().count() >= ENOUGH } {
                return None;
            }
            if let Some(oldest) = own().find(|it| it.is_named()).filter(|_| older) {
                args.set("before", oldest.id.clone());
                args.set("before_ts", oldest.at);
            }
        }
        Some(self.ask("history", args.into(), chat, Then::History(older)))
    }
    /// Whether a chat may have messages before the oldest that is held.
    pub fn has_older(&self, chat: &str) -> bool {
        self.chats.get(chat).is_none_or(|it| !it.is_whole)
    }

    /// Has a page of a thread brought, from where the one before said, or the messages `around` one. On Discord, where a
    /// thread is a chat, only the latter.
    pub fn load_thread(&mut self, chat: &str, root: &str, cursor: &str, around: &str) -> Went<i64> {
        self.may_ask()?;
        let is_out = self.chats.get(chat).is_some_and(|it| it.denies("member"));
        if !self.service.has_workspaces() || self.is_lost(chat) || self.is_off(chat) || is_out {
            return Err(LinkedRefusal::ChatGone);
        }
        let filled = |it: &str| Some(it.to_owned()).filter(|it| !it.is_empty());
        let mut args = Map::default();
        let op = if self.service == LinkedService::Slack {
            for (key, one) in [("to", chat), ("target", root)] {
                args.set(key, one);
            }
            args.set("paged", true);
            put(&mut args, "cursor", filled(cursor));
            "thread"
        } else {
            args.set("chat", chat);
            "history"
        };
        put(&mut args, "around", filled(around));
        let is_it = |it: &(&i64, &Waiting)| it.1.chat == chat && matches!(&it.1.then, Then::Thread(had, asked) if had == root && *asked == args);
        if let Some(it) = self.waiting.iter().find(is_it) {
            return Ok(*it.0);
        }
        Ok(self.ask(op, args.clone().into(), chat, Then::Thread(root.into(), args)))
    }

    // --- reading

    /// The person has read a chat, here as at the service.
    pub fn read(&mut self, chat: &str) {
        if self.clear_unread(chat) {
            self.news.chats.insert(chat.into());
            self.tell_read(chat);
        }
    }

    fn clear_unread(&mut self, chat: &str) -> bool {
        let Some(it) = self.chats.get_mut(chat) else { return false };
        // What came while it was on screen was never counted, and is to be told all the same.
        let came_open = std::mem::take(&mut it.came_open);
        let is_unread = it.number("unread") != 0 || came_open;
        if is_unread {
            it.read_all();
        }
        is_unread
    }

    /// Tells the service how far a chat is read. On Slack that may be a message of the account's own, but none that is
    /// older than what the service named; without one it finds the newest itself.
    pub(super) fn tell_read(&mut self, chat: &str) {
        let service = self.service;
        let is_slack = service == LinkedService::Slack;
        let Some(it) = self.opened(chat) else { return };
        let upto = if is_slack {
            it.read_target().map(str::to_owned)
        } else {
            it.all().iter().rev().find(|it| !it.mine() && (service.counts() || !in_thread(service, it))).map(|it| it.id.clone())
        };
        let mut args = Map(vec![("to".into(), chat.into())]);
        put(&mut args, "paged", Some(true).filter(|_| is_slack && upto.is_some()));
        put(&mut args, "upto", upto);
        self.tell(("read", args.into()), chat);
    }
    /// Has something told as read: a few at once, and the rest as those are answered.
    fn tell(&mut self, (op, args): (&'static str, Json), chat: &str) {
        if self.is_ready() && !self.is_lost(chat) {
            self.reads.push((op, args, Waiting { chat: chat.into(), team: self.team_of(chat), then: Then::Read }));
            self.next_reads();
        }
    }
    fn next_reads(&mut self) {
        let on_their_way = self.waiting.values().filter(|it| matches!(it.then, Then::Read)).count();
        let next = AT_ONCE.saturating_sub(on_their_way).min(self.reads.len());
        for (op, args, waiting) in self.reads.drain(..next).collect::<Vec<_>>() {
            self.tickets += 1;
            self.ask_again(self.tickets, op, args, waiting);
        }
    }

    /// Replies in a thread were read up to one. Slack's ids stand in the order they were written.
    pub(super) fn thread_was_read(&mut self, chat: &str, root: &str, upto: &str) {
        let is_read = |it: &&mut Message| flag(it.is.get("unread_reply")) && it.root() == Some(root) && it.id.as_str() <= upto;
        let Some(it) = self.opened(chat) else { return };
        let read = it.messages.iter_mut().flatten().filter(is_read).map(|it| it.remove("unread_reply")).count();
        if read > 0 {
            self.settle(chat);
        }
    }
    pub fn read_thread(&mut self, chat: &str, root: &str, upto: &str) {
        if self.service.has_threads() && !upto.is_empty() && !upto.starts_with("local-") {
            self.thread_was_read(chat, root, upto);
            self.tell(("thread_read", json!({"to": chat, "target": root, "upto": upto})), chat);
        }
    }

    /// The threads with replies that weren't read, and the last of those in each. `strays`: only of those whose first
    /// message isn't held, whose replies are shown in the channel.
    fn unread_threads(&mut self, chat: &str, strays: bool) -> BTreeMap<String, String> {
        let mut all = BTreeMap::<String, String>::new();
        if let Some(it) = self.opened(chat).filter(|it| it.tail.unread > 0) {
            for one in it.all().iter().filter(|it| flag(it.is.get("unread_reply"))) {
                let Some(root) = one.root().filter(|root| !strays || it.all().iter().all(|it| it.id != *root)) else { continue };
                let last = all.entry(root.into()).or_default();
                if one.id > *last {
                    last.clone_from(&one.id);
                }
            }
        }
        all
    }

    /// The channel's own messages were read as they were shown, and the replies that stand among them.
    pub fn read_channel(&mut self, chat: &str) {
        if self.chats.get(chat).is_some_and(Chat::has_read_target) {
            self.read(chat);
        }
        for (root, upto) in self.unread_threads(chat, true) {
            self.read_thread(chat, &root, &upto);
        }
    }
    /// The person said that chats are read, with all their threads.
    pub fn read_whole(&mut self, chats: &[&str]) {
        for &chat in chats {
            let is_in = self.chats.get(chat).is_some_and(|it| !it.denies("member") && !it.flag("archived"));
            if is_in && self.is_ready() && !self.is_lost(chat) {
                self.read(chat);
                for (root, upto) in self.unread_threads(chat, false) {
                    self.read_thread(chat, &root, &upto);
                }
            }
        }
    }

    // --- what became of it

    pub(super) fn done(&mut self, now: i64, waiting: Waiting, answer: &Json, end: &mut LinkedEnd) {
        let Waiting { chat, team, then } = waiting;
        let rows = |it: &Json| it.list().unwrap_or_default().iter().filter_map(|it| it.map().cloned()).collect::<Vec<_>>();
        let messages = rows(answer.get("messages").unwrap_or(&Json::Null));
        match then {
            Then::Nothing | Then::Brought(_) => {}
            Then::Read => self.next_reads(),
            Then::Chats => rows(answer).iter().for_each(|it| self.take_chat(it)),
            Then::Workspaces => self.workspaces_are(answer),
            Then::Mutes(team) => {
                self.workspaces_are(answer);
                self.channels_again(team.as_deref());
            }
            Then::Channels(is_whole) => self.channels_are(now, &team.unwrap_or_default(), rows(answer), is_whole),
            Then::History(older) => {
                let took = self.take_page(now, &chat, messages.iter());
                if !flag(answer.get("more")) || (older && took == 0) {
                    self.chats.get_mut(&chat).into_iter().for_each(|it| it.is_whole = true);
                    self.news.chats.insert(chat);
                }
            }
            Then::Thread(root_id, _) => {
                if answer.get("messages").and_then(Json::list).is_none() {
                    end.refusal = Some(LinkedRefusal::ChatGone);
                }
                let has_threads = self.service.has_threads();
                let is_of = |m: &&Map| {
                    let id = word(m.get("id"));
                    !has_threads || id == root_id || root(&id, m) == Some(root_id.as_str())
                };
                self.take_page(now, &chat, messages.iter().filter(is_of));
                end.next = word(answer.get("next"));
            }
            Then::Sent(place) => {
                self.goes_well();
                self.sent(&chat, place, answer);
            }
            Then::File(sent) => end.chat = self.file_sent(now, &chat, *sent, answer).then_some(chat),
            Then::Reacted(event) => {
                let mut event = event.into_map();
                put(&mut event, "key", answer.get("key").cloned());
                self.reacted(&event);
            }
            Then::Edited(id, text, mentions) => self.edit(&chat, &id, |it| {
                it.set("text", text);
                it.set("entities", mentions);
                it.set("edited", true);
                it.remove("mentions");
            }),
            Then::Deleted(id) => self.deleted(&chat, &id),
            Then::Found => {
                let is_here = |m: &Map| !word(m.get("chat")).is_empty() || !chat.is_empty();
                end.found = messages.iter().filter(|m| is_here(m)).map(|m| self.found(&chat, m)).collect();
            }
            then => self.workspace_done(&chat, team.as_deref(), then, answer, end),
        }
    }

    pub(super) fn failed(&mut self, waiting: Waiting, end: &mut LinkedEnd) {
        let words = Some(end.words.clone()).filter(|it| !it.is_empty());
        match waiting.then {
            Then::Sent(place) => {
                if let Some(it) = self.chats.get_mut(&waiting.chat) {
                    // One that came back from the service was sent, whatever became of the answer.
                    it.messages.iter_mut().flatten().filter(|it| it.place == place).for_each(Message::give_up);
                    it.all_answered();
                }
                self.settle(&waiting.chat);
            }
            Then::Read => return self.next_reads(),
            Then::Face(_) => return self.next_faces(),
            // It is asked for again once it is drawn again, so telling everyone would have no end.
            Then::Brought(_) => self.news.heard = true,
            Then::History(_) | Then::File(_) | Then::Deleted(_) => {}
            _ => return,
        }
        self.trouble = words;
    }

    /// A message has its id from the service. Where the service said it back before, that one gives way to it.
    fn sent(&mut self, chat: &str, place: i64, answer: &Json) {
        let Some(it) = self.opened(chat) else { return };
        if let Some(mut row) = it.lift(|it| it.place == place) {
            if row.state() == "sending" {
                let id = word(answer.get("id"));
                if let Some(echo) = it.take_out(&id) {
                    it.echoes.remove(&id);
                    echo.is.0.into_iter().for_each(|(key, one)| row.is.set(&key, one));
                    row.at = echo.at;
                }
                row.at = whole(answer.get("ts")).unwrap_or(row.at);
                row.set("state", sent_state(answer));
                if !id.is_empty() {
                    row.id = id;
                }
            }
            it.place(row);
        }
        it.all_answered();
        self.settle(chat);
    }

    /// A file went. Whether it shows in the chat, with the copy that was kept of it.
    fn file_sent(&mut self, now: i64, chat: &str, sent: Sending, answer: &Json) -> bool {
        let Sending { file, text, options: mut is, quote, is_sticker } = sent;
        self.goes_well();
        let id = word(answer.get("id"));
        // Slack may take a file before it has an id. It is said back then.
        if self.service == LinkedService::Slack && id.is_empty() {
            return false;
        }
        let at = whole(answer.get("ts")).unwrap_or(now);
        let id = if id.is_empty() { format!("local-{at}-{}", self.places + 1) } else { id };
        let is_new = self.opened(chat).is_none_or(|it| it.find(&id).is_none());
        // Where the service says what it is brought down by again, that is kept, should the copy go.
        let theirs = answer.get("pointer").filter(|it| it.map().is_some()).cloned();
        let shows = is_new || theirs.is_some();
        let pointer = theirs.unwrap_or(json!({"local": file.kept.clone()}));
        if shows {
            self.files.insert(super::message::file_number(&pointer), file.kept.clone());
        }
        if is_new {
            let mut media = json!({"mime": mime_of(self.service, &file), "name": file.name.as_str()}).into_map();
            put(&mut media, "sticker", Some(true).filter(|_| is_sticker));
            // The service may say what it made of it.
            for (key, one) in answer.get("media").map(Json::members).unwrap_or_default() {
                media.set(key, one.clone());
            }
            media.set("local", file.kept.as_str());
            media.set("pointer", pointer);
            is.set("state", sent_state(answer));
            is.set("media", vec![Json::Map(media)]);
            self.add_mine(chat, Message { id, at, is, place: 0, changed: true }, &text, quote);
        } else if is_sticker {
            self.edit(chat, &id, Message::sent_as_sticker);
        }
        shows
    }

    /// A message that a search found, or that is pinned. It is kept nowhere.
    pub(super) fn found(&mut self, chat: &str, m: &Map) -> LinkedFound {
        let there = word(m.get("chat"));
        let chat = if chat.is_empty() { there } else { chat.to_owned() };
        let name = word(m.get("name"));
        self.people.learn_first(&word(m.get("from")), units::trim(&name));
        let it = found_message(m, self.service, self.me_in(&chat));
        let held = self.chats.get(&chat).map(Chat::all).unwrap_or_default();
        let message = self.drawn(&chat, &it, |id| held.iter().find(|it| it.id == id));
        LinkedFound { chat, message }
    }
}

impl Chat {
    /// Once nothing is on its way any more, what came meanwhile is a message of its own.
    fn all_answered(&mut self) {
        if self.all().iter().all(|it| it.state() != "sending") {
            self.echoes.clear();
        }
    }
}

/// How far a message is that a helper took. Telegram says later that it went.
fn sent_state(answer: &Json) -> &'static str {
    if answer.get_str("state") == Some("sending") { "sending" } else { "sent" }
}

fn entities(mentions: &[LinkedMention]) -> Json {
    let one = |it: &LinkedMention| json!({"start": i64::from(it.start), "length": i64::from(it.length), "user": it.user.clone()});
    Json::List(mentions.iter().map(one).collect())
}
