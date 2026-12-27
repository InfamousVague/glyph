//! One chat as it is read and written in: the rows its page shows ([`rows`]), where a message goes and what a failure does
//! ([`going`]), and what waits for later or is remembered of the writing ([`later`]). A chat of texts, of a linked network
//! and of a space are all put into the one form.
//!
//! The messages of a friend by username are the core's own ([`crate::chats`]): a page reads the newest of them, and older ones
//! as the person reads back. Those of any other chat are handed over by whoever has them. Either way a page is told what is
//! new, what is another and what is gone, and no row twice that is as it was.
pub mod destinations;
pub mod draft;
#[cfg(test)]
mod export;
pub mod given;
pub mod going;
pub mod kept;
pub mod later;
pub mod map;
pub mod mentions;
#[cfg(test)]
mod page_tests;
pub mod requests;
pub mod rows;
#[cfg(test)]
mod rule_tests;
pub mod screen;
pub(crate) mod sheets;
pub mod stickers;
#[cfg(test)]
mod tests;
pub(crate) mod thread;
pub mod typing;
pub mod words;

use crate::chats::{CALL, ChatRow, ChatState, Placed};
use crate::running::{Core, Engine};
use crate::text::format::{self, Formatted, Named};
use crate::time::{Ahead, Calendar};
use crate::{calls, wire};
use rows::{ChatKind, News, RowLook, Rows, Said, Stage};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU32, Ordering};
use words::ScreenEffect;

