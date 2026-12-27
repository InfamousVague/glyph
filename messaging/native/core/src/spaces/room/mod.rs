//! The room of a space: everything that happens in its chat, from one turn to the next. Who is there, what is said and
//! heard and kept of it, the roles, what waits for a moderator, what is on its way, and what those who were away are told.
//!
//! A room goes by a number, since a device may have several of one space, each with a signer of its own: the person's,
//! which keeps what it hears, and those of agents, which keep nothing from one run to the next. The rules it goes by are
//! the space's ([`super`]), and all it asks of the rest of the app is in [`outside`].
mod answer;
mod signals;
use signals::*;
mod adapter;
use adapter::*;
use shown::RoomPerson;
mod circles;
mod heard;
mod held;
mod here;
mod outside;
mod rights;
mod run;
pub(super) mod say;
pub(crate) mod shown;
#[cfg(test)]
mod tests;

use super::kept::{Arriving, Book, FEW, MOST, Message as Row, Paper, Shelves, is_own};
use super::message::Message;
use super::packets::Hi;
use super::roster::{Kind, Notice, Role, Roster};
use super::seals::{Check, Known};
use super::web_roster::WebRoster;
use crate::automod::{Rules, Verdict};
use crate::blocks::{Block, take_own};
use crate::calls;
use crate::calls::Refusal;
use crate::circles::{Place, Tag};
use crate::json::Json;
use crate::running::{Core, Engine, Kept, room_kept};
use crate::search;
use answer::Answer;
use held::Automod;
use here::Person;
use outside::{RoomFacts, RoomPacket, RoomSeat, RoomSpace, RoomWho};
pub use outside::{RoomKey, RoomSent, RoomWay};
use shown::{News, RoomOut, RoomShows, RoomState};
pub use shown::{RoomFile, RoomMention, RoomMessage, RoomPoll, RoomTally, RoomVote};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::Arc;

