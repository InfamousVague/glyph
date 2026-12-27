//! Choose rows by their position in the device snapshot. A row id is only meaningful
//! to its own provider. Photos, files, people and navigation handles stay there.
use super::day::{self, Card, Chat, Line, Of, Said};
use super::requests::RecapSource;
use super::{asked, names_in};
use crate::json::Json;
use crate::{calls, names, wire};
use std::collections::HashSet;

names! {
    pub enum RecapCaption { Body, Missing, Sticker, Picture, Video, Audio, File, Empty }
    pub enum RecapByline { You, Sender, Title, Blank, Address }
    pub enum RecapImage { Thumb, Original, None }
    pub enum RecapFocus { Remove, Keep, Remember, Request }
}
wire! {
    pub struct RecapLinkedCaption {
        pub caption: RecapCaption,
        pub text: String,
    }
    pub struct RecapPhoneMessage {
        pub mine:bool,pub address:String,pub body:bool,pub missing:bool,pub parts:Vec<RecapPhonePart>,
    }
    pub struct RecapPhonePart {pub mime:String,pub name:Option<String>}
    pub struct RecapPhoneLine {
        pub person:Option<u32>,pub caption:RecapCaption,pub assets:Vec<RecapPhoneAsset>,
    }
    pub struct RecapPhoneAsset {pub kind:String,pub part:bool}
    pub struct RecapAttribution {
        pub mine:bool,pub named:bool,pub mentioned:bool,pub mentions:Vec<String>,pub media:Vec<RecapMedium>,
    }
    pub struct RecapMedium {pub kind:String,pub thumb:bool}
    pub struct RecapIllustration {pub kind:String,pub image:RecapImage}
    pub struct RecapCredit {pub byline:RecapByline,pub tagged:bool,pub assets:Vec<RecapIllustration>}
    pub struct RecapChatRows<'a> {
        pub network: &'a str,
        pub source: &'a str,
        pub title: &'a str,
        pub at: i64,
        pub unread: u32,
        pub mentions: u32,
        pub snippet: bool,
        pub since: i64,
        pub rows: Vec<RecapStamp>,
    }
    pub struct RecapStamp {
        pub at: i64,
        pub mine: bool,
        pub unread: bool,
        pub tagged: bool,
        pub blocked: bool,
        pub event: bool,
        pub thread: Option<String>,
        pub empty: bool,
    }
    pub struct RecapSelection {
        pub key: String,
        pub title: String,
        pub rows: Vec<u32>,
        pub snippet: bool,
        pub count: u32,
        pub unread: u32,
        pub mentioned: bool,
        pub mention: Option<u32>,
        pub newest: Option<u32>,
        pub last: i64,
    }
    pub struct RecapCluster {
        pub room: String,
        pub name: String,
        pub last: i64,
        pub count: u32,
        pub unread: u32,
        pub ping: Option<i64>,
        pub times: Vec<i64>,
    }
    pub struct RecapGroup {
        pub circle: u32,
        pub target: u32,
        pub place: String,
        pub rows: Vec<u32>,
        pub count: u32,
        pub unread: u32,
        pub last: i64,
    }
    pub struct RecapEdits {
        pub known: Vec<String>,
        pub previous: Vec<String>,
        pub choices: Vec<RecapVisibility>,
    }
    pub struct RecapSources {
        pub changed: bool,
        pub enabled: String,
        pub hidden: String,
        pub ids: Vec<String>,
        pub raw: String,
    }
    pub struct RecapVisibility {
        pub id: String,
        pub shown: bool,
    }
    pub struct RecapDemand {
        pub worth: bool,
        pub local: bool,
        pub desktop: bool,
        pub focused: bool,
        pub replied: bool,
        pub refresh: bool,
    }
    pub struct RecapProgress {
        pub done: u32,
        pub total: u32,
        pub sentence: Option<u32>,
        pub reply: Option<u32>,
        pub finished: bool,
        pub thinking: bool,
        pub refresh: bool,
    }
}

fn chat(source: String, title: String) -> Chat {
    Chat {
        source,
        title,
        network: String::new(),
        of: Of::Chat,
        place: String::new(),
        known: true,
        pinned: false,
        photo: None,
        at: 0,
        row: None,
        unread: 0,
        mentions: 0,
    }
}

fn position(id: Option<&str>) -> Option<u32> {
    id?.parse().ok()
}