/// A picker or a device request can outlive a page or even the core that
/// requested it. Do not let a delayed answer act on a newly loaded row.
fn next_revision() -> u32 {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

wire! {
    /// At most one pending deletion per source row. A missing ticket without
    /// another request means the message has gone or changed since the press.
    pub struct OpenDelete {
        pub ticket: Option<u32>,
        pub busy: bool,
    }
    /// A row of an open chat.
    pub struct OpenRow {
        /// How many are newer.
        pub index: u32,
        /// What the row is known by: it stays that of the message on its way when that was sent.
        pub key: String,
        /// The message in it, and all of it where the core has it.
        pub message: String,
        pub own: Option<ChatRow>,
        pub look: RowLook,
        /// Stretches of sent_with(words).text. None when drawn as written.
        pub formatted: Option<Formatted>,
    }
    pub struct RowNames {
        pub message: String,
        pub names: Vec<Named>,
    }
    /// An effect to play over a chat, with the words it plays on.
    pub struct Playing {
        pub effect: ScreenEffect,
        pub words: String,
    }
    /// What an open chat shows.
    pub struct OpenNews {
        /// Whether this is all of it, and not only what changed.
        pub whole: bool,
        /// There are older messages than these.
        pub older: bool,
        /// The newest first.
        pub rows: Vec<OpenRow>,
        /// The rows that are gone. One that is in `rows` too is there again.
        pub gone: Vec<String>,
        /// The messages that are no longer on their way: they were sent, or nothing was heard of them.
        pub settled: Vec<String>,
        /// The row that just came, whose bubble comes with its effect.
        pub fresh: Option<String>,
        pub play: Vec<Playing>,
    }
}

calls! {
    now {
        /// Of these messages of a chat, the oldest first, those that have a row of their own in it: their keys, the newest first.
        pub fn with_rows(kind: ChatKind, folds: bool, said: Vec<Said>) -> Vec<String> {
            let mut rows = Rows::new(kind, folds, Calendar::default());
            rows.change(said, &[], 0);
            rows.rows().map(|it| it.said.key.clone()).collect()
        }
    }
    turn {
        /// Opens a chat under a number of the caller's. `own` is its conversation where the core has that, whose newest `most`
        /// messages are read; those of any other come by [`open_chat_put`].
        pub fn open_chat(core: &mut Core, chat: u32, own: Option<i64>, kind: ChatKind, folds: bool, most: u32, calendar: Vec<Ahead>) {
            let rows = Rows::new(kind, folds, Calendar(calendar));
            core.open_chats.all.push(Page { chat, own, rows, deleting: vec![], older: false, known: false, news: None });
            open_chat_older(core, chat, most);
        }
        /// It is found to be of another kind, or its reactions are put on their messages now, or no longer.
        pub fn open_chat_as(core: &mut Core, chat: u32, kind: ChatKind, folds: bool) {
            if let Some(page) = core.open_chats.of(chat) {
                page.rows.become_kind(kind, folds);
            }
        }
        /// Messages that came or are not as they were, the oldest first, and the keys of those that are gone. `older`: whether
        /// there are older ones than those here, which is said as they are read.
        pub fn open_chat_put(core: &mut Core, chat: u32, put: Vec<Said>, gone: Vec<&str>, older: Option<bool>) {
            change(core, chat, older, put.into_iter().map(|it| (it.at, it)).collect(), &gone);
        }
        /// The animation has ended. Keep the source row until the device confirms
        /// deletion, so a refusal needs no second phone read or rollback.
        pub fn open_chat_delete(core: &mut Core, chat: u32, key: &str, at: i64, words: &str) -> OpenDelete {
            let missing = OpenDelete { ticket: None, busy: false };
            let Some(page) = core.open_chats.of(chat) else { return missing };
            if page.deleting.iter().any(|(_, old)| old.key == key) {
                return OpenDelete { ticket: None, busy: true };
            }
            let row = page.rows.rows().find(|it| it.said.key == key && it.said.at == at && it.said.words == words);
            let Some(row) = row else { return missing };
            let ticket = next_revision();
            page.deleting.push((ticket, row.said.clone()));
            OpenDelete { ticket: Some(ticket), busy: false }
        }
        /// A later edit or a replacement page belongs to a different request.
        /// Never drop its row on an old completion, even when the id matches.
        pub fn open_chat_deleted(core: &mut Core, chat: u32, ticket: u32, accepted: bool) -> bool {
            let Some(page) = core.open_chats.of(chat) else { return false };
            let Some(at) = page.deleting.iter().position(|(id, _)| *id == ticket) else { return false };
            let (_, was) = page.deleting.swap_remove(at);
            if !accepted || !page.rows.rows().any(|it| it.said == was) {
                return false;
            }
            change(core, chat, None, vec![], &[&was.key]);
            true
        }
        /// The names in the words of a handed-over message. An empty list takes off those it had.
        pub fn open_chat_names(core: &mut Core, chat: u32, named: Vec<RowNames>) {
            if let Some(page) = core.open_chats.of(chat) {
                for one in named {
                    page.rows.name(one.message,one.names);
                }
            }
        }
        /// The lines that stand among its messages and are none, all of them. One is shown once the messages of its time are.
        pub fn open_chat_lines(core: &mut Core, chat: u32, lines: Vec<Said>) {
            let Some(page) = core.open_chats.of(chat) else { return };
            let had = std::mem::replace(&mut page.rows.lines, lines);
            let gone: Vec<&str> = had.iter().filter(|it| !page.rows.lines.contains(it)).map(|it| it.key.as_str()).collect();
            if page.known {
                change(core, chat, None, vec![], &gone);
            }
        }
        /// Reads the `most` messages before those that are here, where the core has them.
        pub fn open_chat_older(core: &mut Core, chat: u32, most: u32) {
            let Some(page) = core.open_chats.of(chat) else { return };
            let from = page.rows.oldest().unwrap_or(i64::MAX);
            let Some(thread) = page.own.filter(|_| core.chats.are_open()) else { return };
            let read = core.chats.before(thread, from, most as usize);
            let older = read.len() == most as usize;
            let read = said(core, thread, read);
            change(core, chat, Some(older), read, &[]);
        }
        /// Shows a message as on its way, until it comes as sent or was not heard of for too long. One that failed is taken away as
        /// any other.
        pub fn open_chat_sends(core: &mut Core, chat: u32, said: Said) {
            if let Some(page) = core.open_chats.of(chat) {
                page.rows.send(said);
            }
            plan(core);
        }
        /// The chat is in front of the person: whether there is anything in it to be told read.
        pub fn open_chat_read(core: &mut Core, chat: u32) -> bool {
            core.open_chats.of(chat).is_some_and(|page| page.known && page.rows.read())
        }
        pub fn open_chat_end(core: &mut Core, chat: u32) {
            core.open_chats.all.retain(|it| it.chat != chat);
            plan(core);
        }
    }
    feed {
        /// What is in an open chat, once that is known.
        pub fn open_chat_rows(core: &Core, first: bool, chat: u32) -> Option<OpenNews> {
            let page = core.open_chats.all.iter().find(|it| it.chat == chat && it.known)?;
            let (rows, gone) = page.rows.changed(first);
            let news = page.news.as_ref();
            if !first && news.is_none() && rows.is_empty() && gone.is_empty() {
                return None;
            }
            let row = |(index, it): (usize, &rows::Row)| OpenRow {
                index: index as u32,
                key: it.key.clone(),
                message: it.said.key.clone(),
                own: page.own.and_then(|_| own_row(&it.said)),
                look: it.look.clone(),
                formatted: format::format(words::sent_with(&it.said.words).text,page.rows.named(&it.said.key)),
            };
            let play = news.map_or(&[][..], |it| &it.play).iter();
            Some(OpenNews {
                whole: first,
                older: page.older,
                rows: rows.into_iter().map(row).collect(),
                gone: gone.to_vec(),
                settled: news.map_or_else(Vec::new, |it| it.settled.clone()),
                fresh: news.and_then(|it| it.fresh.clone()),
                play: play.map(|(effect, words)| Playing { effect: *effect, words: words.clone() }).collect(),
            })
        }
    }
}

/// When those on their way are looked at that were not heard of.
const WAKE: &str = "open chats";

/// The chats that are open. There can be several: one behind another, and one that opens before the last has closed.
#[derive(Default)]
pub struct OpenChats {
    all: Vec<Page>,
    typing: typing::Typing,
}

struct Page {
    chat: u32,
    own: Option<i64>,
    rows: Rows,
    deleting: Vec<(u32, Said)>,
    older: bool,
    /// Its messages were read, if only that there are none.
    known: bool,
    /// What this turn has to say beside the rows.
    news: Option<News>,
}

impl OpenChats {
    fn of(&mut self, chat: u32) -> Option<&mut Page> {
        self.all.iter_mut().find(|it| it.chat == chat)
    }
}

impl Engine for OpenChats {
    fn settle(&mut self) {
        for page in &mut self.all {
            page.rows.settle();
            page.news = None;
        }
    }
}

/// What a row of the core's own conversations is known by in its chat, as the phone's texts are.
pub fn key(id: i64) -> String {
    format!("sms:{id}")
}
pub fn row_id(key: &str) -> Option<i64> {
    key.strip_prefix("sms:")?.parse().ok()
}

/// Rows of a conversation as messages of its chat, each where it stands. Which are new is not said between two people.
fn said(core: &Core, thread: i64, rows: Vec<Placed>) -> Vec<(i64, Said)> {
    let Some(address) = core.chats.address_of(thread) else { return Vec::new() };
    let said = |Placed { place, row, .. }| {
        let stage = match row.state {
            ChatState::Received => Stage::Came,
            ChatState::Sending => Stage::Sending,
            ChatState::Sent => Stage::Sent,
            ChatState::Delivered => Stage::Delivered,
            ChatState::Failed => Stage::Failed,
        };
        let said = Said {
            key: key(row.id),
            at: row.at,
            who: address.into(),
            via: String::new(),
            flat: true,
            stage,
            words: row.body,
            files: false,
            line: row.notice.is_some(),
            read: true,
            edited: false,
            reactions: Vec::new(),
        };
        (place, said)
    };
    rows.into_iter().map(said).collect()
}

/// The row it was made of; none of a message that came from elsewhere.
fn own_row(said: &Said) -> Option<ChatRow> {
    let state = match said.stage {
        Stage::Came => ChatState::Received,
        Stage::Sending => ChatState::Sending,
        Stage::Delivered => ChatState::Delivered,
        Stage::Failed => ChatState::Failed,
        _ => ChatState::Sent,
    };
    let id = row_id(&said.key)?;
    let notice = said.line.then(|| CALL.into());
    Some(ChatRow { id, body: said.words.clone(), at: said.at, out: state != ChatState::Received, state, notice })
}

/// Brings what this turn changed in the conversations into the pages that show them.
pub fn follow(core: &mut Core) {
    let shown = core.open_chats.all.iter().filter_map(|it| Some((it.chat, it.own?)));
    for (chat, thread) in shown.filter(|it| core.chats.moved(it.1)).collect::<Vec<_>>() {
        let (mut here, mut gone) = core.chats.moved_rows(thread);
        let Some(page) = core.open_chats.of(chat) else { continue };
        let stood = |at: &Placed| page.rows.stands(&key(at.row.id));
        if core.chats.address_of(thread).is_some() && here.iter().all(|at| stood(at).is_none_or(|place| place == at.place)) {
            // Of what is older than the oldest that was read nothing is shown yet.
            let from = page.rows.oldest().filter(|_| page.older).unwrap_or(i64::MIN);
            here.retain(|at| at.place >= from);
        } else {
            // They were put in another order, or the conversation was taken away.
            let mut ids: BTreeSet<i64> = page.rows.keys().filter_map(row_id).collect();
            let older = page.older;
            here = core.chats.before(thread, i64::MAX, ids.len() + here.len());
            let shown = here.iter().rposition(|at| ids.contains(&at.row.id)).map_or(0, |at| at + 1);
            if older {
                here.truncate(shown);
            }
            ids.retain(|id| here.iter().all(|at| at.row.id != *id));
            gone.extend(ids);
        }
        let gone: Vec<String> = gone.into_iter().map(key).collect();
        let here = said(core, thread, here);
        change(core, chat, None, here, &gone.iter().map(String::as_str).collect::<Vec<_>>());
    }
}

/// Takes in what is new in a chat, what is gone, and whether there are older messages, where that is said: as they are read.
fn change(core: &mut Core, chat: u32, older: Option<bool>, put: Vec<(i64, Said)>, gone: &[&str]) {
    let now = core.now;
    let Some(page) = core.open_chats.of(chat) else { return };
    let mut news = page.rows.change_at(put, gone, now);
    let first = !page.known && older.is_some();
    page.known |= first;
    let had = page.older;
    page.older = older.unwrap_or(had);
    if page.known {
        page.rows.place_lines(page.older, now);
    }
    if let Some(had) = page.news.take() {
        news.settled.splice(..0, had.settled);
        news.play.splice(..0, had.play);
        news.fresh = news.fresh.or(had.fresh);
    }
    if first || had != page.older || news != News::default() {
        page.news = Some(news);
    }
    plan(core);
}

/// Wakes when a message that is on its way has been for too long.
fn plan(core: &mut Core) {
    match core.open_chats.all.iter().filter_map(|it| it.rows.wake()).min() {
        Some(at) => core.later(WAKE, at - core.now, |core| {
            let chats: Vec<u32> = core.open_chats.all.iter().map(|it| it.chat).collect();
            chats.into_iter().for_each(|chat| change(core, chat, None, vec![], &[]));
        }),
        None => core.not_later(WAKE),
    }
}
