//! One linked account. What its helper says of it is put in place here ([`heard`](super::heard)), and what the person does
//! is asked of the helper ([`doing`](super::doing)). Nothing here waits: what is to be asked is in [`Account::asks`], and
//! what became of it comes back by [`Account::answered`].
//!
//! Until an account is signed in, what was kept of it can be read all the same.
use super::chat::{Chat, People, team_of};
use super::doing::Sending;
use super::message::{self, Message, quoted_line, reactions};
use super::shelf::Shelf;
use super::shown::*;
use super::{carry, flag, whole, word};
use crate::blocks::Block;
use crate::json::{Json, Map};
use crate::text::units;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// Something to be asked of the helper. Its answer goes to [`Account::answered`] by its ticket.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub ticket: i64,
    pub op: &'static str,
    pub args: Map,
}

/// What an answer is for.
pub(super) enum Then {
    /// It was only told something.
    Nothing,
    Chats,
    Workspaces,
    /// The same, before the channels of one of them, or of all, are listed again.
    Mutes(Option<String>),
    /// Whether every channel was asked for, and not only those the account is in.
    Channels(bool),
    /// Whether what is older was asked for.
    History(bool),
    /// The message whose thread was asked for, and what for the page was asked by.
    Thread(String, Map),
    /// The place of the message that was sent.
    Sent(i64),
    File(Box<Sending>),
    /// The number of the file, and where it is put.
    Brought(u32),
    /// The event it is the same as.
    Reacted(Json),
    /// The message, and what its words are now.
    Edited(String, String, Json),
    Deleted(String),
    /// Something was read: the next is told.
    Read,
    /// It answers with a chat: one the account is in now, or whose person this is.
    Joined,
    /// Who that is, and by what name where it was given.
    Direct(String, String),
    /// Whose picture is asked for.
    Face(String),
    /// A thread was made or opened again, by its message where it hangs from one. Its name, where it is new, and whether
    /// it is private.
    ThreadMade {
        target: Option<String>,
        is_new: bool,
        private: bool,
    },
    Left,
    /// What the channel's topic or purpose is now.
    Says(&'static str, String),
    Found,
    People,
    Presence,
    /// Signed out of the workspace alone.
    Unlinked,
}

/// Something that was asked, with the chat and the workspace it is about. It is let go of with either.
pub(super) struct Waiting {
    pub chat: String,
    pub team: Option<String>,
    pub then: Then,
}

/// The channels of a workspace as they were last listed.
pub(super) struct Listed {
    pub all: Vec<Map>,
    /// Which of them has an id.
    pub by_id: HashMap<String, usize>,
    /// Whether those the account isn't in are among them.
    pub is_whole: bool,
    /// None where it is to be listed again before it is gone by.
    pub at: Option<i64>,
}

impl Listed {
    pub fn of(all: Vec<Map>, is_whole: bool, at: Option<i64>) -> Self {
        let by_id = all.iter().enumerate().map(|(at, it)| (word(it.get("id")), at)).collect();
        Self { all, by_id, is_whole, at }
    }
}

/// What may read otherwise than it did.
#[derive(Default, Debug, PartialEq)]
pub struct News {
    /// All of it, as it is another account's now or nobody's.
    pub whole: bool,
    /// What went wrong last was a file that did not come. Whoever asked for it hears so with the answer.
    pub heard: bool,
    /// Any chat of the list, the workspaces, and which are lost.
    pub list: bool,
    pub listings: bool,
    /// These chats, their messages or who writes in them.
    pub chats: BTreeSet<String>,
    /// These files, which are on this device now.
    pub files: BTreeSet<u32>,
    /// Who is active.
    pub presence: bool,
}

pub struct Account {
    pub service: LinkedService,
    pub standing: LinkedStanding,
    /// What it is called: its handle with an `@`, or else a name.
    pub name: Option<String>,
    /// The helper's own words for why the last thing failed, until something works.
    pub trouble: Option<String>,
    /// Whether the sign-in was made on this device, and is no other's.
    pub is_own: bool,
    /// Whether the helper knows mentions, answers said in the channel too and telling who is answered.
    pub knows_mentions: bool,
    /// Whether it makes Discord's threads.
    pub knows_threads: bool,
    /// The chat on screen: what comes in it is not counted as unread.
    pub watching: Option<String>,
    /// What the helper is to be asked now, in this order.
    pub asks: Vec<Ask>,
    /// What became of what the person asked for.
    pub ended: Vec<LinkedEnd>,
    pub news: News,
    /// Whether something was deleted that the form before still has.
    pub erased: bool,

