//! What a helper says of its account by itself: the lines with `ev`.
use super::account::{Account, Then};
use super::chat::{Chat, handle, team_of};
use super::message::{self, Message, TOLD, count, root};
use super::shown::*;
use super::{carry, flag, put, whole, word};
use crate::json;
use crate::json::{Json, Map};
use crate::text::units;

/// How long someone is shown to be writing after it was last said.
const TYPING_FOR: i64 = 5000;

/// What a service says of a chat, kept as it says it.
const WORDS: [&str; 11] = ["team", "kind", "name", "topic", "purpose", "category", "category_id", "parent", "parent_name", "mark", "older"];
const FLAGS: [&str; 18] = [
    "archived",
    "member",
    "can_send",
    "nsfw",
    "announce",
    "thread",
    "bot",
    "can_start_thread",
    "can_start_private_thread",
    "can_browse_threads",
    "unlisted",
    "pinned",
    "put_away",
    "official",
    "stranger",
    "cold",
    "invite",
    "fleeting",
];
const NUMBERS: [&str; 3] = ["category_position", "position", "slowmode"];

/// Words as they are said, without the gaps around them. Empty for what is no text.
fn trimmed(one: Option<&Json>) -> String {
    one.and_then(Json::text).map(|it| units::trim(&it).to_owned()).unwrap_or_default()
}

impl Account {
    /// Takes one line of the helper that answers nothing it was asked. While a sign-out has yet to reach the helper,
    /// none is to be given here.
    pub fn heard(&mut self, now: i64, line: &Json) {
        let (Some(m), Some(ev)) = (line.map(), line.get("ev").and_then(Json::str)) else { return };
        let (chat, id, target) = (word(m.get("chat")), word(m.get("id")), word(m.get("target")));
        match ev {
            "linked" => self.signed_in(m),
            "unlinked" => self.session_ended(m),
            "connected" if self.is_ready() => {
                self.take_workspaces(m);
                self.list_everything();
            }
            "workspaces" if self.is_ready() => self.list_workspaces(),
            "muted" if self.is_ready() => {
                let team = m.get("team").and_then(Json::str).map(Into::into);
                self.ask("workspaces", json!({}), "", Then::Mutes(team));
            }
            "chat" => self.take_chat(m),
            "name" => self.take_person(m),
            "message" => self.arrived(now, &chat, m),
            // Messages from before, of which none counts as unread.
            "page" => {
                self.take_page(now, &chat, m.get("messages").and_then(Json::list).unwrap_or_default().iter().filter_map(Json::map));
                self.news.list = true;
            }
            "edited" => self.reworded(&chat, &target, m),
            "cards" => self.edit(&chat, &target, |it| take_cards(it, m)),
            "reaction" => self.reacted(m),
            "reactions" => self.edit(&chat, &target, |it| it.set("reactions", m.get("reactions").cloned().unwrap_or(Json::Null))),
            "went" => self.went(&chat, &target, m),
            "receipt" => self.receipt(&chat, m),
            "deleted" => self.deleted(&chat, &target),
            "typing" => self.writes(now, &chat, &word(m.get("from"))),
            "presence" => self.is_active(&id, &word(m.get("presence"))),
            "thread_sync" if self.service == LinkedService::Discord => self.threads_are(m),
            "left" => self.left_chat(&chat),
            "voice_avatar" if self.is_ready() => self.face_came(m),
            "voice_member" if self.is_ready() => m.get("person").and_then(Json::map).into_iter().for_each(|it| self.face_came(it)),
            "gone" => self.drop_chat(&chat),
            _ => {}
        }
    }

    /// Someone's picture came with who is in a call.
    fn face_came(&mut self, m: &Map) {
        self.people.learn(&word(m.get("id")), "", "", m.get("avatar").and_then(Json::str).unwrap_or_default());
    }

    // --- the account

