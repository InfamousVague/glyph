//! Chat maps and dashboard requests. Indices point into the original rows held by the screen.
use super::ahead;
use super::layout::{Layout, Options};
use super::sections::{self, Cut, Mark, Section};
use super::topics::{Ref, Topics};
use crate::json::Json;
use crate::{calls, wire};
use std::borrow::Cow;

wire! {
    pub struct RecapChatState {
        pub muted: bool,
        pub blocked: bool,
        pub archived: bool,
        pub snoozed: bool,
        pub deleted: bool,
        pub hidden: bool,
        pub held: bool,
        pub scam: bool,
        pub service: bool,
        pub away: bool,
    }
    pub struct RecapGridDefaults {
        pub preference:String,pub columns:i64,pub tallest:i64,pub narrowest:i64,pub feeds:u32,
    }
    pub struct TopicEdit {
        pub action:String,pub name:String,pub refs:Vec<Ref>,pub visible:Vec<Ref>,
        pub flag:bool,pub earlier:String,pub later:String,
    }
    pub struct TopicEditResult {pub save:Option<String>}
}

wire! {
    pub struct RecapTileSize {
        pub name:String,pub width:i64,pub height:i64,pub minimum:i64,
    }
    pub struct RecapTileOptions {
        pub title:String,pub hours:i64,pub density:String,pub tone:String,
        pub sources:Vec<String>,pub networks:Vec<String>,pub people:String,
        pub keywords:String,pub exclude:String,pub media:String,
    }
    pub struct RecapTile {
        pub name:String,pub instance:u32,pub x:i64,pub y:i64,pub width:i64,pub height:i64,
        pub options:RecapTileOptions,
    }
    pub struct RecapGrid {
        pub raw:String,pub rows:i64,pub slots:Vec<RecapTile>,
    }
    pub struct RecapMark<'a> {
        pub id: &'a str,
        pub at: i64,
        pub day: i32,
        pub who: &'a str,
        pub name: &'a str,
        pub mine: bool,
        pub text: &'a str,
        pub event: bool,
        pub hidden: bool,
    }
    /// A message as its chat is cut into sections. The id is needed only where there are bookmarks or folds.
    pub struct RecapCut<'a> {
        pub id: &'a str,
        pub at: i64,
        pub day: i32,
        pub who: &'a str,
        pub mine: bool,
        pub event: bool,
        pub asks: bool,
        pub words: Vec<&'a str>,
    }
    pub struct RecapRange {
        pub first: u32,
        pub end: u32,
        pub count: u32,
        pub group: u32,
    }
    pub struct RecapExcerpt {
        pub first: Option<u32>,
        pub last: Option<u32>,
        pub reply: Option<u32>,
    }
    pub struct RecapChunk {
        pub said: Vec<u32>,
        pub section: u32,
        pub text: String,
        pub worth: bool,
    }
}

fn read(marks: Vec<RecapMark>) -> Vec<Mark> {
    marks
        .into_iter()
        .map(|it| Mark {
            id: it.id,
            at: it.at,
            day: it.day,
            who: it.who,
            name: it.name,
            mine: it.mine,
            text: it.text,
            event: it.event,
            hidden: it.hidden,
        })
        .collect()
}

impl From<Options> for RecapTileOptions {
    fn from(o: Options) -> Self {
        Self {
            title: o.title,
            hours: o.hours,
            density: if o.density.is_empty() { "regular".into() } else { o.density },
            tone: if o.tone.is_empty() { "auto".into() } else { o.tone },
            sources: o.sources.into_iter().collect(),
            networks: o.networks.into_iter().collect(),
            people: o.people,
            keywords: o.keywords,
            exclude: o.exclude,
            media: o.media,
        }
    }
}

fn grid(page: Layout) -> RecapGrid {
    let raw = page.written();
    let rows = page.0.iter().map(|s| s.y + s.h).max().unwrap_or(0);
    let slots = page
        .0
        .into_iter()
        .map(|s| {
            let (name, instance) = s.key.split_once('-').unwrap_or((&s.key, "0"));
            RecapTile {
                name: name.into(),
                instance: instance.parse().unwrap_or_default(),
                x: s.x,
                y: s.y,
                width: s.w,
                height: s.h,
                options: s.options.into(),
            }
        })
        .collect();
    RecapGrid { raw, rows, slots }
}

