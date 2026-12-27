//! Choose rooms before the host reads membership. Indices always refer to this
//! snapshot. A reminder can point back to a room but never supply a cached body.
use crate::{calls, wire};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

wire! {
    pub struct LiveWorkspace {
        pub key: String,
        pub voice: bool,
        pub muted: bool,
        pub synced: bool,
    }
    pub struct LiveRoom {
        pub key: String,
        pub voice: bool,
        pub archived: bool,
        pub blend: bool,
        pub outside: bool,
        pub hidden: bool,
        pub shown: bool,
    }
    pub struct LiveScope {
        pub standalone: bool,
        pub circles: Vec<u32>,
    }
    pub struct LiveParticipant {
        pub id: String,
        pub blocked: bool,
        pub screen: bool,
    }
    pub struct LiveAudience {
        pub visible: Vec<u32>,
        pub stream: bool,
        pub own: Vec<u32>,
    }
    pub struct LiveTarget {
        pub key: String,
        pub spaces: Vec<LiveRoom>,
    }
    pub struct LiveReminder {
        pub chat: String,
        pub key: String,
    }
    pub struct LiveDestination {
        pub reminder: u32,
        pub card: u32,
        pub space: Option<u32>,
    }
    pub struct TideRow {
        pub label: u32,
        pub values: Vec<u32>,
    }
    pub struct TideSlice {
        pub count: u32,
        pub messages: Vec<u32>,
    }
    pub struct TidePage {
        pub peak: u32,
        pub high: u32,
        pub rows: Vec<TideRow>,
        pub slices: Vec<TideSlice>,
    }
}

impl LiveRoom {
    pub(super) fn allowed(&self) -> bool {
        !(self.archived || self.hidden || self.blend && self.outside)
    }
}

fn workspaces(rows: &[LiveWorkspace], circle: Option<bool>, key: Option<&str>) -> Vec<u32> {
    if circle == Some(true) {
        return vec![];
    }
    rows.iter().enumerate().filter_map(|(i, w)| (w.voice && !w.muted && w.synced && key.is_none_or(|k| k == w.key)).then_some(i as u32)).collect()
}

fn venues(rooms: &[LiveRoom], sources: &[&str]) -> Vec<u32> {
    let mut seen = HashSet::new();
    rooms
        .iter()
        .enumerate()
        .filter_map(|(i, r)| {
            (r.voice && r.allowed() && r.shown && seen.insert(&r.key) && (sources.is_empty() || sources.contains(&r.key.as_str())))
                .then_some(i as u32)
        })
        .collect()
}

/// Group by first appearance, then rank sources by their total over all 24 buckets.
/// The graph and the six drill-down lists use the same four-source page.
fn tides(buckets: &[Vec<String>]) -> Vec<TidePage> {
    let mut groups = Vec::<TideRow>::new();
    let mut by_key = HashMap::<&str, usize>::new();
    let mut flat = Vec::new();
    let mut high = 0;
    for (bucket, keys) in buckets.iter().take(24).enumerate() {
        for key in keys {
            let g = *by_key.entry(key).or_insert_with(|| {
                groups.push(TideRow { label: 0, values: vec![0; 24] });
                groups.len() - 1
            });
            let row = &mut groups[g];
            row.label = flat.len() as u32;
            row.values[bucket] += 1;
            high = high.max(row.values[bucket]);
            flat.push((g, bucket / 4));
        }
    }
    let mut order: Vec<_> = (0..groups.len()).collect();
    order.sort_by_key(|&k| Reverse(groups[k].values.iter().sum::<u32>()));
    let mut pages = Vec::new();
    let mut positions = vec![0; groups.len()];
    for (p, keys) in order.chunks(4).enumerate() {
        let rows = keys
            .iter()
            .map(|&k| {
                positions[k] = p;
                groups[k].clone()
            })
            .collect();
        let slices = (0..6).map(|_| TideSlice { count: 0, messages: vec![] }).collect();
        pages.push(TidePage { peak: 0, high, rows, slices });
    }
    let mut seen = HashSet::new();
    for (i, &(g, b)) in flat.iter().enumerate().rev() {
        let slice = &mut pages[positions[g]].slices[b];
        if seen.insert((g, b)) {
            slice.count += 1;
        }
        slice.messages.push(i as u32);
    }
    for page in &mut pages {
        let mut best = 0;
        for (i, slice) in page.slices.iter().enumerate() {
            if slice.count > best {
                best = slice.count;
                page.peak = i as u32;
            }
        }
    }
    pages
}

