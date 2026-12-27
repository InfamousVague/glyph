//! Decisions shared by linked chat, the thread pane and a workspace directory.
//! Every index refers to the snapshot supplied by its caller.
use crate::{calls, text::units, wire};
use std::collections::HashMap;
pub mod dashboard;
pub mod inbox;
pub mod live;
pub mod recap;
pub mod updates;

wire! {
    pub struct PanelTeam {
        pub id: String,
        pub me: String,
        pub connected: bool,
        pub muted: bool,
    }
    pub struct PanelAccess {
        pub team: String,
        pub me: String,
        pub current: bool,
        pub ready: bool,
        pub synced: bool,
        pub hidden: bool,
        pub activity: bool,
    }
    pub struct DirectoryFlags {
        pub actions: bool,
        pub archived: bool,
        pub forum: bool,
        pub locked: bool,
        pub can_reopen: bool,
        pub browse: bool,
    }
    pub struct DirectoryChoice {
        pub chat: String,
        pub parent: String,
        pub url: String,
        pub disabled: bool,
        pub reopen: bool,
        pub local: bool,
        pub archives: bool,
    }
    pub struct PanelMember {
        pub name: String,
        pub handle: String,
    }
    pub struct PanelThread {
        pub id:String,
        pub thread:Option<String>,
        pub time:i64,
        pub mine:bool,
    }
    pub struct PanelWindow {
        pub count:u32,
        pub read:Option<String>,
    }
    pub struct PanelSender {
        pub id:String,
        pub mine:bool,
    }
    pub struct PanelRecent {
        pub id:String,
        pub event:bool,
        pub at:i64,
    }
    pub struct PanelCandidate {
        pub id:String,
        pub name:String,
        pub handle:String,
        pub blocked:bool,
    }
    pub struct PanelSuggestion {
        pub id:String,
        pub name:String,
        pub username:Option<String>,
        pub last:Option<i64>,
    }
    pub struct WorkPanelField {
        pub name:String,
        pub state:bool,
        pub filled:bool,
        pub editable:bool,
    }
    pub struct WorkPanelInput {
        pub still:bool,
        pub copied:bool,
        pub account:bool,
        pub edits:bool,
        pub ownable:bool,
        pub assigned:bool,
        pub actions:Vec<String>,
        pub fields:Vec<WorkPanelField>,
    }
    pub struct WorkPanelView {
        pub change:bool,
        pub actions:Vec<u32>,
        pub comment:Option<u32>,
        pub fields:Vec<u32>,
        pub unassigned:bool,
    }
}

