//! Calls: a space's or a friend's, from the names it goes by to the last connection mended. Nothing here has a clock, a
//! socket or a microphone: each is told what happened, and says what is to be done.
//!
//! [`names`] is what a call's rooms, keys and links are. [`session`] is the call this device is in, with its [`whispers`],
//! how it asks for [`sound`] and the [`music`] played to it; [`ringing`] what there is to answer; and [`elsewhere`] a call
//! on another of the account's devices.
pub mod captions;
mod changer;
pub mod controls;
pub mod devices;
mod elsewhere;
#[cfg(test)]
mod engine_tests;
pub mod floor;
pub mod library;
pub mod lossless;
pub mod media;
pub mod mix;
pub mod panel;
pub mod playback;
pub mod playout;
pub mod preview;
pub mod receiver;
pub mod screen;
pub mod studio;
pub use elsewhere::Command;
mod music;
mod names;
pub mod phones;
#[cfg(test)]
mod ring_tests;
mod ringing;
pub mod songs;
pub use names::Channel;
pub use ringing::{Line, Rings, Tone};
mod session;
#[cfg(test)]
mod session_tests;
pub mod sound;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod whisper_tests;
mod whispers;

mod outside;
use crate::circles::keys::BlendKeys;
use crate::json::Json;
use crate::running::{Core, Engine};
use crate::{calls, wire};
use names::Opened;
use session::{CallLink, Recording, Says, Session, Stage};
pub use session::{Sound, Why};
use std::collections::{BTreeMap, BTreeSet};
pub use whispers::Gate;

crate::names! {
    pub enum WaitLink { Connecting, Reconnecting, Connected, Poor, Failed }
    pub enum WaitFor { Space, Microphone, Relay, Back, People, Discord, DiscordAudio }
    pub enum PeerStep { Direct, Relay, Offer, Answer, Take, Candidate, Close }
    pub enum MediaStep { Start, Stop, Enter, Exit, Check, Missing, Mute, Unmute, Deafen, Undeafen, Camera, NoCamera, StopSharing }
    pub enum AudioSignalKind { Hello, Stop, Candidate, Offer, Answer, Quality }
    pub enum CallAction { RaiseHand, Captions, Camera, Deafen, Mute, QuietMute, Away }
    pub enum CallStage { Before, Microphone, Relay, Joined, Left }
    pub enum CallEvent { Came, Went, Lost, Back, Replaced, PutOut, KeyCame }
    pub enum WhisperAction { Press, Hold, Release, Cancel, Toggle, Interrupt, Resume }
}

wire! {
    pub struct AudioSignal {
        pub kind: AudioSignalKind, pub screen: bool, pub to: String, pub mark: String,
        pub value: String, pub relay: bool,
    }
    pub struct WaitingOn {
        pub id: String,
        pub way: Option<WaitLink>,
    }
    pub struct CallWaitReason {
        pub what: WaitFor,
        pub again: bool,
        pub who: Vec<String>,
    }
    pub struct CallNames {
        pub room: String,
        pub admins_only_base: String,
        pub token: String,
        pub key: Vec<u8>,
        pub chat_room: String,
        pub chat_token: String,
    }
    /// The waits for mending a connection in a test, in milliseconds.
    pub struct CallTimes {
        pub every: i64,
        pub first: i64,
        pub second: i64,
        pub finding: i64,
    }
    pub struct CallSeat {
        pub me: String,
        pub key: Vec<u8>,
        pub name: String,
        pub username: Option<String>,
        pub relay: bool,
        pub able: bool,
        pub live_mic: bool,
        pub kbps: u32,
        pub stereo: bool,
        pub times: Option<CallTimes>,
    }
    pub struct CallPerson {
        pub id: String,
        pub says: Says,
        pub silent: bool,
    }
    pub struct CallState {
        pub stage: CallStage,
        pub since: i64,
        pub lost: bool,
        pub mine: Says,
        pub deafened: bool,
        pub locked: bool,
        pub video_locked: bool,
        pub unanswered: Vec<String>,
    }
    pub struct WhisperState {
        pub to: Option<String>,
        pub from: Option<String>,
        pub hands_free: bool,
        pub talking: bool,
        pub failed: bool,
        pub blocked: bool,
        pub interrupted: bool,
        pub returned: bool,
    }
    pub struct CallNews {
        pub state: Option<CallState>,
        pub whispers: Option<WhisperState>,
        pub changed: Vec<CallPerson>,
        pub gone: Vec<String>,
    }
    pub struct CallRights {
        pub refused: Vec<String>,
        pub listening: Vec<String>,
        pub direct: Vec<String>,
        pub unheard: Vec<String>,
        pub locked: bool,
        pub video_locked: bool,
    }
    pub struct CallPath {
        pub line: u32,
        pub way: CallLink,
    }
}