    fn signed_in(&mut self, m: &Map) {
        let me = trimmed(m.get("me"));
        // Another account than the one whose chats are held. On Slack each workspace says whose it is.
        if self.service != LinkedService::Slack && !me.is_empty() && self.me.as_ref().is_some_and(|had| *had != me) {
            self.forget();
            self.mark_history();
            // The form before has the other account's chats until it is written again.
            self.shelf.set_note(carry::READ, Some(""));
            self.erased = true;
        }
        self.is_of(&me);
        self.confirm_owner(&me);
        let (handle, name) = (trimmed(m.get("handle")), trimmed(m.get("name")));
        self.name = if handle.is_empty() { Some(name).filter(|it| !it.is_empty()) } else { Some(format!("@{handle}")) };
        self.knows_mentions = flag(m.get("conversation_v2"));
        self.knows_threads = flag(m.get("thread_actions"));
        self.is_own = flag(m.get("own"));
        self.standing = LinkedStanding::Ready;
        self.trouble = None;
        self.news.list = true;
        self.take_workspaces(m);
        self.list_everything();
    }
    fn take_workspaces(&mut self, m: &Map) {
        m.get("workspaces").and_then(Json::list).unwrap_or_default().iter().for_each(|it| self.take_workspace(it));
    }

    /// The service ended the session, or that of one workspace of several, which goes while the rest carry on. What is
    /// held of the account stays, to be read and for when it is signed in again.
    fn session_ended(&mut self, m: &Map) {
        let team = word(m.get("team"));
        self.trouble = Some(trimmed(m.get("error"))).filter(|it| !it.is_empty());
        self.news.list = true;
        if self.workspaces.len() > 1 && self.workspace(Some(&team)).is_some() {
            return self.drop_workspace(&team);
        }
        self.standing = LinkedStanding::SignedOut;
        self.name = None;
        self.fail_all();
    }

    fn list_everything(&mut self) {
        if self.service.has_workspaces() {
            self.list_workspaces();
        }
        self.tell_off();
        self.ask("chats", json!({}), "", Then::Chats);
    }

    // --- chats and people