calls! {
    now {
        /// The device's calendar resolves a skipped or repeated local time.
        pub fn recap_wall_time(text: &str, sent: i64, offset: i64) -> Option<i64> {
            super::front::wall_time(text, sent, offset)
        }
        pub fn recap_plan_valid(sent: i64, resolved: i64, hour: u32, actual: u32) -> bool {
            resolved > sent && actual == hour
        }
        pub fn recap_open_chat(input: RecapChatState) -> bool {
            let RecapChatState { muted, blocked, archived, snoozed, deleted, hidden, held, scam, service, away } = input;
            ahead::Closed{muted,blocked,archived,snoozed,deleted,hidden,held,scam,service,away}.may_read()
        }
        pub fn recap_topic_allowed(words: &str) -> bool {
            super::topics::may_be_in(words)
        }
        /// The caller resolves the references again from local messages only, immediately before the edit.
        pub fn recap_edit_topics(raw:&str,edit:TopicEdit)->Option<TopicEditResult> {
            let mut topics=Topics::read(raw)?;
            let TopicEdit{action,name,refs,visible,flag,earlier,later}=edit;
            let (name,action)=(name.as_str(),action.as_str());
            // Rebuild derived ids from the same six fields used by the saved format.
            let canonical=|items:Vec<Ref>|items.into_iter().map(|r|Ref::read(&r.written())).collect::<Option<Vec<_>>>();
            let refs=canonical(refs)?;
            let visible=canonical(visible)?;
            let now=|it:&Ref| visible.iter().find(|row|row.id==it.id).cloned();
            let ok=match (action,refs.as_slice()) {
                ("attach",[it])=>topics.attach(name,it.clone(),flag,&now),
                ("review",[it])=>topics.review(name,it.clone(),&now),
                ("confirm",[a,b])=>topics.confirm(name,a.clone(),b.clone(),flag,&now),
                ("destination",[it])=>topics.may_tell(name,&(earlier,later),it,&now),
                ("dismiss",[it])=>{topics.dismiss(name,&it.version);true},
                ("undo",[])=>{topics.undo(name);true},
                ("remove",[])=>{topics.remove(name);true},
                ("remove",[it])=>{topics.take_out(name,it);true},
                ("suggest",[])=>{topics.suggest(name,flag);true},
                _=>false
            };
            ok.then(||TopicEditResult{
                save:(action!="destination").then(||topics.written()).filter(|next|next!=raw),
            })
        }
        /// Oldest first, with the end index exclusive. Every message is told by what [recapAsks] and [recapSubjects] said of its
        /// text, which stays the same: keep both by the text, and a new message costs the reading of one.
        pub fn recap_ranges(marks: Vec<RecapCut>, turns: bool, bookmarks: Vec<&str>, folds: Vec<Vec<String>>) -> Vec<RecapRange> {
            let marks: Vec<_> = marks.into_iter().map(|it| Cut {
                id: it.id, at: it.at, day: it.day, who: it.who, mine: it.mine, event: it.event, asks: it.asks,
                words: it.words.into_iter().map(Cow::Borrowed).collect(),
            }).collect();
            sections::cut_sections(&marks, turns, &bookmarks.into_iter().collect(), &folds)
                .into_iter().map(|it|RecapRange{ first:it.from as u32, end:it.to as u32, count:it.count as u32, group:it.group }).collect()
        }
        /// Whether each of these texts ends on a question.
        pub fn recap_asks(texts: Vec<&str>) -> Vec<bool> {
            texts.into_iter().map(super::asked::ends_asking).collect()
        }
        /// What each of these texts is about. Asked for the newest [recapRead] messages alone.
        pub fn recap_subjects(texts: Vec<&str>) -> Vec<Vec<String>> {
            texts.into_iter().map(sections::subjects).collect()
        }
        pub fn recap_read() -> u32 {
            sections::READ as u32
        }
        pub fn recap_excerpt(marks: Vec<RecapMark>) -> RecapExcerpt {
            let marks=read(marks);
            let span=Section{from:0,to:marks.len(),count:marks.len(),group:0};
            let (first,last)=sections::quotes(&marks,&span);
            let reply=sections::reply(&marks,&span);
            RecapExcerpt{first:first.map(|i|i as u32), last:last.map(|i|i as u32), reply:reply.map(|i|i as u32)}
        }
        pub fn recap_chunks(marks: Vec<RecapMark>, ranges: Vec<RecapRange>) -> Vec<RecapChunk> {
            let ranges:Vec<_>=ranges.into_iter().map(|it|Section{from:it.first as usize,to:it.end as usize,count:it.count as usize,group:it.group}).collect();
            if ranges.iter().any(|it|it.from>it.to || it.to>marks.len()) {return Vec::new();}
            let marks = read(marks);
            sections::chunks(&marks, &ranges).into_iter().map(|it| {
                let span = &ranges[it.section];
                let said = (span.from..span.to).filter(|i| sections::spoken(&marks[*i]))
                    .map(|i| (marks.len() - 1 - i) as u32).collect();
                RecapChunk { section: it.section as u32, text: it.text, worth: it.worth, said }
            }).collect()
        }
        pub fn recap_words(text: &str) -> Vec<String> {
            sections::words(text)
        }
        pub fn recap_folds(raw: &str) -> Vec<Vec<String>> {
            sections::folds(raw)
        }
        pub fn recap_takes(layout: &str, kind: &str) -> bool {
            Layout::read(layout).is_some_and(|it| it.takes(kind))
        }
        pub fn recap_grid_defaults() -> RecapGridDefaults {
            use super::layout::{KEY,COLUMNS,TALLEST,NARROWEST,FEEDS};
            RecapGridDefaults{ preference:KEY.into(),columns:COLUMNS,tallest:TALLEST,narrowest:NARROWEST,feeds:FEEDS as u32 }
        }
        pub fn recap_sizes()->Vec<RecapTileSize>{
            super::layout::PARTS.into_iter().map(|(name,width,height,minimum)|RecapTileSize{name:name.into(),width,height,minimum}).collect()
        }
        pub fn recap_tile_options(raw:&str)->RecapTileOptions {
            Options::read(&Json::read(raw).unwrap_or_default()).into()
        }
        pub fn recap_tile_data(options:RecapTileOptions)->String {
            let o=options;
            let values=Options{title:o.title,hours:o.hours,density:if o.density=="regular"{String::new()}else{o.density},
                tone:if o.tone=="auto"{String::new()}else{o.tone},sources:o.sources.into_iter().collect(),networks:o.networks.into_iter().collect(),
                people:o.people,keywords:o.keywords,exclude:o.exclude,media:o.media,..Options::default()};
            Json::Map(values.written()).to_string()
        }
        pub fn recap_grid(layout:&str,action:&str,key:&str,x:i64,y:i64,minimum:i64,options:&str)->Option<RecapGrid>{
            if matches!(action,"daily"|"community"){return Some(grid(Layout::usual(action=="community")));}
            Some(grid(edit_layout(layout,action,key,x,y,minimum,options)?))
        }
    }
}

