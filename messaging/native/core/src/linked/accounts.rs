//! The accounts at other apps that run on this device. The lines of their helpers come in here, and what a helper is to be
//! asked goes out, each under a number of its own. What a person does is begun under a number the app gave it, by which it
//! is told what came of it. All that changed in a turn is told at once, by the feed of each account.
use super::account::{Account, News};
use super::shelf::{self, Memory, Shelf};
use super::shown::*;
use super::snapshot::{SnapshotPage, SnapshotPlan, SnapshotQuery};
use super::word;
use super::workspace_rules::WorkspaceNotice;
use crate::blocks::{Block, take_own};
use crate::calls::Refusal;
use crate::chats::copies::{CopyPlan, SIZE};
use crate::helpers::telegram::{LinkedClient, LinkedSeen};
use crate::helpers::{LinkedSigning, LinkedStage, LinkedTrouble, Spoken};
use crate::json::Json;
use crate::running::{Core, Engine, linked_answered, linked_blocks, linked_did, linked_pinged, linked_said, linked_say, linked_up};
use crate::{calls, names, wire};
use std::collections::{BTreeMap, HashSet};

wire! {
    pub struct LinkedViewChange {
        pub network: LinkedService,
        pub previous: LinkedView,
        pub standing: LinkedStanding,
        pub signing: bool,
        pub connected: bool,
    }
    pub struct LinkedTransition {
        pub view: LinkedView,
        pub clear_marker: bool,
        pub clear_error: bool,
    }
    pub struct LinkedLoginEnd {
        pub view: LinkedView,
        pub accepted: bool,
    }
    pub struct LinkedDestinationFiles {
        pub path: String,
        pub incoming: String,
    }
    pub struct SnapshotAccess {
        pub ready: bool,
        pub lost: bool,
        pub synced: bool,
        pub connected: bool,
        pub member: Option<bool>,
        pub archived: bool,
        pub deleted: bool,
        pub hidden: bool,
        pub blocked: bool,
        pub held: bool,
    }
    pub struct LinkedTransfer {
        pub file: LinkedFile,
        pub words: LinkedWords,
        pub copy: bool,
        pub last: bool,
    }
    pub struct LinkedDownload {
        pub found: bool,
        pub discard: bool,
        pub partial: bool,
    }

    /// Invalidate old permissions before showing the list, then drop the subscriptions that no longer belong.
    pub struct LinkedAccess {
        pub changes: u32,
        pub teams: Vec<String>,
        pub gaps: Vec<String>,
        pub chats: Vec<String>,
    }
    /// The scope of one redraw. While the initial list arrives, redraws are grouped.
    pub struct LinkedRefresh {
        pub after: Option<u32>,
        pub only: Option<String>,
        pub all: bool,
        pub typing_only: Vec<String>,
        pub access: LinkedAccess,
    }

    /// A chat, with what else its screens ask of it.
    pub struct LinkedRow {
        pub chat: LinkedChat,
        /// The workspace it is of.
        pub workspace: Option<String>,
        pub kind: LinkedKind,
        /// What it is as a channel, where it is one.
        pub channel: Option<LinkedChannel>,
        /// The person it is with, where it is with one.
        pub who: Option<String>,
        /// Whether it is surely a talk with people, and none of a channel, an app or a bot.
        pub personal: bool,
        /// Whether something may be written in it.
        pub writes: bool,
        /// Whether there may be messages before the oldest that is held.
        pub older: bool,
        /// Whether something of its own waits, and how far it was read can be told.
        pub waits: bool,
        /// The page it is at on the service, for [`linked_page`]. None where it has none that the person may see.
        pub page: Option<String>,
        /// The messages that were deleted while the app ran, by their ids.
        pub deleted: Vec<String>,
        /// The message a thread on Discord hangs from, in the channel it is under.
        pub origin: Option<String>,
        /// Who writes in it now, by name; empty for a name that isn't known.
        pub typing: Vec<String>,
        /// The newest message that was counted as unread.
        pub news: Option<LinkedMessage>,
    }

    /// What changed in the messages of a chat: those that stand in place of the ones between.
    pub struct LinkedLines {
        pub chat: String,
        /// How many before them stay as they are, and how many after.
        pub before: u32,
        pub after: u32,
        pub messages: Vec<LinkedMessage>,
    }

    /// The channels of a workspace as they were last listed. `whole`: with those the account isn't in.
    pub struct LinkedListing {
        pub workspace: String,
        pub whole: bool,
        pub channels: Vec<LinkedChannel>,
    }

    /// Someone at the service. Empty for what isn't known.
    pub struct LinkedFace {
        pub id: String,
        pub name: String,
        /// With its `@`.
        pub handle: String,
        /// The file of their picture.
        pub picture: String,
        /// With its `+`.
        pub phone: String,
        /// Whether they are in the account's own list of contacts.
        pub contact: bool,
    }

    pub struct LinkedPresence {
        pub who: String,
        /// "active", "away", or a word of the service's own.
        pub word: String,
    }

    /// What changed of an account. The first time it is all there is.
    pub struct LinkedNews {
        pub refresh: LinkedRefresh,
        pub whole: bool,
        pub standing: LinkedStanding,
        /// Its handle with an `@`, or else a name.
        pub name: Option<String>,
        /// The helper's own words for why the last thing failed.
        pub trouble: Option<String>,
        /// Why it is not signed in, or not as it should be. It may have no words of the helper's for that.
        pub why: Option<LinkedTrouble>,
        /// It was signed out of, and no helper was told yet. The app is to say so as it begins the account the next time.
        pub leaving: bool,
        /// A sign-in that is under way.
        pub signing: Option<LinkedSigning>,
        pub stage: LinkedStage,
        /// Its id at the service.
        pub me: Option<String>,
        /// Whether the sign-in was made on this device, and is no other's.
        pub own: bool,
        /// Whether the helper knows mentions and answers said in the channel too, and whether it makes Discord's threads.
        pub knows_mentions: bool,
        pub knows_threads: bool,
        pub rows: Vec<LinkedRow>,
        /// The chats that are no more.
        pub gone: Vec<String>,
        /// Every workspace, in the order they came, and those and the threads that the account lost; where that changed.
        pub workspaces: Option<Vec<LinkedWorkspace>>,
        pub lost: Option<Vec<String>>,
        /// Every listing there is, where that changed.
        pub listings: Option<Vec<LinkedListing>>,
        pub people: Vec<LinkedFace>,
        pub presence: Vec<LinkedPresence>,
        /// Those who came or went, on Telegram.
        pub seen: Vec<LinkedSeen>,
        pub lines: Vec<LinkedLines>,
    }

}

names! {
    /// What the app displays while the helper connects and reports its account.
    pub enum LinkedView { Unavailable, SignedOut, SigningIn, Ready }
    pub enum LinkedPostResult { Sent, Reject, Report, Failed }

    /// How much of a chat the person has read.
    pub enum LinkedReading {
        /// What is in it as it is opened.
        Chat,
        /// Its own line of messages, with the replies that stand in it.
        Line,
        /// All of it with its threads, as the person said themself.
        Whole,
    }
}