    /// Takes what the service says of a chat: its title, who is in it, its picture, what is unread.
    pub(super) fn take_chat(&mut self, m: &Map) {
        let id = m.get("id").and_then(Json::str).unwrap_or_default();
        let team = team_of(self.service, id, &word(m.get("team")));
        if id.is_empty() || team.is_some_and(|team| self.left.contains(&team)) {
            return;
        }
        if self.left.contains(id) {
            if !flag(m.get("thread")) || !flag(m.get("member")) {
                return;
            }
            self.left.remove(id);
            self.news.list = true;
        }
        // Slack's and Telegram's counts are of what was read there, and are taken in the chat on screen too.
        let is_slack = self.service == LinkedService::Slack;
        let is_told = is_slack || self.service == LinkedService::Telegram;
        let takes_counts = is_told || self.watching.as_deref() != Some(id);
        let it = self.chats.entry(id.into()).or_insert_with(Chat::fresh);
        let before = it.is.clone();

        let title = trimmed(m.get("title"));
        put(&mut it.is, "title", Some(title).filter(|it| !it.is_empty()));
        put(&mut it.is, "group", m.get("group").map(|it| flag(Some(it))));
        let picture = m.get("avatar").and_then(Json::str).filter(|it| !it.is_empty());
        // Matrix and Telegram say it too where a chat has no picture any more.
        if self.service.counts() && m.get("avatar").and_then(Json::str) == Some("") {
            it.is.remove("avatar");
        }
        put(&mut it.is, "avatar", picture);
        // The newest the service itself named, apart from `last`, which a message sent from here moves by this device's
        // clock.
        let last = whole(m.get("last")).unwrap_or(0);
        let is_newer = last > it.number("listed_at");
        if is_newer {
            it.is.set("listed_at", last);
        }
        let mut tells_again = false;
        let mut has_missed = false;
        if let Some(mut unread) = whole(m.get("unread")).filter(|_| takes_counts) {
            let read_at = it.number("read_at");
            let can_tell = !is_slack || it.has_read_target();
            // Read here, and nothing in it is newer: it stays read, and the service is told again, once.
            if unread > 0 && last > 0 && last <= read_at && !self.service.counts() {
                unread = 0;
                tells_again = it.told_again != Some(read_at) && can_tell;
            }
            it.is.set("unread", unread);
            // As it connects again there may be a count for the chat on screen, and no word of the messages.
            has_missed = is_slack && is_newer && unread > 0 && self.watching.as_deref() == Some(id) && !can_tell;
        }
        // Telegram says how a chat stands now, also where its newest message was taken away.
        let is_exact = self.service == LinkedService::Telegram && m.get("last").is_some();
        it.is.set("last", if is_exact { last } else { last.max(it.number("last")) });
        let (snippet, kind) = (trimmed(m.get("snippet")), trimmed(m.get("snippet_kind")));
        if !snippet.is_empty() || !kind.is_empty() || is_exact {
            it.is.set("snippet", snippet);
            it.is.set("snippet_kind", kind);
            it.is.set("snippet_mine", flag(m.get("snippet_mine")));
            it.is.set("snippet_at", last);
        }
        for key in WORDS {
            put(&mut it.is, key, m.get(key).filter(|it| it.text().is_some()).cloned());
        }
        for key in FLAGS {
            put(&mut it.is, key, m.get(key).filter(|it| it.bool().is_some()).cloned());
        }
        for key in NUMBERS {
            put(&mut it.is, key, whole(m.get(key)));
        }
        if it.denies("member") {
            it.typing.clear();
        }
        let says_muted = self.service.has_workspaces() || self.service == LinkedService::Telegram;
        if let Some(muted) = m.get("muted").and_then(Json::bool).filter(|_| says_muted) {
            it.is.set("muted_there", muted);
            match whole(m.get("muted_until")).filter(|until| muted && *until > 0) {
                Some(until) => it.is.set("muted_until", until),
                None => _ = it.is.remove("muted_until"),
            }
        }
        if let Some(mentions) = whole(m.get("mentions")).filter(|_| takes_counts) {
            it.is.set("mentions", if is_slack && it.number("unread") == 0 { 0 } else { mentions });
        }
        let mut members = Vec::new();
        for one in m.get("members").and_then(Json::list).unwrap_or_default().iter().filter(|it| it.map().is_some()) {
            let (who, name, handle) = (word(one.get("id")), trimmed(one.get("name")), handle(one.get("handle")));
            if who.is_empty() {
                continue;
            }
            self.people.learn(&who, &name, &handle, "");
            let mut member = Map(vec![("id".into(), who.into())]);
            put(&mut member, "name", Some(name).filter(|it| !it.is_empty()));
            put(&mut member, "handle", Some(handle).filter(|it| !it.is_empty()));
            members.push(Json::Map(member));
        }
        // The picture of a chat of two in a workspace is that of the person.
        if let ([one], Some(face), true) = (&members[..], picture, self.service.has_workspaces() && !it.flag("group")) {
            self.people.learn(&word(one.get("id")), "", "", face);
        }
        put(&mut it.is, "members", Some(members).filter(|it| !it.is_empty()));
        it.changed |= it.is != before;
        if tells_again {
            it.told_again = Some(it.number("read_at"));
        }
        self.news.chats.insert(id.into());
        if tells_again {
            self.tell_read(id);
        }
        if has_missed {
            self.load(id, false);
        }
    }

    fn take_person(&mut self, m: &Map) {
        let who = word(m.get("id"));
        let (mut name, handle) = (trimmed(m.get("name")), handle(m.get("handle")));
        // A username stands in where there is no name at all.
        if name.is_empty() && handle.starts_with('@') && self.people.name(&who).is_empty() {
            name.clone_from(&handle);
        }
        let face = m.get("avatar").and_then(Json::str).unwrap_or_default();
        if let Some(is_contact) = m.get("contact").and_then(Json::bool).filter(|_| !who.is_empty()) {
            let is_news = if is_contact { self.contacts.insert(who.clone()) } else { self.contacts.remove(&who) };
            self.has_new_contacts |= is_news;
            if is_news {
                self.is_other(&who);
            }
        }
        let is_bare = self.service == LinkedService::Telegram && face.is_empty() && m.get("avatar").is_some();
        if self.people.learn(&who, &name, &handle, face) | (is_bare && self.people.lose_face(&who)) {
            // The line of a chat has them by name where its newest message names them.
            let names = |it: &Chat| it.all().last().is_some_and(|it| it.names(&who));
            let told: Vec<_> = self.chats.iter().filter(|it| names(it.1)).map(|it| it.0.clone()).collect();
            told.iter().for_each(|chat| self.settle(chat));
        }
    }

