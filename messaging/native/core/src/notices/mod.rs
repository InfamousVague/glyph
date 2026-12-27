//! What is worth telling, and when. A delayed notification reads the conversation again at delivery.
mod guard;
mod inbox;
mod menu;
mod phone;
mod replies;
#[cfg(test)]
mod tests;

use self::replies::{PreparedReply, ReplyTarget};
use crate::chats;
use crate::json::Json;
use crate::linked::{alerts::Alerts, check::HumanCheck};
use crate::money::cards;
use crate::open_chat::words::{message_line, reaction_line};
use crate::running::{Core, Engine};
use crate::signed::files_sent_preview;
use crate::text::is_gap;
use crate::time::SECOND;
use crate::{calls, names, wire};
pub use guard::CALLS as GUARD;
pub use inbox::CALLS as INBOX;
pub use menu::CALLS as MENU;
pub(crate) use menu::{OutgoingRoute, outgoing_route};
pub use phone::CALLS as PHONE;
use std::collections::BTreeMap;

names! {
    pub enum Chime { Silent, Message, Callsign, Activity }
}
wire! {
    pub struct GatheringAlert<'a> {
        pub kept: &'a str,
        pub id: &'a str,
        pub until: i64,
        pub now: i64,
        pub mine: bool,
        pub ready: bool,
        pub on: bool,
        pub snoozed: bool,
        pub in_call: bool,
        pub showing: bool,
    }
    pub struct ForegroundNotice {
        pub banner: bool,
        pub island: bool,
        pub preview: bool,
        pub duration_ms: i64,
    }
    pub struct NoticeLimits {
        pub lines: u32,
        pub after: i64,
        pub most: i64,
    }
    pub struct NoticeLine {
        pub body: String,
        pub at: i64,
    }
    pub struct FriendNotice {
        pub session: i64,
        pub thread: i64,
        pub address: String,
        pub lines: Vec<NoticeLine>,
        pub unread: u32,
        pub score: Option<String>,
    }
    pub struct NoticeMention {
        pub at: i64,
        pub mine: bool,
        pub names_me: bool,
    }
    pub struct GatheringNotice {
        pub kept: String,
        pub tell: bool,
    }
}

struct Pending {
    since: i64,
    due: i64,
    score: Option<String>,
}

#[derive(Default)]
pub struct Notices {
    session: i64,
    waiting: BTreeMap<i64, Pending>,
    replies: std::collections::VecDeque<replies::Unsent>,
    owner: replies::Generation,
    opened: replies::Generation,
    fresh: Vec<FriendNotice>,
    alerts: Alerts,
    guard: HumanCheck,
}

impl Engine for Notices {
    fn settle(&mut self) {
        self.fresh.clear();
    }
}

const TIMER: &str = "notices: friends";

pub(crate) fn chats_closed(core: &mut Core) {
    core.not_later(TIMER);
    let session = core.notices.session;
    // A reopen first closes the old database. The unsent text must
    // survive that step but never an account change or a process exit.
    let replies = std::mem::take(&mut core.notices.replies);
    let owner = core.notices.owner;
    *core.notices = Notices { session, replies, owner, ..Notices::default() };
}

