//! A chat timeline has newest-first input. Indices always refer to that same
//! snapshot. A quiet event contributes to activity but never wins a speaker tie.
use crate::time::{DAY, MINUTE};
use crate::{calls, wire};
use std::collections::HashMap;

wire! {
    pub struct RailFoldRange {pub oldest:u32,pub newest:u32,pub held:Option<Vec<u32>>}
    pub struct RailFoldRow {pub oldest:u32,pub spoken:Vec<u32>,pub retained:bool,pub saved:bool}
    pub struct RailFetch {pub tries:u32,pub wait:Option<u32>,pub stop:bool}
    pub struct RailEntry<'a>{pub at:i64,pub who:&'a str,pub quiet:bool}
    pub struct RailSample {pub author:u32,pub rate:f64,pub quiet:bool}
    pub struct DaySample {pub count:u32,pub buckets:Vec<u32>,pub finished:bool,pub show:bool}
    pub struct SpaceActivity {
        pub live:bool,pub loading:bool,pub message:Option<i64>,pub last:Option<i64>,
        pub unread:u32,pub mentions:u32,pub now:i64,
    }
    pub struct ChatSpaceActivityLine {pub at:i64,pub timed:bool,pub unread:u32,pub mentioned:bool}
}
fn ticks(marks: &[RailEntry], rows: usize) -> Vec<RailSample> {
    let n = marks.len();
    let rows = rows.min(n);
    if rows == 0 {
        return vec![];
    }
    let mut lo = 0;
    let mut hi = 0;
    let near = 5 * MINUTE;
    let rate: Vec<f64> = marks
        .iter()
        .enumerate()
        .map(|(i, m)| {
            while marks[lo].at.saturating_sub(m.at) > near {
                lo += 1;
            }
            hi = hi.max(i);
            while hi + 1 < n && m.at.saturating_sub(marks[hi + 1].at) <= near {
                hi += 1;
            }
            (hi.saturating_sub(lo) as f64 / 8.0).min(1.0)
        })
        .collect();
    if rows == n {
        return marks.iter().enumerate().map(|(i, m)| RailSample { author: i as u32, rate: rate[i], quiet: m.quiet }).collect();
    }
    let mut by = HashMap::new();
    let mut samples = Vec::with_capacity(rows);
    for r in 0..rows {
        let start = r * n / rows;
        let end = (r + 1) * n / rows;
        let group = &marks[start..end];
        by.clear();
        for m in group.iter().filter(|m| !m.quiet) {
            *by.entry(m.who).or_insert(0usize) += 1;
        }
        let best = by.values().copied().max().unwrap_or(0);
        let winner = group.iter().find(|m| !m.quiet && by[m.who] == best);
        // In a tie the earliest non-quiet speaker wins. Use their first
        // mark (even a quiet one) for the supplied avatar and ownership.
        let author = winner.and_then(|who| group.iter().position(|m| m.who == who.who)).unwrap_or(0);
        samples.push(RailSample {
            author: (start + author) as u32,
            rate: rate[start..end].iter().sum::<f64>() / group.len() as f64,
            quiet: best == 0,
        });
    }
    samples
}