    /// The account's id at the service.
    pub(super) me: Option<String>,
    pub(super) shelf: Box<dyn Shelf>,
    pub(super) chats: BTreeMap<String, Chat>,
    pub(super) people: People,
    /// Those of them in the account's own list of contacts, and whether that has yet to be kept as it is now.
    pub(super) contacts: BTreeSet<String>,
    pub(super) has_new_contacts: bool,
    pub(super) workspaces: Vec<LinkedWorkspace>,
    pub(super) channels: BTreeMap<String, Listed>,
    /// The workspaces the person switched off, and those only taken off the rail.
    pub(super) off: BTreeSet<String>,
    pub(super) hidden: BTreeSet<String>,
    pub(super) presence: HashMap<String, String>,
    /// Workspaces and threads the account is no longer in. What is still said of them is not taken.
    pub(super) left: HashSet<String>,
    pub(super) waiting: BTreeMap<i64, Waiting>,
    /// What is to be told as read once less is on its way.
    pub(super) reads: Vec<(&'static str, Json, Waiting)>,
    /// Whose picture is wanted, and in which workspace, once less is on its way; and when someone's was asked for last.
    pub(super) faces: Vec<(String, Option<String>)>,
    pub(super) last_typing: Option<i64>,
    pub(super) faces_asked: HashMap<String, i64>,
    pub(super) tickets: i64,
    pub(super) places: i64,
    /// Where files are on this device, and what the service knows those by that were shown.
    pub(super) files: HashMap<u32, String>,
    pub(super) shown: RefCell<HashMap<u32, Json>>,
}

impl Account {
    /// The account of a service as it was kept.
    pub fn on(service: LinkedService, shelf: Box<dyn Shelf>) -> Self {
        let mut it = Self {
            service,
            standing: LinkedStanding::Away,
            name: None,
            trouble: None,
            is_own: false,
            knows_mentions: false,
            knows_threads: false,
            watching: None,
            asks: Vec::new(),
            ended: Vec::new(),
            news: News::default(),
            erased: false,
            me: shelf.note("me"),
            chats: shelf.chats(),
            people: People { all: shelf.people(), changed: BTreeSet::new() },
            contacts: BTreeSet::new(),
            has_new_contacts: false,
            workspaces: Vec::new(),
            channels: BTreeMap::new(),
            off: BTreeSet::new(),
            hidden: BTreeSet::new(),
            presence: HashMap::new(),
            left: HashSet::new(),
            waiting: BTreeMap::new(),
            reads: Vec::new(),
            faces: Vec::new(),
            faces_asked: HashMap::new(),
            last_typing: None,
            tickets: 0,
            // Deleting the newest message must not let another reuse its exported place.
            places: shelf.last_place().max(shelf.note(carry::THROUGH).and_then(|it| it.parse().ok()).unwrap_or_default()),
            files: HashMap::new(),
            shown: RefCell::default(),
            shelf,
        };
        let workspaces = it.shelf.note("workspaces").and_then(|it| Json::read(&it)).unwrap_or(Json::Null);
        it.workspaces = workspaces.list().unwrap_or_default().iter().filter_map(carry::workspace).collect();
        let contacts = it.shelf.note("contacts").and_then(|it| Json::read(&it)).unwrap_or(Json::Null);
        it.contacts = contacts.list().unwrap_or_default().iter().filter_map(|it| Some(it.str()?.into())).collect();
        it
    }

