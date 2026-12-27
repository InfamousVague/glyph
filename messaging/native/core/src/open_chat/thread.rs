//! Read a phone chat snapshot in display order. Keys and live device objects
//! stay with the caller. Never select against a different snapshot.
use super::screen::ChatButton;
use super::{
    destinations::chat_same_address,
    rows::{ChatKind, Stage},
    screen::{MessageAction, MessageFact, MessageFacts, message_menu},
};
use crate::text::units;
use crate::{calls, wire};
use std::collections::{HashMap, HashSet};

wire! {
    pub struct ThreadFilePreview {
        pub name:String, pub kind:u32, pub mime:String, pub video:bool, pub picture:bool, pub file:bool, pub id:i64,
    }
    pub struct ThreadHeaderState<'a>{
        pub people:Vec<&'a str>,pub group:bool,pub remote:bool,pub calls:bool,
        pub callable:bool,pub gone:Option<bool>,pub block:bool,
    }
    pub struct ThreadHeaderActions {pub dial:bool,pub call:bool,pub group_call:bool,pub block:bool}
    pub struct ThreadCardState<'a>{pub body:&'a str,pub notice:bool,pub attachments:bool}
    pub struct ThreadCards {pub gift:bool,pub wallet:bool,pub payment:bool,pub file:bool,pub vault:bool}
    pub struct ThreadSendPlan {pub typed:String,pub friend:Option<String>}
    pub struct ThreadExtras<'a>{
        pub words:&'a str,pub buttons:Vec<ChatButton>,pub editing:bool,pub notes:bool,pub attachments:bool,
        pub creation:bool,pub location:bool,pub wallet:bool,pub friend:bool,
    }
    pub struct ThreadExtrasView {pub text:bool,pub menu:bool,pub create:bool,pub later:bool,pub loud:bool,pub location:bool,pub wallet:bool}
    pub struct ThreadStamp<'a>{
        pub state: &'a str, pub kind: &'a str, pub outgoing:bool,
        pub notice:Option<&'a str>, pub has_body:bool,
    }
    pub struct ThreadTools {
        pub editable:bool, pub react:bool, pub line:bool, pub incoming:bool, pub reportable:bool,
    }
    pub struct ThreadOrder {
        pub messages:Vec<u32>, pub incoming:Vec<u32>, pub edit:Option<u32>, pub report:Vec<u32>,
    }
    pub struct ThreadReport {
        pub username:String,pub buddy:Option<u32>,pub focus:Option<u32>,
    }
    pub struct ThreadReaction<'a>{pub emoji:&'a str,pub by:&'a str}
    pub struct ThreadTally {pub emoji:String,pub count:u32,pub mine:bool,pub people:Vec<u32>}
    pub struct ThreadToggle {pub remove:bool,pub video:bool}
    pub struct ThreadFiles {pub keep:u32,pub full:bool,pub discard:Vec<String>}
}

fn facts(stamp: &ThreadStamp, mut flags: Vec<MessageFact>) -> MessageFacts {
    use MessageFact as F;
    let stage = match stamp.state {
        "failed" => Stage::Failed,
        "waiting" => Stage::Waiting,
        "sending" => Stage::Sending,
        _ => Stage::Sent,
    };
    if stamp.kind == "pending" {
        flags.push(F::Pending)
    }
    if stamp.outgoing {
        flags.push(F::Mine)
    }
    if stamp.has_body {
        flags.push(F::HasBody)
    }
    if stamp.notice.is_some() {
        flags.push(F::Notice)
    }
    if matches!(stamp.state, "pending_download" | "downloading") {
        flags.push(F::Download)
    }
    if stage != Stage::Failed {
        flags.retain(|f| *f != F::Retry);
    }
    MessageFacts { stage, facts: flags }
}
fn tools(kind: ChatKind, stamp: &ThreadStamp) -> ThreadTools {
    let actions = message_menu(kind, facts(stamp, vec![MessageFact::Edit]));
    let line = crate::recaps::maps::chat_map_notice(stamp.notice);
    ThreadTools {
        editable: actions.contains(&MessageAction::Edit) || actions.contains(&MessageAction::EditAndRetry),
        react: actions.contains(&MessageAction::React),
        line,
        incoming: !stamp.outgoing && !line,
        reportable: stamp.kind != "pending" && stamp.notice.is_none(),
    }
}

