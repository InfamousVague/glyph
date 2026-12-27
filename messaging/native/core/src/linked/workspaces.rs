//! Slack's workspaces and Discord's servers: what each has in it, and what the person does there.
use super::account::{Account, Listed, Then};
use super::chat::{Chat, handle, team_of};
use super::message::count;
use super::shown::*;
use super::{carry, flag, whole, word};
use crate::json;
use crate::json::{Json, Map};
use crate::text::units;
use std::collections::BTreeSet;

/// How long a list of channels is gone by before it is asked for again.
const LISTED_FOR: i64 = 2 * 60 * 1000;
/// The most people whose presence is asked for at once.
const PRESENCES: usize = 50;
/// How many pictures of people are asked for at once, and how long after one is asked for again.
const FACES: usize = 4;
const FACE_AGAIN: i64 = 5 * 60 * 1000;
/// The longest name of a thread, in letters.
const TITLE_MOST: usize = 100;

/// Whether a mute holds at `now`. One for a while has an end.
pub(super) fn holds(until: Option<i64>, now: i64) -> bool {
    until.is_none_or(|until| until <= 0 || until > now)
}

fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|c| c.is_ascii_digit())
}

/// The page of a message, by that of its chat. None for one the service has given no id yet.
pub fn message_page(page: &str, id: &str) -> Option<String> {
    let is_named = is_digits(id) || id.split_once('.').is_some_and(|(whole, part)| is_digits(whole) && is_digits(part));
    is_named.then(|| page.to_owned() + &id.replace('.', ""))
}

/// The server and the channel in the id of a Discord channel's chat.
fn guild_channel(chat: &str) -> Option<(&str, &str)> {
    chat.strip_prefix("guild:")?.split_once(':').filter(|(server, channel)| is_digits(server) && is_digits(channel))
}

impl Listed {
    /// The channels in it, muted or not as it is `now`.
    pub fn read(&self, now: i64) -> impl Iterator<Item = LinkedChannel> {
        self.all.iter().map(move |it| {
            let muted = flag(it.get("muted")) && holds(whole(it.get("muted_until")), now);
            LinkedChannel { member: flag(it.get("member")), muted, ..read_channel(&word(it.get("id")), it, Some(it)) }
        })
    }
}

impl Account {
    // --- which there are

    /// The workspaces the person switched off, of which nothing is shown, and those only taken off the rail. Discord's
    /// one sign-in is of every server there is, so there they are chosen.
    pub fn chosen(&mut self, off: &[&str], hidden: &[&str]) {
        if self.service != LinkedService::Discord {
            return;
        }
        let set = |all: &[&str]| all.iter().map(|it| (*it).to_owned()).collect::<BTreeSet<_>>();
        self.hidden = set(hidden);
        let off = set(off);
        if self.off != off {
            self.channels.retain(|team, _| self.off.contains(team) == off.contains(team));
            self.news.listings = true;
            self.off = off;
            self.tell_off();
        }
        self.news.list = true;
    }
    pub fn is_synced(&self, team: &str) -> bool {
        !self.off.contains(team)
    }
    pub fn is_hidden(&self, team: &str) -> bool {
        self.hidden.contains(team)
    }
    /// Whether a workspace is there to be used: signed in, switched on and on the rail.
    fn is_on(&self, it: &LinkedWorkspace) -> bool {
        it.connected && self.is_synced(&it.id) && !self.is_hidden(&it.id)
    }
    /// Tells the helper to pass on nothing of those that are switched off.
    pub(super) fn tell_off(&mut self) {
        if self.is_ready() && self.service == LinkedService::Discord {
            let off: Vec<_> = self.off.iter().cloned().collect();
            self.ask("servers_off", json!({"teams": off}), "", Then::Nothing);
        }
    }

