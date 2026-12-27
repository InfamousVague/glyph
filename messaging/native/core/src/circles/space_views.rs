//! Decisions shared by the spaces tab, the open floor and blend drawers.
use crate::shared_files::screen::{files_sticker as sticker, files_text_limits};
use crate::{calls, names, text::units, wire};
use std::collections::{HashMap, HashSet};

names! {
    pub enum GroupingName { Empty, Known, Fresh }
    pub enum CircleMusic { Local, Remote, Silent }
    pub enum CircleLineKind { Unshared, Alone, Counting, Talking, Files, Message }
}
wire! {
    pub struct CirclePreviewInput<'a> {
        pub voice: bool,
        pub joined: Option<Vec<String>>,
        pub nearby: Vec<String>,
        pub stage_me: Option<&'a str>,
        pub gathering: bool,
        pub history_loading: bool,
        pub kind: super::SpaceKind,
        pub file_loading: bool,
        pub files: Option<i64>,
        pub blend: bool,
        pub removed: bool,
    }
    pub struct CircleHistory {pub at:Option<i64>,pub unread:i64,pub mentions:i64}
    pub struct CircleSummary {pub newest:Option<u32>,pub pending:bool,pub mentioned:bool,pub unread:i64,pub speakers:Vec<String>,pub live:Option<u32>}
    pub struct CircleSpaceActions {pub settings:bool,pub invite:bool,pub share:bool,pub leave:bool,pub discard:bool,pub edit:bool}
    pub struct CircleScreenOptions {pub selected:Option<String>,pub edit:bool}
    pub struct CircleVoiceSlot {pub id:String,pub own:bool,pub listener:Option<String>}
    pub struct CircleSpacePreview {pub people:Vec<CircleVoiceSlot>,pub history:bool,pub loading:bool,pub outside:bool,pub files:Option<i64>,pub here:bool}
    pub struct DrawerLabels {pub you:String,pub online:String,pub owner:String,pub admin:String,pub admins:String,pub members:String}
    pub struct DrawerSearch {pub name:String,pub me:bool,pub here:bool,pub owner:bool,pub admin:bool,pub role:Option<String>,pub status:String,pub shown:String}
    pub struct CircleRowLine {pub kind:CircleLineKind,pub speakers:String}

    pub struct SpaceFolderState {pub id:String,pub folded:bool}
    pub struct SpaceIndexRow {pub index:u32,pub heading:bool,pub count:u32}
    pub struct SpacePhotoInfo {pub picture:bool,pub video:bool,pub name:String,pub waiting:Option<String>,pub error:Option<String>}
    pub struct SpaceFileParts {pub photos:Vec<u32>,pub clips:Vec<u32>,pub others:Vec<u32>,pub sticker:Option<String>,pub waiting:Option<String>,pub error:Option<String>}
    pub struct BlendPresent {pub id:String,pub current:Option<String>,pub known:Option<String>,pub mine:bool}
    pub struct BlendCount {pub id:String,pub count:u32}
    pub struct BlendGroup {pub tag:Option<String>,pub ids:Vec<String>}
    pub struct BlendDrawerOptions {pub full:bool,pub off:bool,pub reuse:bool,pub link_disabled:bool,pub sent:Vec<String>}
    pub struct FloorChatLimits {pub most:u32,pub life:i64,pub fade:i64,pub tick:i64,pub faintest:f64}
    pub struct FloorChatLine {pub id:String,pub from:String,pub name:String,pub text:String,pub group:Option<String>,pub shown:i64}
    pub struct FloorChatState {pub seen:Vec<String>,pub lines:Vec<FloorChatLine>,pub added:bool}
}