fn linked_view(change: LinkedViewChange) -> LinkedView {
    use LinkedView::*;
    match change.standing {
        LinkedStanding::Ready => Ready,
        LinkedStanding::SignedOut if change.signing => SigningIn,
        LinkedStanding::SignedOut => SignedOut,
        // TDLib reports the next sign-in step on connection. Other helpers may reconnect
        // without first signing out and the view keeps the previous account until they answer.
        LinkedStanding::Away if change.network == LinkedService::Telegram => {
            if change.connected {
                SigningIn
            } else {
                SignedOut
            }
        }
        LinkedStanding::Away if change.previous == SigningIn => SignedOut,
        LinkedStanding::Away => change.previous,
    }
}

fn partial_download(network: LinkedService) -> bool {
    network == LinkedService::Signal
}

calls! {
    now {
        /// A Matrix user id includes a server after a colon. Only an unqualified @name is a username.
        pub fn linked_mention_name(user: &str) -> Option<String> {
            user.strip_prefix('@').filter(|id| !id.contains(':')).map(str::to_owned)
        }

        pub fn linked_transition(change: LinkedViewChange, was_leaving: bool, leaving: bool) -> LinkedTransition {
            let previous = change.previous;
            let view = linked_view(change);
            LinkedTransition { view, clear_marker: was_leaving && !leaving, clear_error: view != previous && view == LinkedView::Ready }
        }
        pub fn linked_login_end(view: LinkedView, failed: bool) -> LinkedLoginEnd {
            LinkedLoginEnd {
                view: if view == LinkedView::SigningIn { LinkedView::SignedOut } else { view },
                accepted: view == LinkedView::Ready && !failed,
            }
        }
        pub fn linked_after_logout(available: bool) -> LinkedView {
            if available { LinkedView::SignedOut } else { LinkedView::Unavailable }
        }
        pub fn linked_destination_files(network: LinkedService, dir: &str, name: &str) -> LinkedDestinationFiles {
            let path = format!("{dir}/files/{name}");
            let incoming = if partial_download(network) { format!("{path}.part") } else { path.clone() };
            LinkedDestinationFiles { path, incoming }
        }
        /// A missing body means an attachment. A blank text message must not open the chat.
        pub fn linked_can_post(view: LinkedView, text: Option<&str>) -> bool {
            view == LinkedView::Ready && text.is_none_or(|s| !crate::text::units::trim(s).is_empty())
        }
        pub fn linked_post_result(refusal: Option<LinkedRefusal>) -> LinkedPostResult {
            use LinkedPostResult::*;
            use LinkedRefusal::*;
            match refusal {
                None => Sent,
                Some(ChatGone | MessageGone | Unknown) => Reject,
                Some(Away | Late) => Report,
                _ => Failed,
            }
        }
        /// Only resubmit an undelivered turn, never an operation the helper answered.
        pub fn linked_resubmit_sign_out(current: bool, attempts: u32) -> bool {
            current && attempts == 1
        }

        /// The helper is notified once, on the first file. The caption belongs to the last.
        pub fn linked_transfers(
            network: LinkedService,
            dir: &str,
            separator: &str,
            paths: Vec<String>,
            caption: LinkedWords,
            voice: bool,
            now: i64,
        ) -> Vec<LinkedTransfer> {
            let count = paths.len();
            let copy = network != LinkedService::Telegram;
            paths
                .into_iter()
                .enumerate()
                .map(|(i, path)| {
                    let last = i + 1 == count;
                    let name = path.rsplit(separator).next().unwrap_or_default().to_owned();
                    let kept = if copy { format!("{dir}/files/sent-{now}-{i}{}", super::message::ending(&name)) } else { path.clone() };
                    let file = LinkedFile { path, kept, name, voice };
                    let mut words = caption.clone();
                    if !last {
                        words.text.clear();
                    }
                    if words.text.is_empty() {
                        words.mentions.clear();
                    }
                    words.notify &= i == 0;
                    LinkedTransfer { file, words, copy, last }
                })
                .collect()
        }
        /// Only Signal can leave a partial download under the final name.
        pub fn linked_download(network: LinkedService, size: i64, present: Option<i64>) -> LinkedDownload {
            let partial = partial_download(network);
            let found = present.is_some_and(|n| !partial || n >= size);
            LinkedDownload { found, discard: present.is_some() && !found, partial }
        }
        pub fn linked_snapshot_query(plan: SnapshotPlan) -> SnapshotQuery {
            plan.query()
        }
        pub fn linked_snapshot_allowed(access: SnapshotAccess) -> bool {
            access.ready && !access.lost && access.synced && access.connected && access.member != Some(false)
                && !access.archived && !access.deleted && !access.hidden && !access.blocked && !access.held
        }
        /// The workspace a chat is of by its id alone.
        pub fn linked_workspace_of(network: LinkedService, chat: &str) -> Option<String> {
            super::chat::team_of(network, chat, "")
        }
        /// The page of a message at the service, by that of its chat. None for one the service has given no id yet.
        pub fn linked_page(page: &str, id: &str) -> Option<String> {
            super::workspaces::message_page(page, id)
        }
    }
    turn {
        /// Begins an account with what is kept of it in the device's database. The file `old_form` has it as an older version of
        /// the app keeps it, and is taken in where such a version wrote it. `off` and `hidden` are the workspaces the person
        /// switched off, and took off the rail. `leaving`: it was signed out of, and no helper was told of that. `client` is for
        /// Telegram alone. What the app keeps of messages that were chosen comes back, as it was last given to [`linked_keep_chosen`].
        pub fn linked_begin(
            core: &mut Core, network: LinkedService, old_form: Option<&str>, off: Vec<&str>, hidden: Vec<&str>, leaving: bool,
            client: Option<LinkedClient>,
        ) -> Result<Option<String>, Refusal> {
            let shelf = open(core, network)?;
            let mut account = Account::on(network, shelf);
            account.chosen(&off, &hidden);
            let mut it = Running::on(Spoken::of(account, client, leaving), old_form);
            if it.old.is_some() {
                let note = |name| it.account().shelf.note(name).and_then(|s| s.parse::<i64>().ok());
                let bytes = note(SIZE);
                if bytes.is_some() || it.account().has_something() {
                    it.copy = CopyPlan::opened(bytes, note(EXPORTED));
                }
            }
            it.read_old(core.now);
            if it.old.is_none() { it.copy = CopyPlan::default(); }
            let chosen = it.account().shelf.note(CHOSEN);
            core.linked.on.retain(|had| had.service() != network);
            core.linked.on.push(it);
            Ok(chosen)
        }
        /// Lets go of an account, which stays kept.
        pub fn linked_end(core: &mut Core, network: LinkedService) {
            if let Some(it) = core.linked.of(network) {
                it.keep_unwritten(core.now);
            }
            core.linked.on.retain(|it| it.service() != network);
            set_timers(core);
        }
        /// Keep changes for an older version. Erasure and a memory-only account cannot wait.
        pub fn linked_keep_old_form(core: &mut Core, after: i64) {
            let now = core.now;
            core.not_later(FORGET);
            core.not_later(SAVE);
            for it in &mut core.linked.on {
                if it.account().erased || it.is_unwritten || it.copy.write(now, after) {
                    it.keep_old(now);
                }
            }
        }
        /// Keeps what the app holds of messages that were chosen; none for nothing.
        pub fn linked_keep_chosen(core: &mut Core, network: LinkedService, said: Option<&str>) {
            with(core, network, |it| {
                if it.account().shelf.note(CHOSEN).as_deref() != said {
                    it.edited();
                    it.account_mut().shelf.set_note(CHOSEN, said);
                }
                it.is_unwritten |= !it.account().shelf.lasts() && it.old.is_some();
            });
        }

        /// The account's helper runs, and hears what [`linked_say`] gives. It is told first of a sign-out that is still untold.
        pub fn linked_started(core: &mut Core, network: LinkedService) {
            with(core, network, |it| it.helper.started(it.now));
        }
        /// A line the helper said. Whether it said something new: a message that was held already is none.
        pub fn linked_came(core: &mut Core, network: LinkedService, line: &str) -> bool {
            with(core, network, |it| {
                it.helper.came(it.now, line);
                it.helper.has_news()
            })
            .unwrap_or_default()
        }
        /// The same line, with the changes a workspace plugin subscribed to, evaluated in this turn.
        pub fn linked_followed(core: &mut Core, network: LinkedService, line: &str) -> Vec<WorkspaceNotice> {
            with(core, network, |it| {
                it.helper.came(it.now, line);
                super::workspace_rules::notices(it.account(), it.now, line, it.helper.has_news())
            }).unwrap_or_default()
        }
        /// The helper ended. Nothing it was asked will be answered.
        pub fn linked_lost(core: &mut Core, network: LinkedService) {
            with(core, network, |it| it.helper.ended(it.now));
        }
        /// The person signed out: all that is held and kept of the account goes, and the helper is told as soon as one hears it.
        /// It is done once one was told; refused where none is there to be, which the next one is.
        pub fn linked_sign_out(core: &mut Core, network: LinkedService, number: i64) {
            asks(core, network, number, |it, now| Ok(Some(it.sign_out(now))));
            with(core, network, |it| it.clear_history());
        }
        /// Asks the helper whether its service still answers. [`linked_pinged`] has what it says, under `number`.
        pub fn linked_ping(core: &mut Core, network: LinkedService, number: u32, by_hand: bool) {
            if with(core, network, |it| it.helper.ping(it.now, number, by_hand)).is_none() {
                linked_pinged(core, network, number, None);
            }
        }
        /// Whether something is on its way to the helper that is not to be cut short.
        pub fn linked_is_busy(core: &mut Core, network: LinkedService) -> bool {
            core.linked.of(network).is_some_and(|it| it.helper.is_busy())
        }

        /// The chat that is on screen: what comes in it is not counted as unread.
        pub fn linked_watch(core: &mut Core, network: LinkedService, chat: Option<&str>) {
            with(core, network, |it| it.helper.watch(it.now, chat));
        }
        /// Has the feed give these chats' messages from now on.
        pub fn linked_open(core: &mut Core, network: LinkedService, chats: Vec<&str>) {
            with(core, network, |it| chats.iter().for_each(|chat| it.hold(chat)));
        }
        /// The newest messages of a chat, for this once.
        pub fn linked_messages(core: &mut Core, network: LinkedService, chat: &str, newest: u32) -> Vec<LinkedMessage> {
            let mut all = core.linked.of(network).map(|it| it.account().messages(chat)).unwrap_or_default();
            all.split_off(all.len().saturating_sub(newest as usize))
        }
        /// Read one quiet history page without changing the sidebar or any read mark.
        pub fn linked_snapshot(core: &mut Core, network: LinkedService, plan: SnapshotPlan, line: &str, deleted: Vec<String>) -> Option<SnapshotPage> {
            on(core, network, |it, now| plan.read(it, now, network, line, deleted)).flatten()
        }

        /// The workspaces the person switched off, and those they took off the rail.
        pub fn linked_chosen(core: &mut Core, network: LinkedService, off: Vec<&str>, hidden: Vec<&str>) {
            on(core, network, |it, _| it.chosen(&off, &hidden));
        }

        /// Sends words. They show at once as on their way.
        pub fn linked_send(core: &mut Core, network: LinkedService, number: i64, chat: &str, words: LinkedWords) {
            held(core, network, number, chat, |it, now| it.send(now, chat, &words).map(Some));
        }
        /// Sends a file, with the words that go with it.
        pub fn linked_send_file(
            core: &mut Core, network: LinkedService, number: i64, chat: &str, file: LinkedFile, words: LinkedWords, sticker: bool,
        ) {
            held(core, network, number, chat, |it, _| it.send_file(chat, file, &words, sticker).map(Some));
        }
        pub fn linked_react(core: &mut Core, network: LinkedService, number: i64, chat: &str, id: &str, emoji: &str, takes: bool) {
            held(core, network, number, chat, |it, _| it.react(chat, id, emoji, takes).map(Some));
        }
        pub fn linked_reword(
            core: &mut Core, network: LinkedService, number: i64, chat: &str, id: &str, text: &str, mentions: Vec<LinkedMention>,
        ) {
            held(core, network, number, chat, |it, _| it.reword(chat, id, text, &mentions).map(Some));
        }
        /// Takes a message back for everyone, or lets go of it here alone.
        pub fn linked_delete(core: &mut Core, network: LinkedService, number: i64, chat: &str, id: &str, everyone: bool) {
            with(core, network, |it| it.hold(chat));
            asks(core, network, number, |it, now| it.delete(now, chat, id, everyone));
        }
        /// Lets go of a chat with its messages, for the account alone.
        pub fn linked_delete_chat(core: &mut Core, network: LinkedService, number: i64, chat: &str) {
            asks(core, network, number, |it, now| it.delete_chat(now, chat));
        }
        /// The person writes in a chat.
        pub fn linked_typing(core: &mut Core, network: LinkedService, chat: &str) {
            on(core, network, |it, now| {
                if matches!(network, LinkedService::Slack | LinkedService::Discord | LinkedService::Instagram | LinkedService::Messenger | LinkedService::Twitter) {
                    if it.last_typing.is_some_and(|last| now.saturating_sub(last) < 3000) { return; }
                    it.last_typing = Some(now);
                }
                it.writing(chat);
            });
        }
        /// Has a chat's messages brought where few are held, or those before the oldest of them.
        pub fn linked_load(core: &mut Core, network: LinkedService, number: i64, chat: &str, older: bool) {
            held(core, network, number, chat, |it, _| Ok(it.load(chat, older)));
        }
        /// Has a page of a thread brought, from where the one before it ended, or the messages around one.
        pub fn linked_load_thread(
            core: &mut Core, network: LinkedService, number: i64, chat: &str, root: &str, cursor: &str, around: &str,
        ) {
            held(core, network, number, chat, |it, _| it.load_thread(chat, root, cursor, around).map(Some));
        }
        pub fn linked_read(core: &mut Core, network: LinkedService, chats: Vec<&str>, how: LinkedReading) {
            on(core, network, |it, _| match how {
                LinkedReading::Chat => chats.iter().for_each(|chat| it.read(chat)),
                LinkedReading::Line => chats.iter().for_each(|chat| it.read_channel(chat)),
                LinkedReading::Whole => it.read_whole(&chats),
            });
        }
        /// Replies in a thread were read up to one.
        pub fn linked_read_thread(core: &mut Core, network: LinkedService, chat: &str, root: &str, upto: &str) {
            on(core, network, |it, _| it.read_thread(chat, root, upto));
        }

        /// Has the channels of a workspace listed, where that was a while ago: those the account is in, or with `all` every one.
        pub fn linked_channels(core: &mut Core, network: LinkedService, number: i64, workspace: &str, all: bool) {
            does(core, network, number, |it, now| {
                it.may_ask()?;
                Ok(if it.channels(now, workspace, all).is_some() { None } else { it.listing(workspace, all) })
            });
        }
        /// Finds the chat with someone, or has the service open one. Nothing is written in it.
        pub fn linked_open_direct(core: &mut Core, network: LinkedService, number: i64, workspace: Option<&str>, who: &str, name: &str) {
            asks(core, network, number, |it, now| it.open_chat(now, workspace, who, name));
        }
        pub fn linked_join(core: &mut Core, network: LinkedService, number: i64, chat: &str) {
            asks(core, network, number, |it, now| it.join(now, chat));
        }
        pub fn linked_leave(core: &mut Core, network: LinkedService, number: i64, chat: &str) {
            asks(core, network, number, |it, now| it.leave(now, chat));
        }
        pub fn linked_make_channel(core: &mut Core, network: LinkedService, number: i64, workspace: &str, name: &str, private: bool) {
            does(core, network, number, |it, _| it.make_channel(workspace, name, private).map(Some));
        }
        pub fn linked_set_topic(core: &mut Core, network: LinkedService, number: i64, chat: &str, topic: &str) {
            does(core, network, number, |it, _| it.set_topic(chat, topic).map(Some));
        }
        pub fn linked_set_purpose(core: &mut Core, network: LinkedService, number: i64, chat: &str, purpose: &str) {
            does(core, network, number, |it, _| it.set_purpose(chat, purpose).map(Some));
        }
        /// The messages pinned in a chat, the newest first.
        pub fn linked_pins(core: &mut Core, network: LinkedService, number: i64, chat: &str) {
            does(core, network, number, |it, _| it.pins(chat).map(Some));
        }
        pub fn linked_pin(core: &mut Core, network: LinkedService, number: i64, chat: &str, id: &str, takes: bool) {
            does(core, network, number, |it, _| it.pin(chat, id, takes).map(Some));
        }
        /// Messages with these words in them, the newest first.
        pub fn linked_search(core: &mut Core, network: LinkedService, number: i64, workspace: &str, words: &str) {
            does(core, network, number, |it, _| it.search(workspace, words).map(Some));
        }
        /// The people of a workspace with these letters in their name; everyone for none.
        pub fn linked_members(core: &mut Core, network: LinkedService, number: i64, workspace: &str, letters: &str) {
            does(core, network, number, |it, _| it.members(workspace, letters).map(Some));
        }
        /// Who is in a channel, a page at a time.
        pub fn linked_channel_members(core: &mut Core, network: LinkedService, number: i64, chat: &str, cursor: &str) {
            does(core, network, number, |it, _| it.channel_members(chat, cursor).map(Some));
        }
        /// Who someone is, for a card of them. `workspace`: where they are a member. `username` is for one known by that alone.
        pub fn linked_profile(core: &mut Core, network: LinkedService, number: i64, workspace: &str, who: &str, username: &str) {
            asks(core, network, number, |it, now| it.profile(now, workspace, who, username));
        }
        /// Has the service asked who of these is active.
        pub fn linked_ask_presence(core: &mut Core, network: LinkedService, number: i64, workspace: &str, who: Vec<&str>) {
            does(core, network, number, |it, _| it.ask_presence(workspace, &who).map(Some));
        }
        /// Signs out of one workspace of several.
        pub fn linked_sign_out_of(core: &mut Core, network: LinkedService, number: i64, workspace: &str) {
            does(core, network, number, |it, _| it.sign_out_of(workspace).map(Some));
        }
        /// Starts a thread in a channel on Discord, or on a `message` of it.
        pub fn linked_start_thread(
            core: &mut Core, network: LinkedService, number: i64, parent: &str, name: &str, message: Option<&str>, private: bool,
        ) {
            does(core, network, number, |it, _| it.start_thread(parent, name, message, private).map(Some));
        }
        /// Opens an archived thread again.
        pub fn linked_reopen_thread(core: &mut Core, network: LinkedService, number: i64, parent: &str, thread: &str) {
            does(core, network, number, |it, _| it.reopen_thread(parent, thread).map(Some));
        }

        /// Where a file that was shown may be. None for one that wasn't.
        pub fn linked_file(core: &mut Core, network: LinkedService, file: u32) -> Option<LinkedPlace> {
            core.linked.of(network)?.account().file_place(file)
        }
        /// The host failed to keep its copy. Repoint only the matching attachment(s) in this chat.
        pub fn linked_copy_failed(core: &mut Core, network: LinkedService, chat: &str, file: LinkedFile) {
            with(core, network, |it| {
                let ids: Vec<_> = it.held.get(chat).into_iter().flatten().flat_map(|m| &m.media)
                    .filter(|m| m.path.as_deref() == Some(&file.kept)).map(|m| m.file).collect();
                for id in ids {
                    it.account_mut().file_is_here(id, &file.path);
                }
            });
        }
        /// Redraw every open chat displaying a download whose status changed.
        pub fn linked_file_chats(core: &mut Core, network: LinkedService, file: u32) -> Vec<String> {
            let Some(it) = core.linked.of(network) else { return Vec::new() };
            it.held.iter().filter(|(_, lines)| lines.iter().flat_map(|m| &m.media).any(|m| m.file == file))
                .map(|(id, _)| id.clone()).collect()
        }
        /// A file is on this device, at `path`.
        pub fn linked_file_here(core: &mut Core, network: LinkedService, file: u32, path: &str) {
            on(core, network, |it, _| it.file_is_here(file, path));
        }
        /// Has a file brought down to `path`. It is there once [`linked_file_here`] says so.
        pub fn linked_bring(core: &mut Core, network: LinkedService, number: i64, file: u32, path: &str) {
            does(core, network, number, |it, _| it.bring(file, path).map(Some).ok_or(LinkedRefusal::Unknown));
        }
        /// The pictures of these are wanted, as they are on screen. The service is asked for a few at a time.
        pub fn linked_want_faces(core: &mut Core, network: LinkedService, who: Vec<&str>, workspace: Option<&str>) {
            with(core, network, |it| who.iter().for_each(|who| it.helper.want_face(it.now, who, workspace)));
        }
        /// People's names or pictures came with something the account has no part in. An empty one says nothing.
        pub fn linked_meet(core: &mut Core, network: LinkedService, people: Vec<LinkedFace>) {
            on(core, network, |it, _| {
                for one in &people {
                    it.people.learn(&one.id, &one.name, &one.handle, &one.picture);
                }
            });
        }
    }
    feed {
        /// An account, once it has begun.
        pub fn linked(core: &Core, first: bool, network: LinkedService) -> Option<LinkedNews> {
            let it = core.linked.on.iter().find(|it| it.service() == network)?;
            if first { Some(it.all()) } else { it.news.clone() }
        }
    }
}

