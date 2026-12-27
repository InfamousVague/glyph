//! Conversations with friends by username, and the person's notes to themself: what comes and what goes, each kept once,
//! what has been read, and what the account's other devices are handed.
//!
//! The same message can come here by several ways and at several times: from the friend, as a copy from another device of
//! the account, and in the history such a device hands over. Knowing it again is most of what is done here
//! ([`Chats::held`], [`same_moment`]).
//!
//! Who is a friend is told by whoever runs the core, until that is known here too.
mod carry;
pub(crate) mod copies;
#[cfg(not(target_family = "wasm"))]
mod database;
mod marks;
mod shelf;
pub mod standalone;

use crate::account;
use crate::blocks::{Block, take_own};
use crate::calls::Refusal;
use crate::friends::{chats_closed, chats_opened, read_here};
use crate::linked::linked_closed;
use crate::running::{Core, Engine};
use crate::search;
use crate::spaces::room::Rooms;
use crate::{calls, wire};
#[cfg(not(target_family = "wasm"))]
use database::left_over;
#[cfg(not(target_family = "wasm"))]
pub use database::{FIRST_READ, ON_THE_WAY, TABLES};
use marks::{ChatMark, Marks};
use sha2::{Digest, Sha256};
pub use shelf::{ChatState, on_a_calendar};
use shelf::{Head, Memory, STEP, Shelf};
pub use shelf::{Placed, Row};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::{Deref, DerefMut};

wire! {
    /// Handle and retry policy for one outgoing message. Never persisted or sent to a peer.
    pub struct UsernameOffer {
        pub thread: i64,
        pub instance: u32,
        pub owner: u32,
        pub address: String,
        pub tries: i64,
        pub every_us: i64,
    }
    /// A conversation as the list has it.
    pub struct ChatLine {
        pub id: i64,
        /// The friend's `@username`.
        pub address: String,
        /// Another number whenever something in it changed that its page shows.
        pub rev: u32,
        pub made: i64,
        /// The last message in it, of a very long one the start.
        pub last: Option<ChatRow>,
        pub unread: bool,
        /// What was written up to then has been read, on this device or another of the account's.
        pub read_at: i64,
        pub archived: bool,
        pub pinned: bool,
        pub muted: bool,
        pub draft: Option<String>,
    }
    pub struct ChatList {
        /// Whether this is all of it, and not only what changed.
        pub whole: bool,
        /// Another number whenever the list itself changed.
        pub rev: u32,
        pub chats: Vec<ChatLine>,
        /// The conversations that are no longer there.
        pub gone: Vec<i64>,
    }
    /// One message, or a line about a call.
    pub struct ChatRow {
        pub id: i64,
        pub body: String,
        /// When it was written, in milliseconds.
        pub at: i64,
        /// Whether it is the person's own.
        pub out: bool,
        pub state: ChatState,
        /// What a line that is no message is about: `call`.
        pub notice: Option<String>,
    }
    /// How it went to open the conversations.
    pub struct ChatsBegun {
        /// Whether `record` could be read, where one was given.
        pub read: bool,
        /// How many bytes of room there have to be on the disk first, where there are too few. The conversations are not
        /// open then, and all is as it was.
        pub needs: Option<i64>,
    }
    /// Where a message that came is kept.
    pub struct ChatKept {
        pub thread: i64,
        /// When it is kept as written, which is later than it says where it is news to someone who has read further.
        pub at: i64,
        /// Whether it was not here before.
        pub added: bool,
        /// Whether the person is to be told: it is new, and the conversation unread and not muted.
        pub tell: bool,
    }
    /// The friend's messages nobody has read yet.
    pub struct ChatUnread {
        pub total: u32,
        /// The newest of them, the oldest first.
        pub rows: Vec<ChatRow>,
    }
    /// A message as the devices of an account hand it to one another.
    pub struct PastRow {
        pub body: String,
        pub at: i64,
        pub out: bool,
        /// Its own name; empty where it has none.
        pub mid: String,
        /// When the device that hands it over kept it.
        pub kept: i64,
    }
    pub struct PastChat {
        pub address: String,
        /// Oldest first.
        pub rows: Vec<PastRow>,
    }
}

// Keep the first Android wake short enough to leave time for delivery.
// The import runs only for a history smaller than this many bytes.
const SCREENLESS_LIMIT: u64 = 1024 * 1024;