calls! {
    now {
        pub fn space_history(input: SpaceHistoryInput) -> SpaceHistoryPlan { adapter::history(input) }
        pub fn space_writes(granted: bool, out: bool, outside: bool) -> bool { granted && !out && !outside }
        pub fn space_dj(songs: Vec<Option<String>>) -> Option<String> { songs.into_iter().flatten().find(|s| !s.is_empty()) }
        pub fn space_post_defaults(ids: Vec<&str>, open: bool, exceptions: Vec<&str>) -> Vec<bool> {
            let exceptions: BTreeSet<_> = exceptions.into_iter().collect();
            ids.into_iter().map(|id| exceptions.contains(id) != open).collect()
        }
        pub fn space_sign_limit() -> u32 { 10_000 }
        pub fn space_opened(words: &[u8], key: RoomKey) -> Option<SpaceOpened> { signals::opened(words,key) }
        pub fn space_signal(from: &str, packet: &str) -> Option<SpaceSignalPlan> { signals::receive(from,packet) }
        pub fn space_photo_request(id: &str, present: Option<&str>) -> SpacePhotoRequest { signals::request(id,present) }
        pub fn space_photo_reply(to: &str, small: &str, sharp: &str) -> Option<String> { signals::picture(to,small,sharp) }
        pub fn space_revoke(to: Option<&str>, raw: &str) -> Option<String> { signals::revoke(to,raw) }
        pub fn space_typing(on: bool) -> String { crate::json!({"t":"typing","on":on}).to_string() }
        /// A removal or failed write invalidates the old copy immediately. Reserve a fresh
        /// timestamp before starting the write so a second request cannot start the same work.
        pub fn space_keep_old(begun: bool, keeps: bool, previous: Option<i64>, now: i64, after: i64) -> Option<i64> {
            (begun && keeps && previous.is_none_or(|at| now.saturating_sub(at) >= after)).then_some(now)
        }
        pub fn space_room_data(channel: crate::talk::Channel, room: String, web: Option<i64>) -> RoomSpace { adapter::space(channel,room,web) }
        pub fn space_dispatch(send: SpaceSend) -> SpaceDispatch { adapter::dispatch(send) }
        pub fn space_retune(changed: bool, opened: bool, old: &str, next: &str, anchor: bool) -> SpaceRetune { adapter::retune(changed,opened,old,next,anchor) }
        pub fn space_queue(heard: u32, locked: u32) -> SpaceQueue { adapter::queue(heard,locked) }
        pub fn space_music(was: SpaceMusic, song: Option<&str>, camera: Option<bool>, screen: Option<bool>, voice: Option<bool>) -> Option<SpaceMusic> {
            adapter::music(was,song,camera,screen,voice)
        }
        pub fn space_people(previous: Vec<RoomPerson>, incoming: Vec<RoomPerson>, stranger: Option<RoomPerson>, drawn: Vec<RoomPerson>, whole: bool) -> SpacePeople {
            adapter::people(previous,incoming,stranger,drawn,whole)
        }
        pub fn space_notifications(delta: SpaceRoomDelta, old: RoomState, now: RoomState) -> SpaceNotifications { adapter::notifications(delta,old,now) }
        pub fn space_voting_times(times: Vec<i64>, at: i64, now: i64, until: i64) -> Vec<u32> {
            times.into_iter().enumerate().filter(|(_,t)| *t >= at && *t <= now && *t < until).map(|(i,_)| i as u32).collect()
        }
        pub fn space_blocked_words(words: &str, rules: &str, moderates: bool) -> Option<Verdict> {
            if moderates { return None; }
            let verdict = room_verdict(words,rules);
            (verdict.action == crate::automod::Action::Block).then_some(verdict)
        }
        pub fn space_circle_claim(circle: Option<&str>, blend: bool) -> Option<String> {
            let id = circle.filter(|c| !blend && crate::files::is_hex(c,64))?;
            let parent = crate::files::hex(&crate::crypto::derive(&crate::files::unhex(id)?, "circle room")[..16]);
            Some(crate::files::hex(&crate::crypto::sha256(parent.as_bytes())))
        }
        /// Counts votes of a poll, each person once. `me` is this device's person, `person` what their votes are counted under
        /// ([`RoomState`]).
        pub fn poll_tally(poll: RoomPoll, votes: Vec<RoomVote>, me: &str, person: &str) -> RoomTally {
            shown::tally(poll, votes, me, person)
        }
        /// What the automod makes of `words` by the rules in force ([`RoomRoles`]): why something waits, or why it can't be said.
        pub fn room_verdict(words: &str, rules: &str) -> Verdict {
            crate::automod::check(words, &Json::read(rules).map(|it| Rules::read(&it)).unwrap_or_default())
        }
    }
    turn {
        /// Begins with what is kept of spaces in the device's database, which is at `file` where nothing else opened it yet;
        /// without one, in the blocks the core began with.
        pub fn rooms_begin(core: &mut Core, file: Option<&str>) -> Result<(), Refusal> {
            *core.rooms = Rooms::default();
            core.rooms.shelves = Some(open(core, file)?);
            search::opened(core);
            Ok(())
        }
        /// Tells which ids people had before, each with the one it is now; and what someone is called whose name is unfit to
        /// show, with `{id}` for the start of their id.
        pub fn rooms_names(core: &mut Core, was: Vec<&str>, now: Vec<&str>, stand_in: &str) {
            let moved = was.into_iter().zip(now).map(|(was, now)| (was.into(), now.into())).collect();
            core.rooms.names = Arc::new(Names { moved, stand_in: stand_in.into() });
            for number in core.rooms.all.keys().copied().collect::<Vec<_>>() {
                let names = core.rooms.names.clone();
                at(core, number, |at| {
                    at.room.names = names;
                    at.room.news.whole = true;
                });
            }
        }
        /// Takes in what an earlier version kept of a space, or wrote since: the file with its messages, the one beside it,
        /// and the app's choices about it, as they are. That is done before anything of the space is heard.
        pub fn room_take_old(core: &mut Core, space: &str, file: Option<&[u8]>, tail: Option<&[u8]>, choices: Vec<Kept>) {
            let (now, choices) = (core.now, choices.into_iter().map(|it| (it.name, it.value)).collect::<Vec<_>>());
            if let Some(shelves) = core.rooms.shelves.as_mut() {
                if file.is_some() || tail.is_some() {
                    shelves.take_files(space, true, file, tail, &choices, now);
                } else {
                    shelves.take_old(space, None, &choices, now);
                }
            }
        }
        /// Reads of an actual snapshot and tail distinguish an unavailable
        /// file from a missing one. Other room choices are independent.
        pub fn room_take_files(core: &mut Core, space: &str, readable: bool, file: Option<&[u8]>, tail: Option<&[u8]>, choices: Vec<Kept>) {
            let (now, choices) = (core.now, choices.into_iter().map(|it| (it.name, it.value)).collect::<Vec<_>>());
            if let Some(shelves) = core.rooms.shelves.as_mut() {
                shelves.take_files(space, readable, file, tail, &choices, now);
            }
        }
        /// After a restart the device must check the files again before exporting.
        pub fn room_files_checked(core: &mut Core, space: &str) -> bool {
            core.rooms.shelves.as_ref().is_some_and(|it| it.files_checked(space))
        }
        /// No export mark may survive a failed write. Read again before retry.
        pub fn room_file_write_failed(core: &mut Core, space: &str) {
            if let Some(shelves) = core.rooms.shelves.as_mut() {
                shelves.file_write_failed(space);
            }
        }
        /// What an earlier version would not find of a space as it is now, as choices of the app. The one that is named
        /// `hangout_<space>_m` is the file with its messages, written whole before the one beside it is deleted.
        pub fn room_give_old(core: &mut Core, space: &str) -> Result<Vec<Kept>, Refusal> {
            // Handing over the snapshot lets the host retire the old tail. Flush
            // its rows before give_old advances any export marks, so a refused
            // checkpoint leaves the same work available for a later attempt.
            #[cfg(not(target_family = "wasm"))]
            if let Some(database) = &core.database {
                database.flush()?;
            }
            let given = core.rooms.shelves.as_mut().map_or_else(Vec::new, |it| it.give_old(space));
            Ok(given.into_iter().map(|(name, value)| Kept { name, value }).collect())
        }
        /// The newest messages kept of a space, whether it has a room now or not. The oldest first.
        pub fn room_messages(core: &mut Core, space: &str, most: u32) -> Vec<RoomMessage> {
            let rows = core.rooms.shelves.as_ref().map_or_else(Vec::new, |it| it.page(space, None, most as usize));
            rows.iter().rev().filter_map(read).map(|it| shown::shown(&it)).collect()
        }
        /// Lets go of all that is kept of every space, and of their rooms.
        pub fn rooms_forget(core: &mut Core) {
            core.rooms.all.keys().copied().collect::<Vec<_>>().into_iter().for_each(|room| room_end(core, room));
            core.rooms.shelves.iter_mut().for_each(Shelves::forget);
        }
        /// Begins a room, which goes by the number `room` from now on: the app's choice, and the same when the core is opened
        /// anew, so that whatever watches the room goes on.
        pub fn room_begin(core: &mut Core, room: u32, seat: RoomSeat, space: RoomSpace, facts: RoomFacts, who: RoomWho) -> Result<(), Refusal> {
            let rooms = &mut *core.rooms;
            if !seat.keeps {
                rooms.alone.insert(room, Shelves::in_blocks(&[], FEW).expect("nothing can be read"));
            }
            let names = rooms.names.clone();
            let shelves = rooms.alone.get_mut(&room).or(rooms.shelves.as_mut()).ok_or_else(|| Refusal("the spaces are not open".into()))?;
            rooms.all.insert(room, Room::begin(seat, space, facts, who.into(), names, shelves));
            at(core, room, |at| at.begun());
            Ok(())
        }
        /// Leaves a room and lets go of it. What it kept stays.
        pub fn room_end(core: &mut Core, room: u32) {
            at(core, room, |at| at.close());
            core.rooms.all.remove(&room);
            core.rooms.alone.remove(&room);
            sleep(core);
        }
        /// Tells what became of the space: it is of another kind, or open to websites, or no longer.
        pub fn room_space(core: &mut Core, room: u32, space: RoomSpace) {
            at(core, room, |at| at.is_space(space));
        }
        /// Tells what the circles know of the space, whenever that changes.
        pub fn room_facts(core: &mut Core, room: u32, facts: RoomFacts) {
            at(core, room, |at| at.is_told(facts));
        }
        /// Tells whether the newest key of the space is missing here: what is said there waits for it. It is told too when
        /// any key came.
        pub fn room_locked(core: &mut Core, room: u32, locked: bool) {
            at(core, room, |at| at.is_locked(locked));
        }
        /// Tells the room who this device's person is now. It is said again each time, for it is taken as true for a while.
        pub fn room_who(core: &mut Core, room: u32, who: RoomWho) {
            at(core, room, |at| at.is_now(who.into()));
        }

        /// Goes into the room on the relay, and stays there until it is closed.
        pub fn room_open(core: &mut Core, room: u32) {
            at(core, room, |at| at.open());
        }
        pub fn room_close(core: &mut Core, room: u32) {
            at(core, room, |at| at.close());
        }
        /// This device is in the room on the relay, though that was not waited for any more: with these.
        pub fn room_joined(core: &mut Core, room: u32, there: Vec<&str>) {
            at(core, room, |at| at.joined(there.into_iter().map(Into::into).collect()));
        }
        /// The relay is gone, and the room with it.
        pub fn room_dropped(core: &mut Core, room: u32) {
            at(core, room, |at| at.dropped());
        }
        pub fn room_came(core: &mut Core, room: u32, id: &str) {
            at(core, room, |at| at.came(id));
        }
        pub fn room_went(core: &mut Core, room: u32, id: &str) {
            at(core, room, |at| at.went(id));
        }
        /// What was said in the room, in the order it came. What the relay kept comes a few hundred at a time: each is checked, and
        /// everything else waits for the turn to end.
        pub fn room_heard(core: &mut Core, room: u32, packets: Vec<RoomPacket>) {
            at(core, room, |at| packets.iter().for_each(|it| at.heard(it)));
        }
        /// The relay handed over all it had kept of the room up to `mark`. `room_kept` says whether all of that is kept here too,
        /// once that is known.
        pub fn room_caught_up(core: &mut Core, room: u32, mark: i64) {
            at(core, room, |at| at.room.caught_up.push(mark));
        }
        /// Asks the relay and those who are there for everything again. `room_done` says whether all of it came.
        pub fn room_again(core: &mut Core, room: u32, task: u32) {
            at(core, room, |at| at.again(task));
        }
        /// Says again what this person said in a blend in the last month, for its key was another than the others had.
        /// Whether that was done.
        pub fn room_say_again(core: &mut Core, room: u32) -> bool {
            at(core, room, |at| at.say_again()).unwrap_or_default()
        }

        /// Says a message, given as it is said in the room: a poll, a file and an agent's word are messages too. What `draft`
        /// lacks of its id, its time, its writer's name and what it answers is filled in. Of an agent's the app has found out
        /// that it may, and to one that is paid for, or that pages read, it has added what shows so (`pr` and `im`). Whether it
        /// is said.
        pub fn room_say(core: &mut Core, room: u32, draft: &str) -> bool {
            at(core, room, |at| at.say_message(draft)).unwrap_or_default()
        }
        /// Whether `room_say` would say it, for one that is to be paid for first.
        pub fn room_may_say(core: &mut Core, room: u32, draft: &str) -> bool {
            at(core, room, |at| at.drafted(draft).is_some()).unwrap_or_default()
        }
        /// Changes the words of a message, with whom they mention as a message has it.
        pub fn room_edit(core: &mut Core, room: u32, id: &str, words: &str, mentions: &str) -> bool {
            at(core, room, |at| at.edit(id, words, mentions)).unwrap_or_default()
        }
        /// Takes a message away, out of the chat or from among those that wait for a moderator.
        pub fn room_delete(core: &mut Core, room: u32, id: &str) -> bool {
            at(core, room, |at| at.delete(id)).unwrap_or_default()
        }
        pub fn room_vote(core: &mut Core, room: u32, poll: &str, choices: Vec<i64>) -> bool {
            at(core, room, |at| at.vote(poll, &choices)).unwrap_or_default()
        }
        /// Puts an emoji on a message, or takes it off again.
        pub fn room_react(core: &mut Core, room: u32, id: &str, emoji: &str) -> bool {
            at(core, room, |at| at.react(id, emoji)).unwrap_or_default()
        }
        /// Tells the others of a tip this person gave.
        pub fn room_tip(core: &mut Core, room: u32, id: &str, tip: &str, amount: i64) {
            at(core, room, |at| at.tip(id, tip, amount));
        }
        /// Says something another part of the app has to say there, as a packet in JSON: that somebody is typing, a picture,
        /// what a blend's circles tell one another. `keep`: for those who come later too.
        pub fn room_tell(core: &mut Core, room: u32, packet: &str, keep: bool) {
            at(core, room, |at| at.tell(packet, keep));
        }
        /// In a space open to websites, has a message that is to be said be the circle's alone.
        pub fn room_keep_inside(core: &mut Core, room: u32, id: &str) {
            at(core, room, |at| at.keep_inside(&[id]));
        }

        /// Describes the space, or puts a message on top of it; without words neither. As with all that follow, `room_done`
        /// says with the `task`'s number whether it was done.
        pub fn room_set_about(core: &mut Core, room: u32, task: u32, words: &str) {
            at(core, room, |at| at.set_notice(task, Kind::About, words));
        }
        pub fn room_set_pin(core: &mut Core, room: u32, task: u32, id: &str) {
            at(core, room, |at| at.set_notice(task, Kind::Pin, id));
        }
        /// Gives somebody a role.
        pub fn room_set_role(core: &mut Core, room: u32, task: u32, id: &str, role: &str) {
            at(core, room, |at| at.set_role(task, id, role));
        }
        /// Has the space's `owner`, by the key they had before, make `id` an admin.
        pub fn room_grant(core: &mut Core, room: u32, task: u32, owner: &[u8], id: &str) {
            at(core, room, |at| at.grant(task, owner, id));
        }
        pub fn room_mute(core: &mut Core, room: u32, task: u32, id: &str, on: bool) {
            at(core, room, |at| at.mute(task, id, on));
        }
        /// Puts somebody out of the space, who may come in again.
        pub fn room_remove(core: &mut Core, room: u32, id: &str) -> bool {
            at(core, room, |at| at.remove(id)).unwrap_or_default()
        }
        pub fn room_ban(core: &mut Core, room: u32, task: u32, id: &str, on: bool) {
            at(core, room, |at| at.ban(task, id, on));
        }
        /// Makes a role, given in JSON as a roster has it, or changes the one with its id.
        pub fn room_save_role(core: &mut Core, room: u32, task: u32, role: &str) {
            let role = Json::read(role).and_then(|it| Role::read(&it));
            at(core, room, |at| match role {
                Some(role) => at.save_role(task, role),
                None => at.done(task, false),
            });
        }
        pub fn room_delete_role(core: &mut Core, room: u32, task: u32, id: &str) {
            at(core, room, |at| at.delete_role(task, id));
        }
        /// Has only some speak in the space and the rest listen, or everyone speak again.
        pub fn room_set_stage(core: &mut Core, room: u32, task: u32, on: bool) {
            at(core, room, |at| at.set_stage(task, on));
        }
        /// The role of whoever is given none.
        pub fn room_set_newcomer(core: &mut Core, room: u32, task: u32, role: &str) {
            at(core, room, |at| at.set_newcomer(task, role));
        }
        /// Sets the automod's rules, given in JSON.
        pub fn room_set_automod(core: &mut Core, room: u32, task: u32, rules: &str) {
            at(core, room, |at| at.set_rules(task, rules));
        }
        /// Lets a message through that waits for a moderator.
        pub fn room_approve(core: &mut Core, room: u32, task: u32, id: &str) {
            at(core, room, |at| at.approve(task, id));
        }
    }
    feed {
        /// What a room has to show.
        pub fn room(core: &Core, first: bool, number: u32) -> Option<RoomShows> {
            let rooms = &*core.rooms;
            rooms.all.get(&number)?.news(rooms.alone.get(&number).or(rooms.shelves.as_ref())?, first)
        }
    }
}