/// The note under which the app keeps what it holds of chosen messages, and that of when the form before was written.
const CHOSEN: &str = "sources";
pub(super) const EXPORTED: &str = "exported";
/// The one timer there is for what the accounts wait for, and that for what was deleted to go from the form before.
const DUE: &str = "linked";
const FORGET: &str = "linked forget";
/// Several things deleted together leave that form at once.
const SOON: i64 = 1000;
/// Where that form is all there is, it is written this long after something changed.
const SAVE: &str = "linked save";
const SAVE_AFTER: i64 = 2000;

/// The rows as they would be told now, for the tests.
#[cfg(test)]
pub fn rows_as_they_are(core: &mut Core, network: LinkedService) -> Vec<LinkedRow> {
    let now = core.now;
    let Some(it) = core.linked.of(network) else { return Vec::new() };
    it.now = now;
    it.account().chats.keys().filter_map(|id| it.row(id)).collect()
}

#[derive(Default)]
pub struct Linked {
    on: Vec<Running>,
}

impl Linked {
    pub(crate) fn copies(&self) -> impl Iterator<Item = &CopyPlan> {
        self.on.iter().filter(|it| it.old.is_some()).map(|it| &it.copy)
    }

    /// The same row the network has already given the screen.
    pub fn listed(&self, network: LinkedService, id: &str) -> Option<&LinkedChat> {
        let it = self.on.iter().find(|it| it.service() == network)?;
        Some(&it.rows.get(id)?.chat)
    }

