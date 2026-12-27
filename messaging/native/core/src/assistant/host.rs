//! Decisions shared by the assistant inbox, its transport and the computer running a task.
use super::dm::{TaskStatus, TaskWay};
use super::views::{Busy, TaskView};
use super::{Assistant, tools};
use crate::json::Json;
use crate::text::units;
use crate::{calls, names, wire};

names! {
    pub enum AssistantNotice { Ignore, Retry, Hear, Ask, Running }
    pub enum AssistantControl { Stop, Archive, Unarchive }
    pub enum AssistantActivity { Tasks, Quiet, Working, Thinking, Doing, Waiting, Local }
    pub enum AssistantWait { Write, Queue, Replace }
    pub enum AssistantMedium { Plain, Picture, Pdf }
}
wire! {
    /// Durations are in milliseconds. The task driver and the network adapter use the same defaults.
    pub struct AssistantLimits {
        pub ready_for: i64, pub quiet: i64, pub caption: u32, pub rounds: u32, pub tokens: i64,
        pub direct: Vec<String>, pub concurrency: Vec<u32>,
        pub claim: i64, pub beat: i64, pub doing: i64, pub ready: i64,
        pub connect: i64, pub receive: i64, pub transfer: i64, pub finish: i64,
        pub shell: i64, pub interrupt: i64, pub interval: i64, pub slack: i64, pub notes: i64,
    }
    pub struct AssistantPoll { pub code: Option<i64>, pub wait_us: Option<i64>, pub restart: bool }
    pub struct AssistantRoute {pub room:String,pub relay:bool,pub straight:bool}
    pub struct AssistantLink {pub action:AssistantControl,pub task:String}
    pub struct AssistantCard {pub url:String,pub action:AssistantControl,pub text:String}
    pub struct AssistantLine {pub activity:AssistantActivity,pub live:bool,pub count:i64,pub words:String}
    pub struct AssistantView {pub layout:String,pub filter:String,pub reveal:bool,pub visible:Vec<Option<TaskView>>}
    pub struct AssistantBatch {pub paths:Vec<String>,pub caption:String,pub cache:Vec<u32>}
    pub struct AssistantUpload {pub groups:Vec<AssistantBatch>,pub reveal:bool,pub unarchive:bool,pub stop:bool}
    pub struct AssistantNews {pub who:Assistant,pub kind:String,pub hello:String,pub signal:Option<String>,pub sender:String,pub me:Option<String>,pub sealed:bool,pub connected:bool}
}

fn activity(busy: Busy, local: bool, doing: &str) -> AssistantLine {
    use AssistantActivity as A;
    let live = busy.is_live();
    let (activity, count, words) = match busy {
        Busy::Tasks(n) => (A::Tasks, n as i64, String::new()),
        Busy::Waiting(n) => (A::Waiting, n as i64, String::new()),
        Busy::Quiet(name, n) => (A::Quiet, n, name),
        _ if local => (A::Local, 0, units::trim(doing).to_owned()),
        Busy::Working => (A::Working, 0, String::new()),
        Busy::Thinking => (A::Thinking, 0, String::new()),
        Busy::On(words) => (A::Doing, 0, words),
    };
    AssistantLine { activity, count, words, live }
}

fn scheme(who: Assistant) -> String {
    format!("uplink-{}:", who.name())
}
fn control(open: bool, away: bool) -> AssistantControl {
    if open {
        AssistantControl::Stop
    } else if away {
        AssistantControl::Unarchive
    } else {
        AssistantControl::Archive
    }
}
fn name(action: AssistantControl) -> &'static str {
    match action {
        AssistantControl::Stop => "stop",
        AssistantControl::Archive => "archive",
        AssistantControl::Unarchive => "unarchive",
    }
}