calls! {
    now {
        /// The order that puts `times` oldest first, those of one moment staying as they were.
        pub fn oldest_first(times: Vec<i64>) -> Vec<u32> {
            let mut order: Vec<u32> = (0..times.len() as u32).collect();
            order.sort_unstable_by_key(|&i| (times[i as usize], i));
            order
        }
    }
    aside {
        /// Whether an older version left conversations in the file `old_form` that are to be taken in as those in the
        /// database at `file` are opened ([`chats_begin`]), which can be long work.
        pub fn chats_left_over(file: &str, old_form: &str) -> bool {
            left_over(file.as_ref(), old_form.as_ref())
        }
        /// Whether an Android start with no screen should wait for one before opening chats.
        /// Look only at the prefix and size. A large export beside its own database needs no import.
        pub fn chats_need_screen(file: &str, old_form: &str) -> bool {
            chats_left_over(file, old_form) && std::fs::metadata(old_form).is_ok_and(|it| it.len() >= SCREENLESS_LIMIT)
        }
    }
    turn {
        /// Opens the conversations kept in the database at `file`; without one, those in the blocks the core began with,
        /// and what changes is handed over as such. Their numbers start from `base`. A database that is damaged is put
        /// aside beside its place, and a new one begun. `again`: a turn failed since they were opened.
        ///
        /// Before the core had them they were one JSON text, and an older version of the app that is put back reads and
        /// writes them so. The file `old_form` has that ([`chats_keep_old_form`]), or in a browser the block `old`; it is
        /// where a new database begins from, and what another has written there is taken in. So is `record`, which such a
        /// version left somewhere else, in the file `record_file` where there are files: once they are open, all that was in
        /// it is in the old form too, and it is needed no more. One that can't be read in its own place is put aside.
        pub fn chats_begin(
            core: &mut Core, file: Option<&str>, old_form: Option<&str>, base: i64, record: Option<&[u8]>, record_file: Option<&str>, again: bool,
        ) -> Result<ChatsBegun, Refusal> {
            // Let go of first: a database is open once.
            chats_end(core);
            match Refusal::of(|| begin(core, file, old_form, base, record, record_file, again)) {
                Ok(read) => {
                    chats_opened(core);
                    search::opened(core);
                    Ok(ChatsBegun { read, needs: None })
                }
                Err(why) => {
                    chats_end(core);
                    let (left, room) = old_form.map_or((0, None), size_and_room);
                    let needs = room_for(record.map_or(left, |it| it.len() as u64));
                    // A full disk goes by other names too: that a file can't be opened, or can't be written.
                    let is_full = why.is_full() || room.is_some_and(|room| room < needs);
                    if is_full { Ok(ChatsBegun { read: true, needs: Some(needs as i64) }) } else { Err(why) }
                }
            }
        }
        /// Lets go of them and of the file they are in, and so of all else that is in it.
        pub fn chats_end(core: &mut Core) {
            crate::notices::chats_closed(core);
            chats_closed(core);
            search::closed(core);
            *core.chats = Chats::default();
            *core.rooms = Rooms::default();
            core.none_later("assistant/");
            core.assistants.close();
            linked_closed(core);
            #[cfg(not(target_family = "wasm"))]
            drop(core.database.take());
        }
        /// All of them in the form they had before.
        pub fn chats_export(core: &mut Core) -> Vec<u8> {
            core.chats.export()
        }
        /// The host notifies the core of its lifecycle even if there is no friends account.
        pub fn chats_visible(core: &mut Core, visible: bool) {
            core.copies_hidden = !visible;
            copies::schedule(core);
            if !visible {
                copies::save(core, crate::time::HOUR);
            }
        }
        /// Before a quit or a change of database, even a large pending copy must be written.
        pub fn chats_finish(core: &mut Core) {
            copies::save(core, 0);
        }
        /// Save changes. Only a large repeated write waits for the remaining interval.
        pub fn chats_keep_old_form(core: &mut Core, after: i64) {
            if !core.chats.are_open() { return; }
            // Restore a removed copy at the next ordinary interval. A failed
            // existence check must not be mistaken for a missing file.
            let missing = !core.chats.shelf.copy.dirty && core.chats.shelf.old_form_missing()
                && core.chats.shelf.note(EXPORTED).is_none_or(|at| !(0..after).contains(&core.now.saturating_sub(at)));
            if missing || core.chats.behind || core.is_later(FORGET) || core.chats.shelf.copy.write(core.now, after) {
                keep_old_form(core);
            }
            core.chats.shelf.empty_log();
        }
        /// Tells who the friends are: the usernames of those who said yes, and all that are in the list for any reason.
        /// Whether two conversations became one, where a friend was known by another name for a while.
        pub fn chats_friends(core: &mut Core, yes: Vec<&str>, all: Vec<&str>) -> bool {
            core.chats.friends = yes.iter().map(|name| name.to_lowercase()).collect();
            core.chats.join(&all, core.now)
        }
        /// Tells whether the person's notes to themself are kept here.
        pub fn chats_notes(core: &mut Core, here: bool) {
            core.chats.notes = here;
            if here && core.chats.are_open() {
                core.chats.thread(NOTES, core.now);
            }
        }
        /// Something a friend wrote. `fresh`: it comes from the friend, and is news whatever its time says; else it is
        /// a copy another device of the account passed on. `mid` is its own name, and one that is here is not kept again.
        pub fn chat_in(core: &mut Core, address: &str, body: &str, at: i64, fresh: bool, mid: Option<&str>) -> ChatKept {
            let now = core.now;
            let chats = &mut *core.chats;
            let t = chats.thread(address, now);
            let mut row = Row::said(body, at, false, ChatState::Received, mid);
            if let Some(had) = chats.held(t, &row, now) {
                return ChatKept { thread: chats.all[t].head.id, at: had.at, added: false, tell: false };
            }
            if fresh {
                row.at = chats.news_at(t, row.at);
            }
            let at = row.at;
            let row = chats.new_row(row, now);
            chats.insert(t, row);
            came(core, t, at, false);
            let head = &core.chats.changed(t).head;
            ChatKept { thread: head.id, at, added: true, tell: head.unread && !head.muted }
        }
        /// Something the person wrote; the row it is. `at`: when, for one written on another device of the account, whose
        /// `state` it then has.
        pub fn chat_out(core: &mut Core, address: &str, body: &str, at: Option<i64>, mid: Option<&str>, state: Option<ChatState>) -> i64 {
            let now = core.now;
            let chats = &mut *core.chats;
            let t = chats.thread(address, now);
            let row = Row::said(body, at.unwrap_or(now), true, state.unwrap_or(ChatState::Sending), mid);
            if let Some(had) = chats.held(t, &row, now) {
                // Answered all the same: what came before the answer has been read, however it came to be here.
                if had.out && chats.read_to(t, had.at) {
                    chats.changed(t);
                }
                return had.id;
            }
            let row = chats.new_row(row, now);
            let (id, written) = (row.id, row.at);
            match at {
                None => chats.append(t, row),
                Some(_) => chats.insert(t, row),
            }
            chats.all[t].head.draft = None;
            chats.read_to(t, written);
            chats.changed(t);
            id
        }
        /// Resolve the conversation before the first send, just like the original adapter.
        pub fn chat_offer(core: &mut Core, address: &str, empty: bool, tries: Option<i64>, every_us: Option<i64>) -> Option<UsernameOffer> {
            if empty { return None; }
            let t = core.chats.thread(address, core.now);
            let chat = &core.chats.all[t];
            Some(UsernameOffer {
                thread: chat.head.id, instance: chat.instance,
                owner: core.notices.delivery_owner(), address: chat.head.address.clone(),
                tries: tries.unwrap_or(1), every_us: every_us.unwrap_or(1_000_000),
            })
        }
        /// A retry is another offer to send. Resolve its handle again after every
        /// wait, including an account switch that did not close the phone store.
        pub fn chat_offer_current(core: &mut Core, offer: UsernameOffer) -> bool {
            offer.owner == core.notices.delivery_owner()
                && core.chats.reply_source(offer.thread).is_some_and(|(address, _, instance)| {
                    instance == offer.instance && address == offer.address
                })
        }
        /// A late send failure belongs only to the original conversation. Its numeric
        /// id may already have been reused after deletion.
        pub fn chat_not_sent(core: &mut Core, offer: UsernameOffer, body: &str) -> bool {
            if offer.owner != core.notices.delivery_owner() || !core.chats.are_open() { return false; }
            let now = core.now;
            let chats = &mut *core.chats;
            // A composer send may finish after its page deleted the thread.
            // Preserve its old result. An interrupted retry must tell its caller.
            let Some(t) = chats.at(offer.thread) else { return offer.tries <= 1 };
            if chats.all[t].instance != offer.instance || chats.all[t].head.address != offer.address {
                return offer.tries <= 1;
            }
            let row = Row { id: chats.next_id(), ..Row::said(body, now, true, ChatState::Failed, None) };
            chats.append(t, row);
            chats.changed(t);
            true
        }
        /// What became of a message of the person's. That it was sent is news only of one on its way: another device
        /// that passes it back knows no more than that it went.
        pub fn chat_state(core: &mut Core, id: i64, state: ChatState) {
            let now = core.now;
            let chats = &mut *core.chats;
            let Some(mut at) = chats.shelf.row(id) else { return };
            if state == ChatState::Sent && at.row.state != ChatState::Sending {
                return;
            }
            let was = at.row.handed();
            at.row.state = state;
            // Kept from when it first went: until then it is handed to no other device, and one that caught up
            // meanwhile would never hear of it.
            if !was && at.row.handed() {
                at.row.kept = Some(chats.kept_now(now));
            }
            chats.shelf.put(&at);
            let t = chats.at(at.thread).expect("a row's conversation");
            chats.changed(t);
        }
        /// Takes back a message that is still on its way.
        pub fn chat_take_back(core: &mut Core, id: i64) {
            if core.chats.shelf.row(id).is_some_and(|at| at.row.state == ChatState::Sending) {
                chat_delete_row(core, id);
            }
        }
        /// Takes a message away, whatever became of it. Whether it was here.
        pub fn chat_delete_row(core: &mut Core, id: i64) -> bool {
            let Some(at) = core.chats.shelf.row(id) else { return false };
            core.chats.shelf.drop_row(&at);
            let t = core.chats.at(at.thread).expect("a row's conversation");
            core.chats.changed(t);
            core.later(FORGET, SOON, keep_old_form);
            true
        }
        /// A line about a call. One that was missed is unread.
        pub fn chat_call(core: &mut Core, address: &str, body: &str, at: i64, out: bool) {
            let now = core.now;
            let chats = &mut *core.chats;
            let t = chats.thread(address, now);
            let state = if out { ChatState::Sent } else { ChatState::Received };
            let mut row = Row { id: chats.next_id(), notice: Some(CALL.into()), ..Row::said(body, at, out, state, None) };
            if !out {
                row.at = chats.news_at(t, row.at);
            }
            let at = row.at;
            chats.append(t, row);
            if !out {
                came(core, t, at, false);
            }
            core.chats.changed(t);
        }
        /// The conversation with `address`, made where there is none.
        pub fn chat_with(core: &mut Core, address: &str) -> i64 {
            let t = core.chats.thread(address, core.now);
            core.chats.all[t].head.id
        }
        /// The newest `most` rows, the newest first; all of them where that is 0.
        pub fn chat_rows(core: &mut Core, thread: i64, most: u32) -> Vec<ChatRow> {
            let most = if most == 0 { usize::MAX } else { most as usize };
            core.chats.shelf.before(thread, i64::MAX, most).into_iter().map(|at| shown(at.row)).collect()
        }
        /// What the friend wrote that nobody has read yet, and the newest `most` of it.
        pub fn chat_unread(core: &mut Core, thread: i64, most: u32) -> ChatUnread {
            let chats = &mut *core.chats;
            let Some(t) = chats.at(thread) else { return ChatUnread { total: 0, rows: Vec::new() } };
            let mut rows = chats.shelf.written(thread, false, chats.all[t].head.read_at + 1, i64::MAX, usize::MAX);
            rows.retain(|at| at.row.notice.is_none());
            rows.sort_unstable_by_key(|at| at.place);
            let total = rows.len();
            let rows = rows.drain(total.saturating_sub(most as usize)..).map(|at| shown(at.row)).collect();
            ChatUnread { total: total as u32, rows }
        }
        /// The conversation in front of the person, what comes into it being read as it comes; none, or another's number.
        pub fn chat_open(core: &mut Core, thread: i64) {
            core.chats.open = thread;
        }
        /// The person has read a conversation up to its newest message. The account's other devices are told.
        pub fn chat_read(core: &mut Core, thread: i64) {
            let chats = &mut *core.chats;
            let Some(t) = chats.at(thread) else { return };
            let newest = chats.newest(t);
            let moved = chats.read_to(t, newest);
            if std::mem::take(&mut chats.all[t].head.unread) || moved {
                let head = chats.changed(t).head.clone();
                read_here(core, &head.address, head.read_at);
            }
        }
        /// Another device of the account has read a conversation up to `at`. Whether that is news here.
        pub fn chat_read_up_to(core: &mut Core, address: &str, at: i64) -> bool {
            let (now, at) = (core.now, on_a_calendar(at));
            let chats = &mut *core.chats;
            if !address.starts_with('@') || at <= 0 || (chats.with(address).is_none() && !chats.is_friend(address)) {
                return false;
            }
            let t = chats.thread(address, now);
            let moved = chats.read_to(t, at);
            if moved {
                chats.changed(t);
            }
            moved
        }
        /// Puts a conversation in the archive, pins it or mutes it, or no longer.
        pub fn chat_mark(core: &mut Core, thread: i64, mark: ChatMark, on: bool) {
            let now = core.now;
            let chats = &mut *core.chats;
            let Some(t) = chats.at(thread) else { return };
            let from = if mark == ChatMark::Archived { chats.newest_in(t) } else { 0 };
            let head = &mut chats.all[t].head;
            *flag(head, mark) = on;
            chats.marks.say(mark, &head.address, on, now, from);
            chats.changed(t);
            keep_marks(core);
        }
        /// Notes how the conversations stood before the person's words on them were kept.
        pub fn chats_find_marks(core: &mut Core) {
            let chats = &mut *core.chats;
            let mut new = false;
            for t in 0..chats.all.len() {
                let head = chats.all[t].head.clone();
                if !head.address.starts_with('@') {
                    continue;
                }
                // Notes are pinned by the app itself, so only their being unpinned is anybody's word.
                if head.pinned != (head.address == NOTES) {
                    new |= chats.marks.found(ChatMark::Pinned, &head.address, head.pinned, 1);
                }
                if head.muted {
                    new |= chats.marks.found(ChatMark::Muted, &head.address, true, 1);
                }
                if head.archived {
                    let at = chats.newest_in(t);
                    new |= chats.marks.found(ChatMark::Archived, &head.address, true, at);
                }
            }
            if new {
                keep_marks(core);
            }
        }
        /// Keeps what is half written in a conversation; nothing, where it is empty.
        pub fn chat_draft(core: &mut Core, thread: i64, text: &str) {
            let Some(t) = core.chats.at(thread) else { return };
            let draft = Some(text.to_owned()).filter(|text| !text.is_empty());
            if core.chats.all[t].head.draft != draft {
                core.chats.all[t].head.draft = draft;
                core.chats.set(t);
            }
        }
        pub fn chats_delete(core: &mut Core, threads: Vec<i64>) {
            let had = core.chats.all.len();
            for thread in threads {
                if let Some(t) = core.chats.at(thread) {
                    core.chats.remove(t);
                }
            }
            if core.chats.all.len() != had {
                core.chats.rev += 1;
                core.later(FORGET, SOON, keep_old_form);
            }
        }
        /// What is held here of the conversations with friends, for another device of the account: the newest `most` of
        /// each, of those this device kept at or after `since` and before `before`. All of them where nothing is said.
        pub fn chats_history(core: &mut Core, most: Option<u32>, since: Option<i64>, before: Option<i64>) -> Vec<PastChat> {
            core.chats.history(most.map_or(usize::MAX, |most| most as usize), since.unwrap_or(i64::MIN), before.unwrap_or(i64::MAX))
        }
        /// Keeps what another device of the account holds of a conversation, [`HANDED`] rows at most, each in its place
        /// and none twice. `read_at` is how far that device has read it, where it says. How many were new.
        pub fn chat_keep_history(core: &mut Core, address: &str, rows: Vec<PastRow>, read_at: Option<i64>) -> u32 {
            let (now, chats, read_at) = (core.now, &mut core.chats, read_at.map(on_a_calendar));
            assert!(chats.shelf.shelf.is_some(), "{SHUT}");
            if !chats.hands_over(address) {
                return 0;
            }
            if rows.is_empty() {
                read_at.map(|at| chat_read_up_to(core, address, at));
                return 0;
            }
            let t = chats.thread(address, now);
            let fresh = chats.not_held(t, &rows[..rows.len().min(HANDED)], now);
            let marked = read_at.is_some_and(|at| chats.read_to(t, at));
            let (new, came_in) = (fresh.len() as u32, fresh.iter().filter(|row| !row.out).map(|row| row.at).max());
            if new > 0 {
                chats.straighten(t);
                for row in fresh {
                    chats.insert(t, row);
                }
                if let Some(at) = came_in.filter(|_| read_at.is_some()) {
                    came(core, t, at, true);
                }
            }
            if new > 0 || marked {
                core.chats.changed(t);
            } else {
                core.chats.set(t);
            }
            new
        }
    }
    feed {
        /// Every conversation there is.
        pub fn chats(core: &Core, first: bool) -> Option<ChatList> {
            let line = |it: &Chat| {
                let head = it.head.clone();
                ChatLine {
                    id: head.id,
                    address: head.address,
                    rev: it.rev,
                    made: head.made,
                    last: it.last.clone(),
                    unread: head.unread,
                    read_at: head.read_at,
                    archived: head.archived,
                    pinned: head.pinned,
                    muted: head.muted,
                    draft: head.draft,
                }
            };
            let Chats { shelf, all, gone, rev, .. } = &*core.chats;
            shelf.shelf.as_ref()?;
            let chats: Vec<_> = all.iter().filter(|it| first || it.news).map(line).collect();
            (first || !chats.is_empty() || !gone.is_empty()).then(|| ChatList { whole: first, rev: *rev, chats, gone: gone.clone() })
        }
    }
}

