//! Snapshot rules for a linked conversation. The host retains the actual
//! account, conversation and file handles and rechecks them after each await.
use super::PanelSender;
use crate::{calls, names, open_chat::rows::Stage, text::units, wire};
use std::collections::HashSet;

names! {
    pub enum InboxMentions { None, Provider, Explicit, Handles }
}
wire! {
    pub struct InboxLineMedia {
        pub kind: String,
        pub local: bool,
        pub thumbnail: bool,
        pub requested: bool,
    }
    pub struct InboxLineInput {
        pub mine: bool,
        pub event: bool,
        pub state: String,
        pub text: String,
        pub shown: bool,
        pub sender: String,
        pub id: String,
        pub reply: bool,
        pub media: Vec<InboxLineMedia>,
    }
    pub struct InboxLine {
        pub stage: Stage,
        pub facts: bool,
        pub author: String,
        pub profile: bool,
        pub refresh: bool,
        pub sticker: bool,
        pub photos: Vec<u32>,
        pub media: Vec<u32>,
    }
    pub struct InboxSenders {
        pub author: String,
        pub incoming: Vec<u32>,
    }
    pub struct InboxTarget {
        pub channel: Option<String>,
        pub user: String,
        pub path: String,
    }
    pub struct InboxComposer {
        pub enabled: bool,
        pub schedule: bool,
    }
    pub struct InboxImageInput {
        pub sending: bool, pub editing: bool, pub recording: bool, pub files: u32,
        pub assistant: bool, pub upload: bool, pub emoji: bool,
        pub thread: bool, pub thread_files: bool, pub replying: bool,
        pub workspace: bool, pub writable: bool,
    }
    pub struct InboxQuoteInput {
        pub reaction: bool, pub replying: bool, pub files: u32, pub thread: bool,
        pub reply: bool, pub workspace: bool, pub threads: bool, pub reply_is_thread: bool,
    }
    pub struct InboxGenerated {
        pub same: bool,
        pub image: bool,
    }
    pub struct InboxUploads {
        pub stale: bool,
        pub sticker: bool,
        pub track: Vec<u32>,
        pub notify: bool,
    }
}

fn line(row: InboxLineInput) -> InboxLine {
    let stage = match row.state.as_str() {
        "failed" => Stage::Failed,
        "sending" => Stage::Sending,
        _ => Stage::Sent,
    };
    let words = !units::trim(&row.text).is_empty();
    let refresh = row.text.as_bytes().windows(6).any(|part| part.eq_ignore_ascii_case(b"github"))
        || row.media.iter().any(|m| match m.kind.as_str() {
            "photo" | "sticker" => !m.local,
            "video" => !m.thumbnail && m.requested,
            _ => false,
        });
    let sticker = matches!(row.media.as_slice(),[m] if m.kind=="sticker") && !words && !row.reply;
    // The photo stack takes the first photo's slot. Other media keep their order.
    let mut photos = Vec::new();
    let mut media = Vec::new();
    for (index, item) in row.media.iter().enumerate() {
        if item.kind != "photo" || photos.is_empty() {
            media.push(index as u32);
        }
        if item.kind == "photo" {
            photos.push(index as u32);
        }
    }
    let profile = !row.mine && !row.id.is_empty();
    let author = if row.mine {
        "me".into()
    } else if row.id.is_empty() {
        row.sender
    } else {
        row.id
    };
    InboxLine {
        stage,
        author,
        profile,
        refresh,
        photos,
        media,
        sticker,
        facts: !row.mine && !row.event && stage == Stage::Sent && row.shown && words,
    }
}