    /// Something of someone is another than it was, which may be held elsewhere than with their name.
    pub fn is_other(&mut self, who: &str) {
        self.people.all.entry(who.into()).or_default();
        self.people.changed.insert(who.into());
    }

    // --- messages

    /// A message that came just now.
    fn arrived(&mut self, now: i64, chat: &str, m: &Map) {
        let Some(id) = self.take(now, chat, m, false) else { return };
        let me = self.me_in(chat).map(str::to_owned);
        let has_workspaces = self.service.has_workspaces();
        let is_watched = self.watching.as_deref() == Some(chat);
        let is_reply = self.service.has_threads() && !flag(m.get("broadcast")) && root(&id, m).is_some();
        if let Some(it) = self.chats.get_mut(chat).filter(|_| !flag(m.get("mine"))) {
            if self.service.counts() {
                it.came_open |= is_watched;
            } else if is_reply {
                it.find(&id).into_iter().for_each(|it| it.set("unread_reply", true));
                it.news = Some(id);
            } else if is_watched {
                it.came_open = true;
            } else if flag(m.get("late")) || whole(m.get("ts")).is_none_or(|at| at > it.number("read_at")) {
                it.set("unread", it.number("unread").saturating_add(1));
                let names_me = has_workspaces && me.is_some_and(|me| it.find(&id).is_some_and(|it| it.names(&me)));
                if names_me {
                    it.set("mentions", it.number("mentions").saturating_add(1));
                }
                it.news = Some(id).filter(|_| has_workspaces);
            }
        }
        self.settle(chat);
    }

    /// Puts a message in its chat, or what is new of one that is there already. Gives its id where it wasn't there.
    pub(super) fn take(&mut self, now: i64, chat: &str, m: &Map, is_page: bool) -> Option<String> {
        if chat.is_empty() || self.is_lost(chat) {
            return None;
        }
        let service = self.service;
        let (id, from, mine) = (word(m.get("id")), word(m.get("from")), flag(m.get("mine")));
        if !mine {
            self.people.learn_first(&from, &trimmed(m.get("name")));
        }
        let at = whole(m.get("ts")).unwrap_or(now);
        self.opened(chat);
        if let Some(it) = self.chats.get_mut(chat).filter(|_| !id.is_empty()) {
            if it.deleted.contains(&id) {
                return None;
            }
            // One sent from here was put by this device's clock, until the server says its own time for it.
            let is_other = |it: &Message| service == LinkedService::Matrix && it.mine() && it.id == id && it.at != at;
            if let Some(mut had) = it.lift(is_other) {
                (had.at, had.changed) = (at, true);
                it.place(had);
            }
            if let Some(had) = it.find(&id) {
                // Telegram says all of it as it is by now.
                let is_news =
                    if service == LinkedService::Telegram { had.becomes(read_message(m, service)) } else { enrich(had, m, service, is_page) };
                if is_news {
                    self.settle(chat);
                }
                return None;
            }
            // It may be one that is on its way from here, which its service says before it answers.
            let is_it = |it: &Message| it.state() == "sending" && it.text() == word(m.get("text"));
            if mine && service.has_workspaces() {
                // Two may have the same words, and the service may write them in a form of its own. So the answer says
                // which it is, and until then this one isn't shown.
                let has_media = m.get("media").and_then(Json::list).is_some_and(|it| !it.is_empty());
                let may_be = |it: &Message| it.root() == root(&id, m) && if is_page { is_it(it) } else { it.state() == "sending" };
                if !has_media && it.all().iter().any(may_be) {
                    it.echoes.insert(id.clone());
                }
            } else if let Some(mut sent) = it.lift(|it| mine && service != LinkedService::Telegram && is_it(it)) {
                (sent.id, sent.at) = (id.clone(), at);
                sent.set("state", "sent");
                it.place(sent);
                return Some(id);
            }
        }
        self.places += 1;
        let place = self.places;
        let it = self.made(chat);
        let mut id = id;
        if id.is_empty() {
            id = format!("in-{at}");
            if it.find(&id).is_some() {
                id = format!("in-{at}-{place}");
            }
        }
        it.place(Message { id: id.clone(), at, is: read_message(m, service), place, changed: true });
        if let Some(group) = m.get("group").filter(|_| it.is.get("group").is_none()) {
            it.set("group", flag(Some(group)));
        }
        let root = root(&id, m).filter(|_| service.has_threads());
        if let Some(parent) = root.filter(|_| !is_page).and_then(|root| it.find(root))
            && at > whole(parent.is.get("last_reply")).unwrap_or(0)
        {
            parent.set("last_reply", at);
            parent.set("replies", i64::from(count(parent.is.get("replies"))) + 1);
        }
        // A reply in a thread leaves its channel where it is.
        if (root.is_none() || flag(m.get("broadcast"))) && at > it.number("last") {
            it.set("last", at);
        }
        Some(id)
    }