/// The person's word on a conversation.
pub struct ChatSaid {
    /// The mark and the address, as in `pinned:@maya`.
    pub name: String,
    /// When it was said; below 0 where it was taken off.
    pub at: i64,
}
/// Takes the account's words on the conversations, the newer of each and this device's being what stands.
pub fn chats_take_marks(core: &mut Core, said: Vec<ChatSaid>) {
    let chats = &mut *core.chats;
    let fresh: HashSet<_> = said.into_iter().filter(|it| chats.marks.take(&it.name, on_a_calendar(it.at))).map(|it| it.name).collect();
    if fresh.is_empty() {
        return;
    }
    let mut changed = false;
    for t in 0..chats.all.len() {
        let address = &chats.all[t].head.address;
        if ChatMark::ALL.iter().any(|mark| fresh.contains(&marks::name(*mark, address))) && chats.marked(t) {
            chats.set(t);
            changed = true;
        }
    }
    chats.rev += u32::from(changed);
    keep_marks(core);
}

/// What a line about a call says it is about, which is all a conversation has beside messages.
pub const CALL: &str = "call";
/// The address of the person's notes to themself.
pub const NOTES: &str = "@:notes";
/// What the person's words on them are kept under.
const MARKS: &str = "chat_marks";
/// Noted once what was kept before the core had them is here.
const IMPORTED: &str = "imported";
/// Noted as they are kept in the form they had before.
const EXPORTED: &str = "exported";
const EXPORTED_THROUGH: &str = "exported through";
/// Which text in that form was taken in last, so that none is twice.
const TAKEN: &str = "taken";
/// What was deleted is not to stay in that form, and several that are deleted together are left out of it at once.
const FORGET: &str = "forget";
const SOON: i64 = 1000;
/// How far past the next number an older version begins to number what is written there. What comes here after the old form
/// was written has other numbers then, and one that is kept by itself never stands for two messages.
const APART: i64 = 1_000_000;
/// The most taken from one handover.
pub const HANDED: usize = 300;
/// How close two that say the same are where they are one message, in milliseconds.
const NEAR: i64 = 5000;
/// The same for what a friend wrote, where the later of the two times is one a device of the account made.
const NEAR_IN: i64 = 10 * crate::time::MINUTE;
/// How a message ends that was cut to fit its part of a handover.
pub const CUT: &str = "… (cut: the whole message is on your other device)";
/// As much of a message as the list is given.
const SHOWN: usize = 2000;