fn groups(me: &str, own: Option<&str>, people: Vec<BlendPresent>, members: Vec<String>) -> Vec<BlendGroup> {
    let mut by: Vec<BlendGroup> = vec![];
    let mut unknown = vec![];
    for p in people {
        let tag = if p.id == me { own } else { p.current.as_deref().or(p.known.as_deref()).or(own.filter(|_| p.mine)) };
        if let Some(tag) = tag {
            if let Some(g) = by.iter_mut().find(|g| g.tag.as_deref() == Some(tag)) {
                g.ids.push(p.id);
            } else {
                by.push(BlendGroup { tag: Some(tag.into()), ids: vec![p.id] })
            }
        } else {
            unknown.push(p.id)
        }
    }
    by.sort_by_key(|g| members.iter().position(|m| Some(m) == g.tag.as_ref()).unwrap_or(usize::MAX));
    if !unknown.is_empty() {
        by.push(BlendGroup { tag: None, ids: unknown });
    }
    by
}

fn stack(lines: &mut Vec<FloorChatLine>, groups: &[String]) {
    let mut counts = HashMap::new();
    let most = floor_chat_limits().most;
    lines.reverse();
    lines.retain(|line| {
        let group = line.group.clone().filter(|id| groups.contains(id));
        let n = counts.entry(group).or_insert(0);
        *n += 1;
        *n <= most
    });
    lines.reverse();
}
fn search_terms<'a>(p: &'a DrawerSearch, labels: &'a DrawerLabels) -> Vec<&'a str> {
    let mut terms = vec![p.name.as_str()];
    if p.me {
        terms.push(&labels.you)
    }
    if p.here {
        terms.push(&labels.online)
    }
    if p.owner {
        terms.push(&labels.owner)
    }
    if p.admin || p.owner {
        terms.extend([labels.admin.as_str(), labels.admins.as_str()])
    } else if p.role.is_none() {
        terms.push(&labels.members)
    }
    terms.extend(p.role.as_deref());
    terms.extend([p.status.as_str(), p.shown.as_str()]);
    terms
}
fn lowercase(text: &str) -> String {
    text.chars().map(crate::text::small).collect()
}
calls! {
    now{
        /// Missing histories are loading. Keep the first message when several spaces tie.
        pub fn circle_summary(loading:bool,rooms:Vec<Option<CircleHistory>>,voices:Vec<String>)->CircleSummary{
            let mut pending=loading;
            let mut mentioned=false;
            let mut unread=0i64;
            let mut newest=None;
            let mut latest=None;
            for (i,room) in rooms.into_iter().enumerate(){
                let Some(room)=room else{pending=true;continue};
                unread=unread.saturating_add(room.unread);
                mentioned|=room.mentions>0;
                if room.at>latest{latest=room.at;newest=Some(i as u32);}
            }
            let live=(!voices.is_empty()).then_some(voices.len() as u32);
            let speakers=voices.into_iter().take(3).collect();
            CircleSummary{newest,pending:pending&&newest.is_none()&&live.is_none(),mentioned,unread,speakers,live}
        }
        pub fn circle_space_actions(edit:bool,blend:bool,guest:bool,host_room:Option<bool>,outside:bool)->CircleSpaceActions{
            CircleSpaceActions{settings:edit&&(!blend||host_room.is_some()),invite:edit&&host_room==Some(true),
                share:edit&&!blend,leave:edit&&guest&&!outside,discard:edit&&guest&&outside,edit}
        }
        pub fn circle_grouping_name(name:&str,groups:Vec<String>)->GroupingName{
            let name=units::trim(name);
            if name.is_empty(){GroupingName::Empty}
            else if groups.iter().any(|n|n==name){GroupingName::Known}
            else{GroupingName::Fresh}
        }
        pub fn circle_screen_options(wide:bool,showing:bool,selected:Option<String>,loading:bool,edit:bool)->CircleScreenOptions{
            CircleScreenOptions{selected:selected.filter(|_|wide&&showing),edit:!loading&&edit}
        }
        pub fn circle_spaces_loading(waiting:bool,replaying:bool)->bool{waiting||replaying}
        /// A local call lists this device first. For stage roles look up its actual key.
        pub fn circle_space_preview(input: CirclePreviewInput) -> CircleSpacePreview {
            let CirclePreviewInput { voice, joined, nearby, stage_me, gathering, history_loading, kind, file_loading, files, blend, removed } = input;
            let here=joined.is_some();
            let ids=if !voice{vec![]}else if let Some(members)=joined{
                std::iter::once("me".to_owned()).chain(members).collect()
            }else{nearby};
            let people=ids.into_iter().map(|id|{
                let own=id=="me";
                let listener=stage_me.map(|me|if own{me.to_owned()}else{id.clone()});
                CircleVoiceSlot{id,own,listener}
            }).collect();
            let history=!gathering&&!history_loading;
            let shelf=kind==super::SpaceKind::Files;
            CircleSpacePreview{people,history,loading:!history||(shelf&&file_loading),outside:blend&&removed,
                files:files.filter(|_|shelf),here}
        }
        pub fn circle_listeners(people:Vec<bool>)->Option<u32>{
            (!people.is_empty()).then(||people.iter().filter(|&&listening|listening).count() as u32)
        }
        pub fn circle_music(local:bool,enabled:bool)->CircleMusic{
            if !enabled{CircleMusic::Silent}else if local{CircleMusic::Local}else{CircleMusic::Remote}
        }
        /// An unlabelled message falls back to the name this device knows.
        pub fn circle_author(from:&str,me:Option<&str>,name:&str,mine:&str)->Option<String>{
            if Some(from)==me{Some(mine.to_owned())}else{(!name.is_empty()).then(||name.to_owned())}
        }
        /// Only a different heading can take a dragged heading. Spaces also go on other rows and at the top.
        pub fn circle_drop_allowed(space:Option<&str>,group:Option<&str>,row:Option<&str>,heading:Option<&str>,reorder:bool)->bool{
            match (space,group) {
                (Some(seed),None)=>Some(seed)!=row,
                (None,Some(name))=>reorder&&heading.is_some_and(|target|target!=name),
                _=>false,
            }
        }
        /// Moving a heading removes its old position before counting to the new one.
        pub fn circle_group_drop(groups:Vec<String>,source:&str,target:&str,after:bool)->Option<u32>{
            let at=groups.iter().filter(|n|n.as_str()!=source).position(|n|n==target)?;
            Some(at as u32 + u32::from(after))
        }
        /// No target means the heading. At the list's very top the old first row stays the anchor.
        pub fn circle_space_drop(rows:Vec<String>,source:Option<&str>,target:Option<u32>,after:bool)->Option<String>{
            if let Some(i) = target && !after {
                return rows.get(i as usize).cloned();
            }
            rows.into_iter().skip(target.map_or(0,|i|(i as usize).saturating_add(1))).find(|n|Some(n.as_str())!=source)
        }
        pub fn circle_list_hide(folded:bool,selected:bool,unread:i64,live:bool,here:bool)->bool{
            folded&&!selected&&unread<=0&&!live&&!here
        }
        pub fn circle_banner_fits(size:i64)->bool{size<=32<<20}
        pub fn circle_live_count(sizes:Vec<i64>)->i64{sizes.into_iter().sum()}
        pub fn circle_thread_title(summary:&str)->String{
            units::trim(summary).split(crate::text::is_gap).filter(|s|!s.is_empty()).collect::<Vec<_>>().join(" ")
        }
        pub fn circle_row_line(unshared:bool,names:Vec<String>,listed:bool,files:Option<i64>,message:bool,unread:i64)->CircleRowLine{
            use CircleLineKind::*;
            let kind=if unshared{Unshared}else if !names.is_empty(){
                if names.len()==1{Alone}else if listed{Counting}else{Talking}
            }else if files.is_some()&&(!message||unread==0){Files}else{Message};
            let speakers=names.into_iter().take(3).collect::<Vec<_>>().join(", ");
            CircleRowLine{kind,speakers}
        }
        pub fn drawer_query(raw:&str)->String{lowercase(units::trim(raw))}
        pub fn drawer_terms(person:DrawerSearch,labels:DrawerLabels)->Vec<String>{
            search_terms(&person, &labels).into_iter().map(str::to_owned).collect()
        }
        /// A heading match keeps all its rows, in circle_member_groups order.
        pub fn drawer_matches(term:&str,title:&str,people:Vec<DrawerSearch>,labels:DrawerLabels)->Vec<u32>{
            let all=term.is_empty()||lowercase(title).contains(term);
            people.into_iter().enumerate().filter_map(|(i,p)|{
                (all||search_terms(&p,&labels).into_iter().any(|s|lowercase(s).contains(term))).then_some(i as u32)
            }).collect()
        }
        pub fn drawer_folds(count:u32)->bool{count<=40}

        /// Ungrouped channels come first. Folded headings still count their channels.
        pub fn space_folder_rows(folders:Vec<SpaceFolderState>,channels:Vec<Option<String>>)->Vec<SpaceIndexRow>{
            let channel=|index:usize|SpaceIndexRow{index:index as u32,heading:false,count:0};
            let mut out:Vec<_>=channels.iter().enumerate().filter(|(_,id)|!folders.iter().any(|g|Some(&g.id)==id.as_ref())).map(|(i,_)|channel(i)).collect();
            for (index,g) in folders.iter().enumerate(){
                let children:Vec<_>=channels.iter().enumerate().filter(|(_,id)|Some(&g.id)==id.as_ref()).map(|(i,_)|channel(i)).collect();
                out.push(SpaceIndexRow{index:index as u32,heading:true,count:children.len() as u32});
                if !g.folded{out.extend(children)}
            }
            out
        }
        pub fn space_nonempty(text:&str)->Option<String>{
            let clean=units::trim(text);
            (!clean.is_empty()).then(||clean.into())
        }
        pub fn space_moderation_room(manage:bool,in_circle:bool)->bool{manage&&!in_circle}
        pub fn space_mod_has_room(count:u32)->bool{(count as usize)<crate::automod::WORDS}
        pub fn space_mod_words(current:Vec<String>,word:&str,remove:bool)->Option<Vec<String>>{
            let mut list=current;
            if remove{let index=list.iter().position(|s|s==word)?;list.remove(index);}
            else{
                let word:String=units::trim(word).chars().take(crate::automod::LETTERS).collect();
                if word.is_empty()||list.contains(&word)||list.len()>=crate::automod::WORDS{return None}
                list.push(word);
            }
            Some(list)
        }
        pub fn space_mod_models(models:Vec<String>)->Vec<String>{models.into_iter().take(20).collect()}
        pub fn space_auto_fetch(cached:bool,size:i64)->bool{!cached&&size<=files_text_limits().pictures}
        pub fn space_file_parts(files:Vec<SpacePhotoInfo>,empty:bool,error:Option<String>)->SpaceFileParts{
            let sticker=if empty&&files.len()==1&&files[0].picture{sticker(&files[0].name)}else{None};
            let mut out=SpaceFileParts{photos:vec![],clips:vec![],others:vec![],sticker,waiting:None,error};
            for (i,f) in files.into_iter().enumerate(){
                if f.picture{out.photos.push(i as u32)}
                else if f.video{out.clips.push(i as u32)}
                else{out.others.push(i as u32)}
                out.waiting=out.waiting.or(f.waiting);
                out.error=out.error.or(f.error);
            }
            out
        }
        /// A previously issued link keeps its already occupied place when a blend fills.
        pub fn blend_drawer_options(edit:bool,room:u32,held:Vec<String>,link:Option<&str>,pending:Vec<String>,lapsed:bool,sent:Vec<String>)->BlendDrawerOptions{
            let full=room==0;
            let off=full||!edit;
            let reuse=edit&&!lapsed&&link.is_some_and(|id|pending.iter().any(|g|g==id));
            let sent=sent.into_iter().filter(|id|held.contains(id)).collect();
            BlendDrawerOptions{full,off,reuse,link_disabled:off&&!reuse,sent}
        }
        pub fn blend_may_add(present:bool,can:bool,off:bool)->bool{!present&&can&&!off}
        pub fn blend_pass_on(away:bool,lapsed:bool,available:Vec<bool>)->bool{
            !away&&!lapsed&&!available.is_empty()&&!available.contains(&true)
        }
        pub fn blend_strip_visible(blend:bool,shared:bool,manage:bool)->bool{blend&&(shared||manage)}
        pub fn blend_strip_order(members:Vec<String>,mine:Option<&str>)->Vec<u32>{
            let mut ids:Vec<u32>=(0..members.len() as u32).collect();
            ids.sort_by_key(|&i|Some(members[i as usize].as_str())!=mine);
            ids
        }
        pub fn blend_people(me:&str,own:Option<&str>,people:Vec<BlendPresent>,members:Vec<String>)->Vec<BlendGroup>{groups(me,own,people,members)}
        pub fn blend_counts(own:Option<String>,people:Vec<BlendPresent>)->Vec<BlendCount>{
            let mut counts:Vec<BlendCount>=vec![];
            for id in own.into_iter().chain(people.into_iter().filter_map(|p|p.current.or(p.known))){
                if let Some(row)=counts.iter_mut().find(|row|row.id==id){row.count+=1}
                else{counts.push(BlendCount{id,count:1})}
            }
            counts
        }
        pub fn floor_chat_limits()->FloorChatLimits{FloorChatLimits{most:4,life:10000,fade:1800,tick:200,faintest:0.08}}
        pub fn floor_chat_words(text:&str,sticker:bool,voice:bool,files:u32)->String{
            let words=units::trim(text);
            if !words.is_empty(){return words.into()}
            if sticker{return "Sticker".into()}
            if voice{return "Voice message".into()}
            match files{0=>String::new(),1=>"Sent a file".into(),n=>format!("Sent {n} files")}
        }
        /// History present on entry is marked without presenting it. Later arrivals are shown once.
        pub fn floor_chat_update(seen:Vec<String>,lines:Vec<FloorChatLine>,incoming:Vec<FloorChatLine>,groups:Vec<String>,now:i64,age:bool)->FloorChatState{
            let mut known:HashSet<String>=seen.into_iter().collect();
            let mut lines=lines;
            let mut added=false;
            for line in incoming{
                if known.insert(line.id.clone())&&!line.text.is_empty(){lines.push(line);added=true;}
            }
            if added{stack(&mut lines,&groups);}
            if age{lines.retain(|b|now.saturating_sub(b.shown)<floor_chat_limits().life);}
            FloorChatState{seen:known.into_iter().collect(),lines,added}
        }
        pub fn floor_chat_stack(lines:Vec<FloorChatLine>,groups:Vec<String>,over:Option<&str>)->Vec<FloorChatLine>{
            lines.into_iter().filter(|l|l.group.as_ref().filter(|s|groups.contains(s)).map(String::as_str)==over).collect()
        }
        pub fn floor_chat_opacity(age:i64,self_or_near:bool,group_distance:Option<f64>,gain:Option<f64>)->f64{
            let limits=floor_chat_limits();
            let left=limits.life.saturating_sub(age).clamp(0,limits.fade);
            let heard=if self_or_near{1.0}else if let Some(d)=group_distance{crate::talk::floor::floor_gain(d.max(0.),false,false)}else{gain.unwrap_or(0.4)};
            (left as f64/limits.fade as f64)*(limits.faintest+(1.-limits.faintest)*heard)
        }
    }
}