    fn of(&mut self, network: LinkedService) -> Option<&mut Running> {
        self.on.iter_mut().find(|it| it.service() == network)
    }
}

/// An account that runs, with what the app was told of it so far.
struct Running {
    helper: Spoken,
    /// When this turn is.
    now: i64,
    /// Where the form before is.
    old: Option<String>,
    /// A read error blocks routine exports, but the person may still sign out.
    unreadable: Option<String>,
    signing_out: bool,
    /// Whether something changed since that form was written, where it is all there is.
    is_unwritten: bool,
    copy: CopyPlan,
    /// The numbers the app gave to what it began, by the account's own.
    numbers: BTreeMap<i64, Vec<i64>>,
    /// When the next mute ends.
    mute_ends: Option<i64>,

    rows: BTreeMap<String, LinkedRow>,
    faces: HashSet<String>,
    workspaces: Vec<LinkedWorkspace>,
    lost: HashSet<String>,
    /// The chats whose messages the app holds, with those.
    held: BTreeMap<String, Vec<LinkedMessage>>,
    /// How the account stood as the app was told last, and what changed in this turn. The first time that is all there is.
    stood: Option<LinkedNews>,
    news: Option<LinkedNews>,
}

/// Something done with an account and its helper. What that is to be asked then goes out, and what ended is told.
fn with<T>(core: &mut Core, network: LinkedService, what: impl FnOnce(&mut Running) -> T) -> Option<T> {
    let now = core.now;
    let it = core.linked.of(network)?;
    it.now = now;
    let said = what(it);
    it.helper.go_on(now);
    let news = &it.account().news;
    if news.list || !news.chats.is_empty() {
        if it.account().has_something() {
            it.edited();
        }
        it.mute_ends = it.account().mute_ends(now);
        it.is_unwritten |= !it.account().shelf.lasts() && it.old.is_some() && it.account().has_something();
    }
    let (lines, up, pinged) = (it.helper.lines(), it.helper.up(), it.helper.pinged());
    let (blocks, others) = (it.helper.blocks(), it.helper.others());
    let ended = std::mem::take(&mut it.account_mut().ended);
    let ended: Vec<_> = ended.into_iter().filter_map(|end| Some((it.numbers.remove(&end.ticket)?, end))).collect();
    let answers: Vec<_> = it.helper.answers().into_iter().filter_map(|(ticket, said)| Some((it.numbers.remove(&ticket)?, said))).collect();
    for line in lines {
        linked_say(core, network, &line);
    }
    if let Some(up) = up {
        linked_up(core, network, up);
    }
    for (number, answer) in pinged {
        linked_pinged(core, network, number, answer.map(Into::into));
    }
    for (who, name, is_blocked) in blocks {
        linked_blocks(core, network, &who, &name, is_blocked);
    }
    for m in others {
        linked_said(core, network, &word(m.get("ev")), &Json::Map(m).to_string());
    }
    for (numbers, said) in answers {
        let (said, words) = match said {
            Ok(said) => (Some(said.to_string()), String::new()),
            Err(words) => (None, words),
        };
        numbers.iter().for_each(|number| linked_answered(core, network, *number, said.as_deref(), &words));
    }
    for (numbers, end) in ended {
        numbers.iter().for_each(|ticket| linked_did(core, network, LinkedEnd { ticket: *ticket, ..end.clone() }));
    }
    set_timers(core);
    Some(said)
}
/// The same with the account alone.
fn on<T>(core: &mut Core, network: LinkedService, what: impl FnOnce(&mut Account, i64) -> T) -> Option<T> {
    with(core, network, |it| what(it.helper.account_mut(), it.now))
}