    pub(super) fn list_workspaces(&mut self) {
        self.ask("workspaces", json!({}), "", Then::Workspaces);
    }
    pub(super) fn channels_again(&mut self, team: Option<&str>) {
        let listed: Vec<_> = self.channels.extract_if(.., |had, _| team.is_none_or(|team| team == had)).collect();
        for (team, had) in listed {
            self.news.listings = true;
            self.list_channels(&team, had.is_whole);
        }
    }
    /// The channels of a workspace are to be listed again before they are gone by.
    pub(super) fn drop_listing(&mut self, team: Option<&str>) {
        if team.is_some_and(|team| self.channels.remove(team).is_some()) {
            // What a list says of a channel is in its row too.
            self.news.list = true;
            self.news.listings = true;
        }
    }

    pub(super) fn take_workspace(&mut self, w: &Json) {
        let Some(it) = carry::workspace(w) else { return };
        let had = self.workspaces.iter().position(|had| had.id == it.id);
        let is_other = |had: &LinkedWorkspace| !had.me.is_empty() && !it.me.is_empty() && had.me != it.me;
        self.left.remove(&it.id);
        match had {
            // Two accounts in one workspace have channels and direct messages of their own.
            Some(at) if is_other(&self.workspaces[at]) => {
                let id = it.id.clone();
                self.drop_workspace(&id);
                self.left.remove(&id);
                self.workspaces.insert(at.min(self.workspaces.len()), it);
            }
            Some(at) => self.workspaces[at] = it,
            None => self.workspaces.push(it),
        }
        self.keep_workspaces();
        self.news.list = true;
    }

    /// All the helper has now. The others are gone.
    pub(super) fn workspaces_are(&mut self, all: &Json) {
        let Some(all) = all.list() else { return };
        all.iter().for_each(|it| self.take_workspace(it));
        let is_there = |id: &str| all.iter().any(|it| word(it.get("id")) == id);
        let gone: Vec<_> = self.workspaces.iter().filter(|it| !is_there(&it.id)).map(|it| it.id.clone()).collect();
        gone.iter().for_each(|it| self.drop_workspace(it));
        self.news.list = true;
    }

    /// The account is in a workspace no longer: all that is of it goes.
    pub(super) fn drop_workspace(&mut self, team: &str) {
        let service = self.service;
        let is_of = |id: &str, it: &Chat| team_of(service, id, &it.word("team")).as_deref() == Some(team);
        let gone: Vec<_> = self.chats.extract_if(.., |id, it| is_of(id, it)).map(|it| it.0).collect();
        gone.iter().for_each(|id| self.shelf.remove(id));
        self.drop_waiting(|it| it.team.as_deref() == Some(team) || gone.contains(&it.chat));
        self.news.list = true;
        self.erased = true;
        self.left.insert(team.into());
        self.drop_listing(Some(team));
        self.workspaces.retain(|it| it.id != team);
        self.keep_workspaces();
    }

    // --- what a chat is

    pub fn workspace_of(&self, chat: &str) -> Option<&LinkedWorkspace> {
        self.workspace(self.team_of(chat).as_deref())
    }

    pub fn kind_of(&self, chat: &str) -> Option<LinkedKind> {
        let it = self.chats.get(chat)?;
        Some(match it.word("kind").as_str() {
            "channel" => LinkedKind::Channel,
            "private" => LinkedKind::Private,
            "dm" => LinkedKind::Direct,
            "group" => LinkedKind::Group,
            // An older helper names no kinds, and gives a channel's title with its `#`.
            _ if it.word("title").starts_with('#') => LinkedKind::Channel,
            _ if it.flag("group") => LinkedKind::Group,
            _ => LinkedKind::Direct,
        })
    }

    /// Whether a chat is surely a talk with people, and none of a channel, an app or a bot: only there may something be
    /// sent that the person didn't write.
    pub fn is_personal(&self, chat: &str) -> bool {
        if !self.service.has_workspaces() {
            return true;
        }
        let Some(it) = self.chats.get(chat) else { return false };
        if it.flag("bot") || it.tail.bot || it.flag("archived") || it.denies("member") {
            return false;
        }
        let kind = it.is.get("kind").filter(|it| !it.is_null());
        let is_talk = matches!(kind.and_then(Json::str), Some("dm" | "group"));
        match self.service {
            LinkedService::Discord => is_digits(chat) && self.team_of(chat).is_none() && (is_talk || kind.is_none()),
            _ => is_talk && self.workspace_of(chat).is_some_and(|it| it.connected),
        }
    }

