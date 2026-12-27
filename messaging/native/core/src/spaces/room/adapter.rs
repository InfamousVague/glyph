//! Synchronous choices at the room boundary. The platform holds the actual routes,
//! borrowed ciphertext buffers, pending requests and listeners.
use super::outside::{RoomSpace, RoomWay, RoomWeb};
use super::shown::{RoomPerson, RoomState};
use crate::talk::Channel;
use crate::{names, wire};
use std::collections::{BTreeMap, BTreeSet};

names! {
    pub enum SpaceRoute { Direct, Reaction, Passing, Kept, Confirm }
    pub enum SpaceRefresh { None, All, Shape, Messages }
    pub enum SpaceRetune { Same, Remember, Reopen, Anchor, Announce }
}
wire! {
    pub struct SpaceHistoryInput {
        pub opened: bool, pub out: bool, pub outside: bool, pub dropped: bool, pub receiving: bool,
        pub empty: bool, pub waiting: bool,
    }
    pub struct SpaceHistoryPlan {
        pub receiving: bool, pub loading: bool, pub unavailable: bool, pub check_key: bool,
    }
    pub struct SpaceSend {
        pub way: RoomWay, pub direct: bool, pub reactions: bool, pub hub: bool, pub confirms: bool,
    }
    pub struct SpaceDispatch { pub route: SpaceRoute, pub within_ms: u32 }
    pub struct SpaceQueue { pub take: u32, pub discard: u32, pub first: bool }
    pub struct SpaceMusic { pub song: String, pub camera: bool, pub screen: bool, pub in_voice: bool }
    pub struct SpacePeople {
        pub rows: Vec<u32>, pub remove: Vec<String>, pub redraw: Vec<u32>, pub heard: bool,
    }
    pub struct SpaceRoomDelta {
        pub first: bool, pub state: bool, pub roles: bool, pub people: bool, pub drawn: bool, pub heard: bool,
        pub all: bool, pub messages: bool, pub said: bool, pub fresh: bool, pub activity: bool,
        pub circle: bool, pub blend: bool, pub web_open: bool,
    }
    pub struct SpaceNotifications {
        pub refresh: SpaceRefresh, pub note_said: bool, pub fresh: bool, pub roster: bool, pub enter: bool, pub opened: bool,
    }
}

pub(super) fn history(h: SpaceHistoryInput) -> SpaceHistoryPlan {
    let inside = h.opened && !h.out && !h.outside;
    let receiving = inside && h.receiving;
    let awaiting = inside && !h.dropped && h.empty;
    let loading = receiving || awaiting && h.waiting;
    SpaceHistoryPlan { receiving, loading, unavailable: h.opened && h.dropped && h.empty, check_key: awaiting && !loading }
}

pub(super) fn space(channel: Channel, room: String, web: Option<i64>) -> RoomSpace {
    RoomSpace {
        room,
        owner: channel.owner,
        files: channel.kind == crate::circles::SpaceKind::Files,
        blend: channel.blend,
        web: match web {
            None => RoomWeb::Never,
            Some(t) if t > 0 => RoomWeb::Open,
            _ => RoomWeb::Shut,
        },
    }
}

pub(super) fn dispatch(s: SpaceSend) -> SpaceDispatch {
    let route = if s.direct {
        SpaceRoute::Direct
    } else if s.way == RoomWay::Reaction && s.reactions {
        SpaceRoute::Reaction
    } else if s.way == RoomWay::Passing || !s.hub {
        SpaceRoute::Passing
    } else if s.confirms {
        SpaceRoute::Confirm
    } else {
        SpaceRoute::Kept
    };
    SpaceDispatch { route, within_ms: 10_000 }
}

pub(super) fn retune(changed: bool, opened: bool, old: &str, new: &str, anchor: bool) -> SpaceRetune {
    if !changed {
        SpaceRetune::Same
    } else if !opened {
        SpaceRetune::Remember
    } else if old != new {
        SpaceRetune::Reopen
    } else if anchor {
        SpaceRetune::Anchor
    } else {
        SpaceRetune::Announce
    }
}

pub(super) fn queue(heard: u32, locked: u32) -> SpaceQueue {
    SpaceQueue { take: heard.min(300), discard: locked.saturating_sub(200), first: locked == 1 }
}