/// The conversations of a core that is running.
#[derive(Default)]
pub struct Chats {
    shelf: Desk,
    all: Vec<Chat>,
    marks: Marks,
    /// The usernames of the friends, in small letters.
    friends: HashSet<String>,
    notes: bool,
    open: i64,
    base: i64,
    /// The next row's number, and the last time one was kept at.
    next: i64,
    last_kept: i64,
    rev: u32,
    /// Whether the old form could not be written when it was to be.
    behind: bool,
    /// The conversations taken away in this turn.
    gone: Vec<i64>,
}

/// Where they stand, once they are open. Until then, and where they could not be opened, what is asked of them fails: a
/// message is never taken in and kept nowhere, and a core that failed is opened again.
#[derive(Default)]
struct Desk {
    copy: copies::CopyPlan,
    shelf: Option<Box<dyn Shelf>>,
    /// The rows that this turn put or took away, by their conversation.
    moved: BTreeMap<i64, BTreeSet<i64>>,
}

const SHUT: &str = "the conversations are not open";

impl Deref for Desk {
    type Target = Box<dyn Shelf>;
    fn deref(&self) -> &Self::Target {
        self.shelf.as_ref().expect(SHUT)
    }
}
impl DerefMut for Desk {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.shelf.as_mut().expect(SHUT)
    }
}
impl Desk {
    fn over(mut shelf: impl Shelf + 'static) -> Self {
        let copy = copies::CopyPlan::opened(shelf.note(copies::SIZE), shelf.note(EXPORTED));
        Self { copy, shelf: Some(Box::new(shelf)), moved: BTreeMap::new() }
    }
    fn edited(&mut self) {
        if !self.copy.dirty {
            self.set_note(copies::SIZE, -1);
            self.copy.dirty = true;
        }
    }
    fn set_head(&mut self, head: &Head) {
        self.edited();
        self.deref_mut().set_head(head);
    }
    fn drop_head(&mut self, thread: i64) {
        self.edited();
        self.deref_mut().drop_head(thread);
    }
    fn put(&mut self, at: &Placed) {
        self.edited();
        self.moved.entry(at.thread).or_default().insert(at.row.id);
        self.deref_mut().put(at);
    }
    fn drop_row(&mut self, at: &Placed) {
        self.edited();
        self.moved.entry(at.thread).or_default().insert(at.row.id);
        self.deref_mut().drop_row(at.row.id);
    }
}

/// A conversation, with what of it is held at hand.
struct Chat {
    instance: u32,
    head: Head,
    last: Option<ChatRow>,
    rev: u32,
    /// Whether this turn changed its line.
    news: bool,
}

impl Chat {
    fn new(head: Head) -> Self {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(1);
        Self { instance: NEXT.fetch_add(1, Ordering::Relaxed), head, last: None, rev: 0, news: false }
    }
}

#[cfg(not(target_family = "wasm"))]
fn open(core: &mut Core, file: Option<&str>, old_form: Option<&str>, again: bool) -> Result<Desk, Refusal> {
    let Some(file) = file else { return in_memory(&mut core.blocks) };
    let file = crate::database::Database::open(Some(file.as_ref()), core.now, again)?;
    core.database = Some(file.clone());
    Ok(Desk::over(database::Database::over(file, old_form.map(AsRef::as_ref))))
}
#[cfg(target_family = "wasm")]
fn open(core: &mut Core, _: Option<&str>, _: Option<&str>, _: bool) -> Result<Desk, Refusal> {
    in_memory(&mut core.blocks)
}
fn in_memory(blocks: &mut Vec<Block>) -> Result<Desk, Refusal> {
    let kept = Memory::from(&take_own(blocks, shelf::is_own)).ok_or_else(|| Refusal("what was kept can't be read".into()))?;
    Ok(Desk::over(kept))
}
#[cfg(target_family = "wasm")]
fn left_over(_: &std::path::Path, _: &std::path::Path) -> bool {
    false
}

/// Opens them and takes in what an older version left. Whether `record` could be read.
fn begin(
    core: &mut Core,
    file: Option<&str>,
    old_form: Option<&str>,
    base: i64,
    record: Option<&[u8]>,
    record_file: Option<&str>,
    again: bool,
) -> Result<bool, Refusal> {
    let now = core.now;
    let mut chats = Chats::on(open(core, file, old_form, again)?, base, Marks::kept(core.kept(MARKS)));
    #[cfg(test)]
    tests::checkpoint("database-open");
    let read = record.map(|record| chats.take_in(record, record_file, now)).transpose()?;
    // A browser has blocks and its own export, but never a database to mark as imported.
    let database = file.is_some() && !cfg!(target_family = "wasm");
    let first = chats.shelf.note(if database { IMPORTED } else { EXPORTED }).is_none();
    if chats.catch_up(first, read == Some(true), now)? {
        // Kept before the old form is written over, so that what an older version left is always in one of the two.
        #[cfg(not(target_family = "wasm"))]
        if let Some(db) = &core.database {
            db.flush()?;
        }
        #[cfg(test)]
        tests::checkpoint("import-committed");
        chats.leave_for_older(read == Some(true), now)?;
        // TAKEN belongs with the rows, so a retry won't duplicate them. Only mark the
        // database complete once the older app also has a copy it can read.
        if database && first && read != Some(false) {
            chats.shelf.set_note(IMPORTED, now);
        }
        keep(core);
    }
    #[cfg(test)]
    tests::checkpoint("export-committed");
    *core.chats = chats;
    Ok(read != Some(false))
}
/// In the middle of a turn, so that a disk with too little room is found here.
#[cfg(not(target_family = "wasm"))]
fn keep(core: &Core) {
    if let Some(database) = &core.database {
        database.commit();
    }
}
#[cfg(target_family = "wasm")]
fn keep(_: &Core) {}

/// How much room there is to be for a text of this length to be taken in with ease. It is in the database, and in the log
/// of that until it is emptied, for up to 1.7 times as much each; then in the old form beside the one there is.
fn room_for(text: u64) -> u64 {
    4 * text + (1 << 20)
}
/// Of what is at `path`, and how much its disk has for more, where that can be told.
#[cfg(not(target_family = "wasm"))]
fn size_and_room(path: &str) -> (u64, Option<u64>) {
    (std::fs::metadata(path).map_or(0, |it| it.len()), crate::database::room_beside(path.as_ref()))
}
#[cfg(target_family = "wasm")]
fn size_and_room(_: &str) -> (u64, Option<u64>) {
    (0, None)
}

fn shown(row: Row) -> ChatRow {
    ChatRow { id: row.id, body: row.body, at: row.at, out: row.out, state: row.state, notice: row.notice }
}

fn past(row: Row) -> PastRow {
    PastRow { kept: row.kept_at(), body: row.body, at: row.at, out: row.out, mid: row.mid.unwrap_or_default() }
}

fn flag(head: &mut Head, mark: ChatMark) -> &mut bool {
    match mark {
        ChatMark::Pinned => &mut head.pinned,
        ChatMark::Muted => &mut head.muted,
        ChatMark::Archived => &mut head.archived,
    }
}

fn keep_marks(core: &mut Core) {
    core.keep(MARKS, core.chats.marks.to_keep());
    account::touched(core);
}

fn keep_old_form(core: &mut Core) {
    core.not_later(FORGET);
    // Where it can't be done, the next time does as well.
    let _ = core.chats.keep_old_form(core.now);
}

