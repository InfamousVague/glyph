//! Choose providers before opening a history. A selector can list a room even
//! when the dashboard must not fetch its messages, so these are separate outputs.
use super::history::recap_wanted;
use super::pages::{RecapChatState, recap_open_chat};
use crate::{calls, names, wire};
use std::collections::HashSet;
names! {
    pub enum RecapReceipt { Text, Chat, Thread, Space, Circle }
}
wire! {
    pub struct RecapReadTarget {
        pub stamp:RecapReadStamp,pub text:bool,pub chat:bool,pub space:bool,
        pub helper:bool,pub thread:bool,pub circle:bool,
    }
    pub struct RecapReadDispatch {pub index:u32,pub receipt:RecapReceipt}
    pub struct RecapTally {pub total:i64,pub summarized:i64}

    pub struct RecapTextStatus {pub at:i64,pub unread:bool}
    pub struct RecapTextChange {pub keep:bool,pub read:bool}

    pub struct RecapRoomAccess {pub hangout:bool,pub archived:bool,pub snoozed:bool,pub outside:Option<bool>}
    pub struct RecapCircleTarget {pub key:String,pub rooms:Vec<RecapRoomAccess>}
    pub struct RecapTextTarget {pub key:String,pub state:RecapChatState}
    pub struct RecapDestinations {
        pub home:bool,pub cards:Vec<String>,pub linked:Vec<String>,pub spaces:Vec<String>,
        pub circles:Vec<RecapCircleTarget>,pub texts:Vec<RecapTextTarget>,
    }
    pub struct RecapCircleChoice {pub circle:u32,pub room:u32}
    pub struct RecapDestinationPlan {
        pub linked:Vec<u32>,pub spaces:Vec<u32>,pub circles:Vec<RecapCircleChoice>,pub texts:Vec<u32>,
    }
    pub struct RecapProvider {
        pub community: bool, pub available: bool, pub dms: bool, pub destinations: bool, pub since: i64,
    }
    pub struct RecapMembership {
        pub muted:bool,pub hidden:bool,pub connected:bool,pub synced:bool,
    }
    pub struct RecapLinkedState {
        pub chat:RecapChatState,pub team:Option<RecapMembership>,
        pub muted:bool,pub archived:bool,pub member:Option<bool>,
    }
    pub struct RecapCandidate {
        pub state:RecapLinkedState,pub unread:bool,pub at:i64,pub same:bool,pub group:bool,
        pub kind:String,pub hidden:bool,
    }
    pub struct RecapRoomPlan {
        pub index:u32,pub list:bool,pub read:bool,pub direct:bool,
    }
    pub struct RecapSpaceState {
        pub hangout:bool,pub same:bool,pub archived:bool,pub snoozed:bool,pub outside:bool,pub hidden:bool,pub known:bool,
    }
    pub struct RecapIdentity {pub id:String,pub state:String,}
    pub struct RecapReadStamp {pub key:String,pub unread:bool,pub at:i64,}
    pub struct RecapTeamPlan {
        pub directory:bool,pub gap:bool,pub roots:bool,pub channels:bool,
    }
    pub struct RecapWeeklyAccess {
        pub running:bool,pub shown:bool,pub enabled:bool,pub blocked:bool,pub offline:bool,pub changed:bool,
    }
    pub struct RecapDayAccess {
        pub home:bool,pub networks:bool,pub spaces:bool,
    }
}
pub(super) fn person(address: &str, people: &[&str]) -> Option<u32> {
    people.iter().position(|s| *s == address).map(|i| i as u32).or_else(|| (people.len() == 1).then_some(0))
}

