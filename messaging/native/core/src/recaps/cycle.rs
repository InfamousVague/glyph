//! Changes that require another pass over the dashboard or invalidate a
//! model callback. The host compares opaque provider objects and UI handles.
use super::day::{RecapClock, recap_clock};
use crate::{calls, names, wire};
use std::collections::{BTreeMap, HashSet};
names! {
    pub enum RecapModelChange {Model, Summary, Retry}
    pub enum RecapDue {Wait, Read, Count}
    pub enum RecapScanEvent { Start, Disabled, Checked, Collected, Offline, Stop, Invalidate, Finish }
    pub enum RecapRefresh { Keep, Compare, Work, Show }
    pub enum RecapRun { Stop, Probe, Work }
}
wire! {
    pub struct RecapReset {
        pub replies:bool,pub summaries:bool,pub refresh:Option<Vec<u32>>,
    }
    pub struct RecapWake {pub clock:RecapClock,pub task:RecapDue}
    pub struct RecapVersion<'a> {
        pub summary:&'a str,pub reply:&'a str,pub unread:i64,pub count:i64,
        pub mentioned:bool,pub mention:Option<&'a str>,pub title:&'a str,pub events:i64,
    }
    pub struct RecapSnapshot {pub signature:String,pub forget:Vec<String>,pub withdraw:Vec<String>}

    pub struct RecapScanState {
        pub running:bool,pub collecting:bool,pub stopped:bool,pub unavailable:bool,pub checked:u32,
    }
    pub struct RecapTargets {
        pub key:String,pub circle:Option<String>,pub room:Option<String>,pub seed:Option<String>,
        pub chat:Option<String>,pub provider:Option<String>,pub network:Option<String>,
        pub text:bool,pub last:Option<i64>,pub count:u32,
    }
    pub struct RecapCardIds {pub source:String,pub network:String,pub reply:String,pub version:String}
    pub struct RecapWeekJob {pub chat:u32,pub batch:u32,pub ask:bool}

    pub struct RecapObserver {
        pub cache_only:bool,pub busy:bool,pub gone:bool,pub chosen:bool,pub model:Option<bool>,pub ready:bool,
    }
    pub struct RecapOrigin {
        pub at:i64,pub mine:bool,pub sender:String,pub name:String,pub mentions:Vec<String>,
    }
    pub struct RecapHandle {pub id:String,pub name:Option<String>}
    pub struct RecapDependencies {
        pub names:Vec<RecapHandle>,pub changes:Vec<RecapHandle>,pub until:Option<i64>,pub retain:u32,
    }
    pub struct RecapPrior {pub names:Vec<RecapHandle>}
}

fn due(ready: bool, texts: bool) -> RecapDue {
    if !ready {
        RecapDue::Wait
    } else if texts {
        RecapDue::Read
    } else {
        RecapDue::Count
    }
}