#[derive(Default)]
pub struct Talk {
    calls: BTreeMap<u32, Call>,
    remote: Option<elsewhere::Elsewhere>,
    watches: bool,
}
struct Call {
    channel: Channel,
    blends: BlendKeys,
    deck: Option<music::Deck>,
    session: Session,
    kbps: u32,
    stereo: bool,
    /// The finger still down and the number of the whisper it began.
    press: Option<(u32, u32)>,
    shown: Shown,
    news: Changes,
}

/// A timer can run just before an action. Both contribute to the same turn.
#[derive(Default)]
struct Changes {
    state: bool,
    whispers: bool,
    members: BTreeSet<String>,
}

#[derive(Default)]
struct Shown {
    state: Option<CallState>,
    whispers: Option<WhisperState>,
    members: BTreeMap<String, CallPerson>,
}

impl Call {
    fn changed(&mut self) {
        let s = &self.session;
        let stage = match s.stage {
            Stage::Before => CallStage::Before,
            Stage::Microphone => CallStage::Microphone,
            Stage::Relay(_) => CallStage::Relay,
            Stage::In => CallStage::Joined,
            Stage::Left => CallStage::Left,
        };
        let state = CallState {
            stage,
            since: s.since,
            lost: s.lost,
            mine: s.mine.clone(),
            deafened: s.deafened,
            locked: s.locked,
            video_locked: s.video_locked,
            unanswered: s.unanswered().map(|(it, _)| it.id.clone()).collect(),
        };
        let w = s.whispers.stand();
        let whispers = WhisperState {
            to: w.to.map(Into::into),
            from: w.from.map(Into::into),
            hands_free: w.hands_free,
            talking: w.talking,
            failed: w.failed,
            blocked: w.blocked,
            interrupted: w.interrupted,
            returned: w.returned,
        };
        let before = &mut self.shown;
        if before.state.as_ref() != Some(&state) {
            before.state = Some(state);
            self.news.state = true;
        }
        if before.whispers.as_ref() != Some(&whispers) {
            before.whispers = Some(whispers);
            self.news.whispers = true;
        }
        let mut members = BTreeMap::new();
        for it in &s.people {
            let silent = s.silent(it);
            let was = before.members.remove(&it.id);
            let person = was.filter(|had| had.says == it.says && had.silent == silent).unwrap_or_else(|| {
                self.news.members.insert(it.id.clone());
                CallPerson { id: it.id.clone(), says: it.says.clone(), silent }
            });
            members.insert(it.id.clone(), person);
        }
        self.news.members.extend(std::mem::replace(&mut before.members, members).into_keys());
    }

    fn news(&self, first: bool) -> Option<CallNews> {
        let news = &self.news;
        if !first && !news.state && !news.whispers && news.members.is_empty() {
            return None;
        }
        let mut changed = Vec::new();
        let mut gone = Vec::new();
        if first || !news.members.is_empty() {
            for it in &self.session.people {
                if (first || news.members.contains(&it.id))
                    && let Some(person) = self.shown.members.get(&it.id)
                {
                    changed.push(person.clone());
                }
            }
            if !first {
                gone.extend(news.members.iter().filter(|id| !self.shown.members.contains_key(*id)).cloned());
            }
        }
        let state = if first || news.state { self.shown.state.clone() } else { None };
        let whispers = if first || news.whispers { self.shown.whispers.clone() } else { None };
        Some(CallNews { state, whispers, changed, gone })
    }
}

