//! Collections live in local choices, under a plugin's source and id. An edit applies only to the
//! version the person saw. It cannot turn a stale position into a change to another collection.
use super::WorkspaceChange;
use crate::json::Json;
use crate::text::units;
use crate::{calls, json, names, wire};
use std::collections::HashSet;

const NAME_LIMIT: usize = 40;
const ENTRY_LIMIT: usize = 2000;

wire! {
    pub struct WorkspaceChangeResult {
        pub kept: String,
        pub selected: Option<u32>,
        pub reset: bool,
        pub pinned: bool,
    }
    pub struct WorkspaceForm {
        pub action: Option<WorkspaceEditKind>,
        pub limit: u32,
        pub earlier: bool,
        pub pins: bool,
        pub tasks: bool,
        pub notes: bool,
        pub quiet: bool,
        pub prompt: bool,
        pub can_pin: bool,
    }
    pub struct CollectionChannel {
        pub handle: String,
        pub label: String,
        pub muted: bool,
        pub team_muted: bool,
        pub unread: i64,
    }
    pub struct CollectionEntry {
        pub index: u32,
        pub chosen: bool,
        pub matches: bool,
        pub unread: i64,
    }
    pub struct WorkspaceTask {
        pub title:String,
        pub done:bool,
    }
    pub struct WorkspaceCollection {
        pub name:String,
        pub colour:i64,
        pub icon:String,
        pub quiet:bool,
        pub channels:Vec<String>,
        pub pins:Vec<String>,
        pub notes:Vec<String>,
        pub tasks:Vec<WorkspaceTask>,
    }
    pub struct WorkspaceEdit {
        pub action:WorkspaceEditKind,
        pub space:u32,
        pub row:u32,
        pub value:String,
    }
}

names! {
    pub enum WorkspaceEditKind {
        Create, Rename, Remove, Earlier, Colour, Icon, Quiet, Channel, Pin, Unpin, Note, RemoveNote, Task, RemoveTask, ToggleTask
    }
}

impl WorkspaceCollection {
    fn read(j: &Json) -> Option<Self> {
        let strings = |key: &str, unique: bool| {
            let mut seen = HashSet::new();
            let mut all = vec![];
            for item in j.get(key)?.list()? {
                let value = item.text()?;
                if !unique || seen.insert(value.clone()) {
                    all.push(value.into())
                }
            }
            Some(all)
        };
        let mut tasks = vec![];
        for item in j.get("tasks")?.list()? {
            let row = item.list()?;
            tasks.push(WorkspaceTask { title: row.first()?.text()?.into(), done: row.get(1)?.bool()? });
        }
        Some(Self {
            name: j.get_text("name")?,
            colour: j.get("colour")?.int()?,
            icon: j.get_text("icon")?,
            quiet: j.get("quiet")?.bool()?,
            channels: strings("channels", true)?,
            pins: strings("pins", true)?,
            notes: strings("notes", false)?,
            tasks,
        })
    }

    fn write(self) -> Json {
        let tasks = Json::List(self.tasks.into_iter().map(|t| json!([t.title, t.done])).collect());
        json!({"name":self.name,"colour":self.colour,"icon":self.icon,"quiet":self.quiet,"channels":self.channels,"pins":self.pins,"notes":self.notes,"tasks":tasks})
    }
}

fn read(text: &str) -> Vec<WorkspaceCollection> {
    let Some(Json::List(rows)) = Json::read(text) else { return vec![] };
    rows.iter().filter_map(WorkspaceCollection::read).collect()
}

fn edit(all: &mut Vec<WorkspaceCollection>, change: WorkspaceEdit, features: &[&str]) -> Option<()> {
    use WorkspaceEditKind::*;
    let at = change.space as usize;
    let row = change.row as usize;
    let value = units::trim(&change.value);
    let has = |feature| features.contains(&feature);
    match change.action {
        Create | Rename if value.is_empty() || units::length(value) > NAME_LIMIT => return None,
        Task | Note if value.is_empty() || units::length(value) > ENTRY_LIMIT => return None,
        _ => {}
    }
    if change.action == Create {
        all.push(WorkspaceCollection {
            name: value.into(),
            colour: 0,
            icon: "◆".into(),
            quiet: false,
            channels: vec![],
            pins: vec![],
            notes: vec![],
            tasks: vec![],
        });
        return Some(());
    }
    let item = all.get_mut(at)?;
    match change.action {
        Rename => item.name = value.into(),
        Remove => {
            all.remove(at);
        }
        Earlier if at > 0 => all.swap(at - 1, at),
        Colour if row < 5 => item.colour = row as i64,
        Icon if matches!(value, "◆" | "★" | "☀" | "♥" | "✿" | "⚑" | "♫") => item.icon = value.into(),
        Quiet if has("quiet") => item.quiet = !item.quiet,
        Channel if !value.is_empty() => {
            if let Some(i) = item.channels.iter().position(|v| v == value) {
                item.channels.remove(i);
            } else {
                item.channels.push(value.into())
            }
        }
        Pin if has("pins") && !value.is_empty() => {
            if !item.pins.iter().any(|v| v == value) {
                item.pins.push(value.into())
            }
        }
        Unpin if has("pins") => item.pins.retain(|v| v != value),
        Note if has("notes") => item.notes.push(value.into()),
        RemoveNote if has("notes") && row < item.notes.len() => {
            item.notes.remove(row);
        }
        Task if has("tasks") => item.tasks.push(WorkspaceTask { title: value.into(), done: false }),
        ToggleTask if has("tasks") => {
            let task = item.tasks.get_mut(row)?;
            task.done = !task.done;
        }
        RemoveTask if has("tasks") && row < item.tasks.len() => {
            item.tasks.remove(row);
        }
        _ => return None,
    }
    Some(())
}