/// The rooms of this device.
#[derive(Default)]
pub struct Rooms {
    /// What is kept of spaces; none before the core was told to begin with it.
    shelves: Option<Shelves>,
    /// The shelves of rooms that keep nothing, gone with them.
    alone: BTreeMap<u32, Shelves>,
    all: BTreeMap<u32, Room>,
    known: Known,
    names: Arc<Names>,
}

#[derive(Default)]
struct Names {
    /// The ids that people had before, each with the one it is now.
    moved: HashMap<String, String>,
    /// What someone is called whose name is unfit to show.
    stand_in: String,
}

struct Room {
    space: RoomSpace,
    told: RoomFacts,
    /// The circles of a blend, the host's first.
    places: Vec<Place>,
    me: String,
    key: Vec<u8>,
    /// What this device's person says of themself.
    hi: Hi,
    names: Arc<Names>,

    opened: bool,
    /// Whether this device is in the room on the relay, and whether it is known not to be.
    reached: bool,
    dropped: bool,
    /// Which opening this is: the answer to an earlier one counts for nothing.
    opening: u32,
    out: Option<RoomOut>,
    /// The messages that come in at the beginning, and the task that asked for all of them again.
    arriving: Option<Arriving>,
    again: Option<u32>,
    /// Whether they are all here, or what is here is shown already.
    arrived: bool,

