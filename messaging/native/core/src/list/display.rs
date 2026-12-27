//! Decisions for the conversation list, its Notes row, the map and followed sources.
//! All returned indices refer to the given snapshot, in the order the viewer sees.
mod notes;
use crate::text::{is_gap, letters, units};
use crate::{calls, wire};
use std::collections::HashSet;

wire! {
    pub struct NoteSlice {
        pub more: bool,
        pub read: i64,
        pub words: String,
        pub end: Option<i64>,
    }
    pub struct FeedState {
        pub whole: bool, pub archive: bool, pub select_all: bool, pub chose_all: bool,
        pub selected: Vec<i64>, pub previous: Vec<i64>, pub items: Vec<FeedItem>,
    }
    pub struct FeedChannel {pub hangout:bool,pub circle:bool}
    pub struct FeedItem {pub id:i64, pub archived:bool}
    pub struct FeedView {pub selected:Vec<i64>, pub chose_all:bool, pub recount:bool, pub shown:Vec<i64>}
    pub struct TopicHitView<'a> {
        pub current:Option<&'a str>, pub version:&'a str,
        pub before:Option<&'a str>, pub held:Option<&'a str>,
    }
    pub struct TopicRefreshView {pub picked:Vec<String>,pub hits:Vec<u32>}
    pub struct ListStartup {
        pub soon: bool,
        pub signing_in: bool,
        pub waiting: bool,
    }
    pub struct ListArchiveSpace {
        pub hangout: bool,
        pub circle: bool,
        pub archived: bool,
    }
    pub struct ListSurface {
        pub archive: bool,
        pub listed: Vec<bool>,
        pub from_phone: i64,
        pub linked: Vec<u32>,
        pub channels: Vec<ListArchiveSpace>,
        pub main: bool,
        pub circles: bool,
        pub network: Option<ListStartup>,
        pub services: Vec<ListStartup>,
        pub has_more: bool,
        pub searching: bool,
        pub selecting: bool,
        pub beside: bool,
        pub likely: bool,
        pub explain: bool,
        pub secure: bool,
        pub partial: bool,
    }
    pub struct ListIndicators {
        pub archived: i64,
        pub texts: bool,
        pub more: bool,
        pub starting: bool,
        pub coming: bool,
        pub notice: bool,
        pub words: bool,
        pub partial: bool,
    }
    pub struct RailAuthor<'a> { pub who: &'a str, pub mine: bool, pub quiet: bool }
    pub struct TopicChoice<'a> {pub id: &'a str, pub version: &'a str, pub at: i64, pub draft: bool}
    pub struct TopicCandidate<'a> {pub version: &'a str, pub change: bool, pub flagged: bool}
    pub struct TopicSelection<'a> {
        pub count: u32,
        pub sources: Vec<TopicChoice<'a>>,
        pub picked: Vec<&'a str>,
        pub earlier: Option<&'a str>,
        pub later: Option<&'a str>,
        pub hits: Vec<TopicCandidate<'a>>,
        pub reviewing: Option<&'a str>,
    }
    pub struct TopicComparison {
        pub earlier: Option<u32>,
        pub later: Option<u32>,
        pub pair: Vec<u32>,
        pub review: Option<u32>,
        pub alternatives: Vec<u32>,
        pub related: Vec<u32>,
        pub compact: bool,
        pub selectable: bool,
    }
    pub struct TopicDraftRoutes {pub changed_first: bool, pub changed_second: bool, pub destinations: Vec<u32>}
}

