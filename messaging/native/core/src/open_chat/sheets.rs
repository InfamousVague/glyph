//! Choices for chat settings, the composer, sheets and attachments.
use crate::text::units;
use crate::time::{DAY, HOUR, MINUTE};
use crate::{calls, wire};
use std::collections::HashSet;

wire! {
    pub struct ReactionStickerRow {pub kind:u32,pub count:i64}
    pub struct ReactionStickerPlan {pub total:i64,pub rows:Vec<ReactionStickerRow>}
    pub struct EditorInterval {pub start:i64,pub end:i64}
    pub struct EditorSpan {pub start:u32,pub end:u32,pub run:Option<u32>,pub mention:bool,pub composing:bool}
    pub struct EditorEffect<'a> {pub operation:u32, pub enabled:Option<&'a str>,pub key:bool}
    pub struct ShortcodeEdit {pub text:String,pub cursor:u32}
    pub struct ConversationPrivacy {
        pub group:bool,pub people:bool,pub paired:bool,pub standalone:bool,pub blocked:bool,
        pub buddy:bool,pub known:bool,pub available:bool,pub encrypted:bool,pub offerable:bool,
    }
    pub struct ConversationOptions {pub offer:bool,pub privacy:bool}
    pub struct ChatFileRoute {pub picture:bool,pub content:bool,pub preview:bool}
    pub struct ReportItem<'a> {pub thread:Option<&'a str>,pub id:&'a str,pub at:i64}
    pub struct ReportSelection {pub rows:Vec<u32>,pub focus:Option<u32>}
    pub struct ChatAgo {pub count:i64,pub unit:String}
    pub struct ActivityRefresh {pub moving:bool,pub delay:Option<u32>}
    pub struct ChatParticipant {pub username:bool,pub copy:bool}
}

fn mime_suffix(kind: &str) -> &'static str {
    match units::trim(kind.split(';').next().unwrap_or_default()).to_ascii_lowercase().as_str() {
        "text/x-vcard" | "text/vcard" | "text/directory" => "vcf",
        "text/calendar" | "text/x-vcalendar" => "ics",
        "application/pdf" => "pdf",
        "text/markdown" | "text/x-markdown" => "md",
        "text/plain" => "txt",
        "application/zip" => "zip",
        "image/heic" | "image/heif" => "heic",
        "image/svg+xml" => "svg",
        "application/msword" => "doc",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => "docx",
        "application/vnd.ms-excel" => "xls",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => "xlsx",
        _ => "bin",
    }
}
fn basename(path: &str) -> &str {
    path.rsplit(['/', char::from(92)]).next().unwrap_or_default()
}
fn suffix(name: &str) -> String {
    name.rsplit('.').next().unwrap_or_default().to_ascii_lowercase()
}