fn edit_layout(layout: &str, action: &str, key: &str, x: i64, y: i64, minimum: i64, options: &str) -> Option<Layout> {
    let mut page = Layout::read(layout)?;
    match action {
        "configure" => page.configure(key, Options::read(&Json::read(options)?)),
        "remove" => page.remove(key),
        "once" if !page.0.iter().any(|s| s.key == key) => page.add(key),
        "add" => page.add(key),
        "move" => page = page.shift(key, x, y),
        "reorder" => page = page.reorder(key, y),
        "resize" => page = page.resize(key, x, y, minimum),
        _ => {}
    }
    Some(page)
}

#[test]
fn plans_resolve_in_the_device_calendar_across_both_clock_changes() {
    let cases = Json::read(include_str!("../../vectors/host_policy_0166.json")).unwrap();
    for row in cases.get("times").unwrap().list().unwrap() {
        let [text, sent, offset, expected, hour, resolved, actual] = row.list().unwrap() else { panic!() };
        let sent = sent.int().unwrap();
        let wall = recap_wall_time(text.str().unwrap(), sent, offset.int().unwrap());
        let at = wall.and_then(|w| {
            let asked = w.div_euclid(3_600_000).rem_euclid(24);
            assert_eq!(hour.int(), Some(asked));
            let resolved = resolved.int().unwrap();
            recap_plan_valid(sent, resolved, asked as u32, actual.int().unwrap() as u32).then_some(resolved)
        });
        assert_eq!(at, expected.int(), "{row}");
    }
}