    pub(super) fn is_muted(&self, now: i64, id: &str, it: &Chat) -> bool {
        let there = it.flag("muted_there") && holds(whole(it.is.get("muted_until")), now);
        there || self.workspace_of(id).is_some_and(|it| it.muted && holds(it.muted_until, now))
    }

    // --- channels

    /// The channel a chat is, by what was said of it as a chat and what the list of channels has. None for a chat that is
    /// none.
    pub fn channel(&self, now: i64, chat: &str) -> Option<LinkedChannel> {
        let it = self.channel_of(chat)?;
        let muted = match self.held_channel(chat).filter(|it| it.is.get("muted_there").is_some()) {
            Some(held) => self.is_muted(now, chat, held),
            None => it.muted && holds(self.listed(chat).and_then(|it| whole(it.get("muted_until"))), now),
        };
        Some(LinkedChannel { muted, ..it })
    }

    fn listed(&self, chat: &str) -> Option<&Map> {
        self.channels.values().find_map(|it| it.all.get(*it.by_id.get(chat)?))
    }

    /// The chat that a channel is, where it is one.
    fn held_channel(&self, chat: &str) -> Option<&Chat> {
        self.chats.get(chat).filter(|_| matches!(self.kind_of(chat), Some(LinkedKind::Channel | LinkedKind::Private)))
    }

    /// The same, muted or not as it was last said.
    pub(super) fn channel_of(&self, chat: &str) -> Option<LinkedChannel> {
        let listed = self.listed(chat);
        let Some(held) = self.held_channel(chat) else {
            // One the account hasn't joined.
            return Some(LinkedChannel { member: flag(listed?.get("member")), ..read_channel(chat, listed?, listed) });
        };
        let title = held.word("title");
        let name = Some(held.word("name")).filter(|it| !it.is_empty()).or_else(|| title.strip_prefix('#').map(Into::into));
        let name = name.or_else(|| Some(word(listed?.get("name")))).unwrap_or(title);
        let is_private = self.kind_of(chat) == Some(LinkedKind::Private);
        Some(LinkedChannel {
            name,
            private: is_private,
            archived: held.flag("archived"),
            member: !held.denies("member"),
            unread: count(held.is.get("unread")).saturating_add(held.tail.unread),
            mentions: mentions(held),
            ..read_channel(chat, &held.is, listed)
        })
    }

    /// The channels of a workspace as they were listed: those the account is in, or with `all` every one it can find.
    /// Where that was a while ago, or never, they are asked for again.
    pub fn channels(&mut self, now: i64, team: &str, all: bool) -> Option<Vec<LinkedChannel>> {
        if !self.is_synced(team) {
            return Some(Vec::new());
        }
        let is_fresh = |it: &&Listed| (it.is_whole || !all) && it.at.is_some_and(|at| (0..LISTED_FOR).contains(&(now - at)));
        let Some(listed) = self.channels.get(team).filter(is_fresh) else {
            if self.is_ready() && self.listing(team, all).is_none() {
                self.list_channels(team, all);
            }
            return None;
        };
        Some(listed.read(now).filter(|it| all || it.member).collect())
    }
    /// The number under which a workspace's channels are being listed.
    pub fn listing(&self, team: &str, all: bool) -> Option<i64> {
        let is_it = |it: &super::account::Waiting| it.team.as_deref() == Some(team) && matches!(it.then, Then::Channels(whole) if whole || !all);
        self.waiting.iter().find(|it| is_it(it.1)).map(|it| *it.0)
    }
    fn list_channels(&mut self, team: &str, all: bool) {
        self.ask("channels", json!({"team": team, "all": all}), "", Then::Channels(all));
    }