    /// Takes a page of messages. How many of them were new.
    pub(super) fn take_page<'a>(&mut self, now: i64, chat: &str, page: impl Iterator<Item = &'a Map>) -> usize {
        let took = page.filter(|m| self.take(now, chat, m, true).is_some()).count();
        if took > 0 {
            self.settle(chat);
        }
        took
    }

    /// Changes a message that is held.
    pub(super) fn edit(&mut self, chat: &str, id: &str, how: impl FnOnce(&mut Message)) {
        if let Some(it) = self.opened(chat).and_then(|it| it.find(id)) {
            how(it);
            self.settle(chat);
        }
    }

    /// Whoever wrote a message changed its words. `was`: those before are kept too, as they were shown.
    fn reworded(&mut self, chat: &str, target: &str, m: &Map) {
        // It is said to be changed, or no longer to be, and what it is now comes by itself.
        if m.get("text").is_none() {
            let is_edited = m.get("edited").is_none_or(|it| flag(Some(it)));
            return self.edit(chat, target, |it| it.set("edited", is_edited || !it.versions().is_empty()));
        }
        let text = m.get("text").filter(|it| !it.is_null()).cloned().unwrap_or("".into());
        let had = Some(target).filter(|_| flag(m.get("was"))).and_then(|id| self.held(chat, id)).cloned();
        let mut versions = had.as_ref().map(|it| it.versions().to_vec()).unwrap_or_default();
        if let Some(had) = &had {
            let entities = |of: &Map| of.get("entities").and_then(Json::list).unwrap_or_default().to_vec();
            if had.text() == word(Some(&text)) && entities(&had.is) == entities(m) {
                if let Some(media) = m.get("media").filter(|it| had.is.get("media") != Some(it)) {
                    self.edit(chat, target, |it| it.set("media", media.clone()));
                }
                return;
            }
            // Names may stand in them that aren't in the text. What only happened was said by nobody.
            if !flag(had.is.get("event")) && (had.text() != word(Some(&text)) || had.text().contains(message::PLACE_IN_TEXT)) {
                versions.push(had.words(&|who| self.named(who)).0.into());
            }
        }
        self.edit(chat, target, |it| {
            it.set("text", text);
            // Telegram says apart whether it is edited.
            it.set("edited", m.get("event").is_none() || !versions.is_empty() || flag(it.is.get("edited")));
            for key in ["entities", "mentions", "event"] {
                it.set(key, m.get(key).cloned().unwrap_or(Json::Null));
            }
            m.get("media").into_iter().for_each(|one| it.set("media", one.clone()));
            if had.is_some() {
                it.set("versions", versions);
            }
        });
    }

    pub(super) fn reacted(&mut self, m: &Map) {
        let chat = word(m.get("chat"));
        let me = self.me_in(&chat).map(str::to_owned);
        let is_many = self.service.takes_many();
        // Telegram says itself what is on a message by now, and how many gave each.
        if self.service == LinkedService::Telegram {
            return;
        }
        self.edit(&chat, &word(m.get("target")), |it| {
            if let Some(all) = message::react(it.is.get("reactions"), m, is_many, me.as_deref()) {
                it.set("reactions", all);
            }
        });
    }

    /// One of the account's own that was on its way has gone, and has an id of its own now; or it has `failed`.
    fn went(&mut self, chat: &str, target: &str, m: &Map) {
        let Some(it) = self.opened(chat) else { return };
        let Some(mut sent) = it.lift(|it| it.id == target && it.mine()) else { return };
        let has_failed = flag(m.get("failed"));
        sent.set("state", if has_failed { "failed" } else { "sent" });
        if !has_failed {
            (sent.id, sent.at) = (word(m.get("id")), whole(m.get("ts")).unwrap_or(sent.at));
            it.take_out(&word(m.get("id")));
        }
        it.place(sent);
        self.settle(chat);
        self.news.list = true;
    }

    fn receipt(&mut self, chat: &str, m: &Map) {
        let id = word(m.get("id"));
        let is_mine = self.me_in(chat).is_some_and(|me| word(m.get("from")) == me);
        if let Some(root) = m.get("thread").and_then(Json::str).filter(|_| is_mine) {
            return self.thread_was_read(chat, root, &id);
        }
        if is_mine {
            let is_slack = self.service == LinkedService::Slack;
            let Some(it) = self.chats.get_mut(chat).filter(|it| it.number("unread") != 0) else { return };
            // One for what was read before may come after a newer message.
            let named = it.tail.named.as_ref().map_or(0, |it| it.1).max(it.number("listed_at"));
            if is_slack && whole(m.get("ts")).is_some_and(|at| at < named) {
                return;
            }
            it.read_all();
            self.news.chats.insert(chat.into());
            return;
        }
        // Read by another up to a message, or up to a time where the service gives only that. No screen tells one that
        // was brought from one that was read, so nobody is told.
        let kind = if m.get("kind").and_then(Json::str) == Some("read") { "read" } else { "delivered" };
        let Some(it) = self.opened(chat) else { return };
        let until = it.find(&id).map(|it| it.at).or_else(|| whole(m.get("ts")));
        for one in it.messages.iter_mut().flatten().filter(|it| it.mine()) {
            let is_on_its_way = !["read", "sending", "failed", kind].contains(&one.state());
            if is_on_its_way && until.map_or(one.id == id, |until| one.at <= until) {
                one.set("state", kind);
            }
        }
    }

    pub(super) fn deleted(&mut self, chat: &str, id: &str) {
        let (has_threads, is_exact) = (self.service.has_threads(), self.service == LinkedService::Telegram);
        let Some(it) = self.opened(chat) else { return };
        it.deleted.insert(id.into());
        let gone = it.take_out(id);
        // The service's own line for the chat goes with the message it is of. Telegram says itself what it is now.
        if !is_exact && gone.as_ref().is_some_and(|gone| gone.at == it.number("snippet_at")) {
            for key in ["snippet", "snippet_mine", "snippet_at"] {
                it.is.remove(key);
            }
            it.changed = true;
        }
        if let Some(parent) = gone.as_ref().and_then(Message::root).filter(|_| has_threads).and_then(|root| it.find(root)) {
            parent.set("replies", i64::from(count(parent.is.get("replies"))).saturating_sub(1).max(0));
        }
        self.erased = true;
        self.settle(chat);
    }

    // --- who is there

    fn writes(&mut self, now: i64, chat: &str, who: &str) {
        let is_me = self.me_in(chat) == Some(who) || self.me.as_deref() == Some(who);
        if who.is_empty() || is_me || self.is_lost(chat) {
            return;
        }
        let Some(it) = self.chats.get_mut(chat).filter(|it| !it.denies("member")) else { return };
        match it.typing.iter_mut().find(|had| had.0 == who) {
            Some(had) => had.1 = now,
            None => {
                it.typing.push((who.into(), now));
                self.news.chats.insert(chat.into());
            }
        }
    }
    /// Who writes in a chat now, by name. Empty for someone whose name isn't known.
    pub fn typing_in(&self, chat: &str) -> Vec<&str> {
        self.chats.get(chat).map(|it| it.typing.iter().map(|it| self.people.name(&it.0)).collect()).unwrap_or_default()
    }
    /// When [`Account::wake`] has something to do.
    pub fn wake_at(&self) -> Option<i64> {
        self.chats.values().flat_map(|it| &it.typing).map(|it| it.1.saturating_add(TYPING_FOR + 1)).min()
    }
    pub fn wake(&mut self, now: i64) {
        for (id, chat) in &mut self.chats {
            let had = chat.typing.len();
            chat.typing.retain(|it| now.saturating_sub(it.1) <= TYPING_FOR);
            if chat.typing.len() != had {
                self.news.chats.insert(id.clone());
            }
        }
    }

    pub(super) fn is_active(&mut self, who: &str, word: &str) {
        if !who.is_empty() && self.presence.insert(who.into(), word.into()).as_deref() != Some(word) {
            self.news.presence = true;
        }
    }
    /// "active", "away", or empty where nothing is known.
    pub fn presence_of(&self, who: &str) -> &str {
        self.presence.get(who).map_or("", String::as_str)
    }

    // --- what the account is in no longer

    fn left_chat(&mut self, chat: &str) {
        let team = self.team_of(chat);
        let Some(it) = self.chats.get_mut(chat) else { return };
        if self.service == LinkedService::Discord && it.flag("thread") {
            return self.forget_thread(chat);
        }
        it.set("member", false);
        it.typing.clear();
        self.news.chats.insert(chat.into());
        self.drop_listing(team.as_deref());
    }

    pub(super) fn forget_thread(&mut self, chat: &str) {
        self.drop_listing(self.team_of(chat).as_deref());
        self.left.insert(chat.into());
        self.drop_chat(chat);
    }
    /// Lets go of a chat that is no more, or that the person had taken away.
    pub(super) fn drop_chat(&mut self, chat: &str) {
        self.chats.remove(chat);
        self.shelf.remove(chat);
        self.drop_waiting(|it| it.chat == chat);
        self.erased = true;
        self.news.list = true;
    }

    /// Discord's word on which threads there are in some channels of a server, or in all of them: the rest are gone.
    fn threads_are(&mut self, m: &Map) {
        let team = word(m.get("team"));
        let names = |key: &str| m.get(key).and_then(Json::list).unwrap_or_default().iter().filter_map(Json::str).collect::<Vec<_>>();
        let (parents, active) = (names("parents"), names("active"));
        let is_of = |chat: &Chat| parents.is_empty() || parents.contains(&chat.word("parent").rsplit(':').next().unwrap_or_default());
        let is_gone = |id: &str, it: &Chat| it.flag("thread") && self.team_of(id).as_ref() == Some(&team) && is_of(it) && !active.contains(&id);
        let gone: Vec<String> = self.chats.iter().filter(|it| is_gone(it.0, it.1)).map(|it| it.0.clone()).collect();
        gone.iter().for_each(|chat| self.forget_thread(chat));
        self.drop_listing(Some(&team));
    }
}