calls! {
    now {
        /// Old but visible text threads are still valid destinations for
        /// a draft or pin. Only those within the day or missed need history.
        pub fn recap_text_change(state:Option<RecapChatState>,unread:bool,at:i64,from:i64)->RecapTextChange{
            let keep=state.is_some_and(recap_open_chat);
            RecapTextChange{keep,read:recap_wanted(keep,unread,at,from)}
        }
        pub fn recap_live_texts(rows:Vec<RecapTextStatus>,from:i64)->Vec<u32>{
            rows.into_iter().enumerate().filter_map(|(i,c)|recap_wanted(true,c.unread,c.at,from).then_some(i as u32)).collect()
        }

        /// Keep the original cards, including duplicates. Only destinations
        /// added afterwards are deduplicated, in provider order. The first
        /// circle reserves its key even if it has no accessible channel.
        pub fn recap_destinations(input:RecapDestinations)->RecapDestinationPlan{
            let mut seen:HashSet<_>=input.cards.into_iter().collect();
            let mut append=|keys:Vec<String>|keys.into_iter().enumerate()
                .filter_map(|(i,key)|seen.insert(key).then_some(i as u32)).collect();
            let linked=append(input.linked);
            let spaces=append(input.spaces);
            let mut plan=RecapDestinationPlan{linked,spaces,circles:vec![],texts:vec![]};
            if !input.home{return plan}
            for (i,circle) in input.circles.into_iter().enumerate(){
                if seen.insert(circle.key) && let Some(room)=circle.rooms.into_iter().position(recap_open_room){
                    plan.circles.push(RecapCircleChoice{circle:i as u32,room:room as u32});
                }
            }
            plan.texts=input.texts.into_iter().enumerate().filter_map(|(i,t)|
                (!seen.contains(&t.key)&&recap_open_chat(t.state)).then_some(i as u32)).collect();
            plan
        }
        pub fn recap_include_schedule(home:bool,shown:Option<bool>)->bool{
            home || shown==Some(true)
        }
        pub fn recap_offer_replies(last_mine:Option<bool>)->bool{
            last_mine==Some(false)
        }
        pub fn recap_day_access(scoped:bool,circle:bool)->RecapDayAccess{
            RecapDayAccess{home:!scoped,networks:!circle,spaces:!scoped||circle}
        }
        /// A DM without a workspace needs no team permission. A channel
        /// with revoked membership must disappear even from an active scan.
        pub fn recap_open_linked(state:RecapLinkedState)->bool{
            recap_open_chat(state.chat) && !state.muted && !state.archived && state.member!=Some(false)
                && state.team.is_none_or(|team| !team.muted && !team.hidden && team.connected && team.synced)
        }
        pub fn recap_candidates(source:RecapProvider,rows:Vec<RecapCandidate>)->Vec<RecapRoomPlan>{
            if source.community && !source.available {return vec![]}
            rows.into_iter().enumerate().filter_map(|(index,c)|{
                if !recap_open_linked(c.state) || source.community && !c.same{return None}
                let direct=if source.community{matches!(c.kind.as_str(),"dm"|"group")}else{!c.group};
                if source.community && direct && !source.dms {return None}
                let list=source.community && !source.destinations;
                let read=(!source.community||!c.hidden) && (source.destinations||recap_wanted(true,c.unread,c.at,source.since));
                // Classify an admitted community DM even in a destination
                // scan that hides it. Neither list nor read may be set then.
                (source.community||read).then_some(RecapRoomPlan{index:index as u32,list,read,direct})
            }).collect()
        }
        pub fn recap_space_sources(circle:bool,destinations:bool,rows:Vec<RecapSpaceState>)->Vec<RecapRoomPlan>{
            rows.into_iter().enumerate().filter_map(|(i,v)|{
                if !v.hangout || !v.same || v.archived || v.snoozed || (circle||destinations) && v.outside {return None}
                let list=circle&&!destinations;
                let read=!((circle||destinations)&&v.hidden || destinations&&v.known);
                (list||read).then_some(RecapRoomPlan{index:i as u32,list,read,direct:false})
            }).collect()
        }
        /// The first occurrence is the active account's record.
        pub fn recap_blocked_ids(rows:Vec<RecapIdentity>)->Vec<String>{
            let mut seen=HashSet::new();
            rows.into_iter().filter(|r|seen.insert(r.id.clone()) && r.state=="blocked").map(|r|r.id).collect()
        }
        /// Keep the user's order. An older row must never acknowledge a
        /// newer message, and a thread read must not clear the whole chat.
        pub fn recap_mark(current:Vec<RecapReadStamp>,chosen:Vec<RecapReadTarget>)->Vec<RecapReadDispatch>{
            use RecapReceipt::*;
            let live:HashSet<_>=current.into_iter().filter(|r|r.unread).map(|r|(r.key,r.at)).collect();
            chosen.into_iter().enumerate().filter_map(|(i,r)|{
                if !r.stamp.unread || !live.contains(&(r.stamp.key,r.stamp.at)) {return None}
                let receipt=if r.text {Text}
                    else if r.chat {if r.helper && r.thread {Thread} else {Chat}}
                    else if r.space {if r.circle {Circle} else {Space}}
                    else {return None};
                Some(RecapReadDispatch{index:i as u32,receipt})
            }).collect()
        }
        pub fn recap_week_tally(rows:Vec<RecapTally>)->RecapTally{
            rows.into_iter().fold(RecapTally{total:0,summarized:0},|a,c| RecapTally{
                total:a.total.saturating_add(c.total),summarized:a.summarized.saturating_add(c.summarized),
            })
        }
        pub fn recap_cached_window(same:bool,since:i64,until:Option<i64>,from:i64)->bool{
            same && from>=since && until.is_none_or(|end|from<=end)
        }
        pub fn recap_revoke_week(row:RecapWeeklyAccess)->bool{
            (row.running||row.shown)&&(!row.enabled||row.blocked||row.offline||row.changed)
        }
        pub fn recap_team(network:&str,connected:bool,found:bool)->RecapTeamPlan{
            let roots=connected&&network=="slack";
            RecapTeamPlan{directory:network=="discord",gap:!connected,roots,channels:connected&&!(roots&&found)}
        }
        pub fn recap_channels(rows:Vec<RecapChannelStatus>)->Vec<u32>{
            rows.iter().enumerate().filter_map(|(i,r)|(r.member&&!r.archived&&r.named).then_some(i as u32)).collect()
        }
        /// Only blends have an outside-membership signal. Retain circle and
        /// room positions even for empty circles, without opening a history.
        pub fn recap_open_room(room:RecapRoomAccess)->bool{
            room.hangout && !room.archived && !room.snoozed && room.outside!=Some(true)
        }
        pub fn recap_circle_rooms(circles:Vec<Vec<RecapRoomAccess>>)->Vec<Vec<u32>>{
            circles.into_iter().map(|rooms| rooms.into_iter().enumerate()
                .filter_map(|(i,room)|recap_open_room(room).then_some(i as u32)).collect()).collect()
        }
        pub fn recap_week_rooms(rows:Vec<RecapWeekSpace>)->Vec<u32>{
            let mut seen=HashSet::new();
            rows.into_iter().enumerate().filter_map(|(i,r)|{
                ((r.resolved || !r.grouped) && seen.insert(r.seed) && recap_open_room(r.state)).then_some(i as u32)
            }).collect()
        }
    }
}
wire! {
    pub struct RecapChannelStatus {pub member:bool,pub archived:bool,pub named:bool,}
    pub struct RecapWeekSpace {pub seed:String,pub grouped:bool,pub resolved:bool,pub state:RecapRoomAccess,}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;
    fn open() -> RecapChatState {
        RecapChatState {
            muted: false,
            blocked: false,
            archived: false,
            snoozed: false,
            deleted: false,
            hidden: false,
            held: false,
            scam: false,
            service: false,
            away: false,
        }
    }
    fn bits(selected: &[RecapRoomPlan]) -> i64 {
        selected.first().map_or(0, |p| i64::from(p.list) + 2 * i64::from(p.read) + 4 * i64::from(p.direct))
    }
    #[test]
    fn text_eligibility_when_a_thread_changes_or_the_day_moves_on() {
        for (mask, line) in include_str!("../../vectors/recount_v2.txt").lines().enumerate() {
            let result = Json::read(line).unwrap();
            let row = result.list().unwrap();
            let unread = mask & 1 != 0;
            let at = if mask & 4 != 0 { 10 } else { 9 };
            let plan = recap_text_change(Some(RecapChatState { muted: mask & 2 == 0, ..open() }), unread, at, 10);
            assert_eq!(row[3].bool(), Some(plan.keep));
            assert_eq!(row[4].bool(), Some(plan.read));
            let live = recap_live_texts([true, false, unread].into_iter().map(|unread| RecapTextStatus { unread, at }).collect(), 10);
            assert_eq!(row[5], Json::from(live.into_iter().map(i64::from).collect::<Vec<_>>()));
        }
        assert_eq!(recap_text_change(None, true, 10, 10), RecapTextChange { keep: false, read: false });
    }
    #[test]
    fn saved_targets_never_displace_day_cards() {
        let data = include_str!("../../vectors/recap_destinations_v1.txt");
        assert_eq!(data.lines().count(), 256);
        for (mask, expected) in data.lines().enumerate() {
            let has = |n: usize| mask & (1usize << n) != 0;
            let mut cards = vec!["card".into()];
            for (i, key) in ["net:1", "space:1", "circle:1", "text:1"].into_iter().enumerate() {
                if has(i + 1) {
                    cards.push(key.into());
                }
            }
            let state = |visible: bool| RecapChatState { hidden: !visible, ..open() };
            let circle = |key: &str, active: Vec<bool>| RecapCircleTarget { key: key.into(), rooms: active.into_iter().map(room_access).collect() };
            let result = recap_destinations(RecapDestinations {
                home: !has(0),
                cards,
                linked: ["net:1", "net:2", "net:1"].map(String::from).to_vec(),
                spaces: ["space:1", "space:1", "space:2"].map(String::from).to_vec(),
                circles: vec![circle("circle:1", vec![has(5), has(6)]), circle("circle:1", vec![true]), circle("circle:2", vec![false, true])],
                texts: vec![
                    RecapTextTarget { key: "text:1".into(), state: state(has(7)) },
                    RecapTextTarget { key: "text:2".into(), state: state(true) },
                ],
            });
            let mut chosen: Vec<_> = result.linked.iter().map(|i| format!("n{i}")).collect();
            chosen.extend(result.spaces.iter().map(|i| format!("s{i}")));
            chosen.extend(result.circles.iter().map(|c| format!("c{}/{}", c.circle, c.room)));
            chosen.extend(result.texts.iter().map(|i| format!("t{i}")));
            let include = recap_include_schedule(!has(0), has(1).then(|| !has(2)));
            let replies = recap_offer_replies(has(3).then(|| has(4)));
            assert_eq!(format!("{}|{include}|{replies}", chosen.join(",")), expected, "{mask}");
        }
    }
    fn linked(chat: RecapChatState) -> RecapLinkedState {
        RecapLinkedState { chat, team: None, muted: false, archived: false, member: None }
    }

    fn target(stamp: RecapReadStamp, opens: usize, helper: bool, thread: bool) -> RecapReadTarget {
        RecapReadTarget { stamp, text: opens == 0, chat: opens == 1, space: opens == 2, helper, thread, circle: helper }
    }
    #[test]
    fn replay_receipt_targets_and_totals() {
        use RecapReceipt::*;
        let mut rows = include_str!("../../vectors/recap_receipts_v1.txt").lines();
        for mask in 0..128usize {
            let b = |n: usize| mask & (1usize << n) != 0;
            let stamp = |unread, at| RecapReadStamp { key: "id".into(), unread, at };
            let chosen = target(stamp(b(1), if b(2) { 20 } else { 19 }), mask >> 5, b(3), b(4));
            let plan = recap_mark(vec![stamp(b(0), 20)], vec![chosen]);
            let actual = match plan.first().map(|p| p.receipt) {
                None => "skip",
                Some(Text) => "text",
                Some(Chat) => "chat",
                Some(Thread) => "thread",
                Some(Space) => "space",
                Some(Circle) => "circle",
            };
            assert_eq!(rows.next(), Some(actual));
        }
        for n in 0..10i64 {
            let t = recap_week_tally((0..n).map(|i| RecapTally { total: i + 2, summarized: i % 3 }).collect());
            assert_eq!(rows.next().unwrap(), format!("{}|{}", t.total, t.summarized));
        }
    }

    #[test]
    fn linked_membership_replay() {
        let data = include_str!("../../vectors/recap_membership_v1.txt");
        let mut rows = 0;
        for (mask, result) in data.lines().flat_map(str::bytes).enumerate() {
            let b = |n: usize| mask & (1usize << n) != 0;
            let state = RecapLinkedState {
                chat: RecapChatState { muted: b(1), archived: b(4), ..open() },
                team: b(0).then(|| RecapMembership { muted: b(2), hidden: b(7), connected: !b(8), synced: !b(9) }),
                muted: b(3),
                archived: b(5),
                member: Some(!b(6)),
            };
            assert_eq!(recap_open_linked(state), result == b'1', "{mask}");
            rows += 1;
        }
        assert_eq!(rows, 1024);
    }

    #[test]
    fn access_and_listing_are_separate() {
        let data = Json::read(include_str!("../../vectors/recap_sources_v1.json")).unwrap();
        let rows = |key: &str| data.get(key).unwrap().list().unwrap();
        for (mask, expected) in rows("linked").iter().enumerate() {
            let b = |n: u32| mask & (1usize << n) != 0;
            let source = RecapProvider { community: b(0), destinations: b(1), available: !b(2), dms: b(10), since: 15 };
            let state = RecapChatState { blocked: !b(3), hidden: !b(7), archived: b(8), ..open() };
            let row = RecapCandidate {
                state: linked(state),
                unread: b(4),
                at: if b(5) { 15 } else { 14 },
                same: b(6),
                group: true,
                kind: if b(9) { "dm" } else { "channel" }.into(),
                hidden: !b(11),
            };
            assert_eq!(bits(&recap_candidates(source, vec![row])), expected.int().unwrap(), "{mask}");
        }
        for (mask, expected) in rows("rooms").iter().enumerate() {
            let b = |n: u32| mask & (1usize << n) != 0;
            let v = RecapSpaceState { hangout: b(2), same: b(3), archived: b(4), snoozed: b(5), outside: b(6), hidden: b(7), known: b(8) };
            assert_eq!(bits(&recap_space_sources(b(1), b(0), vec![v])), expected.int().unwrap());
        }
        for r in rows("cache") {
            let v = r.list().unwrap();
            assert_eq!(recap_cached_window(v[0].bool().unwrap(), 0, v[2].int(), v[1].int().unwrap()), v[3].bool().unwrap());
        }
        for r in rows("directory") {
            let v = r.list().unwrap();
            let t = recap_team(v[0].str().unwrap(), v[1].bool().unwrap(), v[2].bool().unwrap());
            assert_eq!([t.directory, t.gap, t.roots, t.channels], [3, 4, 5, 6].map(|i: usize| v[i].bool().unwrap()));
        }
        for r in rows("week") {
            let v = r.list().unwrap();
            let b = |n: u32| v[0].int().unwrap() & (1i64 << n) != 0;
            assert_eq!(
                recap_revoke_week(RecapWeeklyAccess { running: b(0), shown: b(1), enabled: b(2), blocked: b(3), offline: b(4), changed: b(5) }),
                v[1].bool().unwrap()
            );
        }
        for r in rows("reads") {
            let v = r.list().unwrap();
            let b = |n: u32| v[0].int().unwrap() & (1i64 << n) != 0;
            let row = |unread, at| RecapReadStamp { key: "text:2".into(), unread, at };
            assert_eq!(
                recap_mark(vec![row(b(1), 20)], vec![target(row(b(0), if b(2) { 20 } else { 19 }), 0, false, false)]).len() == 1,
                v[1].bool().unwrap()
            );
        }
        for r in rows("names") {
            let v = r.list().unwrap();
            assert_eq!(
                person(v[0].str().unwrap(), &v[1].list().unwrap().iter().map(|s| s.str().unwrap()).collect::<Vec<_>>()).map(i64::from),
                v[2].int()
            );
        }
    }
    #[test]
    fn hidden_direct_destination_is_classified_but_never_listed_or_read() {
        let source = RecapProvider { community: true, destinations: true, available: true, dms: true, since: 15 };
        let row = RecapCandidate { state: linked(open()), unread: true, at: 20, same: true, group: true, kind: "dm".into(), hidden: true };
        let plans = recap_candidates(source, vec![row]);
        assert_eq!(plans, [RecapRoomPlan { index: 0, list: false, read: false, direct: true }]);
    }
    fn room_access(visible: bool) -> RecapRoomAccess {
        RecapRoomAccess { hangout: visible, archived: false, snoozed: false, outside: None }
    }

    #[test]
    fn daily_and_weekly_room_access() {
        for (mask, line) in include_str!("../../vectors/recap_rooms_v2.txt").lines().enumerate() {
            let b = |n: usize| mask & (1usize << n) != 0;
            let state = RecapRoomAccess { hangout: b(0), outside: b(1).then(|| b(2)), archived: b(3), snoozed: b(4) };
            let allowed = recap_open_room(state.clone());
            let circles = recap_circle_rooms(vec![vec![], vec![room_access(false), state.clone()]]);
            assert_eq!(circles[0], Vec::<u32>::new());
            assert_eq!(circles[1], if allowed { vec![1] } else { vec![] });
            let weekly = recap_week_rooms(vec![RecapWeekSpace { seed: "r".into(), resolved: b(5), grouped: b(6), state }]);
            assert_eq!(line, format!("{allowed}|{}", !weekly.is_empty()));
        }
    }

    #[test]
    fn a_blocked_room_cannot_reappear_as_a_duplicate() {
        let room = |id: &str, hidden: bool| RecapWeekSpace { seed: id.into(), grouped: true, resolved: true, state: room_access(!hidden) };
        assert_eq!(recap_week_rooms(vec![room("one", true), room("two", false), room("one", false)]), [1]);
        let person = |id: &str, state: &str| RecapIdentity { id: id.into(), state: state.into() };
        assert_eq!(recap_blocked_ids(vec![person("a", "yes"), person("a", "blocked"), person("b", "blocked")]), ["b"]);
    }
}
