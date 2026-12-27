//! What to hold while the channels change, and when a call can start.
use crate::talk::Channel;
use crate::{calls, names, wire};
use std::collections::BTreeSet;
mod lease;
use super::list::SpaceTime;
use lease::*;
mod rights;
use rights::*;
mod keys;
use super::room::RoomKey;
use keys::*;
mod watch;
use watch::*;
mod floor;
use crate::talk::floor::{FloorGroup, FloorGuest, FloorPlace, FloorPoint};
use floor::*;

names! {
    pub enum SpaceDelivery { Ignore, Remote, Friend, Group }
}
wire! {
    pub struct SpaceJoinRequest<'a> {
        pub channel: Channel, pub room: &'a str, pub active: Option<&'a str>, pub joining: Option<&'a str>,
        pub available: bool, pub via: Option<&'a str>, pub connected: bool, pub allowed: bool, pub out: bool,
    }
    pub struct SpaceJoin {
        pub kind: String,
        pub refused: Option<String>,
        pub duplicate: bool,
    }
    pub struct SpaceRoomState {
        pub space: Channel, pub web: Option<i64>,
        pub held: Option<Channel>, pub held_web: Option<i64>,
    }
    pub struct SpaceListen {
        pub update: Vec<u32>, pub hold: Vec<u32>, pub release: Vec<String>, pub look: Vec<u32>,
    }
    pub struct SpaceHearing {
        pub relink: bool, pub leave: bool, pub quiet: bool, pub no_video: bool, pub muted: Vec<String>,
    }
}