impl From<Card> for RecapSelection {
    fn from(card: Card) -> Self {
        let linked = matches!(card.chat.network.as_str(), "slack" | "discord");
        Self {
            key: card.key(),
            title: card.name(),
            rows: card.lines.iter().filter_map(|it| position(it.id.as_deref())).collect(),
            snippet: card.lines.first().is_some_and(|it| it.id.is_none()),
            count: card.count as u32,
            unread: card.unread as u32,
            mentioned: card.mentioned,
            mention: card.mention.as_ref().and_then(|it| position(it.id.as_deref())),
            newest: position(card.newest.as_deref()).filter(|_| linked),
            last: card.last,
        }
    }
}

calls! {
    now {
        /// Both the day and week put the same plain words into a transcript.
        pub fn recap_plain(text: &str) -> String {
            crate::text::recap::tidy(&crate::text::format::plain(text))
        }
        /// Use the first attachment only when the unformatted message is blank.
        pub fn recap_linked_caption(text: &str, first: Option<&str>) -> RecapLinkedCaption {
            use RecapCaption::*;
            let text = crate::text::units::trim(text);
            if !text.is_empty() {
                return RecapLinkedCaption { caption: Body, text: recap_plain(text) };
            }
            let caption = match first {
                Some("photo") => Picture,
                Some("sticker") => Sticker,
                Some("video") => Video,
                Some("audio") => Audio,
                Some(_) => File,
                None => Empty,
            };
            RecapLinkedCaption { caption, text: String::new() }
        }
        /// Rows are oldest first for every source, including texts. Only metadata crosses here.
        pub fn recap_select(input: RecapChatRows) -> Vec<RecapSelection> {
            let RecapChatRows { network, source, title, at, unread, mentions, snippet, since, rows } = input;
            let mut chat=chat(source.into(),title.into());
            chat.network=network.into();
            chat.at=at;
            chat.unread=unread as usize;
            chat.mentions=mentions as usize;
            chat.row=snippet.then(||Line {at,text:".".into(),..Line::default()});
            let said:Vec<_>=rows.into_iter().enumerate().filter(|(_,m)|!m.event).map(|(i,m)| Said{
                blocked:m.blocked, unread:m.unread,
                line:Line {id:Some(i.to_string()), at:m.at,mine:m.mine,tagged:m.tagged,thread:m.thread,
                    text:if m.empty {String::new()}else{".".into()},..Line::default()}
            }).collect();
            let cards=match network {
                "text"=>day::text(&chat,&said,since).into_iter().collect(),
                "space"=>day::space(&chat,&said,since).into_iter().collect(),
                _=>day::linked(&chat,&said,network=="slack",since),
            };
            cards.into_iter().map(RecapSelection::from).collect()
        }
        /// Combine active rooms once across circles and choose the room to open for each.
        pub fn recap_groups(circles:Vec<Vec<RecapCluster>>)->Vec<RecapGroup>{
            let mut targets=std::collections::HashMap::new();
            let mut running=0u32;
            let groups=circles.into_iter().enumerate().map(|(i,rooms)| {
                let cards=rooms.into_iter().enumerate().map(|(j,room)| {
                    let key=format!("space:{}",room.room);
                    targets.entry(key.clone()).or_insert(j as u32);
                    let mut card=Card::quiet(chat(key,room.name));
                    card.last=room.last;
                    card.unread=room.unread as usize;
                    card.count=room.count as usize;
                    card.mention=room.ping.map(|at|Line{at,..Line::default()});
                    card.mentioned=card.mention.is_some();
                    card.lines=room.times.into_iter().map(|at|{
                        let id=running.to_string();
                        running+=1;
                        Line{at,id:Some(id),..Line::default()}
                    }).collect();
                    card
                }).collect();
                (i.to_string(),String::new(),cards)
            }).collect();
            day::circles(groups).into_iter().map(|card|RecapGroup {
                circle:position(Some(&card.chat.source)).unwrap_or_default(), target:targets[&card.opens],
                place:card.chat.place, count:card.count as u32, unread:card.unread as u32, last:card.last,
                rows:card.lines.iter().filter_map(|it|position(it.id.as_deref())).collect(),
            }).collect()
        }
        /// Only the public room id or workspace key belongs in a preference.
        /// A choice applies only to a currently listed source. Keep old
        /// exclusions for temporarily inaccessible rooms, even if the list
        /// changed while the source picker was open.
        pub fn recap_sources(community:&str,raw:&str,edits:Option<RecapEdits>)->RecapSources {
            let (enabled,hidden)=day::page_keys(community);
            let mut ids=names_in(raw);
            let changed=edits.is_some_and(|edits|{
                let known:HashSet<_>=edits.known.into_iter().collect();
                for change in edits.choices {
                    if !known.contains(&change.id){continue}
                    if change.shown {ids.remove(&change.id);} else {ids.insert(change.id);}
                }
                ids!=edits.previous.into_iter().collect()
            });
            let raw=Json::List(ids.iter().cloned().map(Json::from).collect()).to_string();
            RecapSources{changed,enabled,hidden,ids:ids.into_iter().collect(),raw}
        }
        pub fn recap_writers(lines:Vec<RecapSource>)->Vec<String>{
            let mut seen=HashSet::new();
            lines.iter().rev().filter(|l|!l.mine && !l.who.is_empty() && seen.insert(l.who)).map(|l|l.who.to_owned()).collect()
        }
        pub fn recap_worth(lengths:Vec<u32>)->bool {
            day::worth(lengths.len(),lengths.iter().map(|n|*n as usize))
        }
        pub fn recap_tail(count:u32,most:u32,summary:bool)->u32 {
            count.saturating_sub(if summary {most.min(asked::MOST as u32)}else{most})
        }
        /// Use the same media classification as the SMS reader. Only the first
        /// part contributes a fallback caption, but all parts can be opened.
        pub fn recap_phone_lines(people:Vec<&str>,heic:bool,rows:Vec<RecapPhoneMessage>)->Vec<RecapPhoneLine>{
            use crate::texts::adapter::sms_media;
            use RecapCaption::*;
            rows.into_iter().map(|row|{
                let person=if row.mine {None} else {super::sources::person(&row.address,&people)};
                let mut caption=if row.body {Body} else if row.missing {Missing} else {Empty};
                let assets=row.parts.into_iter().enumerate().map(|(i,a)|{
                    let m=sms_media(&a.mime,a.name.as_deref(),heic);
                    if i==0 && caption==Empty {
                        caption=if m.sticker {Sticker} else if m.image {Picture}
                        else if m.video {Video} else if m.audio {Audio} else {File};
                    }
                    let kind=if m.image {"photo"}else if m.video {"video"}else{"file"};
                    RecapPhoneAsset{kind:kind.into(),part:m.image}
                }).collect();
                RecapPhoneLine{person,caption,assets}
            }).collect()
        }
        /// Day cards omit unknown names in a group. The weekly transcript
        /// uses the provider id to distinguish unnamed authors. Attachment
        /// paths and translated names stay on the device.
        pub fn recap_credits(weekly:bool,group:bool,me:Option<&str>,rows:Vec<RecapAttribution>)->Vec<RecapCredit>{
            let me=me.filter(|who|!who.is_empty());
            rows.into_iter().map(|row|{
                let byline=if row.mine {RecapByline::You}
                    else if row.named {RecapByline::Sender}
                    else if !group {RecapByline::Title}
                    else if weekly {RecapByline::Address}
                    else {RecapByline::Blank};
                let tagged=row.mentioned || me.is_some_and(|id|row.mentions.iter().any(|who|who==id));
                let assets=row.media.into_iter().map(|medium|{
                    let kind=if medium.kind=="sticker" {"photo".to_owned()} else {medium.kind};
                    let image=if medium.thumb {RecapImage::Thumb}
                        else if kind=="photo" {RecapImage::Original} else {RecapImage::None};
                    RecapIllustration{kind,image}
                }).collect();
                RecapCredit{byline,tagged,assets}
            }).collect()
        }
        /// Each visible control owns one request, even when two controls
        /// are watching the same reply. A null last author also covers blur.
        pub fn recap_focus(gone:bool,last_mine:Option<bool>,same:bool,cached:bool)->RecapFocus {
            if gone || !super::sources::recap_offer_replies(last_mine) {RecapFocus::Remove}
            else if same {RecapFocus::Keep}
            else if cached {RecapFocus::Remember}
            else {RecapFocus::Request}
        }
        /// A local attempt counts even on a null result. A desktop answer
        /// covers the same work, but never answers a request for replies.
        pub fn recap_progress(cards:Vec<RecapDemand>,model:bool,making:bool)->RecapProgress {
            let mut plan=RecapProgress{done:0,total:0,sentence:None,reply:None,finished:false,thinking:false,refresh:false};
            for (i,c) in cards.into_iter().enumerate() {
                if c.worth {
                    plan.total+=1;
                    if c.local || c.desktop {plan.done+=1;}
                    else if model && plan.sentence.is_none(){
                        plan.sentence=Some(i as u32);
                        plan.refresh=c.refresh;
                    }
                }
                if c.focused && !c.replied && plan.reply.is_none(){plan.reply=Some(i as u32);}
            }
            plan.finished=model && plan.sentence.is_none() && plan.reply.is_none();
            plan.thinking=making && plan.sentence.is_some();
            plan
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;
    use crate::recaps::tests::{n, s};
    #[test]
    fn transcript_lines_match_released_plain_text_and_first_attachment_choices() {
        use RecapCaption::*;
        let data = Json::read(include_str!("../../vectors/recap_lines_0166.json")).unwrap();
        for row in data.get("rows").unwrap().list().unwrap() {
            let [text, first, answer] = row.list().unwrap() else { panic!() };
            let line = recap_linked_caption(s(text), first.str());
            let words = match line.caption {
                Body => line.text.as_str(),
                Picture => "Picture",
                Sticker => "Sticker",
                Video => "Video",
                Audio => "Audio",
                File => "File",
                Empty => "",
                Missing => panic!(),
            };
            assert_eq!(words, s(answer));
        }
        for row in data.get("lines").unwrap().list().unwrap() {
            let [text, answer] = row.list().unwrap() else { panic!() };
            assert_eq!(recap_plain(s(text)), s(answer));
        }
    }

    #[test]
    fn only_listed_sources_can_change() {
        let data = include_str!("../../vectors/recap_sources_v2.txt");
        for (mask, line) in data.lines().enumerate() {
            let b = |n: usize| mask & (1usize << n) != 0;
            let mut row = line.split('|');
            let raw = row.next().unwrap();
            let original = recap_sources("team", raw, None);
            assert!(!original.changed);
            let known = ["a", "b"].into_iter().enumerate().filter(|(i, _)| b(i + 3)).map(|(_, id)| id.to_owned()).collect();
            let choices = [("a", b(5)), ("b", b(6)), ("hidden", true), ("unknown", false)]
                .into_iter()
                .map(|(id, shown)| RecapVisibility { id: id.into(), shown })
                .collect();
            let result = recap_sources("team", raw, Some(RecapEdits { previous: original.ids, known, choices }));
            assert_eq!(row.next().unwrap(), result.changed.to_string());
            assert_eq!(row.next().unwrap(), result.raw);
        }
    }

    #[test]
    fn replay_phone_captions_and_authors() {
        use RecapCaption::*;
        for (mask, expected) in include_str!("../../vectors/recap_phone_lines_v1.txt").lines().enumerate() {
            let b = |n: usize| mask & (1usize << n) != 0;
            let people = if b(2) { vec!["A"] } else { vec!["A", "B"] };
            let (mime, name) = [("image/png", "p"), ("image/png", "ghost-sticker.png"), ("video/mp4", "v"), ("audio/ogg", "a")][mask >> 5];
            let row = RecapPhoneMessage {
                mine: b(0),
                address: if b(1) { "A" } else { "Z" }.into(),
                body: b(3),
                missing: b(4),
                parts: vec![RecapPhonePart { mime: mime.into(), name: Some(name.into()) }],
            };
            let p = recap_phone_lines(people, true, vec![row]).pop().unwrap();
            let who = if b(0) {
                "you"
            } else if p.person.is_some() {
                "name"
            } else {
                "address"
            };
            let caption = match p.caption {
                Body => "body",
                Missing => "missing",
                Sticker => "sticker",
                Picture => "picture",
                Video => "video",
                Audio => "audio",
                File => "file",
                Empty => "empty",
            };
            let asset = &p.assets[0];
            assert_eq!(expected, format!("{who}|{caption}|{}|{}", asset.kind, asset.part));
        }
    }

    #[test]
    fn replay_linked_card_authors_and_assets() {
        let mut data = include_str!("../../vectors/recap_event_v1.txt").lines();
        for mask in 0..256usize {
            let b = |n: usize| mask & (1usize << n) != 0;
            let me = if b(4) {
                Some("me")
            } else if b(5) {
                Some("")
            } else {
                None
            };
            let mentions = if b(6) { vec!["other".into(), "me".into(), "".into()] } else { vec!["other".into()] };
            let row = RecapAttribution { mine: b(0), named: b(1), mentioned: b(7), mentions, media: vec![] };
            let p = recap_credits(b(3), b(2), me, vec![row]).pop().unwrap();
            let who = match p.byline {
                RecapByline::You => "you",
                RecapByline::Sender => "person",
                RecapByline::Title => "title",
                RecapByline::Blank => "blank",
                RecapByline::Address => "address",
            };
            assert_eq!(data.next().unwrap(), format!("{who}|{}", p.tagged));
        }
        let mut media = vec![];
        for kind in ["photo", "sticker", "video", "audio", "file", "link", ""] {
            for thumb in [false, true] {
                media.push(RecapMedium { kind: kind.into(), thumb });
            }
        }
        let row = RecapAttribution { mine: false, named: false, mentioned: false, mentions: vec![], media };
        for asset in recap_credits(false, true, None, vec![row]).pop().unwrap().assets {
            let path = match asset.image {
                RecapImage::Thumb => "small",
                RecapImage::Original => "full",
                RecapImage::None => "null",
            };
            assert_eq!(data.next().unwrap(), format!("{}|{path}", asset.kind));
        }
        assert!(data.next().is_none());
    }

    #[test]
    fn replay_focus_and_waiting() {
        for (mask, row) in include_str!("../../vectors/recap_queue_v1.txt").lines().enumerate() {
            let has = |n: usize| mask & (1usize << n) != 0;
            let focus = recap_focus(has(0), has(1).then(|| !has(2)), has(3), has(4));
            let action = match focus {
                RecapFocus::Remove => "remove",
                RecapFocus::Keep => "keep",
                RecapFocus::Remember => "remember",
                RecapFocus::Request => "request",
            };
            let p = recap_progress(
                vec![RecapDemand { worth: has(0), local: has(1), desktop: has(2), focused: has(3), replied: has(4), refresh: has(7) }],
                has(5),
                has(6),
            );
            assert_eq!(
                row,
                format!("{mask}|{action}|{}|{}|{}|{}|{}|{}", p.sentence.is_some(), p.reply.is_some(), p.done == 1, p.thinking, p.refresh, p.finished)
            );
        }
    }

    #[test]
    fn only_the_chosen_sentence_bypasses_cache() {
        let waiting = |refresh| RecapDemand { worth: true, local: false, desktop: false, focused: true, replied: false, refresh };
        let p = recap_progress(vec![waiting(false), waiting(true)], true, true);
        assert_eq!(p.sentence, Some(0));
        assert_eq!(p.reply, Some(0));
        assert!(!p.refresh);
        assert!(p.thinking);
        assert!(!p.finished);
    }

    #[test]
    fn dart_rows() {
        // Original _textCard and _conversations with a fixed snippet and 168 histories.
        // Each row carries time, mine/unread/tagged/event/blocked/empty bits and thread.
        let cases = Json::read(include_str!("../../vectors/recaps_rows_v1.json")).unwrap();
        for case in cases.list().unwrap() {
            let [net, unread, mentions, items, expected] = case.list().unwrap() else { panic!() };
            let net = s(net);
            let rows = items
                .list()
                .unwrap()
                .iter()
                .map(|row| {
                    let [at, flags, thread] = row.list().unwrap() else { panic!() };
                    let bits = n(flags);
                    let mine = bits & 1 != 0;
                    RecapStamp {
                        at: at.int().unwrap(),
                        mine,
                        unread: bits & 2 != 0,
                        tagged: net != "text" && bits & 4 != 0,
                        event: bits & 8 != 0,
                        blocked: !mine && bits & 16 != 0,
                        empty: bits & 32 != 0,
                        thread: thread.str().map(str::to_owned),
                    }
                })
                .collect();
            let source = if net == "text" { "text:1".into() } else { format!("net:{net}:c") };
            let cards = recap_select(RecapChatRows {
                network: net,
                source: &source,
                title: "chat",
                at: 111,
                unread: n(unread) as u32,
                mentions: n(mentions) as u32,
                snippet: true,
                since: 90,
                rows,
            });
            let got = Json::List(
                cards
                    .into_iter()
                    .map(|c| {
                        let ping = c.mention.map(|i| items.list().unwrap()[i as usize].list().unwrap()[0].clone());
                        json!([
                            c.key,
                            c.unread as i64,
                            c.count as i64,
                            c.last,
                            Json::List(c.rows.into_iter().map(|i| Json::from(i as i64)).collect()),
                            c.mentioned,
                            ping,
                            c.newest.map(i64::from),
                            c.snippet
                        ])
                    })
                    .collect(),
            );
            assert_eq!(got, *expected, "{case:?}");
        }
    }
}