fn starting(n: &ListStartup) -> bool {
    !n.soon && n.signing_in && n.waiting
}
fn archive(archive: bool, phone: i64, listed: usize, other: i64) -> i64 {
    if archive { 0 } else { phone.max(listed as i64).saturating_add(other) }
}
fn compact(count: u32, confirmed: bool, picked: usize, review: bool) -> bool {
    (count == 2 && (confirmed || picked == 2)) || (count == 1 && review)
}
fn squeezed(input: &str) -> String {
    let mut out = String::new();
    for c in input.chars() {
        if !is_gap(c) {
            out.push(c);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out
}

calls! {
    now {
        /// A missing word limit requests the block boundary rather than accessible text.
        pub fn list_note_slice(note:&str, whole:bool, most:Option<i64>)->NoteSlice {
            notes::preview(note,whole,most)
        }
        pub fn list_indicators(view: ListSurface) -> ListIndicators {
            let total = view.linked.iter().map(|&v| i64::from(v)).sum::<i64>()
                + view.channels.iter().filter(|c| c.hangout && !c.circle && c.archived).count() as i64;
            let archived = archive(view.archive,view.from_phone,view.listed.iter().filter(|&&v| v).count(),total);
            let texts = !view.circles && view.network.is_none();
            let more = texts && view.has_more && !view.archive;
            let quiet = !view.archive && !view.searching && !view.selecting;
            let loading = quiet && view.network.as_ref().map_or_else(|| view.main && view.services.iter().any(starting),starting);
            let home=quiet && view.main;
            ListIndicators { archived,texts,more,starting:loading,coming:more||loading,notice:home && view.likely && !view.beside && view.explain,
                words:home && view.secure,partial:home && view.partial }
        }
        /// A partial refresh can change the archive badge, but cannot deselect
        /// a chat still waiting to arrive. Keep the user's insertion order.
        pub fn list_feed_changed(view:FeedState)->FeedView{
            let mut selected=view.selected;
            let mut chose_all=view.chose_all;
            if view.whole && (!selected.is_empty()||view.archive&&view.select_all&&!chose_all) {
                let present:HashSet<_>=view.items.iter().map(|r|r.id).collect();
                selected.retain(|id|present.contains(id));
                if view.archive&&view.select_all&&!chose_all{
                    chose_all=true;
                    let mut seen:HashSet<_>=selected.iter().copied().collect();
                    selected.extend(view.items.iter().map(|r|r.id).filter(|id|seen.insert(*id)));
                }
            }
            let mut shown=view.previous;
            let mut recount=false;
            if !view.archive{
                let mut seen=HashSet::new();
                let now=view.items.iter().filter(|r|!r.archived && seen.insert(r.id)).map(|r|r.id).collect();
                recount=shown.iter().any(|id|!seen.contains(id));
                shown=now;
            }
            FeedView{selected,chose_all,recount,shown}
        }
        pub fn list_space_rows(spaces:Vec<FeedChannel>)->Vec<u32>{
            spaces.iter().enumerate().filter_map(|(i,s)|(s.hangout&&!s.circle).then_some(i as u32)).collect()
        }
        pub fn list_service_tab(soon:bool,enabled:bool)->bool{!soon&&enabled}
        pub fn list_only_section(section:Option<&str>,hidden:&str,kinds:Vec<&str>)->bool{
            section.is_some_and(|s|s==hidden||kinds.contains(&s))
        }
        pub fn list_all_kinds(others:bool,kinds:Vec<bool>)->bool{others&&kinds.into_iter().all(|on|on)}
        pub fn list_sealed_texts(encrypted:bool,group:bool,addresses:Vec<&str>)->bool{
            encrypted&&!group&&!addresses.iter().any(|a|a.starts_with('@'))
        }
        /// The composer stays invalid after any source disappears. A restored
        /// message or account requires a fresh review.
        pub fn topic_review_live(open:bool,same:bool,earlier:&str,later:&str,recipient:&str,available:Vec<Option<&str>>,allowed:bool)->bool{
            if !open||!same||!allowed{return false;}
            let visible:HashSet<_>=available.into_iter().flatten().collect();
            [earlier,later,recipient].iter().all(|v|visible.contains(v))
        }
        pub fn topic_text_changed(thread:i64,providers:Vec<Option<&str>>,chats:Vec<Option<&str>>)->bool{
            let id=thread.to_string();
            providers.into_iter().zip(chats).any(|(provider,chat)|provider==Some("text")&&(thread<0||chat==Some(id.as_str())))
        }
        pub fn topic_refresh_selection(initial:bool,refs:Vec<&str>,available:Vec<&str>,picked:Vec<&str>,hits:Vec<TopicHitView>)->TopicRefreshView{
            let live:HashSet<_>=available.into_iter().collect();
            let mut picked:Vec<String>=picked.into_iter().filter(|id|live.contains(id)).map(String::from).collect();
            if initial&&refs.len()==2&&refs.iter().all(|id|live.contains(id)){
                for id in refs {if !picked.iter().any(|v|v==id){picked.push(id.into())}}
            }
            let hits=hits.iter().enumerate().filter_map(|(i,h)|
                (h.current==Some(h.version)&&(h.before.is_none()||h.held==h.before)).then_some(i as u32)).collect();
            TopicRefreshView{picked,hits}
        }
        pub fn topic_toggle_selection(picked:Vec<String>,id:&str)->Vec<String>{
            let mut picked=picked;
            if let Some(at)=picked.iter().position(|s|s==id){picked.remove(at);}
            else{
                if picked.len()>=2{picked.clear();}
                picked.push(id.into());
            }
            picked
        }
        pub fn list_recheck_archive(ids:Vec<i64>, archived:Vec<bool>, total:i64)->Vec<i64> {
            let held:Vec<_>=ids.into_iter().zip(archived).filter_map(|(id, archived)|archived.then_some(id)).collect();
            if held.len() as i64 > total { held } else { vec![] }
        }
        pub fn list_recount_after(archive:bool)->Option<i64>{ (!archive).then_some(600) }
        pub fn list_redraw_at_midnight(now:i64, next:i64)->i64{next.saturating_sub(now).saturating_add(1_000_000).max(0)}
        pub fn list_circle_count(live:Vec<bool>, invites:Vec<bool>, offers:Vec<bool>)->u32{
            (live.into_iter().filter(|v|*v).count()+invites.into_iter().chain(offers).filter(|v|!*v).count()) as u32
        }
        pub fn list_contact_order(ids:Vec<&str>)->Vec<u32>{
            let mut order:Vec<_>=(0..ids.len() as u32).collect();
            order.sort_by(|&a,&b| units::order(ids[a as usize],ids[b as usize]));
            order
        }
        pub fn rail_authors(marks:Vec<RailAuthor>)->Vec<String>{
            let others:HashSet<_>=marks.into_iter().filter(|m| !m.mine && !m.quiet).map(|m|m.who).collect();
            let mut all:Vec<_>=others.into_iter().map(str::to_owned).collect();
            all.sort_by(|a,b|units::order(a,b));
            all
        }
        pub fn rail_excerpt(text:&str, attachment:&str)->Option<String>{
            let words=units::trim(text);
            if words.is_empty(){return (!attachment.is_empty()).then(||attachment.to_owned());}
            let mut excerpt=squeezed(letters::first(words,200));
            if words.encode_utf16().nth(200).is_some(){excerpt.push('…');}
            Some(excerpt)
        }
        pub fn topic_comparison(input:TopicSelection)->TopicComparison{
            let index=|version:Option<&str>|input.sources.iter().position(|s|Some(s.version)==version).map(|i|i as u32);
            let earlier=index(input.earlier);
            let later=index(input.later);
            let confirmed=earlier.is_some()&&later.is_some();
            let pair:Vec<_>=input.sources.iter().enumerate().filter_map(|(i,s)|input.picked.contains(&s.id).then_some(i as u32)).collect();
            let mut alternatives:Vec<u32>=input.hits.iter().enumerate().filter_map(|(i,h)|h.change.then_some(i as u32)).collect();
            let review=alternatives.iter().copied().find(|&i|Some(input.hits[i as usize].version)==input.reviewing)
                .or_else(|| if !confirmed && pair.len()!=2 {alternatives.first().copied()} else {None});
            alternatives.retain(|&i|Some(i)!=review);
            let related=input.hits.iter().enumerate().filter_map(|(i,h)|(!h.flagged).then_some(i as u32)).collect();
            let compact=compact(input.count,confirmed,pair.len(),review.is_some());
            TopicComparison {earlier,later,pair,review,alternatives,related,compact,selectable:!confirmed&&input.sources.len()>=2}
        }
        pub fn topic_draft_routes(versions:Vec<&str>,sources:Vec<TopicChoice>,first:&str,second:&str,at:i64,suggestion:bool)->TopicDraftRoutes{
            let kept:HashSet<_>=versions.into_iter().collect();
            let destinations=sources.iter().enumerate().filter_map(|(i,s)|(s.draft&&s.at<at&&kept.contains(s.version)).then_some(i as u32)).collect();
            TopicDraftRoutes{changed_first:!kept.contains(first),changed_second:!suggestion&&!kept.contains(second),destinations}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    #[test]
    fn a_lost_topic_review_stays_closed() {
        let old: Value = serde_json::from_str(include_str!("../../vectors/topic_guard_dart.json")).unwrap();
        for r in old["guard"].as_array().unwrap() {
            let bit = |b: u64| r[0].as_u64().unwrap() & b != 0;
            let versions = vec![bit(1).then_some("a"), bit(2).then_some("b"), bit(4).then_some("c"), None];
            assert_eq!(r[1], topic_review_live(bit(8), bit(16), "a", "b", "c", versions, bit(32)));
        }
    }
    #[test]
    fn selections_match_pre_switch_dart() {
        let old: Value = serde_json::from_str(include_str!("../../vectors/chat_feed_dart.json")).unwrap();
        for r in old["feed"].as_array().unwrap() {
            let bit = |b: u64| r[0].as_u64().unwrap() & b != 0;
            let mut items: Vec<_> = [7, 3, 8, 4].into_iter().map(|id| FeedItem { id, archived: id == 7 }).collect();
            if bit(16) {
                items.push(FeedItem { id: 6, archived: false })
            }
            let next = list_feed_changed(FeedState {
                whole: bit(1),
                archive: bit(2),
                select_all: bit(4),
                chose_all: bit(8),
                selected: vec![5, 3, 7, 8],
                previous: vec![3, 6],
                items,
            });
            assert_eq!(serde_json::json!([next.selected, next.chose_all, next.recount, next.shown]), serde_json::json!(&r.as_array().unwrap()[1..]));
        }
        for r in old["topics"].as_array().unwrap() {
            let initial = r[1].as_bool().unwrap();
            let refs = r[0].as_array().unwrap().iter().map(|id| id.as_str().unwrap()).collect();
            let hits = vec![
                TopicHitView { current: Some("2"), version: "2", before: None, held: None },
                TopicHitView { current: Some("2"), version: "2", before: Some("1"), held: None },
                TopicHitView { current: Some("3"), version: "2", before: Some("1"), held: Some("1") },
            ];
            let next = topic_refresh_selection(initial, refs, vec!["a", "b"], if initial { vec![] } else { vec!["a", "b"] }, hits);
            assert_eq!(next.hits, vec![0]);
            assert_eq!(r[3], serde_json::json!(next.picked));
            assert_eq!(r[4], serde_json::json!(topic_toggle_selection(next.picked, r[2].as_str().unwrap())));
        }
        assert!(!list_sealed_texts(true, false, vec!["1", "@alice"]));
        assert!(list_sealed_texts(true, false, vec!["1"]));
    }
    #[test]
    fn preview_limits_are_in_utf16_units_and_bound_the_answer() {
        let negative = list_note_slice("x", true, Some(-1));
        assert_eq!((negative.read, negative.words.as_str(), negative.end), (0, "", None));
        let line = list_note_slice(&"x".repeat(65_536), true, Some(200));
        assert_eq!(line.words.len(), 200);
        assert_eq!(line.end, Some(200));
        let pair = list_note_slice("a📫 rest", true, Some(2));
        assert_eq!(pair.words, "a📫");
        assert_eq!(pair.end, Some(2));
        let trimmed = list_note_slice("abc   z", true, Some(4));
        assert_eq!(trimmed.words, "abc");
        assert_eq!(trimmed.end, Some(3));
    }
    #[test]
    fn list_surfaces_match_pre_switch_dart() {
        let old: Value = serde_json::from_str(include_str!("../../vectors/chat_screen_dart.json")).unwrap();
        for r in old["head"].as_array().unwrap() {
            let note = format!("{}{}{}\n\nend", r[0].as_str().unwrap(), "plain\n".repeat(40), r[1].as_str().unwrap());
            let result = list_note_slice(&note, true, None);
            assert!(!result.more);
            assert_eq!(r[2], result.end.unwrap_or(units::length(&note) as i64), "{note}");
        }
        for r in old["words"].as_array().unwrap() {
            let answer = list_note_slice(r[0].as_str().unwrap(), true, r[1].as_i64());
            let text = answer.end.map_or_else(|| answer.words.clone(), |n| format!("{}…", units::start(&answer.words, n as usize)));
            assert_eq!(r[2], text);
        }
        for r in old["badges"].as_array().unwrap() {
            assert_eq!(r[3], archive(r[0].as_bool().unwrap(), r[1].as_i64().unwrap(), r[2].as_u64().unwrap() as usize, 3));
        }
        for r in old["changes"].as_array().unwrap() {
            assert_eq!(
                r[4],
                compact(r[1].as_u64().unwrap() as u32, r[0].as_bool().unwrap(), r[2].as_u64().unwrap() as usize, r[3].as_bool().unwrap())
            );
        }
        assert!(list_note_slice("still writing", false, Some(4)).more);
        assert!(!list_note_slice("already enough\nmore", false, Some(4)).more);
        assert_eq!(list_contact_order(vec!["\u{e000}", "😄", "A"]), [2, 1, 0]);
        assert_eq!(list_recheck_archive(vec![23, 24], vec![true, false], 0), vec![23]);
        assert_eq!(list_circle_count(vec![true, false], vec![false, true], vec![false]), 3);
    }
}