    people: BTreeMap<String, Person>,
    /// Arrival order as delivered to the screen, even before its circle is loaded.
    arrivals: Vec<String>,
    typing: BTreeSet<String>,
    /// When whoever came lately was greeted.
    greeted: BTreeMap<String, i64>,
    /// In a blend, the circles people write from.
    tags: BTreeMap<String, Tag>,
    /// Whom a moderator muted for as long as they are there.
    mutes: BTreeSet<String>,
    /// This person's posts that pages can still read, bounded by the kept history.
    web_posts: BTreeSet<String>,
    /// The first post in this session has already introduced its writer to pages.
    named_on_web: bool,

    roster: Roster,
    /// The description and the pin.
    notices: [Slot; 2],
    web: Option<WebRoster>,
    /// When that was last said to pages, and whether it is being signed.
    web_said: i64,
    web_signing: bool,
    automod: Automod,
    /// Messages of this person's that every other device holds back.
    held_elsewhere: BTreeSet<String>,

    /// Edits and deletions that came before their message.
    early_edits: BTreeMap<String, heard::Edit>,
    early_deletions: BTreeMap<String, (String, Option<String>)>,

    /// Whether a signature is waited for, and which packets the relay was given and has not answered to.
    signing: bool,
    flying: BTreeSet<i64>,
    /// How often in a row it did not take one, and when they are tried again.
    failures: u32,
    retry: Option<i64>,
    /// Whether the newest key is missing, and whether something did not go for want of a key.
    locked: bool,
    missed: bool,
    answers: VecDeque<Answer>,