#[cfg(test)]
mod second_pass_blends {
    use super::*;
    use crate::{json, json::Json};
    #[test]
    fn spaces_match_the_pre_switch_drawers() {
        let old = Json::read(include_str!("../../vectors/space_views_old_dart.json")).unwrap();
        let folders = vec![SpaceFolderState { id: "a".into(), folded: false }, SpaceFolderState { id: "b".into(), folded: true }];
        let channels = vec![Some("a".into()), Some("b".into()), Some("a".into()), Some("unknown".into()), None];
        let rows = space_folder_rows(folders.clone(), channels)
            .into_iter()
            .map(|r| {
                if r.heading {
                    json!({"id":folders[r.index as usize].id.as_str(),"count":i64::from(r.count)})
                } else {
                    Json::from((r.index + 1).to_string())
                }
            })
            .collect();
        assert_eq!(old.get("groups"), Some(&Json::List(rows)));
        let mut lines = (0..12)
            .map(|i| FloorChatLine {
                id: i.to_string(),
                name: "".into(),
                text: "".into(),
                from: "".into(),
                shown: i,
                group: if i % 2 == 0 {
                    Some("g".into())
                } else if i % 3 == 0 {
                    Some("gone".into())
                } else {
                    None
                },
            })
            .collect();
        stack(&mut lines, &["g".into()]);
        assert_eq!(old.get("stack"), Some(&Json::List(lines.into_iter().map(|s| Json::Int(s.shown)).collect())));
        for row in old.get("stickers").unwrap().list().unwrap() {
            assert_eq!(sticker(row.get_str("name").unwrap()), row.get_text("want"));
        }
        for row in old.get("words").unwrap().list().unwrap() {
            let list = vec!["duplicate".to_owned()];
            let next = space_mod_words(list.clone(), row.get_str("word").unwrap(), false).unwrap_or(list);
            assert_eq!(Some(&Json::from(next)), row.get("want"));
        }
        let people = ["q", "x", "mine", "me", "p"]
            .iter()
            .map(|&id| BlendPresent {
                id: id.into(),
                current: (id == "p").then(|| "h".into()),
                known: (id == "q").then(|| "z".into()),
                mine: id == "mine",
            })
            .collect();
        let by = blend_people("me", Some("a"), people, vec!["h".into(), "a".into()]);
        for (row, expected) in by.iter().zip(old.get("people").unwrap().list().unwrap()) {
            assert_eq!(row.tag, expected.get_text("id"));
            assert_eq!(Some(&Json::from(row.ids.clone())), expected.get("ids"));
        }
    }

