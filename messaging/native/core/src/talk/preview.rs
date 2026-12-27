//! The microphone, camera and hand while a device has no seat in the room yet.
use super::{CallAction, CallEvent, CallLink, CallPath, CallRights, WhisperAction};
use crate::circles::SpaceKind;
use crate::{calls, wire};

wire! {
    pub struct CallRoomUpdate {
        pub put_out: bool, pub closed: bool, pub replaced: bool,
        pub members: Option<Vec<String>>, pub came: Option<String>, pub went: Option<String>,
    }
    pub struct CallRoomChange {
        pub known: Vec<String>, pub tell: bool, pub event: CallEvent,
        pub person: String, pub there: Vec<String>,
    }
    pub struct CallPermission {
        pub id: String, pub refuse: Option<bool>, pub listen: Option<bool>, pub direct: Option<bool>, pub volume: Option<f64>,
    }
    pub struct CallLinkReading { pub line: u32, pub up: Option<bool>, pub before: Option<CallLink> }
    pub struct CallRoutePlan { pub circle: bool, pub blend: bool, pub read_only: bool }
    pub struct WhisperFinger {
        pub held: Option<u32>, pub serial: u32, pub closing: bool,
        pub joined: bool, pub interrupted: bool, pub blocked: bool,
        pub free: bool, pub target: bool, pub own: bool,
    }
    pub struct WhisperPress {
        pub held: Option<u32>, pub serial: u32, pub closing: bool, pub close: bool,
        pub send: Option<WhisperAction>, pub token: u32,
    }
    pub struct CallMemberRecording {
        pub member: String, pub recording: Option<String>, pub video: bool,
        pub destination: Option<String>, pub captions: bool,
    }
    pub struct CallRecordings {
        pub members: Vec<String>, pub ids: Vec<String>, pub video: bool,
        pub destination: Option<String>, pub captions: bool,
    }
    pub struct CallPreview {
        pub muted: bool, pub deafened: bool, pub video: bool, pub hand: bool, pub captions: bool,
    }
    pub struct CallAdmission { pub commands: Vec<CallAction>, pub video: bool }
    pub struct CallSharePlan { pub done: Option<bool>, pub check: bool, pub capture: bool }
    pub struct CallShareResult { pub sharing: bool, pub audio: bool, pub announce: bool }
    pub struct CallSetup {
        pub preview: CallPreview,
        pub mute: Option<bool>, pub deafen: Option<bool>, pub camera: Option<bool>,
    }
}