    /// How many lots of messages the app was asked about, whether it had no answer for one, and how far the relay had handed
    /// the room over since.
    judging: usize,
    unjudged: bool,
    caught_up: Vec<i64>,
    news: News,
    /// How it was at the end of the last turn.
    shown: Option<RoomState>,
}

/// A notice in force, and one whose signer has no right to it yet.
#[derive(Default)]
struct Slot {
    held: Option<Notice>,
    waiting: Option<Notice>,
}

/// A room in a turn: with what it shares with the others, and what is to be done when it is through.
struct At<'a> {
    room: &'a mut Room,
    shelves: &'a mut Shelves,
    known: &'a mut Known,
    now: i64,
    /// Messages that the app is to be asked about: those said now, and those of a while ago.
    to_judge: [Vec<Message>; 2],
    after: Vec<After>,
}

type After = Box<dyn FnOnce(&mut Core, u32) + Send>;

#[cfg(not(target_family = "wasm"))]
fn open(core: &mut Core, file: Option<&str>) -> Result<Shelves, Refusal> {
    use crate::database::Database;
    if let (None, Some(file)) = (&core.database, file) {
        core.database = Some(Database::open(Some(file.as_ref()), core.now, false)?);
    }
    core.database.clone().map_or_else(|| in_memory(&mut core.blocks), |it| Ok(Shelves::in_database(it)))
}
#[cfg(target_family = "wasm")]
fn open(core: &mut Core, _: Option<&str>) -> Result<Shelves, Refusal> {
    in_memory(&mut core.blocks)
}
fn in_memory(blocks: &mut Vec<Block>) -> Result<Shelves, Refusal> {
    let most = if cfg!(target_family = "wasm") { FEW } else { MOST };
    Shelves::in_blocks(&take_own(blocks, is_own), most).ok_or_else(|| Refusal("what was kept can't be read".into()))
}