/// The same with its helper alone.
pub fn with_helper(core: &mut Core, network: LinkedService, what: impl FnOnce(&mut Spoken, i64)) {
    with(core, network, |it| what(&mut it.helper, it.now));
}

/// Has the core wake for what the accounts that run wait for.
fn set_timers(core: &mut Core) {
    let writes = |core: &mut Core| {
        for it in &mut core.linked.on {
            it.keep_unwritten(core.now);
        }
    };
    let is_erased = core.linked.on.iter().any(|it| it.account().erased && it.old.is_some());
    let is_unwritten = core.linked.on.iter().any(|it| it.is_unwritten);
    for (name, is_set, after) in [(FORGET, is_erased, SOON), (SAVE, is_unwritten, SAVE_AFTER)] {
        if !is_set {
            core.not_later(name);
        } else if !core.is_later(name) {
            core.later(name, after, writes);
        }
    }
    match core.linked.on.iter().filter_map(Running::wake_at).min() {
        Some(at) => core.later(DUE, (at - core.now).max(0), due),
        None => core.not_later(DUE),
    }
}

/// Does what a person began, under the `number` the app gave it, by which it is told what came of that.
pub fn asks(core: &mut Core, network: LinkedService, number: i64, what: impl FnOnce(&mut Spoken, i64) -> Result<Option<i64>, LinkedRefusal>) {
    let went = with(core, network, |it| {
        let went = what(&mut it.helper, it.now);
        if let Ok(Some(own)) = went {
            it.numbers.entry(own).or_default().push(number);
        }
        went
    });
    let refusal = match went {
        Some(Ok(Some(_))) => return,
        Some(Ok(None)) => None,
        Some(Err(refusal)) => Some(refusal),
        None => Some(LinkedRefusal::Away),
    };
    linked_did(core, network, LinkedEnd { refusal, ..LinkedEnd::of(number) });
}
/// The same with the account alone.
fn does(core: &mut Core, network: LinkedService, number: i64, what: impl FnOnce(&mut Account, i64) -> Result<Option<i64>, LinkedRefusal>) {
    asks(core, network, number, |it, now| what(it.account_mut(), now));
}
/// The same in a chat, whose messages the app holds from then on.
fn held(
    core: &mut Core,
    network: LinkedService,
    number: i64,
    chat: &str,
    what: impl FnOnce(&mut Account, i64) -> Result<Option<i64>, LinkedRefusal>,
) {
    with(core, network, |it| it.hold(chat));
    does(core, network, number, what);
}

fn due(core: &mut Core) {
    for network in core.linked.on.iter().map(Running::service).collect::<Vec<_>>() {
        with(core, network, |it| {
            it.helper.tick(it.now);
            let is_over = it.mute_ends.is_some_and(|at| at <= it.now);
            it.account_mut().news.list |= is_over;
        });
    }
}

impl Running {
    fn on(helper: Spoken, old: Option<&str>) -> Self {
        let (numbers, rows, held) = Default::default();
        let mut it = Self {
            helper,
            now: 0,
            old: old.map(Into::into),
            unreadable: None,
            signing_out: false,
            is_unwritten: false,
            copy: CopyPlan::default(),
            numbers,
            mute_ends: None,
            rows,
            held,
            faces: Default::default(),
            workspaces: Vec::new(),
            lost: HashSet::new(),
            stood: None,
            news: None,
        };
        it.account_mut().news.list = true;
        it
    }
    fn account(&self) -> &Account {
        self.helper.account()
    }
    fn account_mut(&mut self) -> &mut Account {
        self.helper.account_mut()
    }
    fn service(&self) -> LinkedService {
        self.account().service
    }