    /// Whose account it is, by the service's id for them.
    pub fn is_of(&mut self, me: &str) {
        if !me.is_empty() {
            self.shelf.set_note("me", Some(me));
            self.me = Some(me.into());
        }
    }
    pub fn is_ready(&self) -> bool {
        self.standing == LinkedStanding::Ready
    }

    // --- what is held

    pub(crate) fn team_of(&self, chat: &str) -> Option<String> {
        team_of(self.service, chat, &self.chats.get(chat).map(|it| it.word("team")).unwrap_or_default())
    }
    pub(super) fn workspace(&self, team: Option<&str>) -> Option<&LinkedWorkspace> {
        self.workspaces.iter().find(|it| Some(it.id.as_str()) == team)
    }
    /// The account's own id in a chat. In each of Slack's workspaces it is another.
    pub fn me_in(&self, chat: &str) -> Option<&str> {
        let there = Some(self.service).filter(|it| *it == LinkedService::Slack);
        let there = there.and_then(|_| self.workspace(self.team_of(chat).as_deref())).map(|it| it.me.as_str());
        there.filter(|me| !me.is_empty()).or(self.me.as_deref())
    }
    /// Whether the account lost a chat: its workspace, or a thread that is gone.
    pub fn is_lost(&self, chat: &str) -> bool {
        self.left.contains(chat) || self.team_of(chat).is_some_and(|team| self.left.contains(&team))
    }
    pub(crate) fn is_off(&self, chat: &str) -> bool {
        self.team_of(chat).is_some_and(|team| self.off.contains(&team))
    }

    /// A chat with its messages read. None where there is no such chat.
    pub(super) fn opened(&mut self, chat: &str) -> Option<&mut Chat> {
        let it = self.chats.get_mut(chat)?;
        if it.messages.is_none() {
            it.messages = Some(kept_messages(self.shelf.as_ref(), chat));
        }
        Some(it)
    }
    /// The same, made where there is none.
    pub(super) fn made(&mut self, chat: &str) -> &mut Chat {
        if self.opened(chat).is_none() {
            self.news.chats.insert(chat.into());
        }
        self.chats.entry(chat.into()).or_insert_with(Chat::fresh)
    }
    /// A chat's messages, read for this alone where nothing needed them yet.
    pub fn messages_of(&self, chat: &str) -> Cow<'_, [Message]> {
        match self.chats.get(chat).map(|it| &it.messages) {
            Some(Some(all)) => Cow::Borrowed(all),
            Some(None) => Cow::Owned(kept_messages(self.shelf.as_ref(), chat)),
            None => Cow::Borrowed(&[]),
        }
    }

    /// Something in a chat's messages changed.
    pub(super) fn settle(&mut self, chat: &str) {
        let me = self.me_in(chat).map(str::to_owned);
        if let Some(it) = self.chats.get_mut(chat) {
            it.settle(self.service, me.as_deref(), &|who| named(&self.people, self.me.as_deref(), who));
            self.news.chats.insert(chat.into());
        }
    }

    // --- asking

    pub(super) fn ask(&mut self, op: &'static str, args: Json, chat: &str, then: Then) -> i64 {
        let team = args.get("team").and_then(Json::str).map(Into::into).or_else(|| self.team_of(chat));
        self.tickets += 1;
        self.ask_again(self.tickets, op, args, Waiting { chat: chat.into(), team, then });
        self.tickets
    }
    pub(super) fn ask_again(&mut self, ticket: i64, op: &'static str, args: Json, waiting: Waiting) {
        let args = if let Json::Map(args) = args { args } else { Map::default() };
        self.asks.push(Ask { ticket, op, args });
        self.waiting.insert(ticket, waiting);
    }