/// Does something in a room. None where it is gone.
fn at<T>(core: &mut Core, number: u32, what: impl FnOnce(&mut At) -> T) -> Option<T> {
    let (now, rooms) = (core.now, &mut *core.rooms);
    let shelves = rooms.alone.get_mut(&number).or(rooms.shelves.as_mut())?;
    let mut at = At { room: rooms.all.get_mut(&number)?, shelves, known: &mut rooms.known, now, to_judge: Default::default(), after: Vec::new() };
    let said = what(&mut at);
    at.settle();
    for then in at.after {
        then(core, number);
    }
    sleep(core);
    Some(said)
}

const TIMER: &str = "rooms";

/// Has the core woken when the first of the rooms wants to be.
fn sleep(core: &mut Core) {
    match core.rooms.all.values().filter_map(|it| it.due(core.now)).min() {
        Some(due) => core.later(TIMER, due - core.now, wake),
        None => core.not_later(TIMER),
    }
}

fn wake(core: &mut Core) {
    let due: Vec<_> = core.rooms.all.iter().filter(|(_, it)| it.due(core.now - 1).is_some_and(|due| due <= core.now)).map(|it| *it.0).collect();
    for number in due {
        at(core, number, |at| at.wake());
    }
}

impl Engine for Rooms {
    fn commit(&mut self) -> Vec<Block> {
        self.alone.values_mut().for_each(|it| drop(it.commit()));
        self.shelves.as_mut().map_or_else(Vec::new, Shelves::commit)
    }
    fn settle(&mut self) {
        for room in self.all.values_mut() {
            if room.news.whole || room.news.everyone || !room.news.people.is_empty() {
                circles::arrivals(&mut room.arrivals, room.people.keys());
            }
            room.news = News::default();
        }
    }
}

