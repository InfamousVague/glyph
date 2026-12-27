//! Live chats. Compare people, not device ids, both to count writers and to exclude people already invited.
use super::message::Mention;
use super::room::{RoomMention, RoomPoll, RoomTally, RoomVote, poll_tally};
use crate::json::Json;
use crate::text::units;
use crate::{calls, names, wire};
use std::collections::{HashMap, HashSet};

const RECENT: i64 = 300_000;
const LOOK_BACK: usize = 250;
const GUESTS: usize = 5;

names! {
    pub enum LiveGoal { Waiting, Ready, Ended }
}

wire! {
    pub struct LiveLimits { pub recent: i64, pub guests: u32 }
    pub struct GatheringAlertsInput<'a> {
        pub now: i64,
        pub kept: &'a str,
        pub room: &'a str,
        pub space: &'a str,
        pub circle: &'a str,
        pub voice: bool,
        pub on: bool,
        pub showing: bool,
        pub snoozed: bool,
        pub in_call: bool,
        pub goals: Vec<LiveGathering>,
    }
    pub struct MentionAlertInput<'a> {
        pub on: bool,
        pub showing: bool,
        pub room: &'a str,
        pub space: &'a str,
        pub circle: Option<&'a str>,
        pub me: &'a str,
        pub read_at: i64,
        pub fresh: Vec<MentionLine<'a>>,
    }
    pub struct LiveAlias<'a> {
        pub id: &'a str,
        pub name: &'a str,
    }
    pub struct LivePresence<'a> {
        pub me: &'a str,
        pub voice: bool,
        pub in_call: bool,
        pub here: Vec<&'a str>,
        pub nearby: Vec<&'a str>,
        pub members: Vec<&'a str>,
        pub mentioned: Vec<&'a str>,
    }
    pub struct LiveAttendees {
        pub ids: Vec<String>,
        pub present: Vec<String>,
        pub speaking: Vec<String>,
    }
    pub struct LiveChatInput<'a> {
        pub space: LiveSpace<'a>,
        pub now: i64,
        pub people: Vec<LivePerson<'a>>,
        pub present: Vec<&'a str>,
        pub friends: Vec<&'a str>,
        pub speaking: Vec<&'a str>,
        pub lines: Vec<LiveLine<'a>>,
        pub polls: Vec<LivePoll<'a>>,
    }
    pub struct LiveSpace<'a> {
        pub joined: bool,
        pub me_now: &'a str,
        pub username: Option<&'a str>,
        pub account: Option<&'a str>,
        pub channel_blend: bool,
        pub channel_web: bool,
        pub blend: bool,
        pub kind_matches: bool,
        pub odd: bool,
        pub files: bool,
        pub web: bool,
        pub texted: bool,
        pub paid: bool,
        pub read_only: bool,
        pub put_out: bool,
        pub waiting_key: bool,
        pub archived: bool,
        pub opened: bool,
        pub reached: bool,
        pub history: bool,
        pub voice: bool,
        pub may_write: bool,
        pub slow_seconds: i64,
        pub me: &'a str,
        pub person: &'a str,
    }
    /// One row for each id seen here, including older ids and the people who voted.
    pub struct LivePerson<'a> {
        pub id: &'a str,
        pub moved_to: &'a str,
        pub buddy_username: Option<&'a str>,
        pub room_username: Option<&'a str>,
        pub blocked_now: bool,
        pub blocked_name: bool,
        pub known_as: Option<&'a str>,
        pub out: bool,
        pub blocked: bool,
        pub banned: bool,
        pub write: bool,
        pub chat: bool,
        pub voice: bool,
        pub audible: bool,
        pub invite: bool,
        pub may_invite: bool,
        pub silenced: bool,
        pub guest: bool,
        pub friend_state: Option<&'a str>,
        pub beyond: bool,
        pub present_name: &'a str,
        pub seen_name: &'a str,
        pub friend_name: &'a str,
    }
    pub struct LiveLine<'a> {
        pub id: &'a str,
        pub author: &'a str,
        pub name: &'a str,
        pub at: i64,
        pub thread: bool,
        pub poll: bool,
        pub note: bool,
        pub held: bool,
        pub mentions_me: bool,
        pub mentions: Vec<&'a str>,
    }
    pub struct LivePoll<'a> {
        pub id: &'a str,
        pub author: &'a str,
        pub at: i64,
        pub held: bool,
        pub thread: bool,
        pub poll: RoomPoll,
        pub votes: Vec<RoomVote>,
    }
    pub struct LiveGathering {
        pub id: String,
        pub tally: RoomTally,
        pub ready: bool,
        pub ended: bool,
        pub mine: bool,
        pub until: i64,
    }
    pub struct LiveGuest {
        pub id: String,
        pub name: String,
        pub reason: String,
    }
    pub struct LivePreview {
        pub text: String,
        pub mentions: Vec<RoomMention>,
    }
    pub struct LiveCard<'a> {
        pub seed: &'a str,
        pub latest: i64,
        pub voices: u32,
        pub active: bool,
        pub mentioned: bool,
        pub connected: bool,
        pub snoozed: bool,
        pub ready: Option<bool>,
        pub mine: bool,
    }
    pub struct LiveSelection {
        pub order: Vec<u32>,
        pub index: u32,
        pub current: u32,
        pub next: Option<u32>,
    }
    pub struct LiveJoin {
        pub show: bool,
        pub enter: bool,
    }
    pub struct LiveWindow {
        pub at_least: u32,
        pub since: i64,
    }
    pub struct LiveChatView {
        pub mine: Vec<String>,
        pub goals: Vec<u32>,
        pub connected: bool,
        pub may_invite: bool,
        pub waiting: bool,
        pub eligible: Vec<String>,
        pub voice: Vec<String>,
        pub writers: Vec<String>,
        pub excerpts: Vec<String>,
        pub mentioned: bool,
        pub active: bool,
        pub latest: i64,
        pub suggestions: Vec<LiveGuest>,
        pub gatherings: Vec<LiveGathering>,
        pub featured: Option<String>,
    }
    pub struct SpaceAlert {
        pub key: String,
        pub place: String,
        pub title: String,
        pub body: String,
    }
    pub struct SpaceAlerts {
        pub seen: Option<String>,
        pub alerts: Vec<SpaceAlert>,
    }
    pub struct MentionLine<'a> {
        pub author: &'a str,
        pub name: &'a str,
        pub at: i64,
        pub text: &'a str,
        pub summary: &'a str,
        pub mentions_me: bool,
    }
}