    /// What the helper answered: a result, or its own words for why not. One that is for nothing any more is let go.
    pub fn answered(&mut self, now: i64, ticket: i64, answer: Result<&Json, &str>) {
        let answer = match answer {
            Ok(answer) => answer,
            Err(words) => return self.refused(ticket, LinkedRefusal::Told, words),
        };
        let Some(waiting) = self.waiting.remove(&ticket) else { return };
        let mut end = LinkedEnd::of(ticket);
        self.done(now, waiting, answer, &mut end);
        // More of the same may be on its way.
        if !self.waiting.contains_key(&ticket) {
            self.ended.push(end);
        }
    }
    /// It was not done, for `refusal`, with whatever words there are for that.
    pub fn refused(&mut self, ticket: i64, refusal: LinkedRefusal, words: &str) {
        let Some(waiting) = self.waiting.remove(&ticket) else { return };
        let mut end = LinkedEnd { refusal: Some(refusal), words: words.into(), ..LinkedEnd::of(ticket) };
        self.failed(waiting, &mut end);
        self.ended.push(end);
    }
    /// The number for something asked of the network that the account has no part in.
    pub fn ticket(&mut self) -> i64 {
        self.tickets += 1;
        self.tickets
    }

    /// The helper ended. Nothing it was asked will be answered.
    pub fn lost(&mut self) {
        self.standing = LinkedStanding::Away;
        self.fail_all();
        self.news.list = true;
    }
    pub(super) fn fail_all(&mut self) {
        self.reads.clear();
        self.faces.clear();
        self.asks.clear();
        for (ticket, waiting) in std::mem::take(&mut self.waiting) {
            let mut end = LinkedEnd { refusal: Some(LinkedRefusal::Away), ..LinkedEnd::of(ticket) };
            self.failed(waiting, &mut end);
            self.ended.push(end);
        }
        for (id, chat) in &mut self.chats {
            if !std::mem::take(&mut chat.typing).is_empty() {
                self.news.chats.insert(id.clone());
            }
        }
    }
    /// Lets go of what was asked about chats and workspaces that are gone. Leaving one was done by that.
    pub(super) fn drop_waiting(&mut self, is_gone: impl Fn(&Waiting) -> bool) {
        self.reads.retain(|it| !is_gone(&it.2));
        for (ticket, waiting) in std::mem::take(&mut self.waiting) {
            if is_gone(&waiting) {
                self.asks.retain(|it| it.ticket != ticket);
                let has_left = matches!(waiting.then, Then::Left | Then::Unlinked);
                let refusal = Some(LinkedRefusal::ChatGone).filter(|_| !has_left);
                self.ended.push(LinkedEnd { refusal, ..LinkedEnd::of(ticket) });
            } else {
                self.waiting.insert(ticket, waiting);
            }
        }
    }

    // --- leaving

    /// The person signed out: all that is held and kept of the account goes, and what the helper still answers is for
    /// nothing. Its files are the host's to delete.
    pub fn forget(&mut self) {
        self.shelf.forget();
        let shelf = std::mem::replace(&mut self.shelf, Box::new(super::shelf::Memory::default()));
        let mut fresh = Self::on(self.service, shelf);
        fresh.standing = if self.standing == LinkedStanding::Away { LinkedStanding::Away } else { LinkedStanding::SignedOut };
        let refused = |ticket: &i64| LinkedEnd { refusal: Some(LinkedRefusal::Away), ..LinkedEnd::of(*ticket) };
        fresh.ended = std::mem::take(&mut self.ended).into_iter().chain(self.waiting.keys().map(refused)).collect();
        fresh.tickets = self.tickets;
        fresh.off = std::mem::take(&mut self.off);
        fresh.hidden = std::mem::take(&mut self.hidden);
        fresh.watching = self.watching.take();
        fresh.news = News { whole: true, list: true, ..News::default() };
        *self = fresh;
    }

    /// Nobody is signed in. What is held stays to be read, but for people an older version left here as it let go of their
    /// chats.
    pub fn clear_left(&mut self) {
        if !self.has_something() && !self.people.all.is_empty() {
            self.forget();
            self.erased = true;
        }
    }

