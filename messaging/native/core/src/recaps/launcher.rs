//! The device gives the local rows it may show. Only the sheet is sent to the launcher.
use super::day::{Card, Chat, File, Line, Of};
use super::layout::Layout;
use super::widgets::{self, Around};
use crate::json::{Json, Map};
use crate::{calls, wire};

wire! {
    pub struct RecapSheetInput<'a> {
        pub owner: Option<&'a str>,
        pub now: i64,
        pub offset: i64,
        pub layout: &'a str,
        pub kinds: Vec<String>,
        pub cards: Vec<RecapCard>,
        pub quiet: Vec<RecapCard>,
        pub drafts: Vec<RecapDraft>,
        pub rooms: Vec<RecapRoom>,
        pub spaces: Vec<RecapSpace>,
        pub later: Vec<RecapLater>,
        pub reminders: Vec<RecapReminder>,
        pub changes: Vec<RecapChanged>,
        pub calls: Vec<RecapCall>,
        pub networks: Vec<RecapNetwork>,
        pub scheduled: &'a str,
        pub thread: &'a str,
    }
    pub struct RecapFile {
        pub kind: String,
        pub name: String,
        pub drawn: bool,
    }
    pub struct RecapEvent {
        pub id: Option<String>,
        pub at: i64,
        pub mine: bool,
        pub who: String,
        pub text: String,
        pub bare: bool,
        pub tagged: bool,
        pub reply: Option<String>,
        pub thread: Option<String>,
        pub files: Vec<RecapFile>,
        pub room: Option<String>,
        pub space: String,
    }
    pub struct RecapCard {
        pub source: String,
        pub network: String,
        pub kind: String,
        pub title: String,
        pub place: String,
        pub known: bool,
        pub pinned: bool,
        pub photo: Option<String>,
        pub at: i64,
        pub snippet: String,
        pub unread: u32,
        pub mentioned: bool,
        pub count: u32,
        pub lines: Vec<RecapEvent>,
        pub opens: String,
        pub summary: Option<String>,
    }
    pub struct RecapDraft {
        pub source: String,
        pub space: Option<String>,
        pub text: String,
        pub chat: Option<String>,
        pub id: Option<String>,
    }
    pub struct RecapRoom {
        pub id: String,
        pub name: String,
        pub people: Vec<String>,
    }
    pub struct RecapSpace {
        pub room: String,
        pub name: String,
        pub unread: u32,
        pub source: String,
        pub place: String,
    }
    pub struct RecapLater {
        pub id: String,
        pub who: String,
        pub text: String,
        pub at: i64,
    }
    pub struct RecapReminder {
        pub chat: String,
        pub message: String,
        pub at: i64,
    }
    pub struct RecapChanged {
        pub topic: String,
        pub version: String,
        pub first_chat: String,
        pub first_id: String,
        pub last_chat: String,
        pub last_id: String,
    }
    pub struct RecapSpeech {
        pub start: i64,
        pub end: i64,
        pub who: String,
        pub text: String,
    }
    pub struct RecapCall {
        pub id: String,
        pub name: String,
        pub at: i64,
        pub seconds: i64,
        pub mark: Option<i64>,
        pub lines: Vec<RecapSpeech>,
    }
    pub struct RecapNetwork {
        pub id: String,
        pub name: String,
    }
    pub struct RecapSheet {
        pub data: String,
        pub actions: String,
    }
}

impl From<RecapEvent> for Line {
    fn from(it: RecapEvent) -> Self {
        Self {
            id: it.id,
            at: it.at,
            mine: it.mine,
            who: it.who,
            text: it.text,
            bare: it.bare,
            tagged: it.tagged,
            reply_to: it.reply,
            thread: it.thread,
            space: it.room.map(|room| (room, it.space)),
            files: it.files.into_iter().map(|it| File { kind: it.kind, name: it.name, drawn: it.drawn }).collect(),
        }
    }
}

impl From<RecapCard> for Card {
    fn from(it: RecapCard) -> Self {
        let of = match it.kind.as_str() {
            "dm" => Of::Dm,
            "circle" => Of::Circle,
            _ => Of::Chat,
        };
        let row = (!it.snippet.is_empty()).then(|| Line { at: it.at, text: it.snippet, ..Line::default() });
        let chat = Chat {
            source: it.source,
            network: it.network,
            of,
            title: it.title,
            place: it.place,
            known: it.known,
            pinned: it.pinned,
            photo: it.photo,
            at: it.at,
            row,
            unread: it.unread as usize,
            mentions: usize::from(it.mentioned),
        };
        let lines: Vec<Line> = it.lines.into_iter().map(Line::from).collect();
        let mention = lines.iter().rev().find(|it| it.tagged).cloned();
        Self {
            chat,
            thread: None,
            lines,
            count: it.count as usize,
            unread: it.unread as usize,
            mentioned: it.mentioned,
            mention,
            last: it.at,
            opens: it.opens,
            newest: None,
        }
    }
}

calls! {
    now {
        /// Addresses of rows stay with the app, separate from the sheet of public display data.
        pub fn recap_sheet(input: RecapSheetInput) -> RecapSheet {
            let RecapSheetInput {
                owner, now, offset, layout, kinds, cards, quiet, drafts, rooms, spaces, later, reminders, changes, calls, networks, scheduled, thread
            } = input;
            let layout=Layout::read(layout);
            let said=cards.iter().filter_map(|it| Some((it.source.clone(),it.summary.clone()?))).collect();
            let day:Vec<Card>=cards.into_iter().map(Card::from).collect();
            let quiet:Vec<Card>=quiet.into_iter().map(Card::from).collect();
            let around=Around {
                owner,now,here:&|_|offset,layout:layout.as_ref(),day:&day,quiet:&quiet,said,
                drafts:drafts.into_iter().map(|it|widgets::Draft{source:it.source,space:it.space,text:it.text,copy:it.chat.zip(it.id)}).collect(),
                rooms:rooms.into_iter().map(|it|widgets::Room{id:it.id,name:it.name,people:it.people}).collect(),
                spaces:spaces.into_iter().map(|it|widgets::Space{room:it.room,name:it.name,unread:it.unread as usize,source:it.source,place:it.place}).collect(),
                later:later.into_iter().map(|it|widgets::Later{id:it.id,who:it.who,text:it.text,at:it.at}).collect(),
                follow_ups:reminders.into_iter().map(|it|(it.chat,it.message,it.at)).collect(),
                changed:changes.into_iter().map(|it|widgets::Changed{topic:it.topic,version:it.version,before:(it.first_chat,it.first_id),after:(it.last_chat,it.last_id)}).collect(),
                calls:calls.into_iter().map(|it|widgets::Call{id:it.id,name:it.name,at:it.at,seconds:it.seconds,mark:it.mark,lines:it.lines.into_iter().map(|line|(line.start,line.end,line.who,line.text)).collect()}).collect(),
                networks:networks.into_iter().map(|it|(it.id,it.name)).collect(),
                words:(scheduled,thread),
            };
            let sheet=widgets::sheet(&around,&kinds.into_iter().collect());
            RecapSheet{data:Json::Map(sheet.is).to_string(),actions:Json::Map(Map(sheet.opens.into_iter().collect())).to_string()}
        }
    }
}