impl LiveSpace<'_> {
    fn allows(&self) -> bool {
        self.joined
            && self.kind_matches
            && !(self.channel_blend
                || self.channel_web
                || self.blend
                || self.odd
                || self.files
                || self.web
                || self.texted
                || self.paid
                || self.read_only
                || self.put_out
                || self.waiting_key
                || self.archived)
    }
}
fn hidden(blocked: bool, moved: bool, name: Option<&str>, by_name: bool) -> bool {
    blocked || moved || (name.is_some_and(|n| !n.is_empty()) && by_name)
}
fn unavailable(state: Option<&str>, beyond: bool) -> bool {
    state.is_some_and(|s| s != "yes" || beyond)
}
impl LivePerson<'_> {
    fn allowed(&self, voice: bool) -> bool {
        !(self.id.is_empty() || self.out || hidden(self.blocked, self.blocked_now, self.known_as, self.blocked_name) || self.banned)
            && self.write
            && self.chat
            && (!voice || (self.voice && self.audible))
    }
    fn invites(&self) -> bool {
        self.invite && self.may_invite
    }
}
fn view(input: LiveChatInput) -> Option<LiveChatView> {
    let LiveChatInput { space, now, people, present, friends, speaking, lines, polls } = input;
    if !space.allows() {
        return None;
    }
    let connected = space.opened && space.reached && !space.history;
    let by_id: HashMap<_, _> = people.iter().map(|p| (p.id, p)).collect();
    let identities: HashMap<_, _> = people
        .iter()
        .map(|p| {
            let name = if p.moved_to == space.me_now { space.username.or(space.account) } else { p.buddy_username.or(p.room_username) };
            let id = match name {
                Some(n) if !n.is_empty() => format!("u:{}", n.to_lowercase()),
                _ => p.moved_to.to_owned(),
            };
            (p.id, id)
        })
        .collect();
    let person = |id: &str| identities.get(id).cloned().unwrap_or_else(|| id.to_owned());
    let allowed = |id: &str| by_id.get(id).is_some_and(|p| p.allowed(space.voice));
    let invites = |id: &str| by_id.get(id).is_some_and(|p| p.invites());
    if !allowed(space.me) {
        return None;
    }
    let mine = person(space.me);
    let may_invite = connected && space.may_write && invites(space.me);
    let eligible = people.iter().filter(|p| allowed(p.id)).map(|p| p.id.to_owned()).collect();
    let waiting = space.slow_seconds > 0
        && lines.iter().rev().take_while(|m| m.at > now.saturating_sub(space.slow_seconds.saturating_mul(1000))).any(|m| person(m.author) == mine);
    let mut exclude = HashSet::new();
    let voice: Vec<_> =
        speaking.into_iter().filter(|id| connected && space.voice && allowed(id) && exclude.insert(person(id))).map(str::to_owned).collect();
    let recent: Vec<_> = lines
        .iter()
        .rev()
        .take_while(|m| connected && m.at > now.saturating_sub(RECENT))
        .filter(|m| m.at <= now && !m.thread && !m.poll && !m.note && !m.held && allowed(m.author))
        .collect();
    let mut seen = HashSet::new();
    let writers: Vec<_> = recent.iter().filter(|m| seen.insert(person(m.author))).map(|m| m.author.to_owned()).collect();
    let excerpts = recent.iter().take(3).rev().map(|m| m.id.to_owned()).collect();
    let mentioned = recent.iter().any(|m| m.mentions_me && person(m.author) != mine);
    let active = !voice.is_empty() || writers.len() >= 2 || mentioned;
    let latest = recent.first().map_or(0, |m| m.at);
    let mut suggestions = vec![];
    if may_invite {
        exclude.extend(seen);
        exclude.insert(mine.clone());
        for m in recent.iter().filter(|m| person(m.author) == mine) {
            exclude.extend(m.mentions.iter().map(|id| person(id)));
        }
        let here: HashSet<_> = present.iter().copied().collect();
        let mut earlier = HashMap::new();
        let mut previous = vec![];
        for m in lines.iter().rev().take(LOOK_BACK).filter(|m| m.at <= now && !m.note && here.contains(m.author)) {
            if !earlier.contains_key(m.author) {
                earlier.insert(m.author, m.name);
                previous.push(m.author);
            }
        }
        for id in friends.into_iter().chain(previous).chain(present) {
            let Some(p) = by_id.get(id) else { continue };
            if !here.contains(id) || exclude.contains(&person(id)) || !allowed(id) || p.silenced || p.guest || unavailable(p.friend_state, p.beyond) {
                continue;
            }
            let was = earlier.get(id);
            let Some(name) =
                [p.present_name, was.copied().unwrap_or_default(), p.seen_name, p.friend_name].into_iter().map(units::trim).find(|n| !n.is_empty())
            else {
                continue;
            };
            if name.contains(['\n', '\r']) || units::length(name) >= 81 {
                continue;
            }
            let reason = match (p.friend_state.is_some(), was.is_some()) {
                (true, true) => "Friend who chats here",
                (true, false) => "Friend in this Circle",
                (false, true) => "Chatted here before",
                (false, false) => "Online in this Circle",
            };
            suggestions.push(LiveGuest { id: id.to_owned(), name: name.to_owned(), reason: reason.into() });
            exclude.insert(person(id));
            if suggestions.len() == GUESTS {
                break;
            }
        }
    }
    let mut gatherings = vec![];
    let mut featured = None;
    let mut best = 0;
    for p in polls {
        let (Some(needed), Some(until)) = (p.poll.needed, p.poll.until) else { continue };
        if p.held || p.at > now || !allowed(p.author) || !invites(p.author) {
            continue;
        }
        let votes = p.votes.into_iter().filter(|v| v.at >= p.at && v.at <= now && v.at < until && allowed(&v.voter)).collect();
        let tally = poll_tally(p.poll, votes, space.me, space.person);
        let mine = tally.mine.contains(&0);
        let goal = live_goal(now, until, needed, tally.answers.first().map(|a| a.people.len() as i64));
        let ended = goal == LiveGoal::Ended;
        let ready = goal == LiveGoal::Ready;
        let priority = if mine && ready {
            3
        } else if mine {
            2
        } else {
            1
        };
        if connected && !ended && !p.thread && p.at > now.saturating_sub(14_400_000) && priority > best {
            featured = Some(p.id.to_owned());
            best = priority;
        }
        gatherings.push(LiveGathering { id: p.id.to_owned(), tally, mine, ended, ready, until });
    }
    let goals = gatherings.iter().enumerate().filter(|(_, g)| connected && !g.ended).map(|(i, _)| i as u32).collect();
    Some(LiveChatView {
        mine: people.iter().filter(|p| p.moved_to == space.me_now).map(|p| p.id.to_owned()).collect(),
        goals,
        connected,
        may_invite,
        waiting,
        eligible,
        voice,
        writers,
        excerpts,
        mentioned,
        active,
        latest,
        suggestions,
        gatherings,
        featured,
    })
}