    fn old_drawer() -> Json {
        Json::read(include_str!("../../vectors/circle_drawer_old_dart.json")).unwrap()
    }
    #[test]
    fn drawer_drop_preserves_the_dart_anchor_and_position() {
        let old = old_drawer();
        let rows = || vec!["a".to_owned(), "b".into(), "c".into()];
        let mut takes = vec![];
        for (space, group) in [(Some("a"), None), (Some("b"), None), (None, Some("a")), (None, Some("b"))] {
            takes.push(vec![
                circle_drop_allowed(space, group, None, None, true),
                circle_drop_allowed(space, group, Some("a"), None, true),
                circle_drop_allowed(space, group, None, Some("a"), true),
            ]);
        }
        assert_eq!(old.get("takes"), Some(&Json::from(takes)));
        assert!(!circle_drop_allowed(None, Some("b"), None, Some("a"), false));
        let mut moves = vec![];
        let mut drops = vec![];
        for source in ["a", "b", "c", "x"] {
            for (i, target) in rows().iter().enumerate() {
                for after in [false, true] {
                    moves.push(circle_group_drop(rows(), source, target, after).map(i64::from));
                    drops.push(circle_space_drop(rows(), Some(source), Some(i as u32), after));
                }
            }
        }
        assert_eq!(old.get("moves"), Some(&Json::from(moves)));
        assert_eq!(old.get("drops"), Some(&Json::from(drops)));
        assert_eq!(circle_space_drop(rows(), None, None, false).as_deref(), Some("a"));
        assert_eq!(circle_space_drop(rows(), Some("a"), None, false).as_deref(), Some("b"));
        assert!(circle_list_hide(true, false, 0, false, false));
        assert!(!circle_list_hide(true, true, 0, false, false));
        assert!(!circle_list_hide(true, false, 1, false, false));
        assert!(!circle_list_hide(true, false, 0, true, false));
        assert!(!circle_list_hide(true, false, 0, false, true));
        assert!(circle_banner_fits(32 << 20));
        assert!(!circle_banner_fits((32 << 20) + 1));
        assert_eq!(circle_live_count(vec![2, 3, 4]), 9);
    }
    #[test]
    fn drawer_preserves_member_terms_and_group_hits() {
        let old = old_drawer();
        let labels = DrawerLabels {
            you: "You".into(),
            online: "Online".into(),
            owner: "Owner".into(),
            admin: "Admin".into(),
            admins: "Admins".into(),
            members: "Members".into(),
        };
        let people = vec![
            DrawerSearch { name: "A".into(), me: true, here: true, owner: true, admin: false, role: None, status: "".into(), shown: "Online".into() },
            DrawerSearch {
                name: "B".into(),
                me: false,
                here: true,
                owner: false,
                admin: true,
                role: Some("Blue".into()),
                status: "Resting".into(),
                shown: "Resting".into(),
            },
        ];
        let terms = people.iter().map(|p| drawer_terms(p.clone(), labels.clone())).collect::<Vec<_>>();
        assert_eq!(old.get("terms"), Some(&Json::from(terms)));
        let mut search = vec![];
        for raw in ["", "  ADMins ", " OwNer ", "blue", "resting", "you", "absent"] {
            let rows = drawer_matches(&drawer_query(raw), "Admins", people.clone(), labels.clone());
            search.push(rows.into_iter().map(|i| people[i as usize].name.clone()).collect::<Vec<_>>());
        }
        assert_eq!(old.get("search"), Some(&Json::from(search)));
        assert!(drawer_folds(40));
        assert!(!drawer_folds(41));
    }
    #[test]
    fn drawer_lines_match_dart() {
        let old = old_drawer();
        let summaries = ["  one\ntwo  ", "three\t four", " five\u{feff}six\u{85}test "].into_iter().map(circle_thread_title).collect::<Vec<_>>();
        assert_eq!(old.get("summaries"), Some(&Json::from(summaries)));
        let mut lines = vec![];
        for i in 0..7usize {
            let names = ["You", "David", "Jane", "Will"].into_iter().take(i.saturating_sub(1)).map(str::to_string).collect::<Vec<_>>();
            let n = names.len();
            let line = circle_row_line(i == 6, names, i == 3, Some(3), true, i as i64);
            use CircleLineKind::*;
            lines.push(match line.kind {
                Unshared => "No longer shared with this circle".to_owned(),
                Alone => {
                    assert_eq!(line.speakers, "You");
                    "You're talking".into()
                }
                Counting => format!("{n} talking"),
                Talking => format!("{n} talking · {}", line.speakers),
                Files => "3 files".into(),
                Message => "Hello".into(),
            });
        }
        assert_eq!(old.get("lines"), Some(&Json::from(lines)));
    }