pub(super) fn music(was: SpaceMusic, song: Option<&str>, camera: Option<bool>, screen: Option<bool>, voice: Option<bool>) -> Option<SpaceMusic> {
    let now = SpaceMusic {
        song: song.map_or_else(|| was.song.clone(), |s| s.chars().take(120).collect()),
        camera: camera.unwrap_or(was.camera),
        screen: screen.unwrap_or(was.screen),
        in_voice: voice.unwrap_or(was.in_voice),
    };
    (now != was || song.is_none() && camera.is_none() && screen.is_none()).then_some(now)
}

pub(super) fn people(
    previous: Vec<RoomPerson>,
    incoming: Vec<RoomPerson>,
    stranger: Option<RoomPerson>,
    drawn: Vec<RoomPerson>,
    whole: bool,
) -> SpacePeople {
    let mut out = SpacePeople { rows: vec![], remove: vec![], redraw: vec![], heard: false };
    if whole {
        let live: BTreeSet<_> = incoming.iter().map(|p| &p.id).collect();
        out.remove = previous.iter().filter(|p| !live.contains(&p.id)).map(|p| p.id.clone()).collect();
    }
    let mut known: BTreeMap<_, _> = previous.iter().map(|p| (&p.id, p)).collect();
    let mut shown: BTreeMap<_, _> = drawn.iter().map(|p| (&p.id, p)).collect();
    for (i, p) in incoming.iter().enumerate() {
        let old = known.insert(&p.id, p);
        if old == Some(p) {
            continue;
        }
        out.rows.push(i as u32);
        out.heard |= old.or(stranger.as_ref()).is_none_or(|o| o.speaks != p.speaks || o.muted != p.muted);
        if p.heard
            && shown
                .insert(&p.id, p)
                .is_none_or(|o| o.name != p.name || o.picture != p.picture || o.username != p.username || o.worn != p.worn || o.circle != p.circle)
        {
            out.redraw.push(i as u32);
        }
    }
    out
}