calls! {
    now {
        pub fn assistant_limits() -> AssistantLimits {
            use super::desk::{CLAIM, BEAT, DOING, READY};
            AssistantLimits {
                claim: CLAIM, beat: BEAT, doing: DOING, ready: READY,
                ready_for: super::dm::READY, quiet: super::dm::QUIET, caption: super::dm::TEXT_WITH_FILES as u32,
                rounds: super::run::ROUNDS, tokens: super::talk::WORDS,
                direct: vec!["p2p".into(), "lan".into()], concurrency: vec![1, 2, 3, 5, 8],
                connect: 20_000, receive: 600_000, transfer: 300_000, finish: 30_000,
                shell: 1_200_000, interrupt: 3_000, interval: 5_000, slack: 90_000, notes: super::told::NOTES as i64,
            }
        }
        pub fn assistant_slept(gap_us: i64) -> bool {
            let limits = assistant_limits();
            gap_us > (limits.interval + limits.slack) * 1_000
        }
        /// Only the small trailer following the command's marker crosses the bridge.
        /// A complete reply wins over an interrupt, and an interrupt wins over timeout.
        pub fn assistant_poll(trailer: Option<&str>, ended: bool, left_us: i64) -> AssistantPoll {
            if let Some(tail) = trailer {
                let first = units::trim(tail).split(crate::text::is_gap).next().unwrap_or_default();
                let code = units::integer(first).unwrap_or(0);
                AssistantPoll {code: Some(code), wait_us: None, restart: false}
            } else if ended {
                AssistantPoll {code: Some(130), wait_us: None, restart: false}
            } else if left_us < 0 {
                AssistantPoll {code: Some(124), wait_us: None, restart: true}
            } else {
                AssistantPoll {code: None, wait_us: Some(left_us.min(1_000_000)), restart: false}
            }
        }
        /// Keep starter prompts and the text sent to the model on the same project rules.
        pub fn assistant_project_mentioned(text:&str)->bool {super::told::is_about_uplink(text)}
        pub fn assistant_project_guide(push:bool,prs:bool)->String {super::told::uplink_guide(push,prs)}
        /// One active write and at most one subsequent write, always the newest request.
        pub fn assistant_log_wait(active:bool,queued:bool)->AssistantWait{
            if queued{AssistantWait::Replace}else if active{AssistantWait::Queue}else{AssistantWait::Write}
        }
        /// The default code folder when this computer has no explicit selection.
        pub fn assistant_folder(setting:&str,home:&str,development:bool)->String{
            if !setting.is_empty(){setting.into()}else if development{format!("{home}/Development")}else{home.into()}
        }
        /// The waiting tasks up to this message, excluding the task itself.
        pub fn assistant_ahead(waiting:Vec<i64>,at:i64,own:bool)->u32{
            waiting.partition_point(|&t|t<=at).saturating_sub(usize::from(own)) as u32
        }
        /// Each route is tried in order until a send succeeds. Direct links supplement a successful room broadcast.
        pub fn assistant_routes(who:Assistant,way:TaskWay,connected:bool)->Vec<AssistantRoute>{
            if who==Assistant::Local||!connected{return vec![];}
            let mut routes=vec![];
            if way==TaskWay::Line{routes.push(AssistantRoute{room:"live".into(),relay:false,straight:true});}
            routes.push(AssistantRoute{room:if way==TaskWay::Kept{"kept"}else{"live"}.into(),relay:way!=TaskWay::Room,straight:false});
            routes
        }
        /// Which messages of this account require an answer from this chat.
        pub fn assistant_notice(news:AssistantNews)->AssistantNotice{
            use AssistantNotice as N;
            let AssistantNews{who,kind,hello,signal,sender,me,sealed,connected}=news;
            if !connected||!sealed||Some(sender)!=me||who==Assistant::Local{return N::Ignore;}
            let normal=format!("{}-dm",who.name());
            if kind==normal||kind==format!("{normal}-live"){N::Hear}
            else if kind==hello{N::Ask}
            else if kind=="voice"&&signal.as_deref()==Some("rcq"){N::Running}
            else{N::Retry}
        }
        /// Controls are local to their assistant and require one task id.
        pub fn assistant_link(who:Assistant,url:&str)->Option<AssistantLink>{
            let (verb,task)=url.strip_prefix(&scheme(who))?.split_once('/')?;
            if task.contains('/'){return None;}
            let action=*AssistantControl::ALL.iter().find(|&&it|name(it)==verb)?;
            Some(AssistantLink{action,task:task.into()})
        }
        /// Whether an address belongs to an assistant chat.
        pub fn assistant_owns(url:&str)->bool{
            Assistant::ALL.iter().any(|&who|url.starts_with(&scheme(who)))
        }
        /// The task control and activity shown under a message.
        pub fn assistant_card(who:Assistant,task:&str,status:TaskStatus,doing:&str,away:bool)->AssistantCard{
            let action=control(status.is_open(),away);
            let url=format!("{}{}/{task}",scheme(who),name(action));
            let text=if status==TaskStatus::Running{doing.into()}else{String::new()};
            AssistantCard{url,action,text}
        }
        /// A snapshot of the work above a composer. A missing status is the chat itself.
        pub fn assistant_line(who:Assistant,status:Option<TaskStatus>,doing:&str,runner:&str,quiet:Option<i64>,ahead:u32,running:u32)->Option<AssistantLine>{
            let busy=Busy::of(status,doing,runner,quiet,ahead as usize,running as usize)?;
            Some(activity(busy,who==Assistant::Local,doing))
        }
        /// The Inbox and Focus settings now mean the same view.
        pub fn assistant_view(layout:&str,filter:&str)->AssistantView{
            let layout=if layout=="inbox"{"focus"}else{layout};
            let filter=super::models::task_filter(filter);
            // Compile the filter once per view. The host only maps matching row handles to widgets.
            let visible = std::iter::once(None).chain(TaskView::ALL.iter().copied().map(Some))
                .filter(|v|assistant_in_view(*v,filter)).collect();
            AssistantView{layout:layout.into(),filter:filter.into(),reveal:matches!(filter,"archived"|"done"|"you"),visible}
        }
        /// Which thread to draw in the selected view.
        pub fn assistant_in_view(task:Option<TaskView>,view:&str)->bool{
            if view=="all"{task!=Some(TaskView::Archived)}else{matches!(view,"archived"|"working"|"you"|"done")&&task==TaskView::named(view)}
        }
        /// Place one file card under the task and the rest in its thread.
        pub fn assistant_upload(paths:Vec<String>,caption:&str,root:Option<&str>)->AssistantUpload{
            let caption=units::trim(caption);
            let groups=paths.chunks(5).enumerate().map(|(index,paths)|{
                let cache=paths.iter().enumerate().filter_map(|(i,p)|(!p.starts_with("content:")).then_some(i as u32)).collect();
                AssistantBatch{paths:paths.to_vec(),caption:if index==0{caption.into()}else{String::new()},cache}
            }).collect();
            let sent=!paths.is_empty();
            // Chat::put_away checks the current archive state after all the file cards are posted.
            let unarchive=sent&&root.is_some();
            AssistantUpload{groups,reveal:sent&&root.is_none(),unarchive,stop:unarchive&&caption.to_lowercase()=="stop"}
        }
        /// The browser tool set given on the first turn is fixed for the life of a conversation.
        pub fn assistant_browses(tools:Option<&str>,bytes:u32,available:bool)->bool{
            match tools.and_then(Json::read){
                Some(Json::List(list))=>tools::has_browser(&list),
                _=>bytes<=2&&available,
            }
        }
        /// An empty key and a key for the other company are different refusals.
        pub fn assistant_key_problem(who:Assistant,key:&str)->Option<super::jobs::TaskEnd>{
            use super::jobs::TaskEnd;
            if key.is_empty(){Some(TaskEnd::NoKey)}else{who.is_for_another(key).then_some(TaskEnd::WrongKey)}
        }
        /// A failed browser result is carried as text in the tool result.
        pub fn assistant_browser_error(name:&str,content:&str)->String{
            let raw=Json::read(content).unwrap_or_default();
            let words=raw.list().unwrap_or_default().iter().filter(|v|v.get_str("type")==Some("text")).map(|v|v.get_str("text").unwrap_or("null")).collect::<Vec<_>>().join("\n");
            if words.is_empty(){format!("Error: {name} failed.")}else{words}
        }
        /// What to tell the model when a file cannot be shared.
        pub fn assistant_send_error(missing:Vec<String>,available:bool)->Option<String>{
            if !missing.is_empty(){Some(format!("There is no file at {}.",missing.join(", ")))}
            else{(!available).then(||"Files can't be sent to the thread from here.".into())}
        }
        /// A completed upload.
        pub fn assistant_sent_files(paths:Vec<String>)->String{
            if let [path]=paths.as_slice(){format!("Sent {} to the thread.",path.rsplit('/').next().unwrap_or_default())}
            else{format!("Sent {} files to the thread.",paths.len())}
        }
        /// Whether the file can also be shown to the model.
        pub fn assistant_medium(path:&str)->AssistantMedium{
            let ext=path.rsplit('.').next().unwrap_or_default().to_lowercase();
            if ext=="pdf"{return AssistantMedium::Pdf;}
            #[cfg(not(target_family="wasm"))]
            if super::editor::PICTURES.contains(&ext.as_str()){return AssistantMedium::Picture;}
            AssistantMedium::Plain
        }
    }
    aside{
        /// Keep only the maps in a readable list of messages or tools, as in the original task logs.
        pub fn assistant_log_rows(data:&str)->Option<String>{
            let Json::List(rows)=Json::read(data)?else{return None};
            Some(Json::List(rows.into_iter().filter(|it|it.map().is_some()).collect()).to_string())
        }
        /// Read the global notes and only those project indices belonging to this code folder.
        pub fn assistant_notes(who:Assistant,folder:&str,home:&str,most:u32)->String{
            #[cfg(not(target_family="wasm"))]
            {project_notes(who,folder,home,most as usize)}
            #[cfg(target_family="wasm")]
            {let _=(who,folder,home,most);String::new()}
        }
    }
}