    fn old_screen() -> Json {
        Json::read(include_str!("../../vectors/circle_screen_old_dart.json")).unwrap()
    }

    #[test]
    fn circle_row_counts_and_newest_match_dart() {
        let mut rows = Vec::new();
        for show in [false, true] {
            for n in 0..=5 {
                let rooms = vec![
                    None,
                    Some(CircleHistory { unread: 2, mentions: 0, at: None }),
                    Some(CircleHistory { unread: 5, mentions: 1, at: Some(2) }),
                    Some(CircleHistory { unread: 1, mentions: 0, at: Some(2) }),
                    Some(CircleHistory { unread: 1, mentions: 0, at: Some(3) }),
                ];
                let voices = if show { ["a", "b", "c", "d"].into_iter().map(str::to_owned).collect() } else { vec![] };
                let s = circle_summary(n == 0, rooms.into_iter().take(n).collect(), voices);
                rows.push(Json::List(vec![
                    s.unread.into(),
                    s.mentioned.into(),
                    s.newest.map(i64::from).into(),
                    s.pending.into(),
                    s.speakers.into(),
                    s.live.map(i64::from).into(),
                ]));
            }
        }
        assert_eq!(old_screen().get("summaries"), Some(&Json::List(rows)));
    }

    #[test]
    fn circle_space_menu_matches_dart_for_hosts_guests_and_ordinary_rooms() {
        let mut menus = vec![];
        for edit in [false, true] {
            for (blend, guest, room, outside) in [
                (false, false, None, false),
                (true, false, Some(false), false),
                (true, false, Some(true), false),
                (true, true, None, false),
                (true, true, None, true),
            ] {
                let a = circle_space_actions(edit, blend, guest, room, outside);
                menus.push(vec![a.settings, a.invite, a.share, a.leave, a.discard]);
            }
        }
        assert_eq!(old_screen().get("menus"), Some(&Json::from(menus)));
        let names = ["", "   ", " Foo ", "foo", "Bar"].map(|n| match circle_grouping_name(n, vec!["Foo".into()]) {
            GroupingName::Empty => "empty",
            GroupingName::Known => "known",
            GroupingName::Fresh => "fresh",
        });
        assert_eq!(old_screen().get("names"), Some(&Json::from(names.to_vec())));
        assert_eq!(circle_author("me", Some("me"), "Ann", "You").as_deref(), Some("You"));
        assert_eq!(circle_author("peer", None, "Ann", "You").as_deref(), Some("Ann"));
        assert_eq!(circle_author("peer", None, "", "You"), None);
        assert!(circle_spaces_loading(true, false));
        assert_eq!(circle_screen_options(false, true, Some("s".into()), false, true).selected, None);
        assert!(!circle_screen_options(true, true, Some("s".into()), true, true).edit);
    }