/// What of the spaces' messages can be found by a search.
impl Rooms {
    /// The messages this turn put or took out, by room, and whether it let go of all that were there before.
    pub fn moved(&self) -> (Vec<(String, Vec<String>)>, bool) {
        let Some((moved, all_went)) = self.shelves.as_ref().map(Shelves::moved) else { return Default::default() };
        (moved.iter().map(|(room, ids)| (room.clone(), ids.iter().cloned().collect())).collect(), all_went)
    }
    pub fn message(&self, room: &str, id: &str) -> Option<RoomMessage> {
        self.shelves.as_ref()?.message(room, id).as_ref().and_then(read).as_ref().map(shown::shown)
    }
    /// The newest `most` before the one of this time and id, the newest first, and where to go on from.
    pub fn before(&self, room: &str, place: Option<(i64, &str)>, most: usize) -> (Vec<RoomMessage>, Option<(i64, String)>) {
        let rows = self.shelves.as_ref().map_or_else(Vec::new, |it| it.page(room, place, most));
        let next = rows.last().filter(|_| rows.len() == most).map(|it| (it.at, it.id.clone()));
        (rows.iter().filter_map(read).map(|it| shown::shown(&it)).collect(), next)
    }
}

/// A message as it is kept, and back.
fn read(row: &Row) -> Option<Message> {
    Message::read(&Json::read(&row.body)?, &row.author)
}
fn row(message: &Message) -> Row {
    Row { id: message.id.clone(), at: message.at, author: message.from.clone(), body: Json::Map(message.write()).to_string() }
}

impl Room {
    fn begin(seat: RoomSeat, space: RoomSpace, facts: RoomFacts, hi: Hi, names: Arc<Names>, shelves: &mut Shelves) -> Self {
        let papers = shelves.books(&space.room, |books| Paper::ALL.map(|it| books.paper(it).and_then(|it| Json::read(&it))));
        let [about, pin, rules, roster, web] = &papers;
        let kept =
            roster.as_ref().and_then(Roster::read).filter(|it| it.owner == space.owner && (it.signature.is_none() || it.trusted(&space.owner)));
        let roster = kept.unwrap_or_else(|| Roster::first(&space.owner, space.files));
        let slot = |kind, kept: &Option<Json>| {
            let kept = kept.as_ref().and_then(|it| Notice::read(kind, it)).filter(|it| it.is_signed(&space.room));
            let (held, waiting) = kept.into_iter().partition::<Vec<_>, _>(|it| roster.can_manage(&it.by));
            Slot { held: held.into_iter().next(), waiting: waiting.into_iter().next() }
        };
        Self {
            notices: [slot(Kind::About, about), slot(Kind::Pin, pin)],
            automod: Automod::begin(rules.as_ref(), facts.automod.as_deref(), &space.room, &roster),
            web: web.as_ref().and_then(|it| WebRoster::read(it.get("r")?, &space.owner, &space.room)),
            web_said: web.as_ref().and_then(|it| it.get("at")?.int()).unwrap_or(0),
            places: facts.places(),
            told: facts.sorted(),
            me: seat.me,
            key: seat.key,
            space,
            roster,
            hi,
            names,
            opened: false,
            reached: false,
            dropped: false,
            opening: 0,
            out: None,
            arriving: None,
            again: None,
            arrived: false,
            people: BTreeMap::new(),
            arrivals: Vec::new(),
            typing: BTreeSet::new(),
            greeted: BTreeMap::new(),
            tags: BTreeMap::new(),
            mutes: BTreeSet::new(),
            web_posts: BTreeSet::new(),
            named_on_web: false,
            web_signing: false,
            held_elsewhere: BTreeSet::new(),
            early_edits: BTreeMap::new(),
            early_deletions: BTreeMap::new(),
            signing: false,
            flying: BTreeSet::new(),
            failures: 0,
            retry: None,
            locked: false,
            missed: false,
            answers: VecDeque::new(),
            judging: 0,
            unjudged: false,
            caught_up: Vec::new(),
            news: News::default(),
            shown: None,
        }
    }