calls! {
    now {
        pub fn live_workspaces(rows:Vec<LiveWorkspace>,circle:Option<bool>,key:Option<&str>)->Vec<u32>{workspaces(&rows,circle,key)}
        pub fn live_scope(circle:Option<bool>,matches:Vec<bool>)->LiveScope{
            let circles=matches.into_iter().enumerate().filter_map(|(i,selected)|{
                (circle.is_none() || (circle==Some(true) && selected)).then_some(i as u32)
            }).collect();
            LiveScope{standalone:circle.is_none(),circles}
        }
        pub fn live_rooms(rooms:Vec<LiveRoom>,sources:Vec<&str>)->Vec<u32>{venues(&rooms,&sources)}
        pub fn live_linked_channel(network:&str,server:&str,channel:&str,connect:bool,shown:bool,sources:Vec<&str>)->Option<String>{
            let key=format!("inbox:{network}:{server}:{channel}");
            (connect && shown && (sources.is_empty() || sources.contains(&key.as_str()))).then_some(key)
        }
        pub fn live_audience(people:Vec<LiveParticipant>,me:Option<&str>,include_empty:bool)->Option<LiveAudience>{
            let mut audience=LiveAudience{visible:vec![],own:vec![],stream:false};
            for (i,p) in people.iter().enumerate().filter(|(_,p)|!p.blocked) {
                audience.visible.push(i as u32);
                audience.stream|=p.screen;
                if p.id=="me" || me==Some(p.id.as_str()){audience.own.push(i as u32);}
            }
            (include_empty || !audience.visible.is_empty()).then_some(audience)
        }
        pub fn live_missing(hours:i64,seen:Vec<&str>,keys:Vec<&str>)->Vec<u32>{
            if hours!=0 {return vec![];}
            let seen:HashSet<_>=seen.into_iter().collect();
            keys.into_iter().enumerate().filter_map(|(i,k)|(!seen.contains(k)).then_some(i as u32)).collect()
        }
        pub fn live_destinations(reminders:Vec<LiveReminder>,cards:Vec<LiveTarget>)->Vec<LiveDestination>{
            let mut out=vec![];
            let mut seen=HashSet::new();
            for (card,c) in cards.iter().enumerate(){
                for (reminder,r) in reminders.iter().enumerate(){
                    let space=c.spaces.iter().position(|v|v.key==r.chat);
                    if space.map_or(c.key==r.chat,|i|c.spaces[i].allowed()) && seen.insert(&r.key){
                        out.push(LiveDestination{reminder:reminder as u32,card:card as u32,space:space.map(|i|i as u32)});
                    }
                }
            }
            out
        }
        pub fn live_schedule(times:Vec<i64>)->Vec<u32>{
            let mut order:Vec<_>=(0..times.len() as u32).collect();
            order.sort_by_key(|&i|times[i as usize]);
            order
        }
        pub fn live_handoffs(places:Vec<&str>)->Vec<Vec<u32>>{
            let stops:Vec<_>=places.iter().enumerate().filter_map(|(i,p)|(i==0 || places[i-1]!=*p).then_some(i as u32)).collect();
            (0..stops.len().saturating_sub(1)).step_by(4).map(|i|stops[i..(i+5).min(stops.len())].iter().rev().copied().collect()).collect()
        }
        pub fn live_echoes(keys:Vec<&str>,times:Vec<i64>)->Vec<u32>{
            let mut by_key=HashMap::new();
            let mut order=vec![];
            for (i,k) in keys.into_iter().take(times.len()).enumerate(){
                let pos=*by_key.entry(k).or_insert_with(||{order.push(0);order.len()-1});
                order[pos]=i as u32;
            }
            order.sort_by_key(|&i| times[i as usize]);
            order
        }
        pub fn live_tides(buckets:Vec<Vec<String>>)->Vec<TidePage>{tides(&buckets)}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{json, json::Json};

    fn indices(items: Vec<u32>) -> Json {
        Json::from(items.into_iter().map(i64::from).collect::<Vec<_>>())
    }

    #[test]
    fn rooms_reminders_and_visuals() {
        let samples = Json::read(include_str!("../../vectors/market_live_panels_v1.json")).unwrap();
        for sample in samples.list().unwrap() {
            let r = sample.list().unwrap();
            let bit = |n: i64| r[1].int().unwrap() & n != 0;
            let normal = || LiveRoom { key: "test".into(), voice: true, archived: false, blend: false, outside: false, hidden: false, shown: true };
            let keys = || r[1].list().unwrap().iter().map(|k| k.str().unwrap()).collect::<Vec<_>>();
            let answer = match r[0].str().unwrap() {
                "room" => {
                    let mut rooms = vec![];
                    if bit(64) {
                        rooms.push(normal())
                    }
                    let i = rooms.len() as u32;
                    rooms.push(LiveRoom {
                        voice: bit(1),
                        archived: bit(2),
                        blend: bit(4),
                        outside: bit(8),
                        hidden: bit(16),
                        shown: bit(32),
                        ..normal()
                    });
                    Json::from(live_rooms(rooms, vec![]).contains(&i))
                }
                "workspace" => {
                    let server = LiveWorkspace { key: "here".into(), voice: bit(1), muted: bit(2), synced: bit(4) };
                    Json::from(!live_workspaces(vec![server], None, bit(8).then_some(if bit(16) { "here" } else { "there" })).is_empty())
                }
                "reminder" => {
                    let room = LiveRoom { archived: bit(4), hidden: bit(8), blend: true, outside: bit(16), ..normal() };
                    let dest = LiveTarget { key: if bit(2) { "test" } else { "other" }.into(), spaces: bit(1).then_some(room).into_iter().collect() };
                    let entry = LiveReminder { chat: "test".into(), key: "test#id".into() };
                    Json::from(!live_destinations(vec![entry], vec![dest]).is_empty())
                }
                "people" => {
                    let people =
                        r[2].list().unwrap().iter().map(|b| LiveParticipant { id: "id".into(), blocked: b.bool().unwrap(), screen: true }).collect();
                    live_audience(people, None, r[1].bool().unwrap()).map_or(Json::Null, |p| indices(p.visible))
                }
                "tides" => {
                    let bins: Vec<Vec<_>> =
                        r[1].list().unwrap().iter().map(|b| b.list().unwrap().iter().map(|k| k.str().unwrap().to_string()).collect()).collect();
                    let keys: Vec<_> = bins.iter().flatten().collect();
                    Json::List(
                        tides(&bins)
                            .into_iter()
                            .map(|page| {
                                let rows = page.rows.iter().map(|row| keys[row.label as usize].as_str()).collect::<Vec<_>>();
                                let slices = page.slices.into_iter().map(|s| json!([i64::from(s.count), indices(s.messages)])).collect::<Vec<_>>();
                                json!([i64::from(page.high), i64::from(page.peak), rows, slices])
                            })
                            .collect(),
                    )
                }
                "links" => indices(live_echoes(keys(), (0..keys().len()).map(|i| -(i as i64)).collect())),
                "handoff" => Json::List(live_handoffs(keys()).into_iter().map(indices).collect()),
                t => panic!("{t}"),
            };
            assert_eq!(answer, *r.last().unwrap(), "{sample}");
        }
    }

    #[test]
    fn blocked_presenter_cannot_mark_a_room_as_streaming() {
        let people =
            vec![LiveParticipant { id: "me".into(), blocked: false, screen: false }, LiveParticipant { id: "x".into(), blocked: true, screen: true }];
        let audience = live_audience(people, None, false).unwrap();
        assert_eq!(audience.own, vec![0]);
        assert!(!audience.stream);
        assert_eq!(live_missing(0, vec!["a"], vec!["a", "b"]), vec![1]);
        assert!(live_missing(1, vec![], vec!["a"]).is_empty());
        assert_eq!(live_schedule(vec![8, 3, 9]), vec![1, 0, 2]);
        assert!(live_linked_channel("n", "w", "r", false, true, vec![]).is_none());
        assert!(live_scope(Some(false), vec![true]).circles.is_empty());
    }
}