impl Engine for Talk {
    fn settle(&mut self) {
        for it in self.calls.values_mut() {
            it.news = Changes::default();
        }
    }
}

/// A turn of one call, if the call is still here when the answer comes back.
fn at<T>(core: &mut Core, call: u32, what: impl FnOnce(&mut Session, i64) -> T) -> Option<T> {
    let it = core.talk.calls.get_mut(&call)?;
    let answer = what(&mut it.session, core.now);
    let out = it.session.todo();
    outside::do_all(core, call, out);
    sleep(core);
    Some(answer)
}

fn sleep(core: &mut Core) {
    let first = core.talk.calls.values().filter_map(|it| it.session.wake()).min();
    match first {
        Some(due) => core.later("talk", (due - core.now).max(1), wake),
        None => core.not_later("talk"),
    }
}

fn wake(core: &mut Core) {
    let due: Vec<_> = core.talk.calls.iter().filter(|(_, it)| it.session.wake().is_some_and(|at| at <= core.now)).map(|(id, _)| *id).collect();
    for call in due {
        if at(core, call, Session::advance) == Some(true) {
            crate::running::call_media(core, call, MediaStep::Check);
        }
    }
}

calls! {
    now {
        pub fn call_patience() -> i64 { session::MICROPHONE }
        pub fn call_wait(stage: CallStage, lost: bool, discord: bool, mic: Option<i64>, people: Vec<WaitingOn>) -> Option<CallWaitReason> {
            use session::Wait;
            use WaitLink::*;
            let stage = match stage {
                CallStage::Before => Stage::Before, CallStage::Microphone => Stage::Microphone, CallStage::Relay => Stage::Relay(0),
                CallStage::Joined => Stage::In, CallStage::Left => Stage::Left,
            };
            let links = people.iter().filter_map(|it| {
                let way = match it.way? {
                    Connected | Poor => CallLink::Through,
                    Connecting | Reconnecting => CallLink::Finding,
                    Failed => CallLink::Failed,
                };
                Some((it.id.as_str(), way, it.way == Some(Reconnecting)))
            });
            let result = |what, again| Some(CallWaitReason { what, again, who: Vec::new() });
            // Discord admits the device first. Every link then goes to the helper on the same computer.
            if discord && stage == Stage::In && !lost && !people.is_empty() && !people.iter().any(|it| matches!(it.way, Some(Connected | Poor))) {
                return result(WaitFor::DiscordAudio, people.iter().any(|it| matches!(it.way, Some(Failed | Reconnecting))));
            }
            match session::waiting(stage, lost, mic.is_some_and(|elapsed| elapsed < session::MICROPHONE), links)? {
                Wait::Space | Wait::Relay if discord => result(WaitFor::Discord, false),
                Wait::Space => result(WaitFor::Space, false),
                Wait::Relay => result(WaitFor::Relay, false),
                Wait::Microphone => result(WaitFor::Microphone, false),
                Wait::Back => result(WaitFor::Back, true),
                Wait::People { who, lost } => Some(CallWaitReason { what: WaitFor::People, again: lost, who: who.into_iter().map(Into::into).collect() }),
            }
        }
        /// The names and keys of a call and the chat beside it.
        pub fn call_names(channel: Channel) -> CallNames {
            CallNames { room: channel.room(), admins_only_base: channel.admins_only_base(), token: channel.token(), key: channel.key(),
                chat_room: channel.chat_room(), chat_token: channel.chat_token() }
        }
        pub fn call_group_seed(group: &str) -> String { Channel::of_group(group, "").seed }
        pub fn call_friend_seed(me: &str, other: &str) -> String { Channel::of_friends(me, other, "").seed }
        pub fn call_new(name: &str, owner: &str, kind: crate::circles::SpaceKind) -> Channel { Channel::new(name, owner, kind) }
        pub fn call_link(channel: Channel, relay: Option<&str>) -> String { channel.link(relay) }
        pub fn call_from_link(link: &str) -> Option<Channel> { Channel::from_link(link) }
        pub fn call_json(channel: Channel, whole: bool) -> String {
            if whole { channel.whole_json() } else { channel.json() }.to_string()
        }
        pub fn call_read(json: &str, whole: bool) -> Option<Channel> {
            let value = Json::read(json)?;
            if whole { Channel::read_whole(&value) } else { Channel::read(&value) }
        }
    }
    turn {
        /// Takes a call in before the microphone starts.
        pub fn call_begin(core: &mut Core, call: u32, channel: Channel, seat: CallSeat) {
            let mut session = Session::new(&seat.me, &seat.key, &channel.room(), &seat.name, seat.username.as_deref());
            session.relay = seat.relay;
            session.times = seat.times;
            session.whispers.able = seat.able;
            session.whispers.live_mic = seat.live_mic;
            let mut it = Call { channel, deck: None, blends: BlendKeys::default(), session, kbps: seat.kbps, stereo: seat.stereo, press: None, shown: Shown::default(), news: Changes::default() };
            it.changed();
            core.talk.calls.insert(call, it);
        }
        /// The keys the chat of this one blend holds, with the time its newest came.
        pub fn call_blend(core: &mut Core, call: u32, epochs: Vec<i64>, keys: Vec<&[u8]>, newest_at: i64) {
            let Some(it) = core.talk.calls.get_mut(&call) else { return };
            it.blends = BlendKeys::default();
            for (epoch, key) in epochs.into_iter().zip(keys) {
                it.blends.take(&it.channel.seed, epoch, key, true, newest_at);
            }
        }
        pub fn call_rights(core: &mut Core, call: u32, rights: CallRights) {
            at(core, call, |s, now| {
                s.direct = Some(rights.direct.into_iter().collect());
                s.refuse(rights.refused.into_iter().collect(), now);
                s.listen_only(Some(rights.listening.into_iter().collect()), now);
                s.unheard(rights.unheard.into_iter().collect(), now);
                if (rights.locked, rights.video_locked) != (s.locked, s.video_locked) {
                    s.lock(rights.locked, rights.video_locked, now);
                    s.out.push(session::Do::Changed);
                }
            });
        }
        pub fn call_enter(core: &mut Core, call: u32, video: bool, moving: bool) {
            at(core, call, |s, now| s.enter(video && !s.video_locked, moving, now));
        }
        pub fn call_started(core: &mut Core, call: u32) { at(core, call, Session::started); }
        pub fn call_entered(core: &mut Core, call: u32, there: Vec<String>) { at(core, call, |s, now| s.entered(&there, now)); }
        pub fn call_leave(core: &mut Core, call: u32, quiet: bool) {
            at(core, call, |s, now| s.leave(quiet, now));
            core.talk.calls.remove(&call);
            sleep(core);
        }
        pub fn call_event(core: &mut Core, call: u32, event: CallEvent, person: &str, there: Vec<String>) {
            at(core, call, |s, now| match event {
                CallEvent::Came => s.came(person, now), CallEvent::Went => s.went(person, now),
                CallEvent::Lost => s.lose(now), CallEvent::Back => s.back(&there, now),
                CallEvent::Replaced => s.replaced(now), CallEvent::PutOut => s.put_out(now), CallEvent::KeyCame => s.key_came(now),
            });
        }
        /// A packet from the room, still sealed.
        pub fn call_packet(core: &mut Core, call: u32, from: &str, sealed: &[u8]) {
            let Some(it) = core.talk.calls.get(&call) else { return };
            match it.channel.open(core.circles.keys.as_ref(), core.circle_pages.blend_keys().unwrap_or(&it.blends), sealed, core.now) {
                Opened::Said(bytes) => {
                    if let Some(packet) = std::str::from_utf8(&bytes).ok().and_then(Json::read) {
                        at(core, call, |s, now| s.heard(from, &packet, now));
                    }
                }
                Opened::KeyWanted => outside::missing(core, call),
                Opened::Nothing => {}
            }
        }
        pub fn call_described(core: &mut Core, call: u32, line: u32, words: &str) {
            let Some(it) = core.talk.calls.get(&call) else { return };
            let words = sound::best_opus(words, it.kbps, it.stereo);
            at(core, call, |s, _| s.described(line, &words));
        }
        pub fn call_candidate(core: &mut Core, call: u32, line: u32, candidate: &str) {
            if let Some(way) = Json::read(candidate) { at(core, call, |s, _| s.local_candidate(line, way)); }
        }
        /// A scheduled check also answers when none of the paths changed. An update from
        /// an individual connection in the meantime does not complete that check.
        pub fn call_paths(core: &mut Core, call: u32, paths: Vec<CallPath>, checked: bool) {
            at(core, call, |s, now| {
                for path in paths { s.way(path.line, path.way, now); }
                if checked { s.mend(now); }
            });
        }
        pub fn call_change(core: &mut Core, call: u32, action: CallAction, on: bool) {
            at(core, call, |s, now| match action {
                CallAction::RaiseHand => s.raise_hand(on), CallAction::Captions => s.want_captions(on),
                CallAction::Camera => s.camera(on), CallAction::Deafen => s.deafen(on, now),
                CallAction::Mute | CallAction::QuietMute => s.mute(on, action == CallAction::QuietMute, now),
                CallAction::Away => s.put_away(on, now),
            });
        }
        pub fn call_share(core: &mut Core, call: u32, sound: bool) -> bool { at(core, call, |s, _| s.share(sound)).unwrap_or(false) }
        pub fn call_sharing(core: &mut Core, call: u32, on: bool, sound: bool) { at(core, call, |s, _| s.sharing(on, sound)); }
        pub fn call_record(core: &mut Core, call: u32, recording: Option<Recording>) { at(core, call, |s, _| s.record(recording)); }
        pub fn call_consent(core: &mut Core, call: u32, id: &str, yes: bool) { at(core, call, |s, _| s.answer_recording(id, yes)); }
        pub fn call_caption(core: &mut Core, call: u32, words: &str, done: bool) { at(core, call, |s, _| s.caption(words, done)); }
        pub fn call_audio_signal(core: &mut Core, call: u32, signal: AudioSignal) {
            if let Some(packet) = signal.packet() { at(core, call, |s, _| s.say(packet)); }
        }
        pub fn call_say(core: &mut Core, call: u32, packet: &str) {
            if let Some(what) = Json::read(packet) { at(core, call, |s, _| s.say(what)); }
        }
        /// A gesture. Its number follows the finger even if another one comes down before it is lifted.
        pub fn call_whisper(core: &mut Core, call: u32, gesture: u32, action: WhisperAction, person: &str, able: bool) {
            let Some(it) = core.talk.calls.get_mut(&call) else { return };
            let s = &mut it.session;
            s.whispers.able = able;
            let now = core.now;
            match action {
                WhisperAction::Press => it.press = s.press(person, now).map(|n| (gesture, n)),
                WhisperAction::Toggle => s.toggle(person, now),
                WhisperAction::Interrupt => s.interrupt(now),
                WhisperAction::Resume => s.back_to_room(now),
                _ => if let Some((_, n)) = it.press.filter(|(id, _)| *id == gesture) {
                    match action {
                        WhisperAction::Hold => s.hold(n, now),
                        WhisperAction::Release => s.release(n, now),
                        WhisperAction::Cancel => s.cancel(n, now),
                        _ => {}
                    }
                },
            }
            at(core, call, |_, _| ());
        }
    }
    feed {
        /// What changed in the call. Nothing crosses for another caption or frame of audio.
        pub fn call_news(core: &Core, first: bool, call: u32) -> Option<CallNews> {
            core.talk.calls.get(&call)?.news(first)
        }
    }
}