calls! {
    now {
        /// Conversations go to the profile island on wide layouts. Other notices
        /// stay in the banner. Neither may show the conversation already open.
        pub fn foreground_notice(thread: Option<i64>, open: Option<i64>, has_island: bool, on: bool, previews: bool, locked: bool) -> ForegroundNotice {
            let show = on && !locked && (thread.is_none() || thread != open);
            let island = thread.is_some() && has_island;
            ForegroundNotice { banner: show && !island, island: show && island, preview: show && previews, duration_ms: 6 * SECOND }
        }
        pub fn notice_limits() -> NoticeLimits { NoticeLimits { lines: 8, after: 300, most: 1200 } }
        pub fn notice_still_wanted(open: bool, unread: bool, muted: bool) -> bool {
            open && unread && !muted
        }
        /// Older lines are left out before the words are hidden or made into one line.
        pub fn desktop_lines(lines: Vec<&str>, previews: bool) -> Vec<String> {
            if !previews || lines.is_empty() { return vec![String::new()]; }
            lines[lines.len().saturating_sub(4)..].iter().map(|it| single_line(&crate::text::format::plain(it))).collect()
        }
        /// Messages and mentions have separate clocks.
        pub fn notice_chime(now: i64, previous: Option<i64>, activity: bool, previews: bool, score: bool) -> Chime {
            if previous.is_some_and(|then|now.abs_diff(then) < (2*SECOND) as u64) { Chime::Silent }
            else if activity { Chime::Activity }
            else if previews && score { Chime::Callsign }
            else { Chime::Message }
        }

        /// The readable part of an answer, reaction, or card.
        pub fn notice_words(body: &str) -> String {
            let line = message_line(body);
            reaction_line(line).unwrap_or_else(||files_sent_preview(cards::preview(without_receipt(line))).into())
        }
        /// The newest mention, preferring the first in a tie.
        pub fn mention_to_tell(on: bool, showing: bool, read_at: i64, fresh: Vec<NoticeMention>) -> Option<u32> {
            if !on || showing { return None; }
            let mut newest = read_at;
            let mut found = None;
            for (place, it) in fresh.iter().enumerate() {
                if !it.mine && it.names_me && it.at > newest {
                    newest = it.at;
                    found = Some(place as u32);
                }
            }
            found
        }

        /// A ready invitation is consumed even while muted or on screen.
        pub fn gathering_notice(alert: GatheringAlert) -> GatheringNotice {
            let GatheringAlert { kept, id, until, now, mine, ready, on, snoozed, in_call, showing } = alert;
            let mut seen = Json::read(kept).unwrap_or_default().into_map();
            if !mine || !ready || until <= now || seen.get(id).is_some() {
                return GatheringNotice {kept:kept.into(),tell:false};
            }
            seen.0.retain(|(_,value)|value.int().is_some_and(|at|at>now));
            seen.set(id,until);
            GatheringNotice {kept:Json::Map(seen).to_string(),tell:on && !snoozed && !in_call && !showing}
        }
    }
    turn {
        /// Account exit can leave Android's conversations open. Retire all
        /// outstanding offers and discard their undelivered words.
        pub fn notice_leave_account(core: &mut Core) {
            core.notices.forget_replies();
        }
        /// Capture before any wait, including an attempt to reopen a shut store.
        pub fn notice_reply_target(core: &mut Core, thread: i64) -> ReplyTarget {
            replies::target(core, thread)
        }
        /// Resolve and read this exact conversation in the same turn.
        pub fn notice_prepare_reply(core: &mut Core, target: ReplyTarget, tries: i64, every_us: i64) -> Option<PreparedReply> {
            replies::prepare(core, target, tries, every_us)
        }
        /// Retain a failed notification reply in this process only. No delivery is scheduled.
        pub fn notice_hold_reply(core: &mut Core, store: &str, target: ReplyTarget, words: &str) {
            replies::hold(core, store, target, words);
        }
        /// Return held words to the conversation for manual review, once.
        pub fn notice_recover_replies(core: &mut Core, store: &str) {
            replies::recover(core, store);
        }
        /// A new desktop handler inherits no pending notifications.
        pub fn notices_begin(core: &mut Core, session: i64) {
            core.not_later(TIMER);
            core.notices.session = session;
            core.notices.waiting.clear();
            core.notices.fresh.clear();
        }
        /// A burst waits at most 1.2 seconds, and normally 300 ms from the newest line.
        pub fn notice_soon(core: &mut Core, session: i64, thread: i64, score: Option<String>, after: i64, most: i64) {
            if core.notices.session != session { notices_begin(core, session); }
            let now = core.now;
            let since = core.notices.waiting.get(&thread).map_or(now,|it|it.since);
            let due = now.saturating_add(after).min(since.saturating_add(most));
            core.notices.waiting.insert(thread,Pending {since,due,score});
            deliver(core);
        }
        pub fn notice_cancel(core: &mut Core, thread: i64) {
            core.notices.waiting.remove(&thread);
            next(core);
        }
    }
    feed {
        /// A burst delivered once. The host adds the local name and picture.
        pub fn friend_notices(core: &Core, _first: bool) -> Option<Vec<FriendNotice>> {
            (!core.notices.fresh.is_empty()).then(||core.notices.fresh.clone())
        }
    }
}

fn next(core: &mut Core) {
    core.not_later(TIMER);
    if let Some(due) = core.notices.waiting.values().map(|it| it.due).min() {
        core.later(TIMER, due.saturating_sub(core.now).max(0), deliver);
    }
}

fn deliver(core: &mut Core) {
    let now = core.now;
    let due = core.notices.waiting.extract_if(.., |_, it| it.due <= now).collect::<Vec<_>>();
    for (thread, it) in due {
        if !core.chats.notifies(thread) {
            continue;
        }
        let unread = chats::chat_unread(core, thread, notice_limits().lines);
        if unread.rows.is_empty() {
            continue;
        }
        let Some(address) = core.chats.address_of(thread).map(str::to_owned) else { continue };
        let lines = unread.rows.into_iter().map(|row| NoticeLine { body: notice_words(&row.body), at: row.at }).collect();
        let session = core.notices.session;
        core.notices.fresh.push(FriendNotice { session, thread, address, lines, unread: unread.total, score: it.score });
    }
    next(core);
}

fn single_line(words: &str) -> String {
    words.split(is_gap).filter(|it| !it.is_empty()).collect::<Vec<_>>().join(" ")
}

fn without_receipt(line: &str) -> &str {
    if !line.starts_with("I sent you ") {
        return line;
    }
    let text = line.trim_end_matches(is_gap);
    for mark in ["Stardust receipt: ", "Souls receipt: "] {
        if let Some((words, receipt)) = text.rsplit_once(mark)
            && receipt.len() <= 32
            && crate::files::is_hex(receipt, receipt.len())
        {
            return words.trim_end_matches(is_gap);
        }
    }
    line
}