calls! {
    now {
        pub fn panel_access(state:PanelAccess, teams:Vec<PanelTeam>)->bool {
            state.current && state.ready && state.synced && !state.hidden && teams.iter().any(|t|
                t.id==state.team && t.me==state.me && t.connected && (!state.activity || !t.muted))
        }
        pub fn panel_activity(team:&str, workspace:Option<&str>, quiet:bool, member:Option<bool>, archived:Option<bool>, muted:Option<bool>)->bool {
            workspace==Some(team) && !quiet && member!=Some(false) && archived!=Some(true) && muted!=Some(true)
        }
        pub fn panel_directory(team:&str,id:&str,parent:&str,flags:DirectoryFlags)->Option<DirectoryChoice> {
            if id.is_empty() || !id.bytes().all(|b|b.is_ascii_digit()) {return None;}
            let reopen = flags.actions && flags.archived && flags.can_reopen;
            Some(DirectoryChoice{
                chat:format!("guild:{team}:{id}"),parent:format!("guild:{team}:{parent}"),
                url:format!("https://discord.com/channels/{team}/{id}"),reopen,
                disabled:flags.actions && flags.archived && !reopen,
                local:!flags.forum && !flags.archived && (!flags.locked || flags.actions),
                archives:flags.forum && flags.actions && flags.browse,
            })
        }
        pub fn panel_channel_query(query:&str)->String {
            units::trim(query).to_lowercase().replacen('#',"",1)
        }
        pub fn panel_filter_people(channel:bool, query:&str, people:Vec<PanelMember>)->Vec<u32> {
            let q=units::trim(query).to_lowercase();
            people.into_iter().enumerate().filter_map(|(i,p)| {
                (!channel || q.is_empty() || p.name.to_lowercase().contains(&q) || p.handle.to_lowercase().contains(&q)).then_some(i as u32)
            }).collect()
        }
        pub fn panel_people_delay(channel:bool)->Option<u32> { (!channel).then_some(300) }
        pub fn panel_thread_fallback(root:&str, messages:Vec<PanelThread>)->Vec<u32> {
            let mut rows:Vec<_>=messages.into_iter().enumerate().filter(|(_,m)|m.thread.as_deref()==Some(root)).collect();
            rows.sort_by_key(|(_,m)|m.time);
            rows.into_iter().map(|(i,_)|i as u32).collect()
        }
        /// Never acknowledge replies beyond the target the person has seen.
        pub fn panel_window(root:&str,target:Option<&str>,later:bool,read:&str,messages:Vec<PanelThread>)->PanelWindow {
            let target=target.filter(|id| !later && *id!=root);
            let count=target.and_then(|id|messages.iter().position(|m|m.id==id)).map_or(messages.len(),|i|i+1);
            let shown=&messages[..count];
            let reached=target.is_none_or(|id|shown.last().is_some_and(|m|m.id==id));
            let last=shown.iter().rev().find(|m|!m.mine);
            let read=last.filter(|m| reached && units::order(&m.id,read).is_gt()).map(|m|m.id.clone());
            PanelWindow{count:count as u32,read}
        }
        pub fn panel_thread_read(service:&str, foreground:bool, foot:bool, showing:bool)->bool {
            service=="slack" && foreground && foot && showing
        }
        pub fn panel_thread_query(service:&str,loading:bool,first:bool,root:&str,target:Option<&str>)->Option<String> {
            (service=="slack"&&(!loading||first)).then(||target.filter(|id|*id!=root).unwrap_or_default().into())
        }
        pub fn panel_self(senders:Vec<PanelSender>)->String {
            senders.into_iter().find(|s|s.mine&&!s.id.is_empty()).map(|s|s.id).unwrap_or_default()
        }
        pub fn panel_mention_delay(prefix:&str)->Option<u32> {
            (prefix.matches('`').count().is_multiple_of(2)).then_some(180)
        }
        pub fn panel_channel_mention(network:&str,chat:&str,member:bool,archived:bool,thread:bool)->Option<String> {
            if !member||archived||thread {return None;}
            let id=chat.rsplit(if network=="discord"{':'}else{'-'}).next()?;
            Some(format!("channel:{id}"))
        }
        pub fn panel_suggestions(people:Vec<PanelCandidate>, messages:Vec<PanelRecent>)->Vec<PanelSuggestion> {
            let times:HashMap<_,_>=messages.into_iter().filter(|m|!m.event&&!m.id.is_empty()).map(|m|(m.id,m.at)).collect();
            people.into_iter().filter(|p|!p.blocked&&!p.id.is_empty()&&!p.name.is_empty()).map(|p|{
                let last=times.get(&p.id).copied();
                let name=if p.handle.is_empty(){p.id.clone()}else{p.handle};
                PanelSuggestion{id:p.id,name:p.name,username:Some(name),last}
            }).collect()
        }
        pub fn work_panel(item:WorkPanelInput)->WorkPanelView {
            let change=!item.still && !item.copied && item.account && item.edits;
            let actions:Vec<_>=item.actions.iter().enumerate().filter_map(|(i,a)|(change||matches!(a.as_str(),"open"|"copy")).then_some(i as u32)).collect();
            let comment=actions.iter().copied().find(|i|item.actions[*i as usize]=="comment");
            let fields:Vec<_>=item.fields.iter().enumerate().filter_map(|(i,f)|(f.state||f.filled||f.editable&&change).then_some(i as u32)).collect();
            let unassigned=item.ownable&&!item.assigned&&!item.copied&&!fields.iter().any(|i|item.fields[*i as usize].name=="Assigned to");
            WorkPanelView{change,actions,comment,fields,unassigned}
        }
        pub fn work_panel_refresh(moving:bool)->Option<u32> {
            moving.then(|| crate::work::requests::work_network().refresh as u32)
        }
        pub fn work_panel_comment(words:&str)->Option<String> {
            let text=units::trim(words);
            (!text.is_empty()).then(||text.to_owned())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{json, json::Json};

    #[test]
    fn thread_and_directory_answers() {
        let cases = Json::read(include_str!("../vectors/linked_panels_v1.json")).unwrap();
        for case in cases.list().unwrap() {
            let r = case.list().unwrap();
            let bit = |n: i64| r[1].int().unwrap() & n != 0;
            let got = match r[0].str().unwrap() {
                "directory" => {
                    let plan = panel_directory(
                        "345",
                        "123",
                        "456",
                        DirectoryFlags { actions: bit(1), archived: bit(2), forum: bit(4), locked: bit(8), can_reopen: bit(32), browse: bit(64) },
                    )
                    .unwrap();
                    json!([plan.disabled, plan.reopen, plan.local && bit(16), plan.archives])
                }
                "thread" => {
                    let messages = r[1]
                        .list()
                        .unwrap()
                        .iter()
                        .map(|s| PanelThread { id: s.str().unwrap().into(), mine: s.str() == Some("d"), time: 0, thread: None })
                        .collect();
                    let plan = panel_window("root", r[2].str(), r[3].bool().unwrap(), "a", messages);
                    json!([i64::from(plan.count), plan.read])
                }
                "work" => {
                    let plan = work_panel(WorkPanelInput {
                        still: bit(1),
                        copied: bit(2),
                        account: bit(4),
                        edits: bit(8),
                        ownable: true,
                        assigned: false,
                        actions: ["comment", "open", "change", "copy"].map(String::from).to_vec(),
                        fields: vec![],
                    });
                    json!([plan.change, plan.actions.into_iter().map(i64::from).collect::<Vec<_>>()])
                }
                "channels" => Json::from(panel_channel_query(r[1].str().unwrap())),
                "people" => {
                    let people = [("Alice", "bee"), ("orange", "apple"), ("BLUE", "joe")]
                        .into_iter()
                        .map(|(n, h)| PanelMember { name: n.into(), handle: h.into() })
                        .collect();
                    Json::from(panel_filter_people(true, r[1].str().unwrap(), people).into_iter().map(i64::from).collect::<Vec<_>>())
                }
                "mention" => Json::from(panel_mention_delay(r[1].str().unwrap()).map(i64::from)),
                _ => panic!("{case}"),
            };
            assert_eq!(&got, r.last().unwrap(), "{case}");
        }
    }
}

#[cfg(test)]
mod host_choices {
    use crate::{api::device::*, games::game_watch, json, json::Json, packs::market_device::*, text::units};

    #[test]
    fn fields_watches_and_api_actions() {
        let data = Json::read(include_str!("../vectors/market_form_choices_v1.json")).unwrap();
        for item in data.list().unwrap() {
            let r = item.list().unwrap();
            let bit = |n: i64| r[1].int().unwrap() & n != 0;
            let answer = match r[0].str().unwrap() {
                "field" => {
                    let text = r[2].str().unwrap();
                    let edit = market_field(text, 0, true, false, r[3].int().unwrap(), r[1].int().unwrap());
                    assert!(!edit.previous);
                    json!([edit.cut.map_or(text, |n| units::cut(text, n as usize)), edit.position])
                }
                "begin" => Json::from(market_begin(bit(1), bit(2), bit(4))),
                "refresh" => Json::from(match market_refresh_step(bit(2), (!bit(4)).then_some(0), 1, bit(1)) {
                    MarketRefreshStep::Join => "join",
                    MarketRefreshStep::Read => "read",
                    MarketRefreshStep::Wait => "wait",
                }),
                "games" => {
                    let watch = game_watch(bit(1), bit(2));
                    json!([watch.attach, watch.observe])
                }
                "members" => Json::from(api_group_edits(&json!({"add":r[1].clone()}).to_string()).add),
                "plugin" => {
                    let flags = json!({"dryRun": r[2].clone(), "on": r[3].clone()});
                    let plan = api_plugin_plan(r[1].bool().unwrap(), &flags.to_string());
                    json!([plan.available, plan.dry, plan.enabled])
                }
                other => panic!("{other}"),
            };
            assert_eq!(answer, *r.last().unwrap(), "{item}");
        }
        assert!(market_field("abc", 2, true, false, 3, 2).previous);
        assert_eq!(market_field("abc", 2, true, true, 3, 2).cut, None);
        assert_eq!(market_field("abc", 2, false, false, 3, 2).cut, Some(2));
        assert_eq!(api_group_edits(r#"{"timer":1.8}"#).timer, Some(1));
        assert!(!api_plugin_plan(false, r#"{"on":"true"}"#).enabled);
    }
}