/// A message as it is held, from how the helper says it.
fn read_message(m: &Map, service: LinkedService) -> Map {
    let mine = flag(m.get("mine"));
    let mut it = Map::default();
    it.set("from", word(m.get("from")));
    it.set("mine", mine);
    it.set("text", m.get("text").filter(|it| !it.is_null()).cloned().unwrap_or("".into()));
    it.set("media", m.get("media").filter(|it| !it.is_null()).cloned().unwrap_or(Json::List(Vec::new())));
    // One of this account's may be on its way still, or not have gone.
    let state = m.get("state").and_then(Json::str).filter(|it| ["sending", "failed"].contains(it)).unwrap_or("sent");
    it.set("state", if mine { state } else { "received" });
    for key in TOLD {
        put(&mut it, key, m.get(key).cloned());
    }
    put(&mut it, "quote", m.get("quote").filter(|it| it.map().is_some()).cloned());
    put(&mut it, "cards", m.get("cards").filter(|it| it.list().is_some_and(|it| !it.is_empty())).cloned());
    put(&mut it, "cards_only", Some(true).filter(|_| flag(m.get("cards_only"))));
    put(&mut it, "reactions", m.get("reactions").and_then(|it| message::reactions_kept(it, service.takes_many())));
    it
}

/// A message that is kept nowhere, as a helper's list of what it found gives it.
pub(super) fn found_message(m: &Map, service: LinkedService, me: Option<&str>) -> Message {
    let mut it = Message::kept(word(m.get("id")), whole(m.get("ts")).unwrap_or(0), 0, read_message(m, service));
    if !it.from().is_empty() && Some(it.from()) == me {
        it.is.set("mine", true);
    }
    it
}