    pub(super) fn channels_are(&mut self, now: i64, team: &str, all: Vec<Map>, is_whole: bool) {
        if !self.is_synced(team) {
            return;
        }
        // Slack's recent chats may leave out channels the account is in. One with something unread is a chat, so that its
        // messages, the list and the rail have one count.
        let is_slack = self.service == LinkedService::Slack && self.workspace(Some(team)).is_some();
        for it in all.iter().filter(|_| is_slack) {
            let (chat, name, unread) = (word(it.get("id")), word(it.get("name")), count(it.get("unread")));
            let is_in = flag(it.get("member")) && !flag(it.get("archived")) && !self.is_lost(&chat);
            let is_known = self.chats.get(&chat).map_or(unread == 0, |it| !it.word("kind").is_empty() || it.denies("member"));
            if !is_in || is_known || self.team_of(&chat).as_deref() != Some(team) {
                continue;
            }
            let kind = if flag(it.get("private")) { "private" } else { "channel" };
            let said = json!({
                "id": chat, "team": team, "kind": kind, "name": name.clone(), "title": format!("#{name}"), "member": true, "group": true,
                "unread": i64::from(unread), "mentions": i64::from(count(it.get("mentions"))), "last": whole(it.get("last")).unwrap_or(0),
            });
            said.map().into_iter().for_each(|it| self.take_chat(it));
        }
        self.channels.insert(team.into(), Listed::of(all, is_whole, Some(now)));
        self.news.list = true;
        self.news.listings = true;
    }

    // --- doing something there