    /// When it wants to be woken, where nothing else happens.
    fn due(&self, now: i64) -> Option<i64> {
        let over = self.arriving.as_ref().map(Arriving::over_at);
        // One packet of the answers a turn, each in one of its own.
        let answer = (!self.answers.is_empty()).then_some(now + 1);
        [over, self.retry, answer].into_iter().flatten().min().map(|it| it.max(now + 1))
    }
}

/// What is kept of it, and the end of a turn.
impl At<'_> {
    /// Does something with the core, once the room is through with this turn.
    fn after(&mut self, what: impl FnOnce(&mut Core, u32) + Send + 'static) {
        self.after.push(Box::new(what));
    }

    fn books<T>(&mut self, what: impl FnOnce(&mut super::kept::Books) -> T) -> T {
        self.shelves.books(&self.room.space.room, what)
    }
    fn is_marked(&self, book: Book, id: &str) -> bool {
        self.shelves.read(&self.room.space.room).is_marked(book, id)
    }

    /// A message that is in the chat, and one that waits for a moderator.
    fn here(&self, id: &str) -> Option<Message> {
        self.shelves.message(&self.room.space.room, id).as_ref().and_then(read)
    }
    fn held(&self, id: &str) -> Option<Message> {
        self.shelves.read(&self.room.space.room).held_message(id).as_ref().and_then(read)
    }

    /// Whether every one of these signatures holds.
    fn hold(&mut self, checks: Option<Vec<Check>>) -> bool {
        checks.is_some_and(|all| self.known.check(&all).iter().all(|it| *it))
    }

    /// It was made just now.
    fn begun(&mut self) {
        if self.room.space.is_shared() {
            self.know_inside();
        }
        let space = &self.room.space;
        if space.blend || space.is_shared() {
            let rows = self.shelves.page(&space.room, None, usize::MAX);
            let tags = rows.iter().rev().filter(|_| space.blend).filter_map(read).filter_map(|it| Some((it.from, it.circle?)));
            self.room.tags.extend(tags);
            self.room.web_posts = rows.into_iter().filter(|it| self.is_on_web(&it.id, &it.author)).map(|it| it.id).collect();
        }
        self.judge_again();
        self.take_up_old();
    }

    /// The end of a turn.
    fn settle(&mut self) {
        self.have_judged();
        if self.room.judging == 0 && !self.room.caught_up.is_empty() {
            let all = !std::mem::take(&mut self.room.unjudged);
            for mark in std::mem::take(&mut self.room.caught_up) {
                self.after(move |core, room| room_kept(core, room, mark, all));
            }
        }
        let state = self.room.state(self.shelves.read(&self.room.space.room));
        if self.room.shown.as_ref() != Some(&state) {
            self.room.shown = Some(state);
            self.room.news.state = true;
        }
    }

    fn wake(&mut self) {
        let now = self.now;
        let is_due = |due: Option<i64>| due.is_some_and(|due| due <= now);
        if is_due(self.room.retry) {
            self.room.retry = None;
            self.send_waiting();
        }
        if is_due(self.room.arriving.as_ref().map(Arriving::over_at)) {
            self.all_came();
        }
        self.answer_on();
    }
}