calls! {
    now {
        pub fn chat_notes_page(people:Vec<&str>,ready:bool)->bool{
            ready&&people==[crate::chats::NOTES]
        }
        /// Choose the first active plugin per operation, in registry order. The
        /// plugin owns its visual properties and the host owns the paint layer.
        pub fn chat_editor_effects(active:Vec<u32>,offered:Vec<EditorEffect>)->Vec<u32>{
            let mut taken:HashSet<u32>=active.into_iter().collect();
            offered.iter().enumerate().filter_map(|(i,e)|
                ((!e.key||e.enabled==Some("on"))&&taken.insert(e.operation)).then_some(i as u32)
            ).collect()
        }
        /// Runs have UTF-16 offsets. Mentions override the run underneath,
        /// and the IME underline can span any number of runs.
        pub fn chat_editor_spans(length:u32,runs:Vec<EditorInterval>,mentions:Vec<EditorInterval>,composing:Option<EditorInterval>)->Vec<EditorSpan>{
            let mut cuts=vec![0,i64::from(length)];
            for span in runs.iter().chain(&mentions).chain(&composing) {
                cuts.extend([span.start,span.end].into_iter().filter(|i|(0..=i64::from(length)).contains(i)));
            }
            cuts.sort_unstable();
            cuts.dedup();
            let mut run=0;
            let mut name=0;
            cuts.windows(2).map(|cut|{
                let (a,b)=(cut[0],cut[1]);
                while runs.get(run).is_some_and(|r|r.end<=a){run+=1;}
                while mentions.get(name).is_some_and(|r|r.end<=a){name+=1;}
                EditorSpan{start:a as u32,end:b as u32,run:runs.get(run).filter(|r|r.start<=a).map(|_|run as u32),
                    mention:mentions.get(name).is_some_and(|r|r.start<=a),
                    composing:composing.as_ref().is_some_and(|r|a>=r.start&&b<=r.end)}
            }).collect()
        }
        pub fn chat_emoji_warm(text:&str,cursor:i64,asked:bool)->bool{
            !asked&&cursor>0&&text.encode_utf16().take(cursor as usize).any(|c|c==58)
        }
        pub fn chat_emoji_pick(text:&str,start:u32,end:u32,emoji:&str)->Option<ShortcodeEdit>{
            let first=units::cut(text,start as usize);
            let last=units::cut(text,end as usize);
            if start>=end||units::length(first)!=start as usize||units::length(last)!=end as usize||!text[first.len()..].starts_with(':'){return None;}
            Some(ShortcodeEdit{text:format!("{first}{emoji}{}",&text[last.len()..]),cursor:start+units::length(emoji)as u32})
        }
        pub fn chat_emoji_search(text:&str)->String{units::trim(text).to_owned()}
        pub fn chat_line_apart(first:i64,second:i64)->bool{first.abs_diff(second)>300_000_000}
        pub fn chat_image_header(bytes:&[u8])->String{
            if bytes.starts_with(&[137,80,78,71]){"png"}
            else if bytes.starts_with(b"GIF8"){"gif"}
            else if bytes.starts_with(b"RIFF")&&bytes.get(8..12)==Some(b"WEBP"){"webp"}
            else if bytes.get(4..8)==Some(b"ftyp")&&(bytes.get(8..11)==Some(b"hei")||bytes.get(8..12)==Some(b"mif1")){"heic"}
            else{"jpg"}.into()
        }
        pub fn chat_image_suffix(path:Option<&str>)->String{
            let ending=suffix(path.unwrap_or_default());
            match ending.as_str(){"png"|"gif"|"webp"|"heic"|"jpeg"|"avif"=>ending,_=>"jpg".to_owned()}
        }
        pub fn chat_image_type(name:&str)->String{
            let end=suffix(name);
            format!("image/{}",if end=="jpg"{"jpeg"}else{&end})
        }
        pub fn chat_file_route(path:&str,mime:&str,open:bool)->ChatFileRoute{
            let content=path.starts_with("content:");
            let picture=content||mime.starts_with("image/");
            ChatFileRoute{picture,content,preview:picture||open}
        }
        pub fn chat_text_suffix(mime:&str)->String{mime_suffix(mime).to_owned()}
        pub fn chat_text_name(name:Option<&str>,label:&str,ending:&str)->String{
            let plain:String=basename(name.unwrap_or_default()).chars().filter(|&c|c>'\u{1f}'&& !matches!(c,':'|'*'|'?'|'"'|'<'|'>'|'|')).collect();
            let own=units::trim(&plain);
            match own {""|"."|".."=>format!("{label}.{ending}"),_ if own.contains('.')=>own.into(),_=>format!("{own}.{ending}")}
        }
        pub fn chat_received_name(path:&str,name:Option<&str>)->String{
            name.map(units::trim).filter(|s|!s.is_empty()).unwrap_or_else(||basename(path)).to_owned()
        }
        pub fn chat_group_members(members:Vec<&str>,friends:Vec<&str>)->Vec<u32>{
            let present:HashSet<_>=members.into_iter().map(crate::friends::friend_address_key).collect();
            friends.into_iter().enumerate().filter_map(|(i,a)|(!present.contains(&crate::friends::friend_address_key(a))).then_some(i as u32)).collect()
        }
        pub fn chat_participant(address:&str,remote:bool)->ChatParticipant{
            let username=address.starts_with('@');
            ChatParticipant{username,copy:username||remote}
        }
        pub fn chat_group_kind(count:u32,ghost:bool,google:bool)->bool{count>1||ghost||google}
        pub fn conversation_options(view:ConversationPrivacy)->ConversationOptions{
            let offer=!view.blocked&&!view.paired&&(view.known||(view.available&&(view.encrypted||view.offerable)));
            let privacy=!view.group&&view.people&&(!view.standalone||offer||view.buddy||view.blocked);
            ConversationOptions{offer,privacy}
        }
        pub fn chat_changed_name(raw:&str,previous:Option<&str>)->Option<String>{
            let typed=units::trim(raw);
            (typed!=previous.unwrap_or_default()).then(||typed.to_owned())
        }
        pub fn chat_recipient_additions(held:Vec<&str>,added:Vec<&str>)->Vec<u32>{
            let mut seen:HashSet<_>=held.into_iter().collect();
            added.into_iter().enumerate().filter_map(|(i,s)|seen.insert(s).then_some(i as u32)).collect()
        }
        pub fn chat_panel_index(ids:Vec<&str>,target:Option<&str>,fallback:bool)->Option<u32>{
            ids.iter().position(|id|Some(*id)==target).map(|i|i as u32).or_else(||(fallback&&!ids.is_empty()).then_some(0))
        }
        pub fn chat_report_selection(rows:Vec<ReportItem>,thread:Option<&str>,id:&str)->ReportSelection{
            let mut selected:Vec<_>=rows.iter().enumerate().filter_map(|(i,m)|(m.thread==thread).then_some(i as u32)).collect();
            selected.sort_by_key(|&i|rows[i as usize].at);
            let focus=selected.iter().position(|&i|rows[i as usize].id==id).map(|i|i as u32);
            ReportSelection{rows:selected,focus}
        }
        pub fn chat_report_message(reported:Vec<bool>)->bool{reported.contains(&true)}
        pub fn chat_report_note(text:&str)->String{units::trim(text).to_owned()}
        pub fn chat_report_block(id:&str,blocked:bool)->bool{!id.is_empty()&&!blocked}
        pub fn chat_report_ready(sending:bool,reason:bool)->bool{!sending&&reason}
        pub fn chat_review_keys(keys:Vec<&str>,retired:Vec<&str>)->Vec<String>{
            keys.into_iter().filter(|k|!retired.contains(k)).map(str::to_owned).collect()
        }
        pub fn chat_report_host(hub:&str)->String{crate::relays::address::bare_host(hub).trim_matches(['[',']']).to_owned()}
        pub fn chat_history_limit(total:u32,limit:u32)->u32{total.min(limit)}
        pub fn chat_ago(at:i64,now:i64)->ChatAgo{
            let diff=now.saturating_sub(at);
            let (unit,count)=if diff<MINUTE{("now",0)}else if diff<HOUR{("m",diff/MINUTE)}else if diff<DAY{("h",diff/HOUR)}else if diff<7*DAY{("d",diff/DAY)}else{("date",0)};
            ChatAgo{count,unit:unit.into()}
        }
        pub fn chat_schedule_day(today:i64,date:i64)->String{
            match date.saturating_sub(today)/DAY {0=>"today",1=>"tomorrow",2..=6=>"week",_=>"date"}.to_owned()
        }
        pub fn chat_activity_refresh(music:bool,length:i64,at:i64)->ActivityRefresh{
            let moving=music&&length>0;
            ActivityRefresh{moving,delay:(moving&&at<length).then_some(1000)}
        }
        pub fn chat_poll_lead(counts:Vec<u32>)->u32{counts.into_iter().max().unwrap_or(0)}
        pub fn chat_poll_ready(question:&str,valid:bool)->bool{!units::trim(question).is_empty()&&valid}
        /// One round per kind before duplicates. The eighth sticker includes
        /// all reactions for which there is no more space.
        pub fn chat_reaction_stickers(counts:Vec<u32>)->ReactionStickerPlan{
            let total=counts.iter().copied().map(i64::from).sum::<i64>();
            let slots=total.min(8) as usize;
            let mut rows=Vec::with_capacity(slots);
            for round in 0..slots {
                if rows.len()==slots {break;}
                for (i,&count) in counts.iter().enumerate(){
                    if count as usize>round{
                        let last=rows.len()+1==slots;
                        rows.push(ReactionStickerRow{kind:i as u32,count:if last{total-slots as i64+1}else{1}});
                        if last{break;}
                    }
                }
            }
            ReactionStickerPlan{total,rows}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    #[test]
    fn editing_cuts_and_plugin_priority() {
        let span = |start, end| EditorInterval { start, end };
        let parts = chat_editor_spans(8, vec![span(0, 6)], vec![span(1, 4)], Some(span(2, 8)));
        assert_eq!(parts.len(), 5);
        assert!(parts[2].mention && parts[2].composing);
        assert!(parts[4].run.is_none());
        assert_eq!(parts[4].end, 8);
        let offer = |operation, enabled| EditorEffect { operation, enabled, key: true };
        assert_eq!(chat_editor_effects(vec![0], vec![offer(0, Some("on")), offer(1, None), offer(1, Some("on")), offer(1, Some("on"))]), [2]);
        assert!(chat_notes_page(vec!["@:notes"], true));
        assert!(!chat_notes_page(vec!["@:notes", "guest"], true));
    }
    #[test]
    fn sheet_answers_match_dart() {
        let old: Value = serde_json::from_str(include_str!("../../vectors/chat_tools_dart.json")).unwrap();
        for v in old["files"].as_array().unwrap() {
            let ending = chat_text_suffix(v[0].as_str().unwrap());
            assert_eq!(v[3], ending);
            assert_eq!(v[4], chat_text_name(v[1].as_str(), v[2].as_str().unwrap(), &ending));
        }
        for v in old["pics"].as_array().unwrap() {
            assert_eq!(v[1], chat_image_suffix(v[0].as_str()));
        }
        for v in old["data"].as_array().unwrap() {
            let bytes: Vec<u8> = serde_json::from_value(v[0].clone()).unwrap();
            assert_eq!(v[1], chat_image_header(&bytes));
        }
        let rows = old["reports"].as_array().unwrap();
        let ids: Vec<_> = rows.iter().map(|v| v[0].to_string()).collect();
        let messages = rows.iter().zip(&ids).map(|(v, id)| ReportItem { id, at: v[2].as_i64().unwrap(), thread: v[1].as_str() }).collect();
        let result = chat_report_selection(messages, Some("topic"), "2");
        assert_eq!(result.focus, Some(1));
        for (i, &index) in result.rows.iter().enumerate() {
            assert_eq!(old["topic"][i], rows[index as usize][0]);
        }
        assert_eq!(chat_review_keys(vec!["x", "y"], vec!["x"]), ["y"]);
        assert_eq!(chat_recipient_additions(vec!["y"], vec!["x", "y", "x"]), [0]);
        assert_eq!(chat_schedule_day(0, DAY), "tomorrow");
        assert_eq!(chat_activity_refresh(true, 50, 50).delay, None);
        let recorded: serde_json::Value = serde_json::from_str(include_str!("../../vectors/topic_guard_dart.json")).unwrap();
        for r in recorded["reactions"].as_array().unwrap() {
            let plan = chat_reaction_stickers(serde_json::from_value(r[0].clone()).unwrap());
            assert_eq!(r[1], plan.total);
            let rows = plan.rows.iter().map(|v| (v.kind, v.count)).collect::<Vec<_>>();
            assert_eq!(r[2], serde_json::json!(rows));
        }
        let edit = chat_emoji_pick("📫 :jo!", 3, 6, "😂").unwrap();
        assert_eq!(edit.text, "📫 😂!");
        assert_eq!(edit.cursor, 5);
        assert!(chat_emoji_pick("📫 :jo!", 1, 6, "😂").is_none());
        assert!(chat_emoji_warm("📫 :j", 4, false));
        assert!(!chat_line_apart(1, 300_000_001));
    }
}