    /// Opens the direct message with someone, whose `name` may be known. Nothing is sent.
    pub fn open_direct(&mut self, team: Option<&str>, who: &str, name: &str) -> Result<i64, LinkedRefusal> {
        self.may_ask()?;
        let mut args = Map(vec![("who".into(), who.into())]);
        super::put(&mut args, "team", team);
        Ok(self.ask("open", args.into(), "", Then::Direct(who.into(), name.into())))
    }
    pub fn join(&mut self, chat: &str) -> Result<i64, LinkedRefusal> {
        self.may_ask()?;
        Ok(self.ask("join", json!({"to": chat}), chat, Then::Joined))
    }
    pub fn leave(&mut self, chat: &str) -> Result<i64, LinkedRefusal> {
        self.may_ask()?;
        Ok(self.ask("leave", json!({"to": chat}), chat, Then::Left))
    }
    pub fn make_channel(&mut self, team: &str, name: &str, private: bool) -> Result<i64, LinkedRefusal> {
        self.may_ask()?;
        Ok(self.ask("create_channel", json!({"team": team, "name": name, "private": private}), "", Then::Joined))
    }
    pub fn set_topic(&mut self, chat: &str, topic: &str) -> Result<i64, LinkedRefusal> {
        self.may_ask()?;
        Ok(self.ask("topic", json!({"to": chat, "text": topic}), chat, Then::Says("topic", topic.into())))
    }
    pub fn set_purpose(&mut self, chat: &str, purpose: &str) -> Result<i64, LinkedRefusal> {
        self.may_ask()?;
        Ok(self.ask("purpose", json!({"to": chat, "text": purpose}), chat, Then::Says("purpose", purpose.into())))
    }
    /// The messages pinned in a chat, the newest first.
    pub fn pins(&mut self, chat: &str) -> Result<i64, LinkedRefusal> {
        self.may_ask()?;
        Ok(self.ask("pins", json!({"to": chat}), chat, Then::Found))
    }
    pub fn pin(&mut self, chat: &str, id: &str, takes: bool) -> Result<i64, LinkedRefusal> {
        self.may_ask()?;
        // A menu may outlast the account's place in the channel.
        if self.is_lost(chat) || self.channel_of(chat).is_some_and(|it| !it.member) {
            return Err(LinkedRefusal::ChatGone);
        }
        Ok(self.ask("pin", json!({"to": chat, "target": id, "remove": takes}), chat, Then::Nothing))
    }
    /// Messages with these words in them, the newest first.
    pub fn search(&mut self, team: &str, words: &str) -> Result<i64, LinkedRefusal> {
        self.may_ask()?;
        let words = units::trim(words);
        if words.is_empty() {
            return Err(LinkedRefusal::Unfit);
        }
        Ok(self.ask("search", json!({"team": team, "query": words}), "", Then::Found))
    }
    /// The people of a workspace with these letters in their name; everyone for none.
    pub fn members(&mut self, team: &str, letters: &str) -> Result<i64, LinkedRefusal> {
        self.may_ask()?;
        Ok(self.ask("people", json!({"team": team, "query": letters}), "", Then::People))
    }
    /// Who is in a channel, a page at a time.
    pub fn channel_members(&mut self, chat: &str, cursor: &str) -> Result<i64, LinkedRefusal> {
        self.may_ask()?;
        let mut args = Map(vec![("to".into(), chat.into())]);
        super::put(&mut args, "cursor", Some(cursor).filter(|it| !it.is_empty()));
        Ok(self.ask("channel_members", args.into(), chat, Then::People))
    }
    pub fn profile(&mut self, team: &str, who: &str) -> Result<i64, LinkedRefusal> {
        self.may_ask()?;
        Ok(self.ask("profile", json!({"team": team, "who": who}), "", Then::People))
    }
    /// Has it asked who of these is active, fifty at most.
    pub fn ask_presence(&mut self, team: &str, who: &[&str]) -> Result<i64, LinkedRefusal> {
        self.may_ask()?;
        let who: Vec<_> = who.iter().take(PRESENCES).copied().collect();
        Ok(self.ask("presence", json!({"team": team, "who": who}), "", Then::Presence))
    }
    /// Someone's picture is wanted. It is asked for once in a while, and only of the workspaces, whose lists of people are too
    /// long to come with their pictures.
    pub fn want_face(&mut self, now: i64, who: &str, team: Option<&str>) {
        let is_out = !self.is_ready() || !self.service.has_workspaces() || team.is_some_and(|team| self.off.contains(team));
        let was_asked = self.faces_asked.get(who).is_some_and(|at| (0..FACE_AGAIN).contains(&(now - at)));
        if !is_out && !was_asked && !who.is_empty() && self.people.face(who).is_none() {
            self.faces_asked.insert(who.into(), now);
            self.faces.push((who.into(), team.map(Into::into)));
            self.next_faces();
        }
    }
    pub(super) fn next_faces(&mut self) {
        let on_their_way = self.waiting.values().filter(|it| matches!(it.then, Then::Face(_))).count();
        let next = FACES.saturating_sub(on_their_way).min(self.faces.len());
        for (who, team) in self.faces.drain(..next).collect::<Vec<_>>() {
            let mut args = Map(vec![("who".into(), who.as_str().into())]);
            super::put(&mut args, "team", team);
            self.ask("who", args.into(), "", Then::Face(who));
        }
    }
    /// Signs out of one workspace of several.
    pub fn sign_out_of(&mut self, team: &str) -> Result<i64, LinkedRefusal> {
        self.may_ask()?;
        Ok(self.ask("unlink", json!({"team": team}), "", Then::Unlinked))
    }

    // --- Discord's threads

    /// The server of a channel that threads can be made in now.
    fn thread_server(&self, parent: &str) -> Result<&LinkedWorkspace, LinkedRefusal> {
        let it = self.workspace_of(parent).filter(|_| self.service == LinkedService::Discord);
        it.filter(|it| {
            super::workspace_rules::linked_thread_access(super::workspace_rules::ThreadAccess {
                actions: self.knows_threads,
                ready: self.is_ready(),
                current: guild_channel(parent).is_some_and(|(server, _)| server == it.id),
                revoked: self.is_lost(parent),
                member: self.channel_of(parent).map(|c| c.member),
                actor: &it.me,
                me: self.me.as_deref().unwrap_or_default(),
                connected: it.connected,
                synced: self.is_synced(&it.id),
                hidden: self.is_hidden(&it.id),
            })
        })
        .ok_or(LinkedRefusal::ChatGone)
    }