calls! {
    now {
        pub fn rail_folds(ids:Vec<u32>,quiet:Vec<bool>,ranges:Vec<RailFoldRange>,bookmarks:Vec<u32>)->Vec<RailFoldRow>{
            let saved:std::collections::HashSet<_>=bookmarks.into_iter().collect();
            ranges.into_iter().map(|r|{
                let spoken:Vec<_>=(r.newest..=r.oldest).rev().take(ids.len()).filter(|&i|(i as usize)<ids.len()&&quiet.get(i as usize)==Some(&false)).collect();
                let retained=r.held.is_some_and(|held|held.iter().copied().eq(spoken.iter().map(|&i|ids[i as usize])));
                RailFoldRow{oldest:r.oldest,spoken,retained,saved:ids.get(r.oldest as usize).is_some_and(|id|saved.contains(id))}
            }).collect()
        }
        pub fn rail_bookmark(available:bool,chat:&str,message:&str)->bool{
            available&&!chat.is_empty()&&!message.is_empty()
        }
        pub fn rail_fetch(stuck:u32,edge:bool)->RailFetch{
            let tries=if edge{stuck.saturating_add(1)}else{0};
            RailFetch{tries,wait:(edge&&tries<=10).then_some(100),stop:tries>10}
        }
        pub fn rail_history_delay(loading:bool,available:bool)->Option<u32>{
            (!loading&&available).then_some(350)
        }
        pub fn rail_samples(marks:Vec<RailEntry>,rows:i64)->Vec<RailSample>{
            ticks(&marks,rows.max(0) as usize)
        }
        pub fn rail_density(positions:Vec<f64>,quiet:Vec<bool>,count:u32)->Vec<u32>{
            if count==0||count>1_000_000{return vec![]}
            let mut by=vec![0;count as usize];
            for (p,silent) in positions.into_iter().zip(quiet){
                if !silent{by[(p.clamp(0.0,1.0)*f64::from(count-1)).round() as usize]+=1;}
            }
            by
        }
        pub fn rail_scale(first:i64,last:i64)->String{
            let days=first.saturating_sub(last);
            if days>45*DAY{"month"}else if days>2*DAY{"day"}else{"time"}.into()
        }
        /// The phone supplies local midnight boundaries, including DST days.
        /// Read in small batches so finding one day's end never needs the whole chat.
        pub fn rail_day(start:i64,end:i64,times:Vec<i64>,quiet:Vec<bool>,prior:Option<DaySample>)->DaySample{
            let mut view=prior.filter(|p|p.buckets.len()==96).unwrap_or_else(||DaySample{count:0,buckets:vec![0;96],finished:false,show:false});
            for (at,silent) in times.into_iter().zip(quiet){
                if !(start..end).contains(&at){view.finished=true;break;}
                if !silent{
                    let q=(at.saturating_sub(start)/(15*MINUTE)).min(95) as usize;
                    view.buckets[q]=view.buckets[q].saturating_add(1);
                    view.count=view.count.saturating_add(1);
                }
            }
            view.show=view.count>=5;
            view
        }
        pub fn rail_unread(known:bool,seen:bool,matches:Vec<bool>)->u32{
            if !known{return 0;}
            let count=if seen{matches.iter().position(|v|*v).unwrap_or(0)}else{matches.len()};
            count.min(100) as u32
        }
        pub fn list_space_activity(view:SpaceActivity)->ChatSpaceActivityLine{
            let said=view.message.filter(|_|!view.loading);
            ChatSpaceActivityLine{
                at:if view.live{view.now}else{said.unwrap_or_default().max(view.last.unwrap_or_default())},
                timed:said.is_some()||view.last.is_some(),
                unread:if view.loading{0}else{view.unread},
                mentioned:!view.loading&&view.mentions>0,
            }
        }
        pub fn list_call_size(members:Option<u32>,others:u32)->u32{
            members.map_or(others,|n|n.saturating_add(1))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    #[test]
    fn samples_match_the_old_chat_rail() {
        let old: Value = serde_json::from_str(include_str!("../../vectors/chat_rail_dart.json")).unwrap();
        let input = old["input"].as_array().unwrap();
        let marks: Vec<_> =
            input.iter().map(|v| RailEntry { at: v[0].as_i64().unwrap(), who: v[1].as_str().unwrap(), quiet: v[2].as_bool().unwrap() }).collect();
        for v in old["lines"].as_array().unwrap() {
            let line = ticks(&marks, v[0].as_u64().unwrap() as usize);
            let expected = v[1].as_array().unwrap();
            assert_eq!(expected.len(), line.len());
            for (r, t) in expected.iter().zip(line) {
                assert_eq!(r[0], input[t.author as usize][1]);
                assert_eq!(r[1], input[t.author as usize][3]);
                assert_eq!(r[2], t.quiet);
                assert!((r[3].as_f64().unwrap() - t.rate).abs() < 1e-12);
            }
        }
    }
    #[test]
    fn paging_respects_midnights_and_vanished_cursors() {
        let end = DAY + 60 * MINUTE;
        let a = rail_day(0, end, vec![1, 2, 3], vec![false, false, true], None);
        let b = rail_day(0, end, vec![4, 5, DAY + 1, end, 6], vec![false; 5], Some(a));
        assert!(b.show && b.finished);
        assert_eq!(b.count, 5);
        assert_eq!(b.buckets[95], 1);
        assert_eq!(rail_unread(true, true, vec![false; 150]), 0);
        assert_eq!(rail_fetch(9, true).wait, Some(100));
        assert!(rail_fetch(10, true).stop);
        assert_eq!(rail_fetch(8, false).tries, 0);
        let fold = rail_folds(vec![2, 3, 4], vec![false, true, false], vec![RailFoldRange { oldest: 2, newest: 0, held: Some(vec![4, 2]) }], vec![4]);
        assert!(fold[0].retained);
        assert_eq!(fold[0].spoken, [2, 0]);
        assert_eq!(rail_unread(true, false, vec![false; 150]), 100);
        assert_eq!(rail_unread(true, true, vec![false, true, false]), 1);
    }
}
