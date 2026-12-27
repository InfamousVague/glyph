//! Planning a weekly history read. Inputs are positions in the provider snapshot.
//! A newer copy replaces a held one in place. Test access after merging so that
//! a deleted copy never brings an earlier version of the message back.
use super::{asked, day, kept, week};
use crate::text::units;
use crate::time::MINUTE;
use crate::{calls, names, wire};
use std::collections::{HashMap, HashSet};

const DAILY_CHATS: usize = 40;
names! {
    pub enum WeekAnswer { Prior, Desktop, Cached, Generate, Empty }
}

pub(super) const KEYS: u32 = 512;
wire! {
    pub struct RecapPhoneInput {
        pub weekly: bool,
        pub from: i64,
        pub lot: u32,
        pub offset: i64,
        pub next: Option<i64>,
        pub floor: Option<i64>,
        pub seen: Vec<i64>,
        pub wanted: u32,
        pub rows: Vec<RecapPhoneChat>,
    }
    pub struct RecapWeekReads {
        pub desktop: bool,
        pub cache_if_missing: bool,
    }
    pub struct RecapWeekCheck {
        pub active: bool,
        pub publish: bool,
        pub finish: bool,
    }
    pub struct WeekChange {
        pub desktop: bool,
        pub received: bool,
        pub different: bool,
    }
    pub struct WeekChanges {
        pub positions: Vec<u32>,
        pub redraw: bool,
    }
    pub struct RecapLimits {
        pub day:i64,pub chats:u32,pub messages:u32,pub missed:u32,pub cards:u32,pub settle:i64,pub tick:i64,
        pub grace:i64,pub keys:u32,pub bytes:u32,pub week:i64,pub page:u32,pub initial:u32,
    }
    pub struct RecapCacheRow {
        pub at:i64,pub mine:bool,pub blocked:bool,pub named:bool,
    }
    pub struct RecapValidity {
        pub keep:bool,pub until:Option<i64>,
    }
    pub struct RecapHistoryRow {
        pub id:String,
        pub at:i64,
        pub thread:Option<String>,
        pub state:String,
        pub event:bool,
        pub blocked:bool,
        pub deleted:bool,
    }
    pub struct RecapWindow {
        pub keep:Vec<u32>,
        pub cursors:Vec<String>,
        pub more:bool,
        pub gap:bool,
    }
    pub struct RecapHistoryGroup {
        pub root:Option<String>,
        pub rows:Vec<u32>,
    }
    pub struct RecapHeld {
        pub id:String,
        pub at:i64,
        pub thread:Option<String>,
        pub last_reply:Option<i64>,
    }
    pub struct RecapFetch {
        pub ask:bool,
        pub parents:Vec<String>,
    }
    pub struct RecapCoverage {
        pub first:u32,
        pub last:u32,
        pub ready:bool,
    }
    pub struct RecapPhoneChat {
        pub id:i64,
        pub at:i64,
        pub pinned:bool,
        pub visible:bool,
        pub unread:bool,
    }
    pub struct RecapPhonePage {
        pub seen:Vec<i64>,
        pub saved:Vec<u32>,
        pub read:Vec<u32>,
        pub next:Option<i64>,
        pub gap:bool,
    }
    pub struct RecapMore {
        pub gap:bool,
        pub next:Option<i64>,
    }
}

fn selected(kind: &str, from: i64, until: i64, rows: &[RecapHistoryRow]) -> Vec<usize> {
    let mut ids = HashMap::new();
    let mut keep = Vec::new();
    for (i, m) in rows.iter().enumerate() {
        if m.event || !(from..=until).contains(&m.at) || matches!(m.state.as_str(), "failed" | "sending") {
            continue;
        }
        if kind == "space" {
            keep.push(i);
            continue;
        }
        let at = *ids.entry(&m.id).or_insert(keep.len());
        if at == keep.len() {
            keep.push(i);
        } else if kind != "text" {
            keep[at] = i;
        }
    }
    keep
}