pub(super) fn notifications(d: SpaceRoomDelta, old: RoomState, now: RoomState) -> SpaceNotifications {
    let refresh = if d.state || d.roles || d.drawn || d.all {
        SpaceRefresh::All
    } else if d.people {
        SpaceRefresh::Shape
    } else if d.messages || d.said {
        SpaceRefresh::Messages
    } else {
        SpaceRefresh::None
    };
    // The first showing must not send a new-message notification. Activity follows the
    // actual send or delivery, not the age of the message or when the room was first drawn.
    let fresh = !d.first && d.fresh;
    SpaceNotifications {
        refresh,
        fresh,
        note_said: d.activity && d.circle && !d.blend && !d.web_open,
        roster: d.roles || d.heard || old.out != now.out,
        enter: now.opened && (now.reached || now.dropped),
        opened: now.reached && !old.reached,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn circle_update(first: bool, age: i64) -> SpaceRoomDelta {
        use crate::spaces::feed::{SpaceFeedChange, SpaceFeedItem, SpaceFeedRow, space_feed};
        let row = SpaceFeedRow { id: "one".into(), author: "other".into(), at: 1, written: 0 };
        let feed = space_feed(SpaceFeedChange {
            whole: first,
            incoming: vec![SpaceFeedItem { row, held: false, elsewhere: false }],
            gone: vec![],
            previous: vec![],
            last: None,
            held: vec![],
            elsewhere: vec![],
            me: "me",
            now: age + 1,
        });
        assert_eq!(feed.recent, age < crate::time::HOUR, "feed age and activity are independent");
        SpaceRoomDelta {
            first,
            state: false,
            roles: false,
            people: false,
            drawn: false,
            heard: false,
            all: feed.all,
            messages: true,
            said: false,
            fresh: !feed.fresh.is_empty(),
            activity: true,
            circle: true,
            blend: false,
            web_open: false,
        }
    }

    fn circle_plan(delta: SpaceRoomDelta) -> SpaceNotifications {
        let room = RoomState {
            opened: false,
            reached: false,
            dropped: false,
            receiving: false,
            waiting: false,
            out: None,
            person: "me".into(),
            writes: true,
            comments: true,
            reacts: true,
            moderates: false,
            reviews: false,
            manages: false,
            stage: false,
            about: None,
            pinned: None,
        };
        notifications(delta, room.clone(), room)
    }

    #[test]
    fn circle_activity_counts_a_delayed_message() {
        for age in [crate::time::HOUR, 2 * crate::time::HOUR] {
            let plan = circle_plan(circle_update(false, age));
            assert!(plan.note_said);
            assert!(plan.fresh);
        }
    }

    #[test]
    fn circle_activity_on_first_show_does_not_dispatch_a_fresh_notice() {
        for age in [0, 2 * crate::time::HOUR] {
            let plan = circle_plan(circle_update(true, age));
            assert!(plan.note_said);
            assert!(!plan.fresh);
        }
    }

    #[test]
    fn circle_activity_requires_a_private_circle_message() {
        let direct = circle_update(false, 0);
        assert!(circle_plan(direct.clone()).note_said);
        assert!(!circle_plan(SpaceRoomDelta { circle: false, ..direct.clone() }).note_said);
        assert!(!circle_plan(SpaceRoomDelta { blend: true, ..direct.clone() }).note_said);
        assert!(!circle_plan(SpaceRoomDelta { web_open: true, ..direct.clone() }).note_said);
        let history = circle_plan(SpaceRoomDelta { activity: false, ..direct });
        assert!(!history.note_said);
        assert!(history.fresh);
    }

    #[test]
    fn reserve_the_old_copy_until_it_is_invalidated() {
        use super::super::space_keep_old;
        assert_eq!(space_keep_old(true, true, Some(100), 149, 50), None);
        let reserved = space_keep_old(true, true, Some(100), 150, 50);
        assert_eq!(reserved, Some(150));
        assert_eq!(space_keep_old(true, true, reserved, 151, 50), None);
        assert_eq!(space_keep_old(true, true, None, 151, 50), Some(151));
        assert_eq!(space_keep_old(false, true, None, 151, 50), None);
        assert_eq!(space_keep_old(true, false, None, 151, 50), None);
    }
    #[test]
    fn post_exceptions_and_poll_boundaries() {
        assert_eq!(super::super::space_post_defaults(vec!["x", "m", "y"], true, vec!["m"]), [true, false, true]);
        assert_eq!(super::super::space_post_defaults(vec!["x", "m", "y"], false, vec!["m"]), [false, true, false]);
        assert_eq!(super::super::space_voting_times(vec![4, 5, 6, 7, 8], 5, 7, 7), [1, 2]);
        assert_eq!(super::super::space_voting_times(vec![4, 5, 6, 7, 8], 5, 7, 9), [1, 2, 3]);
    }
    #[test]
    fn only_empty_connected_rooms_wait_for_a_key() {
        let mut h = SpaceHistoryInput { opened: true, out: false, outside: false, dropped: false, receiving: false, empty: true, waiting: false };
        assert!(history(h.clone()).check_key);
        h.waiting = true;
        assert!(history(h.clone()).loading);
        h.outside = true;
        assert!(!history(h.clone()).loading);
        h.dropped = true;
        assert!(history(h).unavailable);
    }
    #[test]
    fn queue_limits_and_routes() {
        assert_eq!(queue(301, 201), SpaceQueue { take: 300, discard: 1, first: false });
        assert!(queue(0, 1).first);
        let mut s = SpaceSend { direct: true, reactions: true, hub: true, confirms: true, way: RoomWay::Reaction };
        assert_eq!(dispatch(s.clone()).route, SpaceRoute::Direct);
        s.direct = false;
        assert_eq!(dispatch(s.clone()).route, SpaceRoute::Reaction);
        s.reactions = false;
        assert_eq!(dispatch(s.clone()).route, SpaceRoute::Confirm);
        s.hub = false;
        assert_eq!(dispatch(s).route, SpaceRoute::Passing);
    }
    #[test]
    fn reconnect_and_broadcast() {
        assert_eq!(retune(true, true, "a", "b", true), SpaceRetune::Reopen);
        assert_eq!(retune(true, true, "a", "a", true), SpaceRetune::Anchor);
        let m = SpaceMusic { song: String::new(), in_voice: true, camera: false, screen: false };
        let s = " 🎧".repeat(61);
        let now = music(m, Some(&s), None, None, None).unwrap();
        assert_eq!(now.song, " 🎧".repeat(60));
        assert_eq!(music(now, Some(&s), None, None, None), None);
    }
}