calls! {
    now {
        pub fn workspace_form(mode:&str, features:Vec<&str>, selection:Option<i64>, active:bool, pending:bool, pinned:bool)->WorkspaceForm{
            use WorkspaceEditKind::*;
            let action=match mode{
                "New space"=>Some(Create),"Rename"=>Some(Rename),"Task"=>Some(Task),"Note"=>Some(Note),_=>None,
            };
            let limit=(if matches!(action,Some(Create|Rename)){NAME_LIMIT}else{ENTRY_LIMIT}) as u32;
            let pins=features.contains(&"pins");
            WorkspaceForm{
                action,limit,earlier:selection.is_some_and(|i|i>0),pins,notes:features.contains(&"notes"),
                tasks:features.contains(&"tasks"),quiet:features.contains(&"quiet"),prompt:pending&&!pinned,
                can_pin:active&&pins&&selection.is_some(),
            }
        }
        pub fn workspace_collection_sources(provider:&str, connected:bool)->bool {
            connected && matches!(provider,"discord"|"slack")
        }
        pub fn workspace_collection_channels(team:&str, owners:Vec<Option<&str>>)->Vec<u32>{
            owners.into_iter().enumerate().filter_map(|(i,owner)|(owner==Some(team)).then_some(i as u32)).collect()
        }
        pub fn workspace_collection_rows(choosing:bool,selected:Vec<&str>,query:&str,rows:Vec<CollectionChannel>)->Vec<CollectionEntry>{
            let selected: HashSet<_> = selected.into_iter().collect();
            let query=query.to_lowercase();
            rows.into_iter().enumerate().filter_map(|(i,channel)|{
                let chosen=selected.contains(channel.handle.as_str());
                (choosing||chosen).then(||CollectionEntry{index:i as u32,chosen,
                    matches:channel.label.to_lowercase().contains(&query),
                    unread:if channel.muted||channel.team_muted{0}else{channel.unread},
                })
            }).collect()
        }
        pub fn workspace_collection_pins(changes:Vec<WorkspaceChange>)->Vec<u32>{
            changes.into_iter().enumerate().filter_map(|(i,c)|(c!=WorkspaceChange::Deleted).then_some(i as u32)).collect()
        }
        /// A collection belongs to one installation of a tool.
        pub fn workspace_local_key(source: &str, plugin: &str) -> String {
            format!("local_spaces_{source}_{plugin}")
        }
        pub fn workspace_collections(text: &str) -> Vec<WorkspaceCollection> {
            read(text)
        }
        pub fn workspace_serialize(items: Vec<WorkspaceCollection>) -> String {
            Json::List(items.into_iter().map(WorkspaceCollection::write).collect()).to_string()
        }
        /// Only choices from enabled, authorized tools offering quiet are supplied.
        pub fn workspace_quiet(choices: Vec<&str>) -> Vec<String> {
            let mut seen = HashSet::new();
            choices.into_iter().flat_map(read).filter(|item| item.quiet).flat_map(|item| item.channels).filter(|v| seen.insert(v.clone())).collect()
        }
        /// A changed choice has to be drawn again before it can be edited.
        pub fn workspace_edit(previous: &str, current: &str, active: bool, features: Vec<&str>, change: WorkspaceEdit) -> Option<String> {
            workspace_apply(previous,current,active,features,change).map(|answer|answer.kept)
        }
        pub fn workspace_apply(previous: &str, current: &str, active: bool, features: Vec<&str>, change: WorkspaceEdit) -> Option<WorkspaceChangeResult> {
            if !active || previous != current {
                return None;
            }
            use WorkspaceEditKind::*;
            let (action,index)=(change.action,change.space);
            let mut all = read(current);
            edit(&mut all, change, &features)?;
            let selected=match action{
                Create=>Some(all.len() as u32-1),
                Remove=>None,
                Earlier=>Some(index-1),
                _=>Some(index),
            };
            Some(WorkspaceChangeResult{kept:workspace_serialize(all),selected,reset:action==Remove,pinned:action==Pin})
        }
    }
}