/// Something of the friend's written at `at` is in a conversation now: read as it comes where that is in front of the
/// person, unread where it is newer than what has been read.
///
/// News brings an archived conversation back to the list, and so does what was written after it was archived, though
/// another device read it first: it came back there as it was written. What is `past` was handed over by another
/// device. Archived over there after it came, it was there to be seen; archived here, where it had not come yet, it
/// is news, and the other devices are told that the conversation is back.
fn came(core: &mut Core, t: usize, at: i64, past: bool) {
    let chats = &mut *core.chats;
    let newest_in = chats.newest_in(t);
    let head = &mut chats.all[t].head;
    let archived = chats.marks.of(ChatMark::Archived, &head.address).unwrap_or(0);
    let news = at > head.read_at;
    let mut said = false;
    if past && archived > 0 && at <= archived {
        if news && head.archived && chats.marks.said_here(ChatMark::Archived, &head.address) {
            head.archived = false;
            chats.marks.say(ChatMark::Archived, &head.address, false, core.now, newest_in);
            said = true;
        }
    } else if news || (archived > 0 && at > archived) {
        head.archived = false;
    }
    if head.id == chats.open {
        if chats.read_to(t, at) {
            let head = chats.all[t].head.clone();
            read_here(core, &head.address, head.read_at);
        }
    } else if news {
        head.unread = true;
    }
    if said {
        keep_marks(core);
    }
}

/// Whether two that say the same, written at `a` and at `b`, can be one message where no name tells: near one another.
///
/// What a friend wrote can be further apart, where the later time is one a device of the account made: news is kept
/// just after what had been read, a millisecond after another row, and only on the device it came to first. Without
/// that sign, two that say "ok" minutes apart are two messages.
fn same_moment(a: i64, b: i64, out: bool, is_written: impl FnOnce(i64) -> bool) -> bool {
    let apart = (a - b).abs();
    apart <= NEAR || (!out && apart <= NEAR_IN && is_written(a.max(b) - 1))
}

/// During a handover only the names of already matched rows can change. Index nearby messages once for a run
/// of rows from the same side, instead of reading and copying the entire time range for each of those rows.
#[derive(Default)]
struct Nearby {
    center: Option<i64>,
    by_body: HashMap<String, Vec<Candidate>>,
}

struct Candidate {
    id: i64,
    at: i64,
    place: i64,
    named: bool,
}

impl Nearby {
    fn with_words(&mut self, shelf: &mut Desk, thread: i64, row: &Row) -> &[Candidate] {
        let span = if row.out { NEAR } else { NEAR_IN };
        if self.center.is_none_or(|center| (row.at - center).abs() > span) {
            self.center = Some(row.at);
            self.by_body.clear();
            for Placed { place, row, .. } in shelf.written(thread, row.out, row.at - 2 * span, row.at + 2 * span, usize::MAX) {
                if row.notice.is_none() {
                    let it = Candidate { id: row.id, at: row.at, place, named: row.mid.is_some() };
                    self.by_body.entry(row.body).or_default().push(it);
                }
            }
        }
        self.by_body.get(&row.body).map_or(&[], Vec::as_slice)
    }
}

/// Whether `cut`, a message cut short, is as much of `body` as fitted: that is the whole of it, or cut somewhere else.
fn cut_from(cut: &str, body: &str) -> bool {
    let (a, b) = (cut.strip_suffix(CUT).unwrap_or(cut), body.strip_suffix(CUT).unwrap_or(body));
    !a.is_empty() && !b.is_empty() && (b.starts_with(a) || (body.ends_with(CUT) && a.starts_with(b)))
}

impl Engine for Chats {
    fn commit(&mut self) -> Vec<Block> {
        self.shelf.shelf.as_mut().map_or_else(Vec::new, |shelf| shelf.commit())
    }
    fn settle(&mut self) {
        self.gone.clear();
        self.shelf.moved.clear();
        self.all.iter_mut().for_each(|it| it.news = false);
    }
}

impl Chats {
    pub fn are_open(&self) -> bool {
        self.shelf.shelf.is_some()
    }
    /// Whether this turn put or took away a row of it.
    pub fn moved(&self, thread: i64) -> bool {
        self.shelf.moved.contains_key(&thread) || self.gone.contains(&thread)
    }
    /// The conversations of which it did.
    pub fn moved_threads(&self) -> Vec<i64> {
        self.shelf.moved.keys().chain(&self.gone).copied().collect()
    }
    /// The rows it put, and the numbers of those that are no longer in it. Where the conversation itself is gone they were
    /// taken away one by one before.
    pub fn moved_rows(&mut self, thread: i64) -> (Vec<Placed>, Vec<i64>) {
        let (mut here, mut gone) = (Vec::new(), Vec::new());
        for id in self.shelf.moved.get(&thread).cloned().unwrap_or_default() {
            match self.shelf.row(id).filter(|at| at.thread == thread) {
                Some(at) => here.push(at),
                None => gone.push(id),
            }
        }
        (here, gone)
    }
    /// The last `most` rows of a conversation before a place, the newest first.
    pub fn before(&mut self, thread: i64, place: i64, most: usize) -> Vec<Placed> {
        self.shelf.before(thread, place, most)
    }
    pub fn row(&mut self, id: i64) -> Option<Row> {
        self.shelf.row(id).map(|at| at.row)
    }
    /// When the last of its messages that the person has read was written.
    pub fn read_at(&self, thread: i64) -> i64 {
        self.at(thread).map_or(0, |t| self.all[t].head.read_at)
    }
    /// What the list can read here instead of asking the phone for a second copy.
    pub fn list_texts(&self) -> impl Iterator<Item = (i64, &str, Option<&ChatRow>, Option<&str>)> {
        self.all.iter().map(|it| (it.head.id, it.head.address.as_str(), it.last.as_ref(), it.head.draft.as_deref()))
    }

    pub(crate) fn reply_source(&self, thread: i64) -> Option<(&str, i64, u32)> {
        let chat = &self.all[self.at(thread)?];
        Some((&chat.head.address, chat.head.made, chat.instance))
    }
    /// With whom a conversation is.
    pub fn address_of(&self, thread: i64) -> Option<&str> {
        self.at(thread).map(|t| self.all[t].head.address.as_str())
    }
    fn on(mut shelf: Desk, base: i64, marks: Marks) -> Self {
        let mut chats = Self { marks, base, open: -1, ..Self::default() };
        chats.next = shelf.note("next").unwrap_or(base + 1);
        chats.last_kept = shelf.note("last kept").unwrap_or(0);
        chats.all = shelf.heads().into_iter().map(Chat::new).collect();
        chats.shelf = shelf;
        for t in 0..chats.all.len() {
            chats.look_at_last(t);
        }
        chats
    }

    fn at(&self, thread: i64) -> Option<usize> {
        self.all.iter().position(|it| it.head.id == thread)
    }
    fn with(&self, address: &str) -> Option<usize> {
        let address = address.to_lowercase();
        self.all.iter().position(|it| it.head.address.to_lowercase() == address)
    }
    fn is_friend(&self, address: &str) -> bool {
        address.strip_prefix('@').is_some_and(|name| self.friends.contains(&name.to_lowercase()))
    }
    /// Whether the account's devices hand one another this conversation: with a friend of the account signed in to now,
    /// never of one that was signed in to before, and the person's notes.
    fn hands_over(&self, address: &str) -> bool {
        self.is_friend(address) || (address == NOTES && self.notes)
    }