calls! {
    now {
        pub fn recap_wake(previous:Option<RecapClock>,changed:Vec<String>,now:i64,texts:bool)->RecapWake{
            let clock=recap_clock(previous,changed,now);
            RecapWake{task:due(!clock.due.is_empty(),texts),clock}
        }
        /// Card content and reply context have separate versions. A change
        /// to one must not throw away the still-valid answer to the other.
        pub fn recap_snapshot(scope:Option<&str>,rows:Vec<RecapVersion>,summaries:Vec<String>,replies:Vec<String>)->RecapSnapshot{
            let mut parts:Vec<_>=scope.map(str::to_owned).into_iter().collect();
            let mut sentences=HashSet::new();
            let mut contexts=HashSet::new();
            for r in rows{
                sentences.insert(r.summary);
                contexts.insert(r.reply);
                parts.push(format!("{}|{}|{}|{}|{}|{}|{}|{}",r.summary,r.reply,r.unread,r.count,
                    r.mentioned,r.mention.unwrap_or("null"),r.title,r.events));
            }
            RecapSnapshot{
                signature:parts.join("\n"),
                forget:summaries.into_iter().filter(|key|!sentences.contains(key.as_str())).collect(),
                withdraw:replies.into_iter().filter(|key|!contexts.contains(key.as_str())).collect(),
            }
        }

        /// A finished scan stays visible until invalidated. Neither an
        /// overlapping start nor a stop after completion changes that view.
        pub fn recap_scan(previous:RecapScanState,event:RecapScanEvent)->Option<RecapScanState>{
            use RecapScanEvent::*;
            let mut state=previous;
            match event {
                Start | Disabled => {
                    if state.running {return None}
                    state.checked=0;
                    state.stopped=false;
                    state.unavailable=event==Disabled;
                    if event==Start {state.running=true;state.collecting=true;}
                }
                Checked=>state.checked=state.checked.saturating_add(1),
                Collected=>state.collecting=false,
                Offline=>state.unavailable=true,
                Stop if !state.running=>return None,
                Invalidate | Stop | Finish => {
                    state.running=false;
                    state.collecting=false;
                    if event!=Finish {state.stopped=true;}
                }
            }
            Some(state)
        }

        /// Only a public room id belongs in a source preference. The seed
        /// identifies the private reply target and never enters that id.
        pub fn recap_card_ids(input:RecapTargets)->RecapCardIds{
            let source=if let Some(circle)=input.circle{format!("circle:{circle}")}
                else if let Some(room)=input.room{format!("space:{room}")}
                else if let (Some(provider),Some(chat))=(input.provider,input.chat){format!("inbox:{provider}:{chat}")}
                else{input.key.clone()};
            let network=input.network.unwrap_or_else(||if input.text{"text".into()}else{"uplink".into()});
            let reply=input.seed.map_or(input.key,|seed|format!("space:{seed}"));
            let at=input.last.map_or_else(||"null".into(),|v|v.to_string());
            let version=format!("{reply}@{at}@{}",input.count);
            RecapCardIds{source,network,reply,version}
        }
        pub fn recap_summary_version(key:&str,last:i64,digest:&str)->String{
            format!("{key}@{last}@{digest}")
        }
        /// Short batches also count as attempted, even when no provider is called.
        pub fn recap_week_jobs(chats:Vec<Vec<bool>>)->Vec<RecapWeekJob>{
            chats.into_iter().enumerate().flat_map(|(chat,items)|items.into_iter().enumerate().map(move |(batch,ask)|
                RecapWeekJob{chat:chat as u32,batch:batch as u32,ask})).collect()
        }
        pub fn recap_refresh(force:bool, same:bool, sources:bool, reread:bool, matches:Option<bool>)->RecapRefresh {
            if force || !same || !sources {RecapRefresh::Show}
            else if !reread {RecapRefresh::Keep}
            else if matches.is_none() {RecapRefresh::Compare}
            else if matches==Some(true) {RecapRefresh::Work}
            else {RecapRefresh::Show}
        }
        /// Changing the reply model keeps the current summaries, and changing
        /// the summary model keeps replies. Only a deliberate retry replaces
        /// the set of transcripts that must bypass cache.
        pub fn recap_reset(event:RecapModelChange,gone:bool,chosen:bool,worth:Vec<bool>)->Option<RecapReset>{
            use RecapModelChange::*;
            if event==Retry && (gone || !chosen) {return None}
            let refresh=(event==Retry).then(||worth.into_iter().enumerate()
                .filter_map(|(i,ask)|ask.then_some(i as u32)).collect());
            Some(RecapReset{replies:event==Model,summaries:event!=Model,refresh})
        }
        pub fn recap_run(state:RecapObserver)->RecapRun {
            if state.cache_only || state.busy || state.gone || !state.chosen || state.model==Some(false) && !state.ready {
                RecapRun::Stop
            } else if state.model.is_none() {RecapRun::Probe} else {RecapRun::Work}
        }
        pub fn recap_wants_summary(gone:bool, current:bool, chosen:bool, present:bool, desktop:bool)->bool {
            !gone && current && chosen && present && !desktop
        }
        pub fn recap_wants_reply(gone:bool, current:bool, focused:bool)->bool {
            !gone && current && focused
        }
        /// A mention adds a dependency even if nobody here has supplied the
        /// current name. The final author spelling wins in encounter order.
        pub fn recap_dependencies(rows:Vec<RecapOrigin>,from:i64,previous:Vec<RecapHandle>,stable:bool)->RecapDependencies {
            let old:BTreeMap<_,_>=previous.into_iter().map(|p|(p.id,p.name)).collect();
            let retain=if stable {rows.len()} else {rows.len().min(1)} as u32;
            let mut people=BTreeMap::new();
            let mut until=None;
            for row in rows {
                if row.at>=from {until=Some(until.map_or(row.at,|v:i64|v.min(row.at)))}
                for id in row.mentions {people.entry(id).or_insert(None);}
                if !row.mine && !row.sender.is_empty() {people.insert(row.sender,Some(row.name));}
            }
            let names:Vec<_>=people.into_iter().map(|(id,name)|RecapHandle{id,name}).collect();
            let changes=names.iter().filter(|p|p.name.is_some() && old.get(&p.id)!=Some(&p.name)).cloned().collect();
            RecapDependencies{names,changes,until,retain}
        }
        pub fn recap_dependents(changes:Vec<RecapHandle>,chats:Vec<RecapPrior>)->Vec<u32> {
            let by_id:BTreeMap<_,_>=changes.into_iter().map(|p|(p.id,p.name)).collect();
            chats.into_iter().enumerate().filter_map(|(i,chat)|chat.names.iter().any(|p|
                by_id.get(&p.id).is_some_and(|other|other!=&p.name)).then_some(i as u32)).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replay_model_changes_and_retry() {
        let mut rows = include_str!("../../vectors/recap_reset_v1.txt").lines();
        for &event in RecapModelChange::ALL {
            for mask in 0..16usize {
                let bit = |n: usize| mask & (1usize << n) != 0;
                let row = rows.next().unwrap();
                let Some(p) = recap_reset(event, bit(0), bit(1), vec![bit(2), bit(3)]) else {
                    assert_eq!(row, "ignore");
                    continue;
                };
                let retry = p.refresh.is_some();
                let pending = p.refresh.map_or_else(|| vec!["a", "b"], |v| v.into_iter().map(|i| ["c", "d"][i as usize]).collect());
                assert_eq!(row, format!("{retry}|{}|{}|{}", p.replies, p.summaries, pending.join(",")));
            }
        }
        assert!(rows.next().is_none());
    }
    #[test]
    fn card_versions_retire_only_the_matching_cache_entries() {
        use crate::json::Json;
        let lines = include_str!("../../vectors/recount_v2.txt");
        assert_eq!(lines.lines().count(), 32);
        for (mask, line) in lines.lines().enumerate() {
            let bit = |n: usize| mask & (1usize << n) != 0;
            let result = Json::read(line).unwrap();
            let row = result.list().unwrap();
            let versions = [("s1", "r1", "card | 1"), ("s2", "r2", "card | 2"), ("s3", "r3", "card | 3")];
            let cards = versions
                .into_iter()
                .enumerate()
                .filter(|(n, _)| bit(n + 1))
                .map(|(n, (summary, reply, title))| {
                    let i = n as i64 + 1;
                    RecapVersion {
                        summary,
                        reply,
                        title,
                        unread: i,
                        count: 2 * i,
                        mentioned: i == 1,
                        mention: (i == 1).then_some("a\nb"),
                        events: i * 10,
                    }
                })
                .collect();
            let plan = recap_snapshot(
                bit(0).then_some("Club"),
                cards,
                vec!["s1".into(), "s3".into(), "s4".into()],
                vec!["r2".into(), "r1".into(), "r3".into()],
            );
            assert_eq!(row[0].str(), Some(plan.signature.as_str()));
            assert_eq!(row[1], Json::from(plan.forget));
            assert_eq!(row[2], Json::from(plan.withdraw));
            assert_eq!(RecapDue::named(row[6].str().unwrap()), Some(due(bit(3), bit(4))));
        }
    }
    #[test]
    fn explicit_week_scan_transitions() {
        let rows = include_str!("../../vectors/recap_scan_v1.txt");
        assert_eq!(rows.lines().count(), 128);
        for line in rows.lines() {
            let row: Vec<_> = line.split_whitespace().collect();
            let mask: u8 = row[0].parse().unwrap();
            let before =
                RecapScanState { running: mask & 1 != 0, collecting: mask & 2 != 0, stopped: mask & 4 != 0, unavailable: mask & 8 != 0, checked: 7 };
            let next = recap_scan(before.clone(), RecapScanEvent::named(row[1]).unwrap());
            assert_eq!(next.is_some(), row[2] == "true", "{line}");
            let state = next.unwrap_or(before);
            assert_eq!([state.running, state.collecting, state.stopped, state.unavailable], [3, 4, 5, 6].map(|i: usize| row[i] == "true"), "{line}");
            assert_eq!(state.checked, row[7].parse::<u32>().unwrap(), "{line}");
        }
    }
    fn origin(at: i64, id: &str, name: &str, mine: bool, mentions: &[&str]) -> RecapOrigin {
        RecapOrigin { at, mine, sender: id.into(), name: name.into(), mentions: mentions.iter().map(|s| s.to_string()).collect() }
    }
    fn prior(id: &str, name: Option<&str>) -> RecapPrior {
        RecapPrior { names: vec![RecapHandle { id: id.into(), name: name.map(str::to_string) }] }
    }
    #[test]
    fn dependency_recordings() {
        for (n, row) in include_str!("../../vectors/recap_names_v1.txt").lines().enumerate() {
            let mut rows = vec![origin(3, "a", "Ann", false, &["z"])];
            if n & 1 != 0 {
                rows.push(origin(3, "a", "Ana", false, &["b"]))
            }
            rows.push(origin(3, "b", "Bob", n & 2 != 0, &["a"]));
            rows.push(origin(3, "", "Me", false, &["c"]));
            if n & 4 != 0 {
                rows.push(origin(3, "c", "", false, &[]))
            }
            let plan = recap_dependencies(rows, 3, prior("a", Some("Ann")).names, false);
            let chats = vec![
                prior("a", (n & 8 == 0).then_some("Ann")),
                prior("b", (n & 16 == 0).then_some("Bob")),
                prior("c", None),
                prior("z", Some("Zed")),
            ];
            let indices = recap_dependents(plan.changes, chats).into_iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
            let names = plan.names.iter().map(|p| format!("{}={}", p.id, p.name.as_deref().unwrap_or("null"))).collect::<Vec<_>>().join(",");
            assert_eq!(format!("{indices}|{names}"), row);
            assert_eq!(plan.retain, 1);
        }
    }
    #[test]
    fn count_and_work_recordings() {
        let mut lines = include_str!("../../vectors/recap_cycle_v1.txt").lines();
        for n in 0..64 {
            let got = recap_refresh(n & 1 != 0, n & 2 != 0, n & 4 != 0, n & 8 != 0, Some(n & 16 != 0));
            assert_eq!(format!("{got:?}"), lines.next().unwrap());
        }
        for model in [None, Some(false), Some(true)] {
            for n in 0..32 {
                let got = recap_run(RecapObserver {
                    cache_only: n & 1 != 0,
                    busy: n & 2 != 0,
                    gone: n & 4 != 0,
                    chosen: n & 8 != 0,
                    ready: n & 16 != 0,
                    model,
                });
                assert_eq!(format!("{got:?}"), lines.next().unwrap());
            }
        }
        for n in 0..64 {
            let summary = recap_wants_summary(n & 1 != 0, n & 2 == 0, n & 4 != 0, n & 8 != 0, n & 16 != 0);
            let reply = recap_wants_reply(n & 1 != 0, n & 2 == 0, n & 32 != 0);
            assert_eq!(format!("{summary} {reply}"), lines.next().unwrap());
        }
        for n in 0..16 {
            let rows = [2, 3, 7, 5].into_iter().enumerate().filter(|(i, _)| n & (1 << i) != 0).map(|(_, at)| origin(at, "", "", true, &[])).collect();
            let got = recap_dependencies(rows, 3, vec![], true);
            assert_eq!(got.until.map_or_else(|| "-".into(), |d| d.to_string()), lines.next().unwrap());
        }
        assert!(lines.next().is_none());
    }

    #[test]
    fn public_ids_and_private_replies() {
        let mut lines = include_str!("../../vectors/recap_cards_v1.txt").lines();
        for kind in ["text", "space", "chat", "other"] {
            for community in [false, true] {
                for network in [None, Some("account")] {
                    for last in [None, Some(5)] {
                        let key = format!("{kind}:42");
                        let id = recap_card_ids(RecapTargets {
                            key: key.clone(),
                            circle: community.then(|| "public".into()),
                            room: (kind == "space").then(|| "room".into()),
                            seed: (kind == "space").then(|| "private".into()),
                            chat: (kind == "chat").then(|| "id".into()),
                            provider: (kind == "chat").then(|| "n".into()),
                            network: network.map(String::from),
                            text: kind == "text",
                            last,
                            count: if last.is_some() { 3 } else { 0 },
                        });
                        let summary = recap_summary_version(&key, 178, "digest");
                        assert_eq!(format!("{}|{}|{}|{}|{summary}", id.source, id.network, id.reply, id.version), lines.next().unwrap());
                        assert!(!id.source.contains("private"));
                    }
                }
            }
        }
        for n in 0..16 {
            let jobs = recap_week_jobs(vec![vec![n & 1 != 0, false], vec![], vec![n & 4 != 0], vec![false]]);
            let got = jobs.into_iter().map(|j| format!("{}/{}/{}", j.chat, j.batch, j.ask)).collect::<Vec<_>>().join(",");
            assert_eq!(got, lines.next().unwrap());
        }
        assert!(lines.next().is_none());
    }
}