    /// Has everything kept that changed. What a browser is to write of it.
    pub fn commit(&mut self) -> Vec<Block> {
        for (id, chat) in &mut self.chats {
            for place in std::mem::take(&mut chat.gone) {
                self.shelf.drop_message(id, place);
            }
            let older = chat.all().len().saturating_sub(self.service.keeps());
            for (at, it) in chat.messages.iter_mut().flatten().enumerate() {
                if at >= older {
                    if std::mem::take(&mut it.changed) {
                        self.shelf.put_message(id, it);
                    }
                } else if !std::mem::replace(&mut it.changed, true) {
                    self.shelf.drop_message(id, it.place);
                }
            }
            if std::mem::take(&mut chat.changed) {
                self.shelf.put(id, chat);
            }
        }
        for who in std::mem::take(&mut self.people.changed) {
            self.shelf.put_person(&who, &self.people.all[&who]);
        }
        if std::mem::take(&mut self.has_new_contacts) {
            let all: Vec<Json> = self.contacts.iter().map(|it| it.as_str().into()).collect();
            self.shelf.set_note("contacts", Some(&Json::List(all).to_string()));
        }
        self.shelf.commit()
    }

    // --- what the screens are given

    /// One chat's row.
    pub fn row(&self, now: i64, id: &str) -> Option<LinkedChat> {
        self.chats.get(id).filter(|_| !self.is_off(id)).map(|it| self.row_of(now, id, it))
    }
    /// The row of a chat as a helper gives it, which is kept nowhere.
    pub fn drawn_row(&self, now: i64, m: &Map) -> LinkedChat {
        self.row_of(now, &word(m.get("id")), &Chat { is: m.clone(), ..Chat::default() })
    }
    fn row_of(&self, now: i64, id: &str, it: &Chat) -> LinkedChat {
        let tail = &it.tail;
        // The service's own line for it is newer than what is held, or all there is.
        let theirs = (it.word("snippet"), MediaKind::named(&it.word("snippet_kind")));
        // Telegram says its newest line itself, also of a kind of message that can't be shown.
        let is_exact = self.service == LinkedService::Telegram;
        let is_later = it.number("snippet_at") > tail.at || (is_exact && it.number("snippet_at") == tail.at);
        let is_theirs = tail.at == 0 || (is_later && theirs != (String::new(), None));
        let (said, kind) = if is_theirs { theirs } else { (tail.said.clone(), tail.kind) };
        // A thread's reply moved the chat before its replies were told apart, so only what is the chat's own counts.
        let at = Some(tail.at.max(it.number("listed_at"))).filter(|at| self.service.has_threads() && *at > 0);
        LinkedChat {
            id: id.into(),
            title: self.title_of(id, it),
            at: at.unwrap_or(it.number("last")),
            said,
            kind,
            // An invitation is one until it is answered.
            unread: message::count(it.is.get("unread")).saturating_add(tail.unread).max(u32::from(it.flag("invite"))),
            group: it.flag("group"),
            picture: it.other().or(Some(id)).and_then(|who| self.people.face(who)).or_else(|| it.is.get("avatar")?.str()).map(Into::into),
            from_me: if is_theirs { it.flag("snippet_mine") } else { tail.mine },
            muted: self.is_muted(now, id, it),
            pinned: it.flag("pinned"),
            archived: it.flag("put_away"),
            listed: !it.flag("unlisted"),
            invite: it.flag("invite"),
            service: it.flag("official"),
            stranger: it.flag("stranger") || it.flag("invite"),
            cold: it.flag("cold"),
            flag: Some(it.word("mark")).filter(|it| !it.is_empty()),
        }
    }

