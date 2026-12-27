//! A room may stay open for several screens and the channel list. Closing is asynchronous.
use super::super::list::SpaceTime;
use crate::{names, wire};
use std::collections::BTreeMap;

names! {
    pub enum SpaceLeaseEvent { Hold, Release, Retire, Rejoin, Closed }
    pub enum SpaceMessagesFrom { Empty, Room, Last, Load }
}
wire! {
    pub struct SpaceChannelPlan {
        pub hangout: bool, pub resolve_blend: bool, pub follow_circle: bool, pub gatherings: bool,
    }
    pub struct SpaceRoomPulse {
        pub history: bool, pub messages: bool, pub announce: bool,
    }
    pub struct SpacePicture { pub camera: bool, pub screen: bool }
    pub struct SpacePictureSources {
        pub same_room: bool, pub local: bool, pub mine: SpacePicture, pub peer: SpacePicture, pub greeting: SpacePicture,
    }
    pub struct SpaceLease { pub count: u32, pub retiring: bool }
    pub struct SpaceLeasePlan { pub lease: Option<SpaceLease>, pub close: bool, pub set_aside: bool }
    pub struct SpaceListChange { pub changed: bool, pub forward: Vec<SpaceTime> }
}

pub(super) fn picture(s: SpacePictureSources) -> SpacePicture {
    if !s.same_room {
        return s.greeting;
    }
    let mut active = if s.local { s.mine } else { s.peer };
    active.camera &= !active.screen;
    active
}

pub(super) fn pulse(loading: bool, was: bool, same: bool, previous: u32, count: u32) -> SpaceRoomPulse {
    SpaceRoomPulse { history: loading, messages: !loading && (!same || count != previous), announce: !loading || !was }
}

pub(super) fn lease(was: Option<SpaceLease>, event: SpaceLeaseEvent, same: bool, active: bool) -> SpaceLeasePlan {
    use SpaceLeaseEvent::*;
    let mut state = was.unwrap_or(SpaceLease { count: 0, retiring: false });
    let mut set_aside = false;
    match event {
        Hold => state.count = state.count.saturating_add(1),
        Release => state.count = state.count.saturating_sub(1),
        Retire => state.retiring = true,
        Rejoin => state.retiring = false,
        Closed if state.count == 0 && same && !active && state.retiring => {
            state.retiring = false;
            set_aside = true;
        }
        Closed => {}
    }
    let close = event == Release && state.count == 0;
    SpaceLeasePlan { lease: (state.count > 0 || state.retiring).then_some(state), close, set_aside }
}

pub(super) fn change(before: Vec<String>, after: Vec<String>, old: Vec<SpaceTime>, new: Vec<SpaceTime>) -> SpaceListChange {
    let mut marks: BTreeMap<_, _> = old.into_iter().map(|m| (m.seed, m.at)).collect();
    let forward = new
        .into_iter()
        .filter(|m| {
            let last = marks.entry(m.seed.clone()).or_default();
            if m.at <= *last {
                return false;
            }
            *last = m.at;
            true
        })
        .collect();
    SpaceListChange { changed: before != after, forward }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn read_marks_never_move_back() {
        let stamp = |at| SpaceTime { seed: "s".into(), at };
        let plan = change(vec!["a".into()], vec!["b".into()], vec![stamp(4)], vec![stamp(3), stamp(4), stamp(8), stamp(5), stamp(9)]);
        assert!(plan.changed);
        assert_eq!(plan.forward, [stamp(8), stamp(9)]);
    }

    #[test]
    fn history_and_live_camera() {
        assert!(pulse(true, false, false, 1, 2).announce);
        let middle = pulse(true, true, false, 2, 3);
        assert!(!middle.announce && !middle.messages);
        let end = pulse(false, true, true, 1, 3);
        assert!(end.announce && end.messages);
        let both = SpacePicture { camera: true, screen: true };
        let mut s = SpacePictureSources { same_room: true, local: false, mine: both.clone(), peer: both.clone(), greeting: both.clone() };
        assert!(!picture(s.clone()).camera);
        s.same_room = false;
        assert_eq!(picture(s), both);
    }
    #[test]
    fn retire_after_last_holder_and_recheck_after_close() {
        use SpaceLeaseEvent::*;
        let step = |s, e| lease(s, e, true, false);
        let a = step(None, Hold);
        let b = step(a.lease, Hold);
        let c = step(b.lease, Retire);
        let d = step(c.lease, Release);
        assert!(!d.close);
        let e = step(d.lease, Release);
        assert!(e.close);
        assert!(step(e.lease.clone(), Closed).set_aside);
        assert!(!lease(e.lease.clone(), Closed, true, true).set_aside);
        assert!(!lease(e.lease.clone(), Closed, false, false).set_aside);
        assert!(!step(step(e.lease.clone(), Rejoin).lease, Closed).set_aside);
        assert!(!step(step(e.lease, Hold).lease, Closed).set_aside);
    }
}