    #[test]
    fn circle_local_and_remote_stage_previews_match_dart() {
        let mut speakers = Vec::new();
        for voice in [false, true] {
            for here in [false, true] {
                let joined = here.then(|| vec!["a".to_owned(), "b".into()]);
                let p = circle_space_preview(CirclePreviewInput {
                    voice,
                    joined,
                    nearby: vec!["b".into(), "c".into()],
                    stage_me: Some("x"),
                    gathering: false,
                    history_loading: false,
                    kind: crate::circles::SpaceKind::Voice,
                    file_loading: true,
                    files: Some(2),
                    blend: false,
                    removed: true,
                });
                let listening =
                    circle_listeners(p.people.iter().filter_map(|slot| slot.listener.as_ref()).map(|id| id == "x" || id == "b").collect());
                speakers.push(Json::List(vec![p.people.into_iter().map(|slot| slot.id).collect::<Vec<_>>().into(), listening.map(i64::from).into()]));
                assert!(!p.loading && p.history && !p.outside);
                assert_eq!(p.files, None);
                assert_eq!(p.here, here);
            }
        }
        assert_eq!(old_screen().get("speakers"), Some(&Json::List(speakers)));
        let p = circle_space_preview(CirclePreviewInput {
            voice: false,
            joined: None,
            nearby: vec![],
            stage_me: None,
            gathering: true,
            history_loading: false,
            kind: crate::circles::SpaceKind::Files,
            file_loading: false,
            files: Some(2),
            blend: true,
            removed: true,
        });
        assert!(p.loading && !p.history && p.outside);
        assert_eq!(p.files, Some(2));
        assert_eq!(circle_music(true, true), CircleMusic::Local);
        assert_eq!(circle_music(false, true), CircleMusic::Remote);
        assert_eq!(circle_music(true, false), CircleMusic::Silent);
    }
}