calls! {
    now {
        pub fn space_channel_plan(channel: Channel) -> SpaceChannelPlan {
            let circle = channel.circle.is_some();
            SpaceChannelPlan { hangout:channel.group.is_none(), resolve_blend:circle && channel.blend,
                follow_circle:circle, gatherings:circle && !channel.blend }
        }
        pub fn space_room_pulse(loading: bool, was: bool, same: bool, previous: u32, count: u32) -> SpaceRoomPulse {
            lease::pulse(loading, was, same, previous, count)
        }
        pub fn space_picture(sources: SpacePictureSources) -> SpacePicture { lease::picture(sources) }
        pub fn space_loading_preview(routed: bool, app: bool, channel: Channel) -> bool { !routed && app && channel.group.is_none() }
        pub fn space_phone_kept(seeds: Vec<&str>, removed: &str) -> Vec<u32> {
            seeds.iter().enumerate().filter(|(_,s)| **s != removed).map(|(i,_)| i as u32).collect()
        }
        pub fn space_lease(was: Option<SpaceLease>, event: SpaceLeaseEvent, same: bool, active: bool) -> SpaceLeasePlan {
            lease::lease(was, event, same, active)
        }
        pub fn space_list_change(before: Vec<String>, after: Vec<String>, old: Vec<SpaceTime>, incoming: Vec<SpaceTime>) -> SpaceListChange {
            lease::change(before, after, old, incoming)
        }
        pub fn space_carry(own: Vec<Channel>, old: &str) -> Vec<u32> {
            own.iter().enumerate().filter(|(_, c)| c.circle.is_none() && c.owner == old).map(|(i,_)| i as u32).collect()
        }
        pub fn space_messages_from(hangout: bool, read: Option<bool>, app: bool, cached: bool) -> SpaceMessagesFrom {
            use SpaceMessagesFrom::*;
            if !hangout { Empty }
            else if read.is_some_and(|ready| ready || !app) { Room }
            else if cached { Last }
            else if app { Load } else { Empty }
        }
        pub fn space_initial_mark(newest: Option<i64>, from: Option<i64>, now: i64) -> i64 { newest.or(from).unwrap_or(now) }
        pub fn space_candidates(named: Vec<String>, plugins: Vec<String>, moved: Vec<SpaceAlias>, owner: String, admins: Vec<String>, removed: Vec<String>) -> SpaceCandidates {
            rights::candidates(named, plugins, moved, owner, admins, removed)
        }
        pub fn space_post_rights(open: bool, post: Vec<SpaceDecision>, run: Vec<SpaceDecision>, removed: Vec<String>) -> SpacePostRights {
            rights::rights(open, post, run, removed)
        }
        pub fn space_key_seal(scope: SpaceKeyScope, key: RoomKey) -> SpaceKeyRoute { scope.seal(key) }
        pub fn space_key_attempts(scope: SpaceKeyScope) -> Vec<SpaceKeyRoute> { scope.attempts() }
        pub fn space_key_result(scope: SpaceKeyScope, attempt: SpaceKeyAttempt) -> Option<SpaceKeyResult> { scope.opened(attempt) }
        pub fn space_key_needed(scope: SpaceKeyScope) -> SpaceKeyRoute {
            if scope.blend { SpaceKeyRoute::Blend }
            else if scope.circle.is_some() && !scope.open() { SpaceKeyRoute::Circle }
            else { SpaceKeyRoute::Plain }
        }
        pub fn space_member_words(scope: SpaceKeyScope, id: &str, from: &str, proof: Option<&str>) -> Option<Vec<u8>> {
            scope.circle.as_ref()?;
            let valid = proof.map_or_else(|| scope.open(), |p| crate::text::units::length(p) <= 600);
            valid.then(|| format!("{id}|{from}").into_bytes())
        }
        pub fn space_member_check(expected: &[u8], clear: Option<&[u8]>, unknown: bool, stale: bool) -> Option<bool> {
            if clear.is_none() && unknown { None } else { Some(!stale && clear == Some(expected)) }
        }
        pub fn space_inside_key(circle: &str, key: &[u8]) -> Option<Vec<u8>> {
            Some(crate::crypto::hkdf(key, &super::unhex(circle)?, b"ghost-circle web space v1|inside", 32))
        }
        pub fn space_watch_start(id: String, space: String, now: i64) -> SpaceWatchStart { watch::start(id, space, now) }
        pub fn space_watch_packet(file: &str, state: Option<SpaceWatch>) -> String { watch::send(file, state) }
        pub fn space_watch_news(from: &str, raw: &str, at: i64, previous: Option<SpaceWatch>) -> Option<SpaceWatchNews> {
            watch::receive(from, raw, at, previous)
        }
        pub fn space_watch_position(state: SpaceWatch, now: i64) -> i64 { watch::position(&state, now) }
        pub fn space_watch_player(watch: Option<SpaceWatch>, player: SpacePlayer, now: i64) -> SpacePlayback { watch::apply(watch, player, now) }
        pub fn space_watch_beat(watch: Option<SpaceWatch>, session: bool, player: Option<SpacePlayer>, now: i64) -> SpaceHeartbeat {
            watch::heartbeat(watch, session, player, now)
        }
        pub fn space_arrive(angle: f64, range: f64) -> SpaceMotion { floor::arrive(angle, range) }
        pub fn space_step(motion: SpaceMotion, event: SpaceStep, point: Option<FloorPoint>, seconds: Option<f64>, now: i64, joined: bool) -> SpaceMotionPlan {
            floor::move_on(motion, event, point, seconds, now, joined)
        }
        pub fn space_floor_edit(action: SpaceGroupEdit, old: Option<FloorGroup>, count: u32, at: FloorPoint, name: &str, now: i64) -> Option<FloorGroup> {
            floor::edit(action, old, count, at, name, now)
        }
        pub fn space_floor_group(group: FloorGroup) -> String { floor::group(&group).to_string() }
        pub fn space_floor_groups(groups: Vec<FloorGroup>, packet: bool) -> String { floor::groups(groups, packet) }
        pub fn space_floor_heard(raw: &str, previous: Option<FloorPlace>) -> Option<SpaceFloorNews> { floor::heard(raw, previous) }
        pub fn space_visitors(known: Vec<String>, present: Vec<String>) -> SpaceVisitors { floor::visitors(known, present) }
        pub fn space_floor_mix(groups: Vec<FloorGroup>, guests: Vec<FloorGuest>, previous: Vec<SpaceFloorLevel>) -> SpaceFloorMix {
            floor::mix(groups, guests, previous)
        }
        pub fn space_circles_changed(before: Vec<Channel>, after: Vec<Channel>) -> bool {
            fn mark(list: Vec<Channel>) -> String {
                let mut key = String::new();
                for c in list {
                    key.push_str(&c.seed);
                    key.push_str(c.kind.word());
                    key.push_str(&c.name);
                    key.push_str(if c.blend { "true" } else { "false" });
                }
                key
            }
            mark(before) != mark(after)
        }
        pub fn space_after_invite(channel: Channel, calls: bool) -> bool { channel.kind.has_voice() && calls }
        pub fn space_join(request: SpaceJoinRequest) -> SpaceJoin {
            let SpaceJoinRequest { channel, room, active, joining, available, via, connected, allowed, out } = request;
            let kind = match channel.group.as_deref() { Some("call") => "friend", Some(_) => "group", None => "space" };
            let duplicate = active == Some(room) || joining == Some(room);
            let refused = if duplicate { None }
                else if !available { Some("browser") }
                else if channel.group.as_deref().is_some_and(|g| g.starts_with("discord:")) && via != Some(room) { Some("discord_route") }
                else if !connected { Some("no_relay") }
                else if !channel.kind.has_voice() { Some("no_voice") }
                else if !allowed { Some("role") }
                else if channel.blend && out { Some("blend") }
                else { None };
            SpaceJoin { kind: kind.into(), refused: refused.map(str::to_owned), duplicate }
        }
        pub fn space_delivery(tag: Option<&str>, calls: bool, group: bool, member: bool) -> SpaceDelivery {
            match tag {
                Some("rcs" | "rcc" | "rcq") => SpaceDelivery::Remote,
                Some("channel") => SpaceDelivery::Friend,
                Some("call" | "cancel" | "decline" | "answered") if calls => SpaceDelivery::Friend,
                Some("ring") if calls && group && member => SpaceDelivery::Group,
                _ => SpaceDelivery::Ignore,
            }
        }
        pub fn space_hearing(
            members: Vec<String>, silenced: Vec<String>, blocked: Vec<String>, room: bool, put_out: bool,
            heard: bool, video: bool,
        ) -> SpaceHearing {
            let mut excluded: BTreeSet<_> = silenced.into_iter().collect();
            if room { excluded.extend(blocked); }
            let muted = members.into_iter().filter(|id| excluded.contains(id.as_str())).collect();
            SpaceHearing { relink: !room, leave: room && put_out, quiet: !heard, no_video: !video, muted }
        }
        pub fn space_follow(rooms: Vec<SpaceRoomState>, listening: Vec<String>) -> SpaceListen {
            let mut watch = SpaceListen { update: vec![], hold: vec![], release: vec![], look: vec![] };
            let was: BTreeSet<_> = listening.iter().map(String::as_str).collect();
            let mut wanted = BTreeSet::new();
            for (index, room) in rooms.iter().enumerate() {
                let c = &room.space;
                if c.kind.has_voice() { watch.look.push(index as u32); }
                if c.group.is_some() { continue; }
                wanted.insert(c.seed.as_str());
                if !was.contains(c.seed.as_str()) { watch.hold.push(index as u32); }
                if room.held.as_ref().is_some_and(|old| {
                    old.kind != c.kind || old.name != c.name || old.blend != c.blend || old.owner != c.owner || room.held_web != room.web
                }) {
                    watch.update.push(index as u32);
                }
            }
            watch.release = listening.into_iter().filter(|seed| !wanted.contains(seed.as_str())).collect();
            watch
        }
        pub fn space_look_changed(previous: i64, signed_in: i64, nonempty: bool, occupied: bool) -> bool {
            previous != signed_in || nonempty || occupied
        }
        pub fn space_mark_forward(held: bool, previous: i64, at: i64) -> bool { held && at > previous }
        pub fn space_offer_new(seed: &str, own: Vec<&str>, circled: Vec<&str>, gone: Vec<&str>) -> bool {
            !own.contains(&seed) && !circled.contains(&seed) && !gone.contains(&seed)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circles::SpaceKind;

    #[test]
    fn join_order_and_membership() {
        let answers = ["no_relay", "no_voice", "no_voice"];
        for (i, kind) in [SpaceKind::Open, SpaceKind::Text, SpaceKind::Files].into_iter().enumerate() {
            let channel = Channel { kind, group: None, ..Channel::of_group("id", "old") };
            let join = space_join(SpaceJoinRequest {
                channel,
                room: "room",
                active: None,
                joining: None,
                available: true,
                via: None,
                connected: i > 0,
                allowed: true,
                out: false,
            });
            assert_eq!(join.refused.as_deref(), Some(answers[i]));
        }
        let channel = Channel::of_group("discord:room", "Discord");
        let request = SpaceJoinRequest {
            channel,
            room: "room",
            active: None,
            joining: None,
            available: true,
            via: None,
            connected: true,
            allowed: true,
            out: false,
        };
        assert_eq!(space_join(request.clone()).refused.as_deref(), Some("discord_route"));
        assert!(space_join(SpaceJoinRequest { joining: Some("room"), available: false, connected: false, allowed: false, ..request }).duplicate);
        assert_eq!(space_delivery(Some("ring"), true, true, false), SpaceDelivery::Ignore);
        assert_eq!(space_delivery(Some("ring"), true, true, true), SpaceDelivery::Group);
        assert_eq!(space_delivery(Some("rcs"), false, false, false), SpaceDelivery::Remote);
        let hearing = space_hearing(vec!["a".into(), "b".into()], vec!["a".into()], vec!["b".into()], true, false, true, false);
        assert_eq!(hearing.muted, vec!["a", "b"]);
        assert!(hearing.no_video && !hearing.quiet);
    }

    #[test]
    fn listen_once_and_let_go() {
        let group = Channel::of_group("id", "Group");
        let one = Channel { group: None, ..Channel::of_group("one", "Room") };
        let two = Channel { group: None, kind: SpaceKind::Text, ..Channel::of_group("two", "Chat") };
        let room = |space| SpaceRoomState { space, web: None, held: None, held_web: None };
        let plan = space_follow(
            vec![room(group), SpaceRoomState { held: Some(one.clone()), web: Some(1), ..room(one.clone()) }, room(two)],
            vec![one.seed, "gone".into()],
        );
        assert_eq!(plan.look, vec![0, 1]);
        assert_eq!(plan.update, vec![1]);
        assert_eq!(plan.release, vec!["gone"]);
        assert_eq!(plan.hold, vec![2]);
    }
}