    fn thread(&mut self, address: &str, now: i64) -> usize {
        self.with(address).unwrap_or_else(|| {
            // An odd number made from the address.
            let hash = address.to_lowercase().bytes().fold(0x811c_9dc5_u32, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193));
            self.new_thread(self.base + i64::from(hash & 0x3fff_ffff | 1), address, now)
        })
    }
    /// Begins a conversation by this number, or the next odd one that is not taken.
    fn new_thread(&mut self, mut id: i64, address: &str, now: i64) -> usize {
        while self.at(id).is_some() {
            id += 2;
        }
        let head = Head { id, address: address.into(), made: now, pinned: address == NOTES, ..Head::default() };
        self.all.push(Chat::new(head));
        let t = self.all.len() - 1;
        self.marked(t);
        self.set(t);
        t
    }

    fn remove(&mut self, t: usize) {
        let chat = self.all.remove(t);
        self.shelf.drop_head(chat.head.id);
        self.gone.push(chat.head.id);
    }

    /// Keeps what a conversation is beside its rows.
    fn set(&mut self, t: usize) {
        self.look_at_last(t);
        self.shelf.set_head(&self.all[t].head);
        self.all[t].news = true;
    }
    fn look_at_last(&mut self, t: usize) {
        let chat = &mut self.all[t];
        chat.last = self.shelf.before(chat.head.id, i64::MAX, 1).pop().map(|at| shown(at.row)).map(|mut row| {
            row.body.truncate(row.body.floor_char_boundary(SHOWN));
            row
        });
    }
    /// The same, and its page is to be drawn again.
    fn changed(&mut self, t: usize) -> &Chat {
        self.set(t);
        self.all[t].rev += 1;
        &self.all[t]
    }

    fn next_id(&mut self) -> i64 {
        self.next += 1;
        self.shelf.set_note("next", self.next);
        self.next - 1
    }
    /// When a row is kept: never the same time twice, and never back. So "all that was kept since" cuts between two
    /// rows wherever it is asked from. When a message was written can't say that: it may be long on its way.
    fn kept_now(&mut self, now: i64) -> i64 {
        self.last_kept = now.max(self.last_kept + 1);
        self.shelf.set_note("last kept", self.last_kept);
        self.last_kept
    }
    /// The row a message becomes that is kept now.
    fn new_row(&mut self, said: Row, now: i64) -> Row {
        Row { id: self.next_id(), kept: Some(self.kept_now(now)), ..said }
    }

    /// Puts a row after all others, whatever its time.
    fn append(&mut self, t: usize, row: Row) {
        let thread = self.all[t].head.id;
        if self.shelf.after(thread, row.at, false).is_some() {
            self.all[t].head.jumbled = true;
        }
        let place = self.shelf.before(thread, i64::MAX, 1).pop().map_or(0, |last| last.place + STEP);
        self.shelf.put(&Placed { thread, place, row });
    }

    /// Puts a row before the first that was written after it.
    fn insert(&mut self, t: usize, row: Row) {
        let Head { id: thread, jumbled, .. } = self.all[t].head;
        let Some(next) = self.shelf.after(thread, row.at, jumbled) else { return self.append(t, row) };
        let room = |chats: &mut Self| chats.shelf.before(thread, next, 1).pop().map_or(STEP, |before| next - before.place);
        if room(self) < 2 {
            self.make_room(thread, next);
        }
        let place = next - room(self) / 2;
        self.shelf.put(&Placed { thread, place, row });
    }

    /// Moves as few of the rows before `next` apart as leaves room between them all, and before it.
    fn make_room(&mut self, thread: i64, next: i64) {
        let mut most = 32;
        loop {
            let mut rows = self.shelf.before(thread, next, most + 1);
            let start = if rows.len() > most { rows.pop().map(|at| at.place) } else { None };
            let parts = rows.len() as i64 + 1;
            let step = start.map_or(STEP, |start| (next - start) / parts);
            if step >= STEP / 16 {
                for (at, n) in rows.iter_mut().zip(1..) {
                    at.place = next - step * n;
                    self.shelf.put(at);
                }
                return;
            }
            most *= 4;
        }
    }

    /// All rows of a conversation, in order.
    fn rows(&mut self, thread: i64) -> Vec<Placed> {
        let mut rows = self.shelf.before(thread, i64::MAX, usize::MAX);
        rows.reverse();
        rows
    }
    fn put_in_order(&mut self, rows: Vec<Placed>) {
        for (n, mut at) in rows.into_iter().enumerate() {
            let place = n as i64 * STEP;
            if at.place != place {
                at.place = place;
                self.shelf.put(&at);
            }
        }
    }
    /// Puts all rows in the order they were written in.
    fn straighten(&mut self, t: usize) {
        if std::mem::take(&mut self.all[t].head.jumbled) {
            let mut rows = self.rows(self.all[t].head.id);
            rows.sort_by_key(|at| at.row.at);
            self.put_in_order(rows);
        }
    }

    fn newest_of(&mut self, t: usize, out: bool) -> Option<i64> {
        self.shelf.written(self.all[t].head.id, out, i64::MIN, i64::MAX, 1).pop().map(|at| at.row.at)
    }
    fn newest_in(&mut self, t: usize) -> i64 {
        self.newest_of(t, false).unwrap_or(0)
    }
    /// When the newest thing in it was written; when it was made, where nothing is.
    fn newest(&mut self, t: usize) -> i64 {
        self.newest_of(t, false).max(self.newest_of(t, true)).unwrap_or(self.all[t].head.made)
    }
    fn is_written(&mut self, thread: i64, at: i64) -> bool {
        [false, true].into_iter().any(|out| !self.shelf.written(thread, out, at, at, 1).is_empty())
    }

    /// Moves how far it has been read forward, never back. Whether it moved.
    fn read_to(&mut self, t: usize, at: i64) -> bool {
        if at <= self.all[t].head.read_at {
            return false;
        }
        self.all[t].head.read_at = at;
        if self.all[t].head.unread && self.newest_in(t) <= at {
            self.all[t].head.unread = false;
        }
        true
    }

    /// When something that has just come from the friend is kept as written: as they say, or just after what has been
    /// read where their clock is behind. Else an answer would arrive read, above the message it answers.
    fn news_at(&self, t: usize, at: i64) -> i64 {
        at.max(self.all[t].head.read_at + 1)
    }

    /// The row of a message that is here already: the one kept under its name, whatever it says and whenever. Else the
    /// nearest that has no name, says the same and was written at the same moment, which takes the name. None is, of a
    /// message without a name.
    ///
    /// One of the person's own that never went is on its way again then, or went from another device.
    fn held(&mut self, t: usize, said: &Row, now: i64) -> Option<Row> {
        let (thread, mid) = (self.all[t].head.id, said.mid.as_deref()?);
        if let Some(had) = self.shelf.named(thread, mid) {
            return Some(had.row);
        }
        let mut near = self.alike(thread, said.at, said.out, |row| row.mid.is_none() && row.body == said.body, |_| false)?;
        near.row.mid = Some(mid.into());
        if near.row.state == ChatState::Failed && said.out {
            near.row.state = said.state;
            if near.row.handed() {
                near.row.kept = Some(self.kept_now(now));
            }
        }
        self.shelf.put(&near);
        self.set(t);
        Some(near.row)
    }

    /// The message nearest to `at` that is `like` it and of the same moment. `also` says of a time whether it is another
    /// row's, beside those that are here.
    fn alike(&mut self, thread: i64, at: i64, out: bool, like: impl Fn(&Row) -> bool, also: impl Fn(i64) -> bool) -> Option<Placed> {
        let within = if out { NEAR } else { NEAR_IN };
        let mut near = self.shelf.written(thread, out, at - within, at + within, usize::MAX);
        near.retain(|it| it.row.notice.is_none() && like(&it.row));
        near.sort_unstable_by_key(|it| ((it.row.at - at).abs(), it.place));
        near.into_iter().find(|it| same_moment(it.row.at, at, out, |time| also(time) || self.is_written(thread, time)))
    }

    /// Those of `rows` that are not here, as they will be kept. One that is here takes the name it is handed over with,
    /// and stands for one of them alone: two that say "ok" are two messages.
    fn not_held(&mut self, t: usize, rows: &[PastRow], now: i64) -> Vec<Row> {
        let thread = self.all[t].head.id;
        let state = |out| if out { ChatState::Sent } else { ChatState::Received };
        let rows: Vec<_> = rows.iter().map(|it| Row::said(&it.body, it.at, it.out, state(it.out), Some(&it.mid))).collect();
        let times: HashSet<i64> = rows.iter().map(|row| row.at).collect();
        // What each name stands for by now, whether or not that row keeps it.
        let mut names = HashSet::new();
        let mut taken = HashSet::new();
        let mut nearby = [Nearby::default(), Nearby::default()];
        let mut fresh = Vec::new();
        for mut row in rows.into_iter().filter(|row| !row.body.is_empty()) {
            let mid = row.mid.clone();
            if let Some(mid) = &mid {
                if names.contains(mid) {
                    continue;
                }
                if let Some(had) = self.shelf.named(thread, mid) {
                    taken.insert(had.row.id);
                    continue;
                }
            }
            let is_cut = row.body.ends_with(CUT);
            let candidates = nearby[usize::from(row.out)].with_words(&mut self.shelf, thread, &row);
            let same = candidates
                .iter()
                .filter(|had| !taken.contains(&had.id) && (mid.is_none() || !had.named))
                .filter(|had| same_moment(had.at, row.at, row.out, |time| times.contains(&time) || self.is_written(thread, time)));
            if let Some(had) = same.min_by_key(|had| ((had.at - row.at).abs(), had.place)) {
                taken.insert(had.id);
                if mid.is_some() && !is_cut {
                    let mut near = self.shelf.row(had.id).expect("a row found in this handover");
                    near.row.mid.clone_from(&mid);
                    self.shelf.put(&near);
                }
                names.extend(mid);
                continue;
            }
            if is_cut {
                // The message it was cut from is here: this device's own, handed back to it.
                let whole = |had: &Row| !taken.contains(&had.id) && cut_from(&row.body, &had.body);
                if let Some(near) = self.alike(thread, row.at, row.out, whole, |time| times.contains(&time)) {
                    taken.insert(near.row.id);
                    continue;
                }
                // Kept under no name: under its own it would be taken for the whole of it when that comes.
                row.mid = None;
            }
            fresh.push(self.new_row(row, now));
            names.extend(mid);
        }
        fresh
    }

    /// Puts a conversation as the person said. Whether that changed it. An archive from before the friend last wrote is
    /// over, and is not put back.
    fn marked(&mut self, t: usize) -> bool {
        let newest_in = self.newest_in(t);
        let head = &mut self.all[t].head;
        let was = head.clone();
        for &mark in ChatMark::ALL {
            match self.marks.of(mark, &head.address) {
                Some(said) if mark != ChatMark::Archived || said < 0 || newest_in <= said => *flag(head, mark) = said > 0,
                _ => {}
            }
        }
        *head != was
    }

    /// Joins the conversation kept under `@name@relay` into `@name`'s, where the friend is known as `name` alone now. A
    /// friend labelled by their relay for a while wrote into one of that name. Whether any was.
    fn join(&mut self, all: &[&str], now: i64) -> bool {
        let known: HashSet<String> = all.iter().map(|name| name.to_lowercase()).collect();
        let labelled: Vec<_> = self.all.iter().map(|it| (it.head.id, it.head.address.to_lowercase())).collect();
        let mut joined = false;
        for (id, address) in labelled {
            let Some((name, plain)) = address.strip_prefix('@').and_then(|name| Some((name, name.split_once('@')?.0))) else { continue };
            if plain.is_empty() || known.contains(name) || !known.contains(plain) {
                continue;
            }
            let into = self.thread(&format!("@{plain}"), now);
            let from = self.at(id).expect("one of the list");
            let thread = self.all[into].head.id;
            let mut rows = self.rows(thread);
            rows.extend(self.rows(id));
            rows.sort_by_key(|at| at.row.at);
            for (n, at) in rows.iter_mut().enumerate() {
                (at.thread, at.place) = (thread, n as i64 * STEP);
                self.shelf.put(at);
            }
            let gone = self.all[from].head.clone();
            let head = &mut self.all[into].head;
            head.unread |= gone.unread;
            head.read_at = head.read_at.max(gone.read_at);
            head.pinned |= gone.pinned;
            head.draft = head.draft.take().or(gone.draft);
            head.jumbled = false;
            self.changed(into);
            self.remove(from);
            joined = true;
        }
        self.rev += u32::from(joined);
        joined
    }

    pub fn history(&mut self, most: usize, since: i64, before: i64) -> Vec<PastChat> {
        let threads: Vec<_> =
            self.all.iter().map(|it| (it.head.id, it.head.address.clone())).filter(|(_, address)| self.hands_over(address)).collect();
        let mut all = Vec::new();
        for (thread, address) in threads {
            let mut rows = Vec::new();
            let mut from = i64::MAX;
            // From the newest back, some at a time.
            while rows.len() < most {
                let page = self.shelf.before(thread, from, 256);
                let Some(last) = page.last() else { break };
                from = last.place;
                rows.extend(page.into_iter().map(|at| at.row).filter(|row| row.handed() && (since..before).contains(&row.kept_at())));
            }
            rows.truncate(most);
            rows.reverse();
            if !rows.is_empty() {
                all.push(PastChat { address, rows: rows.into_iter().map(past).collect() });
            }
        }
        all
    }

    /// What this device kept at or after `from` and before `before` of the conversations it hands over, each message with
    /// whose conversation it is in: the last `most`, the newest kept first.
    pub fn kept_between(&mut self, from: i64, before: i64, most: usize) -> Vec<(String, PastRow)> {
        let handed: HashMap<_, _> =
            self.all.iter().filter(|it| self.hands_over(&it.head.address)).map(|it| (it.head.id, it.head.address.clone())).collect();
        let (mut all, mut before) = (Vec::new(), (before, i64::MIN));
        while all.len() < most {
            let page = self.shelf.kept(from, before, 512);
            let Some(last) = page.last() else { break };
            before = (last.row.kept_at(), last.row.id);
            for at in page {
                if let Some(address) = handed.get(&at.thread).filter(|_| at.row.handed()) {
                    all.push((address.clone(), past(at.row)));
                }
            }
        }
        all.truncate(most);
        all
    }
    /// When the person said each thing of a conversation, by the mark and the address: below 0 where it was taken off. None
    /// before they are open.
    pub fn marks_said(&self) -> Option<Vec<(String, i64)>> {
        self.are_open().then(|| self.marks.all().map(|(name, at)| (name.to_owned(), at)).collect())
    }
    /// How far each conversation with a friend by username has been read.
    pub fn read_marks(&self) -> impl Iterator<Item = (&str, i64)> {
        self.all.iter().map(|it| (it.head.address.as_str(), it.head.read_at)).filter(|(address, at)| address.starts_with('@') && *at > 0)
    }
    /// Whether anything newer than has been read is in the conversation with a friend, by its number and that.
    pub fn stands_unread(&self, address: &str) -> Option<(i64, bool)> {
        self.with(address).map(|t| (self.all[t].head.id, self.all[t].head.unread))
    }
    /// The number of a message that went to a friend under the name `mid`. Another version of the app may have known it by
    /// `row`, which is another message's here by now. 0 where it is gone.
    pub fn row_named(&mut self, address: &str, mid: &str, row: i64) -> i64 {
        let thread = self.with(address).map(|t| self.all[t].head.id);
        let named = thread.and_then(|thread| self.shelf.named(thread, mid));
        // One kept before messages had names, or in a conversation that goes by another address now.
        let is_it = |at: &Placed| at.row.out && at.row.mid.as_deref().is_none_or(|it| it == mid);
        named.or_else(|| self.shelf.row(row).filter(is_it)).map_or(0, |at| at.row.id)
    }
    /// Whether a delayed notification is still wanted.
    pub fn notifies(&self, thread: i64) -> bool {
        self.are_open()
            && self.at(thread).is_some_and(|t| {
                let head = &self.all[t].head;
                crate::notices::notice_still_wanted(true, head.unread, head.muted)
            })
    }
    /// What became of a message.
    pub fn state_of(&mut self, row: i64) -> Option<ChatState> {
        self.shelf.row(row).map(|at| at.row.state)
    }
    /// What of friends' messages is on its way, which is kept in the same moment as their rows.
    pub fn on_the_way(&mut self) -> Vec<String> {
        self.shelf.on_the_way()
    }
    pub fn set_on_the_way(&mut self, name: &str, what: Option<&str>) {
        if let Some(shelf) = &mut self.shelf.shelf {
            shelf.set_on_the_way(name, what);
        }
    }

    /// Takes in what a version from before the core has left in its own place, unless it left `another` that was taken in.
    /// Whether there was any, or may have been.
    fn catch_up(&mut self, new: bool, another: bool, now: i64) -> Result<bool, Refusal> {
        let took = another || new || self.shelf.old_form(false)?.is_some_and(|text| !carry::is_ours(&text));
        if took
            && !another
            && let Some(text) = self.shelf.old_form(true)?
            && !self.take_in(&text, None, now)?
        {
            self.shelf.put_old_form_aside(now)?;
        }
        Ok(took)
    }

    /// Whether the text can be read. It is taken in once. Where it is in a `file` that is not the old form's, that is the
    /// old form too until one is written: while there is room for it, and before the text goes from where it is.
    fn take_in(&mut self, text: &[u8], file: Option<&str>, now: i64) -> Result<bool, Refusal> {
        let print = i64::from_le_bytes(*Sha256::digest(text).first_chunk().expect("32 bytes"));
        let mut all = None;
        if self.shelf.note(TAKEN) != Some(print) {
            // With less than twice as much it can't go in. That can take long to find out.
            if self.shelf.room().is_some_and(|room| room < 2 * text.len() as u64) {
                return Err(Refusal::full());
            }
            all = carry::All::read(text);
            if all.is_none() {
                return Ok(false);
            }
        }
        if let Some(file) = file {
            // Whether it went is looked at where it matters.
            let _ = self.shelf.old_form_is(file);
        }
        if let Some(all) = all {
            self.import(all, now);
            self.shelf.set_note(TAKEN, print);
        }
        Ok(true)
    }

    /// Writes the old form for the first time, or over what an older version left. Where that can't be done, what that left
    /// is to be there, or they are not opened: they may have come from a record, and go from that once they are.
    fn leave_for_older(&mut self, from_record: bool, now: i64) -> Result<(), Refusal> {
        let Err(why) = self.keep_old_form(now) else { return Ok(()) };
        let is_there = self.shelf.old_form(false)?.is_some_and(|text| !from_record || !carry::is_ours(&text));
        if is_there { Ok(()) } else { Err(why.into()) }
    }

    /// Keeps them as they were kept before the core had them, for an older version, and leaves no log file behind.
    fn keep_old_form(&mut self, now: i64) -> std::io::Result<()> {
        let text = self.in_old_form(self.next + APART);
        self.behind = true;
        let size = text.len() as i64;
        let written = self.shelf.keep_old_form(text);
        // The pre-write checkpoint commits earlier requests. Drain the later export notes too.
        self.shelf.empty_log();
        if let Err(error) = written {
            self.shelf.copy.failed(now);
            return Err(error);
        }
        self.shelf.copy.written(now, size);
        self.shelf.set_note(copies::SIZE, size);
        self.behind = false;
        self.shelf.set_note(EXPORTED, now);
        // Several messages and the export can share a millisecond. A row
        // kept after this snapshot was never available to the older app.
        self.shelf.set_note(EXPORTED_THROUGH, self.last_kept);
        Ok(())
    }

    fn import(&mut self, all: carry::All, now: i64) {
        let first = self.all.is_empty();
        self.next = self.next.max(all.next);
        // What of the text was here already, by its row; and which conversations are in it.
        let (mut had, mut threads) = (HashSet::new(), HashSet::new());
        for mut thread in all.threads {
            let mut head = thread.head(now);
            let rows: Vec<Row> = std::mem::take(&mut thread.rows).into_iter().map(Into::into).collect();
            self.next = rows.iter().map(|row| row.id + 1).fold(self.next, i64::max);
            if first {
                self.last_kept = rows.iter().filter_map(|row| row.kept).fold(self.last_kept, i64::max);
                // Kept by a version from before read marks: one that is read is read up to its newest message.
                if !head.unread && head.read_at == 0 {
                    head.read_at = rows.iter().map(|row| row.at).max().unwrap_or(head.made);
                }
                head.jumbled = !rows.is_sorted_by_key(|row| row.at);
                for (n, row) in rows.into_iter().enumerate() {
                    self.shelf.put(&Placed { thread: head.id, place: n as i64 * STEP, row });
                }
                self.all.push(Chat::new(head));
                self.set(self.all.len() - 1);
            } else {
                threads.insert(self.absorb(head, rows, now, &mut had));
            }
        }
        if let Some(exported) = self.shelf.note(EXPORTED) {
            self.leave_out(&threads, &had, exported);
        }
        self.shelf.set_note("next", self.next);
        self.shelf.set_note("last kept", self.last_kept);
        self.rev += 1;
    }

    /// Takes in a conversation an older version went on with: what is new in it, what became of what is here, and how the
    /// person left it. Which it is here, and in `had` the rows of it that were here.
    ///
    /// What is new keeps the numbers it had there where they are free, as other things are kept by them: what is put away
    /// until later, and how the person has a conversation look.
    fn absorb(&mut self, head: Head, rows: Vec<Row>, now: i64, had: &mut HashSet<i64>) -> i64 {
        let t = self.with(&head.address).unwrap_or_else(|| self.new_thread(head.id, &head.address, now));
        let thread = self.all[t].head.id;
        let newest = rows.iter().filter(|row| !row.out).map(|row| row.at).max().unwrap_or(i64::MIN);
        for row in rows {
            let same = |had: &Placed| had.thread == thread && had.row.at == row.at && had.row.body == row.body;
            let named = row.mid.as_ref().and_then(|mid| self.shelf.named(thread, mid));
            match named.or_else(|| self.shelf.row(row.id).filter(same)) {
                Some(mut here) => {
                    had.insert(here.row.id);
                    if (here.row.state, &here.row.mid) != (row.state, &row.mid) {
                        (here.row.state, here.row.mid) = (row.state, row.mid);
                        self.shelf.put(&here);
                    }
                }
                None => {
                    let id = if self.shelf.row(row.id).is_none() { row.id } else { self.next_id() };
                    let row = Row { id, kept: Some(self.kept_now(now)), ..row };
                    self.insert(t, row);
                }
            }
        }
        // What came here since that version had them, it can't have called read.
        let newer = self.all[t].head.unread && self.newest_in(t) > newest;
        self.read_to(t, head.read_at);
        let here = &mut self.all[t].head;
        (here.archived, here.pinned, here.muted, here.draft) = (head.archived, head.pinned, head.muted, head.draft);
        let is_news = self.newest_in(t) > self.all[t].head.read_at;
        self.all[t].head.unread = (head.unread || newer) && is_news;
        self.changed(t);
        thread
    }

    /// Lets go of what an older version was given as it stood here at `exported`, and no longer had: it was deleted there.
    /// Nothing goes where not a row of it is in what that version left, which then never knew of these.
    fn leave_out(&mut self, threads: &HashSet<i64>, had: &HashSet<i64>, exported: i64) {
        // Older stores have only the wall time, as do imported rows with no kept stamp.
        let through = self.shelf.note(EXPORTED_THROUGH).unwrap_or(exported);
        for t in (0..self.all.len()).rev() {
            let Head { id, made, .. } = self.all[t].head;
            let rows = self.rows(id);
            let knew = if threads.contains(&id) { rows.iter().any(|at| had.contains(&at.row.id)) } else { !had.is_empty() };
            if !knew {
                continue;
            }
            let (gone, stay): (Vec<_>, Vec<_>) =
                rows.iter().partition(|at| at.row.kept.map_or(at.row.at <= exported, |kept| kept <= through) && !had.contains(&at.row.id));
            if stay.is_empty() && made <= exported && !threads.contains(&id) {
                self.remove(t);
            } else if !gone.is_empty() {
                gone.iter().for_each(|at| self.shelf.drop_row(at));
                self.changed(t);
            }
        }
    }

    fn export(&mut self) -> Vec<u8> {
        self.in_old_form(self.next)
    }
    /// All of them, with the number that the next row is to have.
    fn in_old_form(&mut self, next: i64) -> Vec<u8> {
        let heads: Vec<_> = self.all.iter().map(|it| Head { jumbled: false, ..it.head.clone() }).collect();
        let threads = heads.iter().map(|head| carry::Thread::of(head, self.rows(head.id).iter().map(|at| (&at.row).into()).collect())).collect();
        serde_json::to_vec(&carry::All::of(next, threads)).expect("what is held can be written")
    }
}

#[cfg(test)]
mod tests;