fn history(kind: &str, from: i64, until: i64, rows: &[RecapHistoryRow]) -> Vec<RecapHistoryGroup> {
    let keep = selected(kind, from, until, rows);
    let mut groups = Vec::<RecapHistoryGroup>::new();
    let mut threads = HashMap::new();
    for i in keep {
        let m = &rows[i];
        if m.blocked || m.deleted {
            continue;
        }
        let at = *threads.entry(&m.thread).or_insert(groups.len());
        if at == groups.len() {
            groups.push(RecapHistoryGroup { root: m.thread.clone(), rows: Vec::new() });
        }
        groups[at].rows.push(i as u32);
    }
    for group in &mut groups {
        if kind == "space" {
            group.rows.sort_by_key(|i| rows[*i as usize].at);
        } else if kind != "text" {
            group.rows.sort_by(|&i, &j| {
                let (a, b) = (&rows[i as usize], &rows[j as usize]);
                a.at.cmp(&b.at).then_with(|| units::order(&a.id, &b.id))
            });
        }
    }
    groups
}

calls! {
    now {
        pub fn recap_limits()->RecapLimits{
            RecapLimits{day:day::SPAN,chats:DAILY_CHATS as u32,messages:80,missed:day::MISSED as u32,cards:day::MOST as u32,
                settle:day::SETTLE,tick:MINUTE,grace:kept::HEAD_START,keys:KEYS,bytes:asked::WEEK_BYTES as u32,week:week::SPAN,page:80,initial:160}
        }
        /// Re-read a room when a name depends on an address book that can change silently.
        /// Its first expiring message includes hidden messages in the source snapshot.
        pub fn recap_validity(since:i64,unread:u32,rows:Vec<RecapCacheRow>)->RecapValidity {
            let until=rows.iter().map(|m|m.at).filter(|&at|at>=since).min();
            let keep=rows.iter().rev().filter(|m|!m.mine&&!m.blocked).enumerate()
                .all(|(i,m)|m.named || (i>=unread as usize && m.at<since));
            RecapValidity{keep,until}
        }
        pub fn recap_wanted(visible:bool,unread:bool,at:i64,from:i64)->bool {
            visible && (unread || at>=from)
        }
        /// A refresh with a model skips both reads. Without one, a
        /// refresh may use the desktop but never the old local cache.
        pub fn recap_week_reads(refresh: bool, available: bool) -> RecapWeekReads {
            RecapWeekReads { desktop: !refresh || !available, cache_if_missing: !refresh }
        }
        /// Only the owning scan may clear the spinner. Its generated text
        /// may not replace a desktop answer that arrived during inference.
        pub fn recap_week_check(disposed: bool, current: bool, enabled: bool, desktop: bool) -> RecapWeekCheck {
            let finish = !disposed && current;
            let active = finish && enabled;
            RecapWeekCheck { active, publish: active && !desktop, finish }
        }
        /// Refresh may bypass a saved answer. It cannot displace one received
        /// while the history was being read, or require a model absent on this phone.
        pub fn recap_week_answer(refresh:bool,available:bool,failed:bool,remote:bool,saved:bool,answered:bool)->WeekAnswer {
            let reads = recap_week_reads(refresh, available);
            if !reads.desktop && answered {return WeekAnswer::Prior;}
            if reads.desktop && remote {return WeekAnswer::Desktop;}
            if reads.cache_if_missing && saved {WeekAnswer::Cached}
            else if available && !failed {WeekAnswer::Generate}
            else {WeekAnswer::Empty}
        }
        /// Removing a desktop result removes its copy in the inspector too, but
        /// leaves unrelated local answers alone. Notify only for visible changes.
        pub fn recap_week_changes(rows:Vec<WeekChange>)->WeekChanges {
            let mut redraw=false;
            let mut positions=Vec::new();
            for (i,row) in rows.iter().enumerate(){
                if row.received || row.desktop {
                    positions.push(i as u32);
                    redraw |= row.different;
                }
            }
            WeekChanges{positions,redraw}
        }
        pub fn recap_week_order(times:Vec<i64>)->Vec<u32>{
            let mut order:Vec<_>=(0..times.len() as u32).collect();
            order.sort_by_key(|&i|std::cmp::Reverse(times[i as usize]));
            order
        }
        /// Providers without a history API can return overlapping snapshots.
        /// Retain only one eligible copy of each row while reading older pages.
        pub fn recap_window(from:i64,until:i64,last:i64,cursors:Vec<String>,first:u32,rows:Vec<RecapHistoryRow>)->RecapWindow {
            let mut cursors=cursors;
            let more=rows.get(first as usize).is_some_and(|m|m.at>=from && !cursors.contains(&m.id));
            if more {cursors.push(rows[first as usize].id.clone());}
            let keep=selected("linked",from,until,&rows);
            let gap=!more && keep.is_empty() && (from..=until).contains(&last);
            RecapWindow{keep:keep.into_iter().map(|i|i as u32).collect(),cursors,more,gap}
        }
        pub fn recap_history(kind:&str,from:i64,until:i64,rows:Vec<RecapHistoryRow>)->Vec<RecapHistoryGroup>{
            history(kind,from,until,&rows)
        }
        pub fn recap_fetch(network:&str,chat:&str,last:i64,from:i64,until:i64,roots:Vec<String>,held:Vec<RecapHeld>)->RecapFetch {
            let inside=|m:&RecapHeld|(from..=until).contains(&m.at);
            let ask=week::may_ask(network,chat,last,held.iter().any(inside),from);
            let mut parents=roots;
            if network=="slack" {
                for m in held {
                    if inside(&m) && let Some(thread)=m.thread {parents.push(thread);}
                    if m.last_reply.is_some_and(|at|at>=from){parents.push(m.id);}
                }
            }
            let mut seen=HashSet::new();
            parents.retain(|s|seen.insert(s.clone()));
            RecapFetch{ask,parents}
        }
        /// A single-day read includes old unread chats. The weekly scan has no page cap.
        pub fn recap_phone_page(input: RecapPhoneInput) -> RecapPhonePage {
            let RecapPhoneInput { weekly, from, lot, offset, next, floor, seen, wanted, rows } = input;
            let mut known:HashSet<_>=seen.iter().copied().collect();
            let mut page=RecapPhonePage{seen,saved:Vec::new(),read:Vec::new(),next:None,gap:false};
            let earliest=floor.or_else(||if weekly {None}else{rows.iter().filter(|c|!c.pinned).map(|c|c.at).min()});
            for (i,c) in rows.iter().enumerate() {
                if !known.insert(c.id){continue;}
                page.seen.push(c.id);
                if !c.visible {continue;}
                page.saved.push(i as u32);
                if weekly && c.at>=from || !weekly && recap_wanted(c.visible,c.unread,c.at,from) && page.read.len()+ (wanted as usize)<DAILY_CHATS {page.read.push(i as u32);}
            }
            if earliest.is_none_or(|t|t>=from) && (weekly || earliest.is_some() && lot<7 && page.read.len()+(wanted as usize)<DAILY_CHATS) {
                page.gap=weekly && next.is_some_and(|n|n<=offset);
                if !page.gap {page.next=next;}
            }
            page
        }
        pub fn recap_more(limit:i64,previous:i64,received:i64,oldest:Option<i64>,from:i64)->RecapMore{
            let gap=received==0 || received<=previous;
            let next=(!gap && received>=limit && oldest.is_some_and(|t|t>=from)).then(||limit.saturating_mul(2));
            RecapMore{gap,next}
        }
        pub fn recap_reload(ids:Vec<i64>)->bool {
            ids.len()>12 || ids.iter().any(|&n|n<0)
        }
        pub fn recap_coverage(count:u32,batches:Vec<RecapCoverage>)->u32 {
            week::covered(count as usize,batches.iter().filter(|b|!b.ready).map(|b|(b.first as usize,b.last as usize))) as u32
        }
        pub fn recap_reply_choices(answers:Vec<&str>)->Vec<String>{
            answers.into_iter().map(units::trim).filter(|s|!s.is_empty()).take(3).map(str::to_owned).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;
    use crate::recaps::tests::{n, s, yes};
    #[test]
    fn recorded_limits_and_cache_expiry() {
        let input = Json::read(include_str!("../../vectors/recaps_limits_v1.json")).unwrap();
        let a = recap_limits();
        let got = [
            a.day,
            a.chats as i64,
            a.messages as i64,
            a.missed as i64,
            a.cards as i64,
            a.settle,
            a.tick,
            a.grace,
            a.keys as i64,
            a.bytes as i64,
            a.week,
            a.page as i64,
            a.initial as i64,
        ];
        assert_eq!(got.as_slice(), input.get("limits").unwrap().list().unwrap().iter().map(|x| x.int().unwrap()).collect::<Vec<_>>());
        for row in input.get("cache").unwrap().list().unwrap() {
            let [rows, unread, expected] = row.list().unwrap() else { panic!() };
            let rows = rows
                .list()
                .unwrap()
                .iter()
                .map(|item| {
                    let [at, from, name] = item.list().unwrap() else { panic!() };
                    RecapCacheRow { at: at.int().unwrap(), mine: s(from) == "m", blocked: s(from) == "b", named: !s(name).is_empty() }
                })
                .collect();
            let cache = recap_validity(100, n(unread) as u32, rows);
            let [keep, until] = expected.list().unwrap() else { panic!() };
            assert_eq!((cache.keep, cache.until), (yes(keep), until.int()));
        }
        assert_eq!(recap_week_order(vec![12, 10, 14, 12]), [2, 0, 3, 1]);
    }
    #[test]
    fn windows_replace_old_rows_and_end_on_a_repeated_cursor() {
        let row =
            |id: &str, at| RecapHistoryRow { id: id.into(), at, thread: None, state: String::new(), event: false, blocked: false, deleted: false };
        let first = recap_window(10, 42, 40, Vec::new(), 1, vec![row("a", 30), row("b", 20), row("a", 30)]);
        assert!(first.more && !first.gap);
        assert_eq!(first.keep, [2, 1]);
        let last = recap_window(10, 42, 40, first.cursors, 2, vec![row("a", 30), row("b", 20), row("b", 20), row("c", 70)]);
        assert!(!last.more && !last.gap);
        assert_eq!(last.keep, [0, 2]);
        assert!(recap_window(10, 42, 40, Vec::new(), 0, vec![row("a", 1)]).gap);
    }
    #[test]
    fn the_recorded_week() {
        let cases = Json::read(include_str!("../../vectors/recaps_history_v1.json")).unwrap();
        for case in cases.list().unwrap() {
            let [items, result] = case.list().unwrap() else { panic!() };
            let rows = items
                .list()
                .unwrap()
                .iter()
                .map(|item| {
                    let [id, thread, at, state, event, blocked] = item.list().unwrap() else { panic!() };
                    RecapHistoryRow {
                        id: s(id).into(),
                        at: at.int().unwrap(),
                        state: s(state).into(),
                        event: yes(event),
                        blocked: yes(blocked),
                        thread: thread.str().map(str::to_owned),
                        deleted: s(id) == "d7",
                    }
                })
                .collect();
            let got = recap_history("linked", 20, 60, rows);
            let result = result.list().unwrap();
            assert_eq!(got.len(), result.len());
            for (group, expected) in got.iter().zip(result) {
                let [name, indices] = expected.list().unwrap() else { panic!() };
                assert_eq!(group.root.as_deref(), name.str());
                assert_eq!(group.rows, indices.list().unwrap().iter().map(|i| n(i) as u32).collect::<Vec<_>>());
            }
        }
    }
    #[test]
    fn answers_and_coverage() {
        let cases = Json::read(include_str!("../../vectors/recaps_models_v1.json")).unwrap();
        for example in cases.get("coverage").unwrap().list().unwrap() {
            let [bits, result] = example.list().unwrap() else { panic!() };
            let parts = [(0, 2), (3, 3), (3, 3), (4, 7)]
                .into_iter()
                .enumerate()
                .map(|(i, (first, last))| RecapCoverage { first, last, ready: n(bits) & (1 << i) != 0 })
                .collect();
            assert_eq!(recap_coverage(8, parts) as usize, n(result));
        }
        for example in cases.get("answers").unwrap().list().unwrap() {
            let [items, result] = example.list().unwrap() else { panic!() };
            let input = items.list().unwrap().iter().map(s).collect();
            assert_eq!(recap_reply_choices(input), result.list().unwrap_or_default().iter().map(s).collect::<Vec<_>>());
        }
    }
    #[test]
    fn weekly_reads_and_late_answers_follow_the_owning_scan() {
        let old = Json::read(include_str!("../../vectors/recaps_week_races_v1.json")).unwrap();
        for mask in 0..16 {
            let flag = |i: usize| mask & (1usize << i) != 0;
            let reads = recap_week_reads(flag(0), flag(1));
            let probes = [reads.desktop, reads.cache_if_missing && !flag(2)];
            let check = recap_week_check(flag(0), flag(1), flag(2), flag(3));
            let changes = [check.active, check.publish, check.finish];
            for (key, expected) in [("reads", probes.as_slice()), ("changes", changes.as_slice())] {
                let row = &old.get(key).unwrap().list().unwrap()[mask];
                assert_eq!(row.list().unwrap().iter().map(yes).collect::<Vec<_>>(), expected, "{key} {mask}");
            }
        }
    }

    #[test]
    fn weekly_answer_sources_match_the_dashboard() {
        let examples = Json::read(include_str!("../../vectors/recaps_week_answers_v1.json")).unwrap();
        for example in examples.get("choose").unwrap().list().unwrap() {
            let [bits, answer, desktop, hit, ask] = example.list().unwrap() else { panic!() };
            let flag = |i: usize| n(bits) & (1 << i) != 0;
            let source = recap_week_answer(flag(0), flag(1), flag(2), flag(3), flag(4), flag(5));
            let shown = match source {
                WeekAnswer::Prior => Some("arrived"),
                WeekAnswer::Desktop => Some("remote"),
                WeekAnswer::Cached => Some("cached"),
                _ => None,
            };
            assert_eq!(shown, answer.str());
            assert_eq!(matches!(source, WeekAnswer::Prior | WeekAnswer::Desktop), yes(desktop));
            assert_eq!(source == WeekAnswer::Cached, yes(hit));
            assert_eq!(source == WeekAnswer::Generate, yes(ask));
        }
        for example in examples.get("events").unwrap().list().unwrap() {
            let [old, desktop, new, answer, from_desktop, invalidate, update] = example.list().unwrap() else { panic!() };
            let plan = recap_week_changes(vec![WeekChange { desktop: yes(desktop), received: new.str().is_some(), different: old != new }]);
            let changed = plan.positions == [0];
            assert_eq!(changed, yes(invalidate));
            assert_eq!(plan.redraw, yes(update));
            assert_eq!(if changed { new } else { old }, answer);
            assert_eq!(if changed { new.str().is_some() } else { yes(desktop) }, yes(from_desktop));
        }
    }

    #[test]
    fn page_boundaries() {
        let row = |id, at, unread| RecapPhoneChat { id, at, pinned: false, visible: true, unread };
        let page = recap_phone_page(RecapPhoneInput {
            weekly: false,
            from: 3,
            lot: 0,
            offset: 0,
            next: Some(40),
            floor: None,
            seen: vec![7],
            wanted: 39,
            rows: vec![row(7, 5, false), row(8, 2, true), row(9, 6, false)],
        });
        assert_eq!(page.read, [1]);
        assert_eq!(page.saved, [1, 2]);
        assert_eq!(page.next, None);
        let page = recap_phone_page(RecapPhoneInput {
            weekly: true,
            from: 3,
            lot: 7,
            offset: 12,
            next: Some(12),
            floor: None,
            seen: Vec::new(),
            wanted: 0,
            rows: vec![row(8, 2, true), row(4, 3, false)],
        });
        assert_eq!(page.read, [1]);
        assert!(page.gap);
        assert_eq!(recap_more(160, 0, 160, Some(3), 3).next, Some(320));
        assert!(recap_more(320, 160, 160, Some(3), 3).gap);
    }
}