    pub fn can_start_thread(&self, chat: &str, private: bool) -> bool {
        self.channel_of(chat).is_some_and(|c| {
            super::workspace_rules::linked_can_start(super::workspace_rules::ThreadChannel {
                network: Some(self.service),
                member: c.member,
                writable: c.can_send,
                thread: c.thread,
                archived: c.archived,
                normal: c.can_start_thread,
                restricted: c.can_start_private_thread,
                announce: c.announce,
                private,
            })
        })
    }

    /// Starts a thread in a channel, or on a `message` of it.
    pub fn start_thread(&mut self, parent: &str, name: &str, message: Option<&str>, private: bool) -> Result<i64, LinkedRefusal> {
        let server = self.thread_server(parent)?.clone();
        let title = units::trim(name);
        if title.is_empty() || title.chars().count() > TITLE_MOST || title.contains(char::is_control) {
            return Err(LinkedRefusal::Unfit);
        }
        let must_have_message = self.channel_of(parent).is_some_and(|it| it.announce);
        if !self.can_start_thread(parent, private) || (message.is_some() && private) || (message.is_none() && must_have_message) {
            return Err(LinkedRefusal::ChatGone);
        }
        self.may_write(parent, message)?;
        if let Some(message) = message {
            if !is_digits(message) || self.opened(parent).is_none_or(|it| it.find(message).is_none()) {
                return Err(LinkedRefusal::MessageGone);
            }
            if self.thread_on(parent, message).is_some() {
                return Err(LinkedRefusal::Already);
            }
        }
        let op = match (message, private) {
            (Some(_), _) => "start_message_thread",
            (None, true) => "start_private_thread",
            (None, false) => "start_thread",
        };
        self.make_thread(op, &server, parent, message, Some(title), private)
    }

    /// Opens an archived thread again.
    pub fn reopen_thread(&mut self, parent: &str, thread: &str) -> Result<i64, LinkedRefusal> {
        let server = self.thread_server(parent)?.clone();
        if !is_digits(thread) {
            return Err(LinkedRefusal::MessageGone);
        }
        self.make_thread("reopen_thread", &server, parent, Some(thread), None, false)
    }

    fn make_thread(
        &mut self,
        op: &'static str,
        server: &LinkedWorkspace,
        parent: &str,
        target: Option<&str>,
        title: Option<&str>,
        private: bool,
    ) -> Result<i64, LinkedRefusal> {
        let is_same =
            |it: &super::account::Waiting| it.chat == parent && matches!(&it.then, Then::ThreadMade { target: had, .. } if had.as_deref() == target);
        if self.waiting.values().any(is_same) {
            return Err(LinkedRefusal::Already);
        }
        let mut args =
            Map(vec![("team".into(), server.id.as_str().into()), ("actor".into(), server.me.as_str().into()), ("to".into(), parent.into())]);
        super::put(&mut args, "name", title);
        super::put(&mut args, "target", target);
        let then = Then::ThreadMade { target: target.map(Into::into), is_new: title.is_some(), private };
        Ok(self.ask(op, args.into(), parent, then))
    }

    /// The message a thread hangs from, with its channel, where that is held.
    pub fn thread_origin(&self, chat: &str) -> Option<(String, String)> {
        let it =
            self.channel_of(chat).filter(|it| self.service == LinkedService::Discord && it.thread && !it.private && it.member && !it.archived)?;
        self.channel_of(&it.parent).filter(|it| it.member)?;
        // A thread on a message has that message's id. A forum's post has none.
        let starter = chat.rsplit(':').next()?;
        let is_held = self.chats.get(&it.parent)?.all().iter().any(|it| it.id == starter);
        is_held.then(|| (it.parent, starter.into()))
    }
    /// The thread that hangs from a message.
    pub fn thread_on(&self, chat: &str, message: &str) -> Option<String> {
        let child = format!("guild:{}:{message}", self.team_of(chat)?);
        self.thread_origin(&child).filter(|it| it.0 == chat && it.1 == message).map(|_| child)
    }