    /// The person a chat is with, where it is with one.
    pub fn other_in(&self, chat: &str) -> Option<String> {
        self.chats.get(chat)?.other().map(Into::into)
    }
    /// Whether something waits in a chat's own line of messages, and it can be told how far that was read.
    pub fn own_line_waits(&self, chat: &str) -> bool {
        self.chats.get(chat).is_some_and(|it| (it.came_open || it.number("unread") > 0) && it.has_read_target())
    }
    /// When the next mute runs out, which its service says nothing of.
    pub fn mute_ends(&self, now: i64) -> Option<i64> {
        let chats = self.chats.values().filter(|it| it.flag("muted_there")).filter_map(|it| whole(it.is.get("muted_until")));
        let all = self.workspaces.iter().filter(|it| it.muted).filter_map(|it| it.muted_until);
        chats.chain(all).filter(|until| *until > now).min()
    }
    /// The messages of a chat that were deleted while the app ran.
    pub fn deleted_in(&self, chat: &str) -> Vec<String> {
        let mut all = self.chats.get(chat).map(|it| Vec::from_iter(it.deleted.iter().cloned())).unwrap_or_default();
        all.sort_unstable();
        all
    }
    /// Whether anything of an account is held.
    pub fn has_something(&self) -> bool {
        self.me.is_some() || !self.chats.is_empty()
    }

    /// The service's title for a chat, or else the names of those in it.
    fn title_of(&self, id: &str, it: &Chat) -> String {
        let title = units::trim(&it.word("title")).to_owned();
        if !title.is_empty() {
            return title;
        }
        let members = it.is.get("members").and_then(Json::list).unwrap_or_default();
        let names: Vec<_> = members.iter().map(|it| self.people.name(&word(it.get("id"))).to_owned()).filter(|it| !it.is_empty()).collect();
        if names.is_empty() { self.people.name(id).into() } else { names.join(", ") }
    }

    /// The messages of a chat that are held, oldest first.
    pub fn messages(&self, chat: &str) -> Vec<LinkedMessage> {
        let all = self.messages_of(chat);
        let echoes = self.chats.get(chat).map(|it| &it.echoes);
        let by_id: HashMap<&str, &Message> = all.iter().rev().map(|it| (it.id.as_str(), it)).collect();
        let shown = all.iter().filter(|it| echoes.is_none_or(|echoes| !echoes.contains(&it.id)));
        shown.map(|it| self.drawn(chat, it, |id| by_id.get(id).copied())).collect()
    }

    /// The newest message that was counted as unread, for the alert of it.
    pub fn latest(&self, chat: &str) -> Option<LinkedMessage> {
        let id = self.chats.get(chat)?.news.as_ref()?;
        let all = self.messages_of(chat);
        let find = |id: &str| all.iter().find(|it| it.id == id);
        Some(self.drawn(chat, find(id)?, find))
    }

    /// A message as it is shown. `find` finds another of its chat.
    pub(super) fn drawn<'a>(&self, chat: &str, it: &Message, find: impl Fn(&str) -> Option<&'a Message>) -> LinkedMessage {
        let list = |key: &str| it.is.get(key).and_then(Json::list).unwrap_or_default();
        let me = self.me_in(chat);
        let (text, mentions) = it.words(&|who| self.named(who));
        LinkedMessage {
            id: it.id.clone(),
            row: it.is.get("local_id").and_then(Json::str).unwrap_or(&it.id).into(),
            text,
            at: it.at,
            mine: it.mine(),
            name: if it.mine() { String::new() } else { self.people.heads(it.from()).into() },
            from: it.from().into(),
            sending: it.state() == "sending",
            failed: it.state() == "failed",
            media: list("media").iter().filter_map(|it| self.media(it)).collect(),
            reactions: reactions(it.is.get("reactions"), me),
            quote: it.is.get("quote").and_then(Json::map).map(|quote| self.quoted(quote, me, find)),
            edited: flag(it.is.get("edited")) && !flag(it.is.get("event")),
            versions: it.versions().iter().map(super::said).collect(),
            event: flag(it.is.get("event")),
            locked: flag(it.is.get("locked")),
            pinned: flag(it.is.get("pinned")),
            broadcast: it.is_broadcast(),
            unread: flag(it.is.get("unread_reply")),
            names_me: self.service.has_workspaces() && me.is_some_and(|me| it.names(me)),
            mentions,
            thread: it.root().filter(|_| self.service.has_threads()).map(Into::into),
            replies: message::count(it.is.get("replies")),
            repliers: list("reply_users").iter().filter_map(|it| Some(it.str()?.into())).collect(),
            last_reply: whole(it.is.get("last_reply")),
            cards: message::cards(&it.is),
            cards_only: flag(it.is.get("cards_only")),
            stays: self.stays(chat, it),
            unsends: if self.service == LinkedService::Telegram { flag(it.is.get("for_all")) } else { it.mine() && it.is_named() },
        }
    }
    /// Whether a message stays where it is, as far as is known.
    fn stays(&self, chat: &str, it: &Message) -> bool {
        let is_in = |key: &str| self.chats.get(chat).is_some_and(|it| it.flag(key));
        let is_durable = flag(it.is.get("durable_text"));
        match self.service {
            // Helpers from before did not say. Then it is known only of plain words sent from here to one person.
            LinkedService::Signal => {
                let is_from_here = it.is.get("local_id").is_some() && it.is.get("media").and_then(Json::list) == Some(&[]);
                is_durable || (is_from_here && !is_in("group"))
            }
            LinkedService::Matrix => !flag(it.is.get("locked")) && !is_in("invite"),
            // One on its way has an id only until it went.
            LinkedService::Telegram => is_durable && it.state() != "sending" && !is_in("fleeting"),
            _ => is_durable,
        }
    }