calls! {
    now {
        pub fn live_limits() -> LiveLimits {
            LiveLimits { recent: RECENT, guests: GUESTS as u32 }
        }

        /// Preserve insertion order across room, circle and call. Only the active call includes this device.
        pub fn live_attendees(input: LivePresence) -> LiveAttendees {
            let LivePresence { me, voice, in_call, here, nearby, members, mentioned } = input;
            let mut seen = HashSet::new();
            let present: Vec<_> = here.into_iter().chain(nearby).filter(|id|seen.insert(*id)).collect();
            let speaking = match (voice, in_call) {
                (false, _) => vec![],
                (true, true) => std::iter::once(me).chain(members).collect(),
                (true, false) => members,
            };
            seen.clear();
            let ids = std::iter::once(me).chain(present.iter().copied()).chain(speaking.iter().copied()).chain(mentioned)
                .filter(|id| seen.insert(*id)).map(str::to_owned).collect();
            LiveAttendees { ids, present:present.into_iter().map(str::to_owned).collect(), speaking:speaking.into_iter().map(str::to_owned).collect() }
        }
        pub fn live_name(id: &str, mine: bool, present: Option<&str>, past: Vec<LiveAlias>) -> Option<String> {
            if mine {return Some("You".into());}
            present.filter(|n| !n.is_empty()).or_else(||past.iter().rev().find(|s| s.id == id && !s.name.is_empty()).map(|s|s.name)).map(str::to_owned)
        }
        /// A poster can already show the new deadline while the room still holds the previous message.
        pub fn live_goal(now: i64, until: i64, needed: i64, count: Option<i64>) -> LiveGoal {
            if now >= until {
                LiveGoal::Ended
            } else if count.is_some_and(|n| n >= needed) {
                LiveGoal::Ready
            } else {
                LiveGoal::Waiting
            }
        }
        /// Do not build a complete roster for a room without a call, recent message or gathering.
        pub fn live_quiet(now: i64, last: Option<i64>, voice: bool, joined: bool, occupied: bool, gatherings: bool) -> bool {
            last.is_none_or(|at| at <= now.saturating_sub(RECENT)) && (!voice || (!joined && !occupied)) && !gatherings
        }
        /// A targeted sheet includes its space even when it would be hidden on the home screen.
        pub fn live_select(cards: Vec<LiveCard>, sheet: bool, chosen: Option<&str>) -> Option<LiveSelection> {
            let visible = |c:&LiveCard| sheet || (!c.snoozed && c.connected && (c.active || c.ready.is_some()));
            let mut order: Vec<u32> = cards.iter().enumerate().filter(|(_,c)| visible(c)).map(|(i,_)|i as u32).collect();
            order.sort_by_key(|i| {
                let c = &cards[*i as usize];
                let rank = if c.mine && c.ready==Some(true) {5} else if c.mentioned {4} else if c.voices>0 {3} else if c.active {2} else {1};
                std::cmp::Reverse((rank, c.voices, c.latest))
            });
            let at=order.iter().position(|i| Some(cards[*i as usize].seed)==chosen).unwrap_or(0);
            let current=*order.get(at)?;
            let next=(order.len()>1).then(|| order[(at+1)%order.len()]);
            Some(LiveSelection {order, index: at as u32, current, next})
        }
        pub fn live_join(supported: bool, voice: bool, busy: bool, call: bool, connected: bool, mine: bool, ready: bool) -> LiveJoin {
            LiveJoin {
                show: supported && voice && !busy && (call || mine && ready),
                enter: connected && !busy && (call || ready),
            }
        }
        /// Recheck the poll at the moment the person acts, including a vote changed on another device.
        pub fn live_vote(connected: bool, ended: bool, mine: bool, reviewed: bool, present: bool, comment: bool) -> Option<Vec<i64>> {
            (connected && !ended && mine==reviewed && present && comment).then(|| if mine {vec![]} else {vec![0]})
        }
        pub fn live_window(now: i64, slow: i64) -> LiveWindow {
            LiveWindow {at_least: LOOK_BACK as u32, since: now.saturating_sub(RECENT.max(slow.saturating_mul(1000)))}
        }
        /// Lines are in message order, gatherings in newest first order.
        pub fn live_chat(input: LiveChatInput) -> Option<LiveChatView> {
            view(input)
        }
        /// Rebuild on the latest view before sending; nobody may be added, removed or renamed after review.
        pub fn live_preview(
            may_invite: bool,
            waiting: bool,
            voice: bool,
            suggestions: Vec<LiveGuest>,
            selected: Vec<&str>,
            reviewed: Option<&str>,
        ) -> Option<LivePreview> {
            if !may_invite || selected.is_empty() || selected.len() > GUESTS || waiting && reviewed.is_some() {
                return None;
            }
            let mut text = String::new();
            let mut mentions = vec![];
            for g in suggestions.into_iter().filter(|g| selected.contains(&g.id.as_str())) {
                if !text.is_empty() {
                    text.push(' ');
                }
                mentions.push(Mention { start: units::length(&text) as i64, length: units::length(&g.name) as i64 + 1, id: g.id });
                text.push('@');
                text.push_str(&g.name);
            }
            text.push_str(if voice { " Want to join voice here?" } else { " Want to chat here?" });
            let mentions = Mention::checked(mentions, &text);
            if mentions.len() != selected.len() || reviewed.is_some_and(|old| old != text) {
                return None;
            }
            Some(LivePreview { text, mentions: mentions.into_iter().map(|m| RoomMention { id: m.id, start: m.start, length: m.length }).collect() })
        }
        pub fn space_mention_alert(input: MentionAlertInput) -> Option<SpaceAlert> {
            let MentionAlertInput { on, showing, room, space, circle, me, read_at, fresh } = input;
            if !on || showing {
                return None;
            }
            let m =
                fresh.into_iter().filter(|m| m.author != me && m.at > read_at && m.mentions_me).reduce(|a, b| if a.at >= b.at { a } else { b })?;
            let who = if m.name.is_empty() { "Someone" } else { m.name };
            let body = if !m.text.is_empty() {
                m.text
            } else if !m.summary.is_empty() {
                m.summary
            } else {
                "Mentioned you"
            };
            Some(SpaceAlert {
                key: format!("space:{room}"),
                place: circle.unwrap_or("Spaces").into(),
                title: format!("{who} in #{space}"),
                body: body.into(),
            })
        }
        /// Skip the poll lookup entirely while the room is loading its history.
        pub fn space_gathering_scan(reached: bool, history: bool, empty: bool) -> bool {
            reached && !history && !empty
        }
        /// Avoid reading the full roster or the device record for expired gatherings.
        pub fn space_gathering_key(room: &str, now: i64, deadlines: Vec<i64>) -> Option<String> {
            deadlines.into_iter().any(|end| end > now).then(|| format!("gatherings_{room}"))
        }
        /// Mark a gathering seen even when its notification is suppressed.
        pub fn space_gathering_alerts(input: GatheringAlertsInput) -> SpaceAlerts {
            let GatheringAlertsInput { now, kept, room, space, circle, voice, on, showing, snoozed, in_call, goals } = input;
            let mut seen = Json::read(kept).map(Json::into_map).filter(|m| m.0.iter().all(|(_, v)| v.int().is_some())).unwrap_or_default();
            let mut alerts = vec![];
            let mut changed = false;
            for g in goals {
                if !g.mine || !g.ready || g.until <= now || seen.get(&g.id).is_some() {
                    continue;
                }
                seen.0.retain(|(_, v)| v.int().is_some_and(|n| n > now));
                seen.set(&g.id, g.until);
                changed = true;
                if !on || snoozed || in_call || showing {
                    continue;
                }
                let count = g.tally.answers.first().map_or(0, |a| a.people.len());
                let body = if voice { "Your group is ready. Open the chat to join voice." } else { "Your group is ready. Come chat." };
                alerts.push(SpaceAlert {
                    key: format!("space:{room}"),
                    place: circle.to_owned(),
                    title: format!("{count} are in · #{space}"),
                    body: body.into(),
                });
            }
            SpaceAlerts { seen: changed.then(|| Json::Map(seen).to_string()), alerts }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recorded_gathering_lookup_and_expiry() {
        // v0.16.6 GatheringAlerts.changed, including whether gatheringPolls was called.
        let cases = Json::read(include_str!("../../vectors/gathering_scan_v0166.json")).unwrap();
        let mut rows = cases.list().unwrap().iter();
        for reached in [false, true] {
            for history in [false, true] {
                for empty in [false, true] {
                    for ends in [&[][..], &[99], &[100], &[101], &[99, 101], &[101, 100]] {
                        let row = rows.next().unwrap().list().unwrap();
                        let scan = space_gathering_scan(reached, history, empty);
                        let key = if scan { space_gathering_key("x-💬", 100, ends.to_vec()) } else { None };
                        assert_eq!(Some(scan), row[0].bool());
                        assert_eq!(key.as_deref(), row[1].str());
                    }
                }
            }
        }
        assert!(rows.next().is_none());
    }

    #[test]
    fn invite_as_reviewed() {
        let guests = vec![
            LiveGuest { id: "one".into(), name: "A😀".into(), reason: String::new() },
            LiveGuest { id: "two".into(), name: "B".into(), reason: String::new() },
        ];
        let got = live_preview(true, false, true, guests.clone(), vec!["one", "two"], None).unwrap();
        assert_eq!(got.mentions[1].start, 5);
        assert!(live_preview(true, false, true, guests, vec!["one"], Some(&got.text)).is_none());
    }
}

#[test]
fn circle_phone_uses_current_names_and_friendships() {
    let old = Json::read(include_str!("../../vectors/circle_phone_v3.json")).unwrap();
    let past = [("x", "X1"), ("x", "X2"), ("x", ""), ("y", "Y1")].map(|(id, name)| LiveAlias { id, name });
    let names = [("me", true, Some("My name")), ("old", true, None), ("x", false, Some("")), ("y", false, Some("Y2")), ("z", false, None)]
        .map(|(id, mine, here)| live_name(id, mine, here, past.to_vec()).unwrap_or_else(|| "Fallback".into()));
    assert_eq!(Json::from(names.to_vec()), *old.get("names").unwrap());
    for mask in 0..64 {
        let flag = |i: usize| mask & (1usize << i) != 0;
        let name = if flag(0) { "name" } else { "" };
        let block = hidden(flag(1), flag(2), Some(name), flag(3));
        let gone = unavailable(flag(4).then_some(if flag(5) { "yes" } else { "no" }), flag(2));
        assert_eq!(Some(block), old.get("blocked").unwrap().list().unwrap()[mask].bool());
        assert_eq!(Some(gone), old.get("unavailable").unwrap().list().unwrap()[mask].bool());
    }
    let mut input = LivePresence {
        me: "me",
        voice: true,
        in_call: true,
        here: vec!["a"],
        nearby: vec!["a", "b"],
        members: vec!["b", "c"],
        mentioned: vec!["c", "d"],
    };
    let page = live_attendees(input.clone());
    assert_eq!(page.ids, ["me", "a", "b", "c", "d"]);
    assert_eq!(page.speaking, ["me", "b", "c"]);
    assert_eq!(page.present, ["a", "b"]);
    input.voice = false;
    assert!(live_attendees(input).speaking.is_empty());
}