    /// The page a chat is at on the service, which the pages of its messages begin with. None where it has none that the
    /// person may see.
    pub fn page_of(&self, chat: &str) -> Option<String> {
        let team = self.workspace_of(chat);
        let is_out = team.is_some() && self.channel_of(chat).is_some_and(|it| !it.member);
        if self.is_lost(chat) || is_out || team.is_some_and(|it| !self.is_on(it)) {
            return None;
        }
        if self.service == LinkedService::Discord {
            let channel = chat.rsplit(':').next()?;
            let place = team.map_or("@me", |it| &it.id);
            let is_there = is_digits(channel) && (team.is_some() || !chat.starts_with("guild:"));
            return is_there.then(|| format!("https://discord.com/channels/{place}/{channel}/"));
        }
        let domain = &team.filter(|_| self.service == LinkedService::Slack)?.domain;
        let is_domain = !domain.is_empty() && domain.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-');
        let channel = chat.rsplit('-').next()?;
        is_domain.then(|| format!("https://{domain}.slack.com/archives/{channel}/p"))
    }

    // --- what became of it

    pub(super) fn workspace_done(&mut self, chat: &str, team: Option<&str>, then: Then, answer: &Json, end: &mut LinkedEnd) {
        let team_name = team.unwrap_or_default();
        match then {
            Then::Joined | Then::Direct(..) => {
                let Some(mut it) = answer.map().cloned().filter(|it| !word(it.get("id")).is_empty()) else {
                    if chat.is_empty() {
                        end.refusal = Some(LinkedRefusal::Unsure);
                    } else {
                        // The chat of a channel that was there is said by itself.
                        self.drop_listing(team);
                    }
                    return;
                };
                let id = word(it.get("id"));
                if let Then::Direct(who, name) = &then {
                    let name = if name.is_empty() { self.people.name(who).to_owned() } else { name.clone() };
                    self.people.learn_first(&id, &name);
                    if team.is_none() {
                        // It is in the list once something is written in it.
                        end.chat = Some(id);
                        return;
                    }
                    // One on Slack is the workspace's, and one on Discord the account's.
                    super::put(&mut it, "team", team.filter(|_| self.service == LinkedService::Slack));
                    if it.get("kind").is_none_or(Json::is_null) {
                        it.set("kind", "dm");
                    }
                } else {
                    it.set("member", true);
                    self.drop_listing(team);
                }
                self.take_chat(&it);
                end.chat = Some(id);
            }
            Then::ThreadMade { target, is_new, private } => {
                end.chat = self.thread_made(chat, team_name, (target.as_deref(), is_new, private), answer);
                if end.chat.is_none() {
                    end.refusal = Some(LinkedRefusal::Unsure);
                }
            }
            Then::Left => {
                if let Some(it) = self.chats.get_mut(chat) {
                    it.set("member", false);
                    it.typing.clear();
                }
                self.news.chats.insert(chat.into());
                self.drop_listing(team);
            }
            Then::Says(key, text) => {
                self.chats.get_mut(chat).into_iter().for_each(|it| it.set(key, text.as_str()));
                self.news.chats.insert(chat.into());
                self.drop_listing(team);
            }
            Then::People => {
                let people = answer.list().or_else(|| answer.get("members")?.list());
                let people = people.unwrap_or_else(|| std::slice::from_ref(answer));
                end.people = people.iter().filter_map(|it| self.person(it.map()?)).collect();
                end.next = word(answer.get("next"));
            }
            Then::Presence => {
                for (who, word) in answer.map().into_iter().flat_map(|it| &it.0) {
                    self.is_active(who, &super::said(word));
                }
            }
            Then::Unlinked => self.drop_workspace(team_name),
            Then::Face(who) => {
                if word(answer.get("id")) == who {
                    self.people.learn(&who, "", "", answer.get("avatar").and_then(Json::str).unwrap_or_default());
                }
                self.next_faces();
            }
            _ => {}
        }
    }