calls! {
    now {
        pub fn call_kind(word: &str) -> SpaceKind { SpaceKind::of(word) }
        pub fn call_available(kind: SpaceKind) -> bool { kind.has_voice() }
        pub fn call_room_event(put_out: bool, closed: bool, replaced: bool, members: bool, came: bool, went: bool) -> Option<CallEvent> {
            if put_out { Some(CallEvent::PutOut) }
            else if closed { Some(if replaced { CallEvent::Replaced } else { CallEvent::Lost }) }
            else if members { Some(CallEvent::Back) }
            else if came { Some(CallEvent::Came) }
            else if went { Some(CallEvent::Went) }
            else { None }
        }
        pub fn call_route_plan(circle: bool, keys: bool, blend: bool, restricted: bool, read_only: bool, supported: bool) -> CallRoutePlan {
            CallRoutePlan { circle: circle && keys && !blend, blend, read_only: restricted && read_only && supported }
        }
        pub fn call_room_update(info: CallRoomUpdate, known: Vec<String>) -> Option<CallRoomChange> {
            let event = call_room_event(info.put_out, info.closed, info.replaced, info.members.is_some(), info.came.is_some(), info.went.is_some())?;
            let mut plan = CallRoomChange {
                known, event, tell: false, person: String::new(), there: Vec::new(),
            };
            match event {
                CallEvent::Back => {
                    plan.there = info.members?;
                    let mut seen = std::collections::HashSet::new();
                    plan.known = plan.there.iter().filter(|id| seen.insert(*id)).cloned().collect();
                    plan.tell = true;
                }
                CallEvent::Came => {
                    plan.person = info.came?;
                    if !plan.known.contains(&plan.person) { plan.known.push(plan.person.clone()); }
                    plan.tell = true;
                }
                CallEvent::Went => {
                    plan.person = info.went?;
                    plan.known.retain(|it| *it != plan.person);
                }
                _ => {}
            }
            Some(plan)
        }
        /// Preserve the local member first in the listen-only list. Unknown
        /// volume means unmodified, and missing direct permission means the
        /// route does not constrain the connection.
        pub fn call_policy(
            previous: Option<CallRights>, me: &str, listening: bool, members: Vec<CallPermission>, locked: bool, video_locked: bool,
        ) -> Option<CallRights> {
            let mut next = CallRights {
                refused: vec![], listening: vec![], direct: vec![], unheard: vec![], locked, video_locked,
            };
            if listening { next.listening.push(me.into()); }
            for m in members {
                if m.refuse == Some(true) { next.refused.push(m.id.clone()); }
                if m.id != me && m.listen == Some(true) { next.listening.push(m.id.clone()); }
                if m.direct != Some(false) { next.direct.push(m.id.clone()); }
                if m.volume.is_some_and(|v| v <= 0.0) { next.unheard.push(m.id); }
            }
            (previous.as_ref() != Some(&next)).then_some(next)
        }
        /// A periodic repair check still runs if no path changed.
        pub fn call_link_changes(readings: Vec<CallLinkReading>, checked: bool) -> Option<Vec<CallPath>> {
            let mut changes = Vec::new();
            for item in readings {
                let way = match item.up {
                    Some(true) => CallLink::Through,
                    Some(false) => CallLink::Finding,
                    None => CallLink::Failed,
                };
                if item.before != Some(way) { changes.push(CallPath { line: item.line, way }); }
            }
            (checked || !changes.is_empty()).then_some(changes)
        }
        pub fn call_recordings(id: Option<&str>, mine: CallMemberRecording, others: Vec<CallMemberRecording>) -> CallRecordings {
            let mut view = CallRecordings {
                members: Vec::new(), ids: Vec::new(), video: false,
                destination: None, captions: mine.captions,
            };
            let own = id.is_some() && mine.recording.as_deref() == id;
            let mut known = own;
            if own {
                view.video = mine.video;
                view.destination = mine.destination;
            }
            for other in others {
                view.captions |= other.captions;
                let Some(name) = other.recording else { continue };
                // A repeated recording id uses the first destination, any
                // camera, and the last member when projected into a map.
                if !own && Some(name.as_str()) == id {
                    if !known { view.destination = other.destination; }
                    known = true;
                    view.video |= other.video;
                }
                view.members.push(other.member);
                view.ids.push(name);
            }
            view
        }
        pub fn call_picture_consent(pictured: bool, agreed: bool, declined: bool) -> bool {
            pictured && agreed && !declined
        }
        pub fn whisper_available(one: bool, audio: bool, signer: Option<&str>, me: &str) -> bool {
            one && audio && signer == Some(me)
        }
        /// Close the local gate synchronously, before the asynchronous room
        /// turn. Only the finger which closed it may finish that gesture.
        pub fn whisper_finger(finger: WhisperFinger, action: WhisperAction, token: u32) -> WhisperPress {
            use WhisperAction::*;
            let f = finger;
            let mut result = WhisperPress {
                held: f.held, serial: f.serial, closing: f.closing, close: false, send: Some(action), token,
            };
            let ready = f.joined && !f.interrupted && !f.own;
            match action {
                Press if !ready => result.send = None,
                Press if f.held.is_some() || f.free => {
                    result.send = Some(Interrupt);
                    result.close = f.closing || f.blocked;
                    result.held = None;
                }
                Press => {
                    result.serial = f.serial.wrapping_add(1);
                    result.held = Some(result.serial);
                    result.token = result.serial;
                    result.close = true;
                    result.closing = true;
                }
                Release | Cancel if f.held == Some(token) => {
                    result.held = None;
                    result.close = true;
                }
                Interrupt => {
                    result.close = f.closing || f.blocked;
                    result.held = None;
                }
                Toggle if !f.target && ready => {
                    result.close = true;
                    result.closing = true;
                }
                _ => {}
            }
            result
        }
        pub fn call_admission(preview: CallPreview, with_video: bool) -> CallAdmission {
            let mut commands = Vec::new();
            if preview.muted { commands.push(CallAction::QuietMute); }
            if preview.deafened { commands.push(CallAction::Deafen); }
            if preview.captions { commands.push(CallAction::Captions); }
            if preview.hand { commands.push(CallAction::RaiseHand); }
            CallAdmission { commands, video: with_video || preview.video }
        }
        pub fn call_share_plan(
            on: bool, current: bool, sound: bool, seated: bool, locked: bool,
        ) -> CallSharePlan {
            let done = if !on && !current { Some(true) } else if on && !seated && locked { Some(false) } else { None };
            CallSharePlan { done, check: on && seated, capture: on && sound }
        }
        pub fn call_share_result(
            on: bool, started: bool, ended: bool, audio: bool, current: bool,
        ) -> CallShareResult {
            let sharing = on && started && !ended;
            CallShareResult { sharing, audio: sharing && audio, announce: sharing && !current }
        }
        pub fn call_mic_off(preview: CallPreview, locked: bool, blocked: bool) -> bool {
            preview.muted || preview.deafened || locked || blocked
        }
        pub fn call_prepare(
            preview: CallPreview, action: CallAction, on: bool, locked: bool, no_video: bool, blocked: bool,
        ) -> Option<CallSetup> {
            let mut p = preview;
            let (mut mute, mut deafen, mut camera) = (None, None, None);
            match action {
                CallAction::Mute | CallAction::QuietMute => {
                    if !on && locked { return None; }
                    p.muted = on;
                    mute = Some(call_mic_off(p.clone(), locked, blocked));
                }
                CallAction::Deafen => {
                    p.deafened = on;
                    deafen = Some(on);
                    mute = Some(call_mic_off(p.clone(), locked, blocked));
                }
                CallAction::Camera => {
                    if on && no_video { return None; }
                    p.video = on;
                    camera = Some(on);
                }
                CallAction::RaiseHand => p.hand = on,
                CallAction::Captions => p.captions = on,
                CallAction::Away => return None,
            }
            Some(CallSetup { preview: p, mute, deafen, camera })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;
    use CallAction::*;

    #[test]
    fn setup_before_joining() {
        let tape = Json::read(include_str!("../../vectors/space_room_policy_v1.json")).unwrap();
        let mut preview = CallPreview { muted: false, deafened: false, video: false, hand: false, captions: false };
        let mut mic = false;
        let mut frames = vec![];
        for (locked, actions) in [
            (false, vec![(Mute, true)]),
            (true, vec![(Mute, false), (Camera, true)]),
            (false, vec![(Deafen, true), (Mute, false), (Camera, true)]),
            (false, vec![(Deafen, false), (Captions, true), (RaiseHand, true)]),
        ] {
            for (action, on) in actions {
                if let Some(setup) = call_prepare(preview.clone(), action, on, locked, locked, false) {
                    preview = setup.preview;
                    mic = setup.mute.unwrap_or(mic);
                }
            }
            frames.push(Json::from(vec![preview.muted, preview.deafened, preview.video, preview.captions, preview.hand, mic]));
        }
        assert_eq!(frames, tape.get("media").unwrap().list().unwrap());
        let plan = call_admission(preview.clone(), false);
        assert_eq!(plan.commands, vec![Captions, RaiseHand]);
        assert!(plan.video && call_mic_off(preview, false, true));

        let mut current = false;
        let mut shares = vec![];
        for (on, locked, started, ended) in [
            (false, false, true, false),
            (true, true, true, false),
            (true, false, false, false),
            (true, false, true, true),
            (true, false, true, false),
            (false, false, true, false),
        ] {
            let plan = call_share_plan(on, current, true, false, locked);
            let mut attempts = vec![];
            if plan.done.is_none() {
                attempts.push(on);
                current = call_share_result(on, started, ended, false, current).sharing;
            }
            shares.push(crate::json!([plan.done.unwrap_or(started), current, false, attempts]));
        }
        assert_eq!(shares, tape.get("shares").unwrap().list().unwrap());
    }
}

#[cfg(test)]
#[test]
fn recorded_whisper_presses_and_routes() {
    let mut finger = WhisperFinger {
        held: None,
        serial: 2,
        closing: false,
        joined: true,
        interrupted: false,
        blocked: false,
        free: false,
        target: false,
        own: false,
    };
    let press = whisper_finger(finger.clone(), WhisperAction::Press, 0);
    assert_eq!(press.held, Some(3));
    assert!(press.close && press.closing);
    finger.held = press.held;
    finger.closing = true;
    assert!(!whisper_finger(finger.clone(), WhisperAction::Release, 2).close);
    let other = whisper_finger(finger, WhisperAction::Press, 0);
    assert!(other.close && other.held.is_none());
    assert_eq!(other.send, Some(WhisperAction::Interrupt));
    assert_eq!(call_room_event(true, true, true, true, true, true), Some(CallEvent::PutOut));
    assert_eq!(call_room_event(false, true, true, true, true, true), Some(CallEvent::Replaced));
    assert_eq!(call_room_event(false, false, false, true, true, true), Some(CallEvent::Back));
}

#[cfg(test)]
#[test]
fn room_order_policy_and_repair_checks() {
    let info = CallRoomUpdate {
        put_out: false,
        closed: false,
        replaced: false,
        members: Some(vec!["y".into(), "x".into(), "y".into()]),
        came: Some("z".into()),
        went: None,
    };
    let room = call_room_update(info, vec!["old".into()]).unwrap();
    assert_eq!(room.known, ["y", "x"]);
    assert_eq!(room.there, ["y", "x", "y"]);
    assert!(room.tell);
    let reads = vec![CallPermission { id: "sam".into(), refuse: Some(true), listen: Some(true), direct: None, volume: Some(0.0) }];
    let rights = call_policy(None, "me", true, reads.clone(), false, true).unwrap();
    assert_eq!(rights.listening, ["me", "sam"]);
    assert_eq!(rights.direct, ["sam"]);
    assert_eq!(rights.unheard, ["sam"]);
    assert!(call_policy(Some(rights), "me", true, reads, false, true).is_none());
    let same = vec![CallLinkReading { line: 1, up: Some(false), before: Some(CallLink::Finding) }];
    assert!(call_link_changes(same.clone(), false).is_none());
    assert_eq!(call_link_changes(same, true), Some(vec![]));
}