calls! {
    now {
        pub fn thread_header_actions(view:ThreadHeaderState)->ThreadHeaderActions{
            ThreadHeaderActions{
                dial:!view.remote&&!view.group&&view.people.first().is_some_and(|a| !a.starts_with('@')),
                call:view.callable&&view.calls,group_call:view.gone==Some(false)&&view.calls,
                block:!view.group&&view.people.len()==1&&view.block,
            }
        }
        pub fn thread_extra_buttons(view:ThreadExtras)->ThreadExtrasView{
            let written=!units::trim(view.words).is_empty();
            let picker=view.buttons.contains(&ChatButton::Attach);
            let create=picker&&view.creation;
            let friend=view.friend&&!view.editing;
            ThreadExtrasView{
                text:!view.words.is_empty()||view.attachments||view.editing,
                menu:create||(!picker&&view.buttons.contains(&ChatButton::FriendMenu)),create,
                later:written&&view.buttons.contains(&ChatButton::Later),loud:written&&view.buttons.contains(&ChatButton::Loud),
                location:friend&&!view.notes&&view.location,wallet:friend&&view.wallet,
            }
        }
        pub fn thread_cards(view:ThreadCardState)->ThreadCards{
            let gift=!view.notice&&!view.attachments;
            let wallet=crate::money::wallet::like_card(view.body);
            ThreadCards{gift,wallet,payment:gift&&wallet,file:gift&&units::trim_start(view.body).starts_with("📎 "),vault:view.body.starts_with("🔐 Shared login")}
        }
        pub fn thread_direct_recipient(addresses:Vec<&str>)->Option<String>{
            match addresses.as_slice(){[one] if one.starts_with('@')=>Some((*one).to_owned()),_=>None}
        }
        pub fn thread_prepare_send(words:&str,to:Vec<&str>,attachments:bool,sending:bool)->Option<ThreadSendPlan>{
            let typed=units::trim(words);
            if sending||to.is_empty()||(typed.is_empty()&&!attachments){return None;}
            Some(ThreadSendPlan{typed:typed.into(),friend:thread_direct_recipient(to)})
        }
        pub fn thread_menus(kind:ChatKind,changed:Vec<ThreadStamp>)->Vec<ThreadTools>{
            changed.iter().map(|row| tools(kind,row)).collect()
        }
        pub fn thread_menu(kind:ChatKind,row:ThreadStamp,flags:Vec<MessageFact>)->Vec<MessageAction>{
            message_menu(kind,facts(&row,flags))
        }
        pub fn thread_order(rows:Vec<ThreadTools>)->ThreadOrder{
            let indices=|take:fn(&ThreadTools)->bool|rows.iter().enumerate().filter_map(move |(i,r)|take(r).then_some(i as u32));
            ThreadOrder{messages:indices(|r|!r.line).collect(),incoming:indices(|r|r.incoming).collect(),edit:indices(|r|r.editable).next(),report:indices(|r|r.reportable).rev().collect()}
        }
        pub fn thread_report(from:&str,buddies:Vec<&str>,keys:Vec<&str>,key:&str)->ThreadReport{
            let username=from.strip_prefix('@').unwrap_or("").to_lowercase();
            let buddy=if username.is_empty(){None}else{buddies.iter().position(|s|s.to_lowercase()==username).map(|i|i as u32)};
            ThreadReport{username,buddy,focus:keys.iter().position(|&k|k==key).map(|i|i as u32)}
        }
        pub fn thread_person(address:&str,people:Vec<&str>,exact:bool,single:bool)->Option<u32>{
            people.iter().position(|&p| if exact {p==address} else {chat_same_address(p,address)}).map(|i|i as u32)
                .or_else(||(single&&people.len()==1).then_some(0))
        }
        pub fn thread_toggle(reactions:Vec<ThreadReaction>,emoji:&str,videos:Vec<bool>)->ThreadToggle{
            ThreadToggle{remove:reactions.iter().any(|r|r.by.is_empty()&&r.emoji==emoji),video:videos.contains(&true)}
        }
        pub fn thread_tallies(reactions:Vec<ThreadReaction>)->Vec<ThreadTally>{
            let mut out:Vec<ThreadTally>=Vec::new();
            let mut indices=HashMap::new();
            for (i,r) in reactions.iter().enumerate(){
                let index=*indices.entry(r.emoji).or_insert_with(||{
                    out.push(ThreadTally{emoji:r.emoji.to_owned(),count:0,mine:false,people:Vec::new()});
                    out.len()-1
                });
                let t=&mut out[index];
                t.mine|=r.by.is_empty();
                t.count+=1;
                t.people.push(i as u32);
            }
            out
        }
        /// A draft and its pending row share the same preview. A picked content
        /// URI can yield a picture without a filename, even for an unknown type.
        pub fn thread_file_preview(path:&str,separator:&str,heic:bool,micros:i64,index:u32)->ThreadFilePreview{
            use crate::shared_files::{Kind,engine::file_type};
            let tail=path.rsplit_once(separator).map_or(path,|(_,tail)|tail);
            let name=tail.rsplit('/').next().unwrap_or_default();
            let info=file_type(name,"",heic);
            let content=path.starts_with("content:");
            let video=info.kind==Kind::Video as u32;
            let file=!video&&!content&&info.kind!=Kind::Image as u32&&info.kind!=Kind::Other as u32;
            let mime=if video {
                if info.mime.starts_with("video/"){info.mime}else{"video/*".into()}
            }else if content||info.mime.starts_with("image/")||info.mime=="application/octet-stream" {
                "image/jpeg".into()
            }else{info.mime};
            let id=-micros.rem_euclid(1_000_000_000)*10-i64::from(index);
            ThreadFilePreview{name:name.into(),kind:info.kind,mime,video,picture:content||info.picture,file,id}
        }
        pub fn thread_files(held:Vec<&str>,picked:Vec<&str>,limit:u32)->ThreadFiles{
            let keep=(limit as usize).saturating_sub(held.len()).min(picked.len());
            let in_use:HashSet<_>=held.into_iter().chain(picked[..keep].iter().copied()).collect();
            let discard=picked[keep..].iter().filter(|p|!in_use.contains(**p)).map(|s|s.to_string()).collect();
            ThreadFiles{keep:keep as u32,full:picked.len()>keep,discard}
        }
        pub fn thread_repeated_gift(id:&str,older:Vec<&str>)->bool{
            older.iter().any(|s|crate::money::gifts::gift_read(s).is_some_and(|g|g.id==id))
        }
        pub fn thread_blend_invite(links:Vec<&str>)->Option<String>{
            links.into_iter().find_map(crate::circles::sharing::blend_link_in)
        }
        pub fn thread_thumbnail(images:Vec<bool>,stickers:Vec<bool>)->Option<u32>{
            images.iter().zip(stickers).position(|(&image,sticker)|image&&!sticker).map(|i|i as u32)
        }
        pub fn thread_thumb_file(thumbs:Vec<bool>)->Option<u32>{thumbs.iter().position(|v|*v).map(|i|i as u32)}
        pub fn thread_can_text(addresses:Vec<&str>)->bool{
            addresses.into_iter().all(|a|crate::chats::standalone::username_contact(a).is_none())
        }
        pub fn thread_index(keys:Vec<&str>,key:&str)->Option<u32>{
            keys.into_iter().position(|k|k==key).map(|i|i as u32)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    #[test]
    fn preview_matches_pending_rows() {
        let rows: serde_json::Value = serde_json::from_str(include_str!("../../vectors/thread_preview_dart.json")).unwrap();
        for (i, row) in rows.as_array().unwrap().iter().enumerate() {
            let p = thread_file_preview(row[0].as_str().unwrap(), "\\", false, 1_798_333_334_567_890, i as u32);
            assert_eq!(serde_json::json!([p.name, p.id, p.video, p.file, p.mime, p.picture]), serde_json::json!(&row.as_array().unwrap()[1..]));
        }
    }
    #[test]
    fn header_actions_match_dart() {
        let old: Value = serde_json::from_str(include_str!("../../vectors/thread_toolbar_dart.json")).unwrap();
        for row in old.as_array().unwrap() {
            let b = |n: u64| row[0].as_u64().unwrap() & n != 0;
            let people = if b(1) {
                vec!["@amy"]
            } else if b(2) {
                vec!["555"]
            } else {
                vec![]
            };
            let actions = thread_header_actions(ThreadHeaderState {
                people,
                group: b(8),
                remote: b(4),
                calls: b(256),
                callable: b(16),
                gone: b(64).then(|| b(128)),
                block: b(32),
            });
            assert_eq!(row[1], actions.dial);
            assert_eq!(row[2], actions.block);
            assert_eq!(row[3], actions.group_call);
            assert_eq!(row[4], actions.call);
        }
        assert!(thread_prepare_send("  ", vec!["@amy"], false, false).is_none());
        let plan = thread_prepare_send("  ", vec!["@amy"], true, false).unwrap();
        assert_eq!(plan.friend.as_deref(), Some("@amy"));
        assert_eq!(plan.typed, "");
        assert!(thread_prepare_send("hello", vec!["144"], false, true).is_none());
    }
    #[test]
    fn device_snapshot_matches_old_screen() {
        let expected: Value = serde_json::from_str(include_str!("../../vectors/thread_screen_dart.json")).unwrap();
        let reactions = [("👏", "a"), ("🥲", ""), ("👏", ""), ("⭐", "?")];
        let tallies = thread_tallies(reactions.into_iter().map(|(emoji, by)| ThreadReaction { emoji, by }).collect());
        assert_eq!(expected["counts"], json!(tallies.iter().map(|t| (&t.emoji, t.count, t.mine)).collect::<Vec<_>>()));
        assert_eq!(tallies[0].people, [0, 2]);
        for pair in expected["from"].as_array().unwrap() {
            let report = thread_report(pair[0].as_str().unwrap(), vec!["ADA", "ada"], vec!["old", "new"], "new");
            assert_eq!(pair[1], report.username);
            assert_eq!(report.buddy, (report.username == "ada").then_some(0));
            assert_eq!(report.focus, Some(1));
        }
        let files = thread_files(vec!["c"], vec!["a", "b", "c", "a", "d", "e"], 3);
        assert!(files.full);
        assert_eq!(files.keep, 2);
        assert_eq!(expected["discard"], json!(files.discard));
        let rows = thread_menus(
            ChatKind::Texts,
            (0..5)
                .map(|i| ThreadStamp {
                    state: "sent",
                    kind: if i == 2 { "pending" } else { "sms" },
                    outgoing: i == 1,
                    notice: (i == 3).then_some("device"),
                    has_body: true,
                })
                .collect(),
        );
        let order = thread_order(rows);
        assert_eq!(expected["shown"], json!(order.report));
        assert_eq!(order.incoming, [0, 2, 4]);
        assert_eq!(order.messages, [0, 1, 2, 4]);
        assert_eq!(thread_person("x", vec!["y"], true, false), None);
        assert_eq!(thread_thumbnail(vec![true, true], vec![true, false]), Some(1));
    }
}