calls! {
    now {
        /// The chat and its unread arrow share a single newest-first snapshot.
        pub fn inbox_senders(rows: Vec<PanelSender>) -> InboxSenders {
            let incoming = rows.iter().enumerate().filter_map(|(i, row)| (!row.mine).then_some(i as u32)).collect();
            InboxSenders { author: super::panel_self(rows), incoming }
        }
        pub fn inbox_line(row:InboxLineInput)->InboxLine{line(row)}
        pub fn inbox_reaction(mine:Vec<&str>,chosen:&str)->Option<String>{
            let key=crate::linked::bare(chosen);
            mine.into_iter().find(|emoji|crate::linked::bare(emoji)==key).map(String::from)
        }
        pub fn inbox_reactions(mine:Vec<&str>,choices:Vec<String>)->Vec<String>{
            let keys: HashSet<_>=mine.into_iter().map(crate::linked::bare).collect();
            choices.into_iter().filter(|emoji|keys.contains(&crate::linked::bare(emoji))).collect()
        }
        pub fn inbox_mentions(workspace:bool,via:Option<&str>,original:bool,explicit:bool)->InboxMentions{
            if workspace || matches!(via,Some("discord"|"slack")){
                if original {InboxMentions::Provider}else{InboxMentions::None}
            }else if original&&explicit{InboxMentions::Explicit}else{InboxMentions::Handles}
        }
        pub fn inbox_ping(mine:bool,mentioned:bool,ids:Vec<&str>,me:&str,account:Option<&str>)->bool{
            if mine||mentioned{return !mine;}
            let member=format!("n:{me}");
            let handle=account.and_then(|a|a.strip_prefix('@')).map(|a|format!("u:{}",a.to_lowercase()));
            ids.into_iter().any(|id| if id.starts_with("n:"){ !me.is_empty() && id==member }
                else{handle.as_ref().is_some_and(|name|if id.starts_with("u:"){id.to_lowercase()==*name}else{id==name})})
        }
        pub fn inbox_mention_target(network:&str,team:&str,id:&str,connected:bool,synced:bool,hidden:bool)->Option<InboxTarget>{
            if !connected || !synced || hidden {return None;}
            let user=id.get(2..)?;
            if user.starts_with("role:"){return None;}
            let channel=user.strip_prefix("channel:").map(|id|if network=="discord"{format!("guild:{team}:{id}")}else{format!("{team}-{id}")});
            Some(InboxTarget{channel,user:user.into(),path:format!("profile:{team}:{user}")})
        }
        pub fn inbox_composer(text:&str,editing:bool,files:bool,sending:bool,later:bool)->InboxComposer{
            let words=!units::trim(text).is_empty();
            InboxComposer{enabled:(words||!editing&&files)&&!sending,schedule:later&&words}
        }
        /// The file picker and paste callback can outlive the limit check on the button.
        pub fn inbox_attachment_room(files: u32) -> bool {
            files < crate::open_chat::screen::LINKED_ATTACHMENT_LIMIT
        }
        /// Check the effective network again when the image editor hands back its file.
        pub fn inbox_can_create(state: InboxImageInput) -> bool {
            !state.sending && !state.editing && !state.recording && inbox_attachment_room(state.files)
                && !state.assistant && state.upload && state.emoji && (!state.thread || state.thread_files)
                && (!state.replying || state.workspace) && state.writable
        }
        /// A provider whose reply creates a thread must not turn a reaction into a new thread.
        pub fn inbox_quote_image(state: InboxQuoteInput) -> bool {
            state.reaction && !state.replying && state.files == 0 && !state.thread && state.reply
                && state.workspace && !(state.threads && state.reply_is_thread)
        }
        pub fn inbox_attach_as_reply(eligible: bool, reaction: bool, files: u32) -> bool {
            eligible && reaction && files == 0
        }
        pub fn inbox_edit_words(text:&str,original:&str,helper:bool)->Option<String>{
            let trimmed=units::trim(text);
            if trimmed.is_empty()||!helper && text==original{return None;}
            Some(if helper{trimmed}else{text}.into())
        }
        pub fn inbox_uploads(files:Vec<Option<InboxGenerated>>,text:&str,target:bool,stickers:bool,notify:bool,replying:bool)->InboxUploads{
            let stale=files.iter().flatten().any(|g|!g.same);
            let track=files.iter().enumerate().filter_map(|(i,g)|g.is_some().then_some(i as u32)).collect();
            let sticker=matches!(files.as_slice(),[Some(g)] if g.same&&!g.image)&&!target&&units::trim(text).is_empty()&&stickers;
            InboxUploads{stale,track,sticker,notify:notify&&replying}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{json, json::Json};
    #[test]
    fn image_choices_match_the_old_composer_and_recheck_file_counts() {
        let samples = Json::read(include_str!("../../vectors/inbox_images_dart.json")).unwrap();
        for (i, sample) in samples.list().unwrap().iter().enumerate() {
            // The first set exercises mixed providers. The second flips a single
            // field at a time on a writable, fully capable workspace.
            let mask = if i < 1024 { i as u64 * 1_327_217_885 + 0x8400 } else { 0x3e18 ^ (1 << ((i - 1024) / 16)) };
            let bit = |n: u32| mask & (1_u64 << n) != 0;
            let files = [0, 1, 9, 10, 11][i % 5];
            let create = inbox_can_create(InboxImageInput {
                sending: bit(0),
                editing: bit(1),
                recording: bit(2),
                files,
                upload: bit(3),
                emoji: bit(4),
                assistant: bit(5),
                thread: bit(6),
                thread_files: bit(7),
                replying: bit(8),
                workspace: bit(9),
                writable: bit(10),
            });
            let quote = inbox_quote_image(InboxQuoteInput {
                reaction: bit(11),
                replying: bit(8),
                files,
                thread: bit(6),
                reply: bit(12),
                workspace: bit(13),
                threads: bit(14),
                reply_is_thread: bit(15),
            });
            let bits = i64::from(create) + 2 * i64::from(quote) + 4 * i64::from(inbox_attachment_room(files));
            assert_eq!(sample.int(), Some(bits), "sample {i}");
        }
        assert!(inbox_attach_as_reply(true, true, 0));
        assert!(!inbox_attach_as_reply(true, true, 1));
        assert!(!inbox_attach_as_reply(true, false, 0));
        assert!(!inbox_attach_as_reply(false, true, 0));
    }

    fn input() -> InboxLineInput {
        InboxLineInput {
            mine: false,
            event: false,
            state: "sent".into(),
            text: String::new(),
            shown: true,
            sender: "some".into(),
            id: String::new(),
            reply: false,
            media: vec![],
        }
    }
    #[test]
    fn incoming_and_mixed_media_keep_source_order() {
        let senders = inbox_senders(
            [("a", false), ("", true), ("b", false), ("me", true)].into_iter().map(|(id, mine)| PanelSender { id: id.into(), mine }).collect(),
        );
        assert_eq!(senders.incoming, [0, 2]);
        assert_eq!(senders.author, "me");
        let media = ["video", "photo", "file", "photo", "photo", "audio"]
            .into_iter()
            .map(|kind| InboxLineMedia { kind: kind.into(), local: false, thumbnail: false, requested: false })
            .collect();
        let line = inbox_line(InboxLineInput { media, ..input() });
        assert_eq!(line.photos, [1, 3, 4]);
        assert_eq!(line.media, [0, 1, 2, 5]);
    }
    #[test]
    fn linked_line_and_composer_answers() {
        let samples = Json::read(include_str!("../../vectors/market_inbox_v1.json")).unwrap();
        for sample in samples.list().unwrap() {
            let r = sample.list().unwrap();
            let bit = |n: i64| r[1].int().unwrap() & n != 0;
            let answer = match r[0].str().unwrap() {
                "composer" => {
                    let text = if bit(1) { "x" } else { " " };
                    let view = inbox_composer(text, bit(2), bit(4), bit(8), bit(16));
                    let files = if bit(4) { vec![Some(InboxGenerated { image: false, same: true })] } else { vec![] };
                    let plan = inbox_uploads(files, text, bit(32), bit(64), false, false);
                    json!([view.enabled, view.schedule, plan.sticker])
                }
                "line" => {
                    let row = InboxLineInput {
                        mine: bit(1),
                        event: bit(2),
                        state: if bit(4) {
                            "failed"
                        } else if bit(8) {
                            "sending"
                        } else {
                            "sent"
                        }
                        .into(),
                        text: "Hi".into(),
                        shown: !bit(64),
                        id: if bit(16) { "id" } else { "" }.into(),
                        ..input()
                    };
                    let p = inbox_line(row);
                    json!([p.stage == Stage::Sent, p.facts, p.author, p.profile && bit(32)])
                }
                "media" => {
                    let bit = |n: i64| r[2].int().unwrap() & n != 0;
                    let media = InboxLineMedia { kind: r[1].str().unwrap().into(), local: bit(1), thumbnail: bit(2), requested: bit(4) };
                    let p = inbox_line(InboxLineInput { media: vec![media], ..input() });
                    let asks = inbox_line(InboxLineInput { text: if bit(8) { "GitHub" } else { "" }.into(), ..input() });
                    json!([asks.refresh || p.refresh, !p.photos.is_empty(), p.sticker])
                }
                "ping" => Json::from(inbox_ping(r[2].bool().unwrap(), false, vec![r[1].str().unwrap()], "me", Some("@Me"))),
                "mention" => Json::from(
                    inbox_mention_target(r[1].str().unwrap(), "team", r[2].str().unwrap(), true, true, false).map(|t| t.channel.unwrap_or(t.user)),
                ),
                "edit" => Json::from(inbox_edit_words(r[1].str().unwrap(), "hello", r[2].bool().unwrap())),
                other => panic!("{other}"),
            };
            assert_eq!(answer, *r.last().unwrap(), "{sample}");
        }
        assert_eq!(inbox_mentions(false, Some("slack"), false, true), InboxMentions::None);
        assert!(inbox_mention_target("slack", "team", "n:user", true, true, true).is_none());
        assert_eq!(inbox_reaction(vec!["❤️"], "❤").as_deref(), Some("❤️"));
        assert_eq!(inbox_reactions(vec!["❤"], vec!["❤️".into(), "x".into()]), ["❤️"]);
        let stale = inbox_uploads(vec![Some(InboxGenerated { same: false, image: false })], "", false, true, true, false);
        assert!(stale.stale && !stale.sticker && !stale.notify);
    }
}