/// Takes what is new of a message that is held: a page asked for later may say more of it. Whether anything was.
fn enrich(had: &mut Message, m: &Map, service: LinkedService, is_page: bool) -> bool {
    let list = |of: &Map, key: &str| of.get(key).and_then(Json::list).map(<[Json]>::len);
    let mut keys = TOLD.to_vec();
    let is_opened = service == LinkedService::Slack || flag(had.is.get("locked"));
    if is_opened && list(m, "media") > Some(0) && list(&had.is, "media").unwrap_or(0) == 0 {
        keys.push("media");
    }
    if is_page && service.takes_many() && list(m, "reactions").is_some() {
        keys.push("reactions");
    }
    let is_all_cards = flag(m.get("cards_only"));
    let has_cards = list(m, "cards") > Some(0);
    if flag(m.get("edited")) || list(m, "entities").is_some() || (has_cards && is_all_cards) {
        keys.push("text");
    }
    if m.get("quote").is_some_and(|it| it.map().is_some()) {
        keys.push("quote");
    }
    let before = had.is.clone();
    if has_cards {
        put_cards(had, m.get("cards"), is_all_cards);
    }
    for key in keys {
        // Nothing where there was nothing is no news.
        let is_new = m.get(key).is_some_and(|it| it != had.is.get(key).unwrap_or(&Json::Null));
        put(&mut had.is, key, m.get(key).filter(|_| is_new).cloned());
    }
    let is_news = had.is != before;
    had.changed |= is_news;
    is_news
}