    fn wake_at(&self) -> Option<i64> {
        self.helper.wake().into_iter().chain(self.mute_ends).min()
    }

    // --- the form before

    fn read_old(&mut self, now: i64) {
        let Some(path) = self.old.as_deref() else { return };
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                // A stop may have separated putting the file aside from its first replacement.
                if self.account().chats.is_empty()
                    && matches!(self.service(), LinkedService::Signal | LinkedService::WhatsApp)
                    && let Some(dir) = std::path::Path::new(path).parent()
                    && let Ok(entries) = std::fs::read_dir(dir)
                    && entries.flatten().any(|it| crate::helpers::store::history_aside(&it.file_name().to_string_lossy()))
                {
                    self.account_mut().put_aside();
                }
                return self.missing();
            }
            Err(_) => {
                // The file may still hold the only copy. Do not export over it, even if it becomes writable later.
                self.unreadable = self.old.take();
                return;
            }
        };
        let text = std::str::from_utf8(&bytes).ok();
        match text.and_then(|text| self.helper.read_old(now, text)) {
            Some(true) if self.account().shelf.lasts() => self.keep_old(now),
            Some(_) => {}
            None => {
                let aside = format!("{path}.unreadable-{now}");
                if !matches!(std::path::Path::new(&aside).try_exists(), Ok(false)) || std::fs::rename(path, aside).is_err() {
                    self.unreadable = self.old.take();
                } else {
                    self.account_mut().put_aside();
                    self.missing();
                }
            }
        }
    }
    /// A known size describes the previous file. Without that file even a large,
    /// unchanged database needs a fresh copy on the next export.
    fn missing(&mut self) {
        if self.account().shelf.lasts() && self.account().has_something() && self.service() != LinkedService::Matrix {
            self.copy = CopyPlan::opened(None, None);
            self.account_mut().shelf.set_note(SIZE, Some("-1"));
        }
    }

    /// A change in a run with a blocked copy must still reach the next open.
    fn edited(&mut self) {
        if !self.copy.dirty && (self.old.is_some() || self.account().shelf.lasts()) {
            self.copy.dirty = true;
            self.account_mut().shelf.set_note(SIZE, Some("-1"));
        }
    }

    fn clear_history(&mut self) {
        if self.old.is_none() {
            self.old = self.unreadable.take();
        }
        let Some(path) = self.old.as_deref() else { return };
        // A sign-out can also run without a device-side helper. Reclaim any
        // partial writes before putting the empty account in place.
        let path = std::path::Path::new(path);
        if path.file_name().and_then(|name| name.to_str()) == Some("chats.json")
            && let Some(dir) = path.parent()
            && let Ok(entries) = std::fs::read_dir(dir)
        {
            for entry in entries.flatten() {
                if entry.file_name().to_str().is_some_and(crate::helpers::store::history_copy) && entry.file_type().is_ok_and(|kind| kind.is_file()) {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
        self.signing_out = true;
        self.keep_old(self.now);
    }

    fn keep_old(&mut self, now: i64) {
        let Some(path) = self.old.clone() else { return };
        let lasts = self.account().shelf.lasts();
        let matrix = self.service() == LinkedService::Matrix;
        let text = (!matrix).then(|| {
            self.account_mut().mark_history();
            self.account().old_form(lasts)
        });
        if lasts {
            // Persist the account rows and their own import note before publishing the database id.
            // A failed checkpoint must leave the previous writer's copy available for another try.
            let clearing = self.signing_out && !self.account().has_something();
            if !matrix && !clearing {
                self.account_mut().shelf.set_note(super::carry::READ, Some(""));
            }
            self.account_mut().commit();
            if !self.account().shelf.flushed() && !clearing {
                self.copy.failed(now);
                return;
            }
        }
        let size = text.as_ref().map_or(0, |text| text.len() as i64);
        let is_kept = if let Some(text) = text {
            put_file(&path, &text)
        } else {
            if lasts || !self.account().has_something() {
                match std::fs::remove_file(path) {
                    Ok(()) => true,
                    Err(error) => error.kind() == std::io::ErrorKind::NotFound,
                }
            } else {
                true
            }
        };
        if !is_kept {
            if self.signing_out {
                self.account_mut().erased = true;
            }
            self.copy.failed(now);
        } else {
            self.copy.written(now, size);
            self.signing_out = false;
            self.account_mut().shelf.set_note(SIZE, Some(&size.to_string()));
            self.is_unwritten = false;
            let account = self.account_mut();
            account.erased = false;
            account.shelf.set_note(EXPORTED, Some(&now.to_string()));
            account.mark_exported_rows();
        }
    }

    /// Keeps what that form must not go on without: that something is gone, or anything where it is all there is.
    fn keep_unwritten(&mut self, now: i64) {
        if self.account().erased || self.is_unwritten {
            self.keep_old(now);
        }
    }

    // --- what the app is told

    fn row(&self, id: &str) -> Option<LinkedRow> {
        let it = self.account();
        let chat = it.row(self.now, id)?;
        let channel = it.channel(self.now, id);
        Some(LinkedRow {
            chat,
            workspace: it.team_of(id),
            kind: it.kind_of(id)?,
            who: match &self.helper {
                Spoken::Telegram(td) => td.network.direct_user(id),
                _ => it.other_in(id),
            },
            personal: it.is_personal(id),
            writes: it.takes(id),
            older: it.has_older(id),
            waits: it.own_line_waits(id),
            page: it.page_of(id),
            deleted: it.deleted_in(id),
            origin: channel.as_ref().filter(|it| it.thread).and_then(|_| it.thread_origin(id)).map(|it| it.1),
            typing: it.typing_in(id).into_iter().map(Into::into).collect(),
            news: it.latest(id),
            channel,
        })
    }

    /// Gives the app a chat's messages from now on, and those of the channel a thread is under.
    fn hold(&mut self, chat: &str) {
        let parent = self.rows.get(chat).and_then(|it| it.channel.as_ref()).filter(|it| it.thread).map(|it| it.parent.clone());
        for chat in [Some(chat), parent.as_deref()].into_iter().flatten() {
            // One that isn't there yet, or is of a workspace that is switched off, is given once it is.
            if !self.held.contains_key(chat) {
                self.held.insert(chat.into(), Vec::new());
                self.account_mut().opened(chat);
                self.account_mut().news.chats.insert(chat.into());
            }
        }
    }

    /// All there is, as the app is told it first.
    fn all(&self) -> LinkedNews {
        let faces = self.account().people.all.keys().filter_map(|who| self.face(who)).collect();
        let lines = |(chat, all): (&String, &Vec<LinkedMessage>)| LinkedLines { chat: chat.clone(), before: 0, after: 0, messages: all.clone() };
        LinkedNews {
            whole: true,
            rows: self.rows.values().cloned().collect(),
            workspaces: Some(self.account().workspaces.clone()),
            lost: Some(self.account().left.iter().cloned().collect()),
            listings: Some(self.listings()),
            people: faces,
            presence: self.presence(),
            seen: self.helper.seen(),
            lines: self.held.iter().map(lines).collect(),
            ..self.standing()
        }
    }
    fn standing(&self) -> LinkedNews {
        let it = self.account();
        LinkedNews {
            whole: false,
            refresh: LinkedRefresh { after: None, only: None, all: true, typing_only: vec![], access: LinkedAccess::empty() },
            standing: it.standing,
            name: it.name.clone(),
            trouble: it.trouble.clone(),
            why: self.helper.trouble(),
            leaving: self.helper.is_leaving(),
            signing: self.helper.signing().cloned(),
            stage: self.helper.stage(),
            me: it.me.clone(),
            own: it.is_own,
            knows_mentions: it.knows_mentions,
            knows_threads: it.knows_threads,
            rows: Vec::new(),
            gone: Vec::new(),
            workspaces: None,
            lost: None,
            listings: None,
            people: Vec::new(),
            presence: Vec::new(),
            seen: Vec::new(),
            lines: Vec::new(),
        }
    }
    fn face(&self, who: &str) -> Option<LinkedFace> {
        self.account().people.all.get(who)?;
        let LinkedPerson { id, name, handle, picture, phone, .. } = self.helper.person(who);
        Some(LinkedFace { id, name, handle, picture: picture.unwrap_or_default(), phone, contact: self.account().is_contact(who) })
    }
    fn listings(&self) -> Vec<LinkedListing> {
        let all = self.account().channels.iter();
        all.map(|(team, it)| LinkedListing { workspace: team.clone(), whole: it.is_whole, channels: it.read(self.now).collect() }).collect()
    }
    fn presence(&self) -> Vec<LinkedPresence> {
        self.account().presence.iter().map(|(who, word)| LinkedPresence { who: who.clone(), word: word.clone() }).collect()
    }

    /// Works out what changed in this turn.
    fn look(&mut self) {
        let mut said = std::mem::take(&mut self.account_mut().news);
        let people: Vec<_> = self.account().people.changed.iter().cloned().collect();
        let stands = self.standing();
        if let (true, Some(stood)) = (std::mem::take(&mut said.heard), &mut self.stood) {
            stood.trouble.clone_from(&stands.trouble);
        }
        if said == News::default() && people.is_empty() && self.stood.as_ref() == Some(&stands) {
            return;
        }
        let stood = self.stood.replace(stands.clone());
        let is_first = said.whole || stood.is_none();
        let mut news = stands;
        if said.list || is_first {
            let account = self.account();
            if !is_first {
                let access = &mut news.refresh.access;
                access.teams_changed(&self.workspaces, &account.workspaces);
                for id in account.left.difference(&self.lost).filter(|id| self.rows.contains_key(*id)) {
                    access.changes += 1;
                    access.chats.push(id.clone());
                }
            }
            let (workspaces, lost) = (account.workspaces.clone(), account.left.clone());
            self.workspaces = workspaces;
            self.lost = lost;
        }
        // A name may stand in any chat.
        let all = said.list || !people.is_empty();
        let mut rows: Vec<String> = if all {
            self.account().chats.keys().chain(self.rows.keys().filter(|id| !self.account().chats.contains_key(*id))).cloned().collect()
        } else {
            said.chats.iter().cloned().collect()
        };
        if !all && self.service() == LinkedService::Discord {
            // What a thread hangs from is a message of its channel.
            let is_under = |it: &LinkedRow| it.channel.as_ref().is_some_and(|it| it.thread && said.chats.contains(&it.parent));
            rows.extend(self.rows.iter().filter(|it| is_under(it.1)).map(|it| it.0.clone()));
        }
        for id in rows {
            match self.row(&id) {
                // A channel on Telegram is in no list. The app hears of it once it is opened.
                Some(row) if !row.chat.listed && !self.rows.contains_key(&id) && !self.held.contains_key(&id) => {}
                Some(row) if self.rows.get(&id) != Some(&row) => {
                    if !self.rows.contains_key(&id) && self.account().chats.get(&id).is_some_and(|it| it.is_new) {
                        self.held.entry(id.clone()).or_default();
                        said.chats.insert(id.clone());
                    }
                    if self.rows.get(&id).is_some_and(|old| old.reads_as(&row)) {
                        news.refresh.typing_only.push(id.clone());
                    }
                    if self.rows.get(&id).and_then(|r| r.channel.as_ref()).is_some_and(|c| c.member)
                        && row.channel.as_ref().is_some_and(|c| !c.member)
                    {
                        news.refresh.access.chats.push(id.clone());
                    }
                    self.rows.insert(id, row.clone());
                    news.rows.push(row);
                }
                Some(_) => {}
                None => {
                    if self.rows.remove(&id).is_some() {
                        self.held.remove(&id);
                        news.refresh.access.chats.push(id.clone());
                        news.gone.push(id);
                    }
                }
            }
        }
        let mut held = std::mem::take(&mut self.held);
        for (chat, had) in &mut held {
            let shows =
                |it: &LinkedMessage| it.media.iter().any(|it| said.files.contains(&it.file) || it.still.is_some_and(|it| said.files.contains(&it)));
            if people.is_empty() && !said.chats.contains(chat) && (said.files.is_empty() || !had.iter().any(shows)) {
                continue;
            }
            let is = self.account().messages(chat);
            if is == *had {
                continue;
            }
            let before = had.iter().zip(&is).take_while(|(a, b)| a == b).count();
            let after = had[before..].iter().rev().zip(is[before..].iter().rev()).take_while(|(a, b)| a == b).count();
            let messages = is[before..is.len() - after].to_vec();
            news.lines.push(LinkedLines { chat: chat.clone(), before: before as u32, after: after as u32, messages });
            *had = is;
        }
        self.held = held;
        if said.list {
            news.workspaces = Some(self.account().workspaces.clone());
            news.lost = Some(self.account().left.iter().cloned().collect());
        }
        if said.listings {
            news.listings = Some(self.listings());
        }
        if said.presence {
            news.presence = self.presence();
            news.seen = self.helper.came_or_went();
        }
        news.people = people.iter().filter_map(|who| self.face(who)).collect();
        // What was said again changes nothing, and is told to nobody.
        if is_first {
            let all = self.all();
            self.faces = all.people.iter().map(|p| p.id.clone()).collect();
            self.news = Some(all);
        } else if stood.as_ref() != Some(&news) {
            news.redraw(stood.as_ref(), &self.faces);
            self.faces.extend(news.people.iter().map(|p| p.id.clone()));
            self.news = Some(news);
        }
    }
}

impl LinkedAccess {
    fn empty() -> Self {
        Self { changes: 0, teams: vec![], gaps: vec![], chats: vec![] }
    }

    fn teams_changed(&mut self, before: &[LinkedWorkspace], after: &[LinkedWorkspace]) {
        let now: BTreeMap<_, _> = after.iter().map(|w| (&w.id, w)).collect();
        for old in before {
            match now.get(&old.id) {
                Some(it) if it.me == old.me => {
                    if !old.connected || it.connected {
                        continue;
                    }
                    self.gaps.push(old.id.clone());
                }
                _ => self.teams.push(old.id.clone()),
            }
            self.changes += 1;
        }
    }
}

impl LinkedRow {
    /// The typing strip is drawn separately from the conversation.
    fn reads_as(&self, other: &Self) -> bool {
        self.chat == other.chat
            && self.channel == other.channel
            && self.workspace == other.workspace
            && self.kind == other.kind
            && self.who == other.who
            && self.personal == other.personal
            && self.writes == other.writes
            && self.older == other.older
            && self.waits == other.waits
            && self.page == other.page
            && self.origin == other.origin
            && self.deleted.len() == other.deleted.len()
            && self.news.as_ref().map(|m| &m.id) == other.news.as_ref().map(|m| &m.id)
    }
}

impl LinkedNews {
    fn redraw(&mut self, old: Option<&Self>, faces: &std::collections::HashSet<String>) {
        let same = old.is_some_and(|old| {
            old.why == self.why
                && old.trouble == self.trouble
                && old.standing == self.standing
                && old.name == self.name
                && old.signing == self.signing
                && old.stage == self.stage
                && old.me == self.me
                && old.own == self.own
                && old.knows_mentions == self.knows_mentions
                && old.knows_threads == self.knows_threads
        });
        if same && self.stage.lists {
            self.refresh.after = Some(40);
            self.refresh.all = false;
            return;
        }
        // A first name arrives with a first message. A changed name or a picture can be visible anywhere.
        if !same
            || self.workspaces.is_some()
            || self.listings.is_some()
            || self.people.iter().any(|p| p.contact || !p.picture.is_empty() || faces.contains(&p.id))
        {
            return;
        }
        let mut changed = self.rows.iter().map(|r| &r.chat.id).chain(&self.gone).chain(self.lines.iter().map(|l| &l.chat));
        if let Some(id) = changed.next() {
            if changed.all(|other| other == id) {
                self.refresh.only = Some(id.clone());
                self.refresh.all = false;
            }
        } else {
            self.refresh.all = self.presence.is_empty() && self.seen.is_empty();
        }
    }
}

impl Engine for Linked {
    fn commit(&mut self) -> Vec<Block> {
        let each = self.on.iter_mut().flat_map(|it| {
            it.look();
            it.account_mut().commit()
        });
        each.collect()
    }
    fn settle(&mut self) {
        self.on.iter_mut().for_each(|it| it.news = None);
    }
}

/// Lets go of every account, as the database is closed.
pub fn linked_closed(core: &mut Core) {
    let now = core.now;
    core.linked.on.iter_mut().for_each(|it| it.keep_unwritten(now));
    *core.linked = Linked::default();
}

/// Whether a file was written. A browser has none.
#[cfg(not(target_family = "wasm"))]
fn put_file(path: &str, text: &str) -> bool {
    crate::database::put_file(path.as_ref(), text.as_bytes()).is_ok()
}
#[cfg(target_family = "wasm")]
fn put_file(_: &str, _: &str) -> bool {
    false
}

/// Where an account is kept: in the device's database, or in memory where that isn't open.
fn open(core: &mut Core, network: LinkedService) -> Result<Box<dyn Shelf>, Refusal> {
    if network == LinkedService::Telegram {
        return Ok(Box::new(shelf::Nowhere));
    }
    #[cfg(not(target_family = "wasm"))]
    if let Some(it) = &core.database {
        return Ok(Box::new(super::database::Shelved(it.clone(), network.id())));
    }
    let own = take_own(&mut core.blocks, |name| shelf::is_of(name, network.id()));
    Ok(Box::new(Memory::from(network.id(), &own).ok_or_else(|| Refusal("what was kept can't be read".into()))?))
}

#[cfg(test)]
mod transfer_tests {
    use super::*;

    #[test]
    fn a_gap_keeps_the_sources_but_a_different_login_must_forget_them() {
        let team = |id: &str, me: &str, connected| LinkedWorkspace {
            id: id.into(),
            name: id.into(),
            domain: String::new(),
            url: String::new(),
            icon: None,
            me: me.into(),
            my_name: String::new(),
            connected,
            muted: false,
            muted_until: None,
        };
        let before = [team("one", "a", true), team("two", "b", true), team("three", "c", true), team("four", "d", false)];
        let after = [team("one", "a", false), team("two", "c", true), team("four", "d", true)];
        let mut access = LinkedAccess::empty();
        access.teams_changed(&before, &after);
        assert_eq!(access.changes, 3);
        assert_eq!(access.gaps, ["one"]);
        assert_eq!(access.teams, ["two", "three"]);
    }

    #[test]
    fn the_first_notifies_and_the_last_carries_the_caption() {
        let words = LinkedWords { text: "look".into(), target: Some("t".into()), thread: None, mentions: vec![], notify: true, broadcast: false };
        let files = linked_transfers(LinkedService::Discord, "dir", "/", vec!["/a/a.jpg".into(), "/b/b.png".into()], words.clone(), false, 10);
        assert_eq!(files[0].file.kept, "dir/files/sent-10-0.jpg");
        assert!(files[0].copy && files[0].words.notify && files[0].words.text.is_empty());
        assert!(!files[1].words.notify && files[1].last);
        assert_eq!(files[1].words.text, "look");
        assert!(files.iter().all(|it| it.words.target.as_deref() == Some("t")));
        let one = linked_transfers(LinkedService::Telegram, "dir", "\\", vec!["C:\\a.jpg".into()], words.clone(), false, 10);
        assert_eq!(one[0].words, words);
        assert_eq!(one[0].file.name, "a.jpg");
        assert!(!one[0].copy);
        assert_eq!(one[0].file.kept, one[0].file.path);
    }

    #[test]
    fn the_last_helper_status_and_post_failures_match_the_linked_account() {
        use LinkedView::*;
        let change = |network, previous, connected| {
            linked_view(LinkedViewChange { network, previous, standing: LinkedStanding::Away, signing: false, connected })
        };
        assert_eq!(change(LinkedService::Signal, Ready, false), Ready);
        assert_eq!(change(LinkedService::Signal, SigningIn, true), SignedOut);
        assert_eq!(change(LinkedService::Telegram, Ready, false), SignedOut);
        assert_eq!(change(LinkedService::Telegram, SignedOut, true), SigningIn);
        assert_eq!(linked_mention_name("@name").as_deref(), Some("name"));
        assert_eq!(linked_mention_name("@name:example.com"), None);
        assert!(linked_login_end(Ready, false).accepted);
        assert!(!linked_login_end(Ready, true).accepted);
        assert_eq!(linked_login_end(SigningIn, false).view, SignedOut);
        assert_eq!(linked_after_logout(false), Unavailable);
        assert_eq!(linked_destination_files(LinkedService::Signal, "/local", "f").incoming, "/local/files/f.part");
        assert_eq!(linked_destination_files(LinkedService::Matrix, "/local", "f").incoming, "/local/files/f");
        assert!(linked_can_post(Ready, None));
        assert!(!linked_can_post(Ready, Some(" \u{feff}")));
        assert!(!linked_can_post(SigningIn, Some("hello")));
        assert_eq!(linked_post_result(Some(LinkedRefusal::Late)), LinkedPostResult::Report);
        assert_eq!(linked_post_result(Some(LinkedRefusal::MessageGone)), LinkedPostResult::Reject);
        assert_eq!(linked_post_result(Some(LinkedRefusal::Told)), LinkedPostResult::Failed);
        assert!(linked_resubmit_sign_out(true, 1));
        assert!(!linked_resubmit_sign_out(true, 2));
        assert!(!linked_resubmit_sign_out(false, 1));
    }

    #[test]
    fn signal_replaces_a_short_copy_but_uses_complete_downloads() {
        assert!(linked_download(LinkedService::Signal, 2, Some(1)).discard);
        assert!(linked_download(LinkedService::Signal, 2, Some(2)).found);
        assert!(linked_download(LinkedService::Discord, 2, Some(1)).found);
        assert!(!linked_download(LinkedService::Signal, 0, None).found);
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod history_tests;