    /// Takes the thread that was made, where the answer is the one that was asked for. Gives its chat.
    fn thread_made(&mut self, parent: &str, team: &str, (target, is_new, private): (Option<&str>, bool, bool), answer: &Json) -> Option<String> {
        // It may be the account's channel no longer.
        self.thread_server(parent).ok()?;
        let is = |key: &str, one: &str| answer.get(key).and_then(Json::str) == Some(one);
        let id = answer.get("id").and_then(Json::str).unwrap_or_default();
        let is_there = guild_channel(id).is_some_and(|(server, thread)| server == team && target.is_none_or(|it| it == thread));
        let is_kind = is("kind", if private { "private" } else { "channel" }) || (!is_new && is("kind", "private"));
        let is_in = flag(answer.get("thread")) && flag(answer.get("member")) && !flag(answer.get("archived"));
        let made = answer.map().filter(|_| is_there && is_kind && is_in && id != parent && is("team", team) && is("parent", parent))?;
        self.take_chat(made);
        // The channel beside it stays as it was listed until the list is asked for again.
        if let Some(listed) = self.channels.get_mut(team) {
            let had = listed.all.iter().position(|it| it.get("id").and_then(Json::str) == Some(id));
            let mut it = had.map(|at| listed.all.remove(at)).unwrap_or_default();
            made.0.iter().for_each(|(key, one)| it.set(key, one.clone()));
            listed.all.push(it);
            *listed = Listed::of(std::mem::take(&mut listed.all), listed.is_whole, None);
            self.news.listings = true;
        }
        Some(id.into())
    }

    /// Someone, as the helper gives them and with what is known of them already.
    fn person(&mut self, it: &Map) -> Option<LinkedPerson> {
        let text = |key: &str| word(it.get(key));
        let id = Some(text("id")).filter(|it| !it.is_empty())?;
        let name = Some(units::trim(&text("name")).to_owned()).filter(|it| !it.is_empty()).unwrap_or_else(|| text("handle"));
        let face = it.get("avatar").and_then(Json::str).unwrap_or_default();
        self.people.learn(&id, &name, &handle(None), face);
        let presence = text("presence");
        if !presence.is_empty() {
            self.is_active(&id, &presence);
        }
        Some(LinkedPerson {
            name,
            handle: text("handle"),
            picture: self.people.face(&id).map(Into::into),
            title: text("title"),
            status: text("status_text"),
            status_emoji: text("status_emoji"),
            time_zone: text("tz"),
            presence: self.presence_of(&id).into(),
            bot: flag(it.get("bot")),
            admin: flag(it.get("admin")),
            owner: flag(it.get("owner")),
            email: text("email"),
            phone: text("phone"),
            id,
        })
    }
}

/// How often a channel names the account in what wasn't read.
pub(super) fn mentions(it: &Chat) -> u32 {
    count(it.is.get("mentions")).saturating_add(it.tail.mentions)
}

/// A channel by what is said of it, and for what is not by what the list of channels has.
fn read_channel(chat: &str, said: &Map, listed: Option<&Map>) -> LinkedChannel {
    let of = |key: &str| said.get(key).filter(|it| !it.is_null()).or_else(|| listed?.get(key));
    LinkedChannel {
        chat: chat.into(),
        name: word(said.get("name")),
        topic: word(of("topic")),
        purpose: word(of("purpose")),
        private: flag(said.get("private")),
        archived: flag(said.get("archived")),
        member: false,
        members: count(listed.and_then(|it| it.get("members"))),
        unread: count(said.get("unread")),
        mentions: count(said.get("mentions")),
        at: whole(listed.and_then(|it| it.get("last"))).filter(|at| *at > 0),
        category: word(of("category")),
        category_id: word(of("category_id")),
        category_position: whole(of("category_position")).unwrap_or(-1),
        position: whole(of("position")).unwrap_or(0),
        can_send: of("can_send") != Some(&Json::Bool(false)),
        can_start_thread: flag(of("can_start_thread")),
        can_start_private_thread: flag(of("can_start_private_thread")),
        can_browse_threads: flag(of("can_browse_threads")),
        slowmode: count(of("slowmode")),
        nsfw: flag(of("nsfw")),
        announce: flag(of("announce")),
        muted: flag(of("muted")),
        thread: flag(of("thread")),
        parent: word(of("parent")),
        parent_name: word(of("parent_name")),
    }
}