/// An app's cards in place of those before. `is_all`: the message's words are only what they say.
fn put_cards(it: &mut Message, cards: Option<&Json>, is_all: bool) {
    match cards.filter(|it| it.list().is_some_and(|it| !it.is_empty())) {
        Some(cards) => it.set("cards", cards.clone()),
        None => it.remove("cards"),
    }
    if is_all {
        it.set("cards_only", true);
    } else {
        it.remove("cards_only");
    }
}

/// What an app has changed of its cards, as of an alert that is over.
fn take_cards(it: &mut Message, m: &Map) {
    let is_all = flag(m.get("cards_only"));
    for (key, one) in
        [("media", m.get("media").filter(|it| it.list().is_some())), ("text", m.get("preview").filter(|it| is_all && it.text().is_some()))]
    {
        if let Some(one) = one {
            it.set(key, one.clone());
        }
    }
    put_cards(it, m.get("cards"), is_all);
}

impl Chat {
    /// Whether a message is held to say how far the chat was read: the newest its service named for the chat, or later.
    pub fn has_read_target(&self) -> bool {
        self.read_target().is_some()
    }
    /// That message.
    pub fn read_target(&self) -> Option<&str> {
        self.tail.named.as_ref().filter(|it| it.1 >= self.number("listed_at")).map(|it| it.0.as_str())
    }
}

impl Account {
    pub(super) fn keep_workspaces(&mut self) {
        let all: Vec<_> = self.workspaces.iter().map(carry::workspace_json).collect();
        let said = (!all.is_empty()).then(|| Json::List(all).to_string());
        self.shelf.set_note("workspaces", said.as_deref());
    }
}