    /// What an answer shows of the message it answers: that one as it reads now where it is held, or else what came along
    /// with the answer.
    fn quoted<'a>(&self, quote: &Map, me: Option<&str>, find: impl Fn(&str) -> Option<&'a Message>) -> LinkedQuote {
        let id = word(quote.get("id"));
        let held = find(&id);
        let (said, kind) = quoted_line(quote, held, &|who| self.named(who));
        let first = |keys: [&str; 2]| keys.iter().find_map(|key| quote.get(key).filter(|it| !it.is_null()));
        let who = held.map_or_else(|| word(first(["from", "author"])), |it| it.from().into());
        let name = Some(self.people.name(&who)).filter(|it| !it.is_empty()).map(Into::into);
        LinkedQuote {
            id,
            said,
            kind,
            name: name.unwrap_or_else(|| units::trim(&word(quote.get("name"))).into()),
            mine: held.map_or(!who.is_empty() && me == Some(who.as_str()), Message::mine),
            author: who,
        }
    }

    fn media(&self, it: &Json) -> Option<LinkedMedia> {
        it.map()?;
        let seen = |it: &Json| {
            let file = message::file_number(it.get("pointer").unwrap_or(&Json::Null));
            self.shown.borrow_mut().entry(file).or_insert_with(|| it.clone());
            file
        };
        let (file, still) = (seen(it), it.get("still").map(seen));
        let mime = word(it.get("mime"));
        let number = |key: &str| whole(it.get(key)).unwrap_or(0);
        Some(LinkedMedia {
            kind: MediaKind::of(&mime, flag(it.get("sticker"))),
            file,
            mime,
            name: it.get("name").and_then(Json::text).map(Into::into),
            path: self.files.get(&file).cloned(),
            size: number("size"),
            width: number("width"),
            height: number("height"),
            seconds: number("seconds"),
            still,
            still_path: still.and_then(|it| self.files.get(&it).cloned()),
        })
    }

    /// What someone is called in words that leave a place for their name.
    pub(super) fn named(&self, who: &str) -> String {
        named(&self.people, self.me.as_deref(), who)
    }
    /// Someone, by what the account's service said of them.
    pub fn someone(&self, who: &str) -> LinkedPerson {
        let (name, face) = (self.people.name(who).to_owned(), self.people.face(who).map(Into::into));
        let handle = self.people.all.get(who).map(|it| it.handle.as_str()).unwrap_or_default();
        let (phone, handle) = if handle.starts_with('+') { (handle, "") } else { ("", handle) };
        LinkedPerson { name, handle: handle.into(), phone: phone.into(), picture: face, ..LinkedPerson::of(who) }
    }
    pub(crate) fn remember_name(&mut self, id: &str, name: &str) {
        self.people.learn(id, name, "", "");
    }

    pub fn is_contact(&self, who: &str) -> bool {
        self.contacts.contains(who) && self.me.as_deref() != Some(who)
    }
    /// The account's own contacts there, without itself.
    #[cfg(test)]
    pub fn contacts(&self) -> Vec<LinkedPerson> {
        let mut all: Vec<_> = self.contacts.iter().filter(|it| self.me.as_ref() != Some(it)).map(|it| self.someone(it)).collect();
        all.sort_by_cached_key(|it| (it.name.is_empty(), it.name.to_lowercase()));
        all
    }
    /// A message that is held.
    pub fn held(&mut self, chat: &str, id: &str) -> Option<&Message> {
        self.opened(chat)?.find(id).map(|it| &*it)
    }
    /// What it said of a chat.
    pub fn chat(&self, chat: &str) -> Option<&Map> {
        self.chats.get(chat).map(|it| &it.is)
    }
    pub fn chat_ids(&self) -> Vec<String> {
        self.chats.keys().cloned().collect()
    }

    // --- files

    /// Where a file that was shown may be on this device. The host looks there, and has it brought down ([`Account::bring`])
    /// where it isn't.
    pub fn file_place(&self, file: u32) -> Option<LinkedPlace> {
        let shown = self.shown.borrow();
        let it = shown.get(&file)?;
        Some(LinkedPlace {
            local: self.files.get(&file).map(String::as_str).or_else(|| it.get("local")?.str()).map(Into::into),
            name: message::file_name(self.service, file, it),
            size: whole(it.get("size")).unwrap_or(0),
        })
    }
    /// A file is on this device, at `path`.
    pub fn file_is_here(&mut self, file: u32, path: &str) {
        if self.files.insert(file, path.into()).as_deref() != Some(path) {
            self.news.files.insert(file);
        }
    }
    /// Has a file brought down to `path`, of which the host then says that it is here. None where there is nothing to bring it down by, or it is on its way.
    pub fn bring(&mut self, file: u32, path: &str) -> Option<i64> {
        let is_coming = |it: &Waiting| matches!(it.then, Then::Brought(number) if number == file);
        let pointer = self.shown.borrow().get(&file)?.get("pointer").cloned()?;
        if !self.is_ready() || pointer.map()?.get("local").is_some() || self.waiting.values().any(is_coming) {
            return None;
        }
        Some(self.ask("download", crate::json!({"pointer": pointer, "path": path}), "", Then::Brought(file)))
    }
}

/// What someone is called where a message names them.
fn named(people: &People, me: Option<&str>, who: &str) -> String {
    let other = if me == Some(who) { "You" } else { "Someone" };
    Some(people.name(who)).filter(|it| !it.is_empty()).unwrap_or(other).into()
}

/// A chat's messages as they were kept.
fn kept_messages(shelf: &dyn Shelf, chat: &str) -> Vec<Message> {
    let mut all = shelf.messages(chat);
    all.iter_mut().for_each(Message::give_up);
    all.sort_by_key(Message::stands);
    all
}

impl LinkedPerson {
    pub fn of(id: &str) -> Self {
        let none = String::new;
        let (presence, status, status_emoji, time_zone) = (none(), none(), none(), none());
        let (name, handle, title, email, phone) = (none(), none(), none(), none(), none());
        let (bot, admin, owner, picture) = (false, false, false, None);
        Self { id: id.into(), name, handle, picture, title, status, status_emoji, time_zone, presence, bot, admin, owner, email, phone }
    }
}

impl LinkedEnd {
    pub fn of(ticket: i64) -> Self {
        let (found, people) = (Vec::new(), Vec::new());
        Self { ticket, refusal: None, words: String::new(), chat: None, found, people, group: None, next: String::new() }
    }
}