#[cfg(not(target_family = "wasm"))]
fn project_notes(who: Assistant, folder: &str, home: &str, most: usize) -> String {
    use std::collections::HashMap;
    use std::fs;
    use std::path::Path;
    fn key(path: &str) -> String {
        path.replace('/', "-")
    }
    fn collect(dir: &str, depth: usize, all: &mut HashMap<String, String>) {
        if depth > 3 {
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            if !e.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let Some(path) = e.path().to_str().map(str::to_owned) else {
                continue;
            };
            let name = path.rsplit('/').next().unwrap_or_default();
            if name.starts_with('.') || matches!(name, "node_modules" | "build") {
                continue;
            }
            all.insert(key(&path), path.clone());
            let git = e.path().join(".git");
            if !git.is_dir() && !git.is_file() {
                collect(&path, depth + 1, all);
            }
        }
    }
    fn read(path: &str) -> Option<String> {
        fs::read_to_string(path).ok().map(|s| s.strip_prefix('\u{feff}').unwrap_or(&s).to_owned())
    }
    if who == Assistant::Codex {
        let text = read(&format!("{home}/.codex/AGENTS.md")).unwrap_or_default();
        return super::told::notes(who, &[("", &text)]);
    }
    let global = format!("{home}/.claude/CLAUDE.md");
    let mut files = Vec::new();
    if let Some(body) = read(&global) {
        files.push((format!("{global} (their instructions for all work)"), body));
    }
    let projects = format!("{home}/.claude/projects");
    if Path::new(&projects).is_dir() {
        let mut all = HashMap::from([(key(folder), folder.to_owned())]);
        collect(folder, 1, &mut all);
        let Ok(entries) = fs::read_dir(&projects) else {
            return String::new();
        };
        let mut found = vec![];
        for e in entries.flatten() {
            if !e.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let Some(path) = e.path().to_str().map(str::to_owned) else {
                continue;
            };
            let Some(repo) = all.get(path.rsplit('/').next().unwrap_or_default()) else {
                continue;
            };
            if e.path().join("memory/MEMORY.md").is_file() {
                found.push((repo, path));
            }
        }
        found.sort_by(|a, b| units::order(a.0, b.0));
        for (repo, dir) in found {
            let path = format!("{dir}/memory/MEMORY.md");
            let Some(body) = read(&path) else {
                return String::new();
            };
            files.push((format!("{path} (their notes for {repo}; each line points to a file in {dir}/memory/ with the whole note: read it with cat before acting on it)"),body));
        }
    }
    let parts = files.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect::<Vec<_>>();
    super::told::notes_with_limit(who, &parts, most)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_deadlines_preserve_the_marker_and_wake_boundaries() {
        assert!(!assistant_slept(95_000_000));
        assert!(assistant_slept(95_000_001));
        for (trailer, ended, left, code, wait, restart) in [
            (Some(" 17\n"), true, -1, Some(17), None, false),
            (Some("\t-3 output"), false, 99, Some(-3), None, false),
            (Some("bogus"), false, 0, Some(0), None, false),
            (Some(""), false, -1, Some(0), None, false),
            (None, true, -1, Some(130), None, false),
            (None, false, -1, Some(124), None, true),
            (None, false, 0, None, Some(0), false),
            (None, false, 987, None, Some(987), false),
            (None, false, 1_500_000, None, Some(1_000_000), false),
        ] {
            let poll = assistant_poll(trailer, ended, left);
            assert_eq!((poll.code, poll.wait_us, poll.restart), (code, wait, restart));
        }
    }

    #[test]
    fn released_device_defaults() {
        let answers: serde_json::Value = serde_json::from_str(include_str!("../../vectors/assistant_limits_0166.json")).unwrap();
        let limits = assistant_limits();
        let local = crate::assistant::device::assistant_local_limits();
        assert_eq!(answers["durations"], serde_json::json!([limits.ready_for, limits.ready, limits.quiet, local.metadata]));
        assert_eq!(answers["links"], serde_json::json!(limits.direct));
        assert_eq!(answers["files"], limits.caption);
        assert_eq!(answers["mosts"], serde_json::json!(limits.concurrency));
        assert_eq!((limits.tokens, limits.notes, limits.rounds), (16_000, 60_000, 250));
    }

    #[test]
    fn routes_keep_offline_and_local_chats_separate() {
        for way in TaskWay::ALL {
            assert!(assistant_routes(Assistant::Local, *way, true).is_empty());
            assert!(assistant_routes(Assistant::Claude, *way, false).is_empty());
        }
        let routes = assistant_routes(Assistant::Claude, TaskWay::Line, true);
        assert_eq!(
            routes,
            [
                AssistantRoute { room: "live".into(), relay: false, straight: true },
                AssistantRoute { room: "live".into(), relay: true, straight: false }
            ]
        );
        let mut news = AssistantNews {
            who: Assistant::Claude,
            kind: "claude-dm-live".into(),
            hello: "hello".into(),
            signal: None,
            sender: "self".into(),
            me: Some("self".into()),
            sealed: true,
            connected: true,
        };
        assert_eq!(assistant_notice(news.clone()), AssistantNotice::Hear);
        news.kind = "voice".into();
        news.signal = Some("rcq".into());
        assert_eq!(assistant_notice(news.clone()), AssistantNotice::Running);
        news.sender = "someone".into();
        assert_eq!(assistant_notice(news.clone()), AssistantNotice::Ignore);
        news.sender = "self".into();
        news.sealed = false;
        assert_eq!(assistant_notice(news), AssistantNotice::Ignore);
    }

    #[test]
    fn chat_controls_attachments_and_history() {
        assert_eq!(assistant_link(Assistant::Claude, "uplink-codex:stop/shop"), None);
        assert_eq!(assistant_link(Assistant::Claude, "uplink-claude:archive/a/b"), None);
        assert_eq!(assistant_link(Assistant::Claude, "uplink-claude:stop/task").unwrap().action, AssistantControl::Stop);
        let mut paths: Vec<_> = (0..6).map(|n| format!("/task/{n}")).collect();
        paths[2] = "content:third".into();
        let upload = assistant_upload(paths, " STOP ", Some("t"));
        assert!(upload.stop && upload.unarchive && !upload.reveal);
        assert_eq!(upload.groups.len(), 2);
        assert_eq!(upload.groups[0].cache, [0, 1, 3, 4]);
        assert_eq!(upload.groups[0].caption, "STOP");
        assert!(upload.groups[1].caption.is_empty());
        let empty = assistant_upload(vec![], "stop", Some("t"));
        assert!(!empty.unarchive && !empty.reveal && !empty.stop);
        let fresh = assistant_upload(vec!["/file".into()], "stop", None);
        assert!(!fresh.unarchive && fresh.reveal && !fresh.stop);
        assert!(assistant_browses(None, 2, true));
        assert!(!assistant_browses(None, 3, true));
        assert!(!assistant_browses(Some("[]"), 2, true));
        assert!(assistant_browses(Some(r#"[{"type":"browser_toolset_20260801"}]"#), 5, false));
        assert_eq!(assistant_log_rows(r#"[{"a":true},null,1,["a"],{"b":"two"}]"#).as_deref(), Some(r#"[{"a":true},{"b":"two"}]"#));
        assert!(assistant_log_rows("{").is_none());
        assert_eq!(assistant_ahead(vec![1, 3, 3, 5], 3, true), 2);
        assert_eq!(assistant_ahead(vec![1, 3, 3, 5], 4, false), 3);
    }
}
