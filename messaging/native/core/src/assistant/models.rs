//! The on-device model catalogue and the decisions between disk, network and inference operations.
#![expect(clippy::too_many_arguments, reason = "local_provider accepts independent named capabilities from existing device hosts")]
use super::{Assistant, dm::TaskStatus, setup::Setup};
use crate::json::Json;
use crate::text::units;
use crate::time::MINUTE;
use crate::{calls, wire};

const OLLAMA: &str = "ollama:qwen3.5:27b";

struct Model {
    name: &'static str,
    file: &'static str,
    size: i64,
    source: &'static str,
    sha: &'static str,
    summary: bool,
}

const MODELS: &[Model] = &[
    Model {
        name: "qwen25",
        file: "qwen2.5-1.5b-instruct-q4_k_m.gguf",
        size: 1117320736,
        source: "Qwen/Qwen2.5-1.5B-Instruct-GGUF/resolve/main",
        sha: "6a1a2eb6d15622bf3c96857206351ba97e1af16c30d7a74ee38970e434e9407e",
        summary: false,
    },
    Model {
        name: "qwen35Two",
        file: "Qwen3.5-2B-Q4_K_M.gguf",
        size: 1280835840,
        source: "unsloth/Qwen3.5-2B-GGUF/resolve/f6d5376be1edb4d416d56da11e5397a961aca8ae",
        sha: "aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223",
        summary: false,
    },
    Model {
        name: "qwen35Four",
        file: "Qwen3.5-4B-Q4_K_M.gguf",
        size: 2740937888,
        source: "unsloth/Qwen3.5-4B-GGUF/resolve/e87f176479d0855a907a41277aca2f8ee7a09523",
        sha: "00fe7986ff5f6b463e62455821146049db6f9313603938a70800d1fb69ef11a4",
        summary: false,
    },
    Model {
        name: "qwen35Nine",
        file: "Qwen3.5-9B-Q4_K_M.gguf",
        size: 5680522464,
        source: "unsloth/Qwen3.5-9B-GGUF/resolve/3885219b6810b007914f3a7950a8d1b469d598a5",
        sha: "03b74727a860a56338e042c4420bb3f04b2fec5734175f4cb9fa853daf52b7e8",
        summary: true,
    },
    Model {
        name: "qwen35TwentySeven",
        file: "Qwen3.5-27B-Q4_K_M.gguf",
        size: 16740812704,
        source: "unsloth/Qwen3.5-27B-GGUF/resolve/3221f178a6b842d04f1fb42f1c413534adcc0a6a",
        sha: "84b5f7f112156d63836a01a69dc3f11a6ba63b10a23b8ca7a7efaf52d5a2d806",
        summary: true,
    },
];

wire! {
    pub struct AssistantStats {
        pub total:u32,pub needs_you:u32,pub running:u32,pub cost:f64,pub runners:Vec<String>,pub archived:bool,
    }
    pub struct ModelLine {pub mine:bool,pub who:String,pub text:String}
    pub struct ReplyQuestion {pub indices:Vec<u32>,pub key:String,pub transcript:String}
    pub struct DeviceModel {
        pub name:String,pub file:String,pub bytes:i64,pub url:String,pub sha:String,pub summary_only:bool,pub supported:bool,
    }
    pub struct ModelTable {
        pub models:Vec<DeviceModel>,pub inference:bool,pub manage:bool,pub ollama:String,pub retry_ms:i64,pub idle_ms:i64,
    }
    pub struct ModelSelection {pub general:Option<String>,pub summaries:Option<String>,pub ollama:bool}
    pub struct ModelRun {
        pub selected:ModelSelection,pub summary:bool,pub failed:bool,pub cooling:bool,pub wanted:bool,pub paced:bool,
        pub loaded:Option<String>,pub loaded_paced:bool,pub processors:i64,pub recap:bool,pub brief:bool,pub json:bool,
    }
    pub struct ModelSettings {pub threads:i64,pub context_size:i64,pub batch:i64,pub micro_batch:i64}
    pub struct ModelJob {
        pub model:String,pub ollama:bool,pub unload:bool,pub paced:bool,pub threads:i64,pub tokens:i64,pub temp:f64,
        pub context_size:i64,pub batch:i64,pub micro_batch:i64,pub penalty:Option<f64>,
    }
    pub struct ModelSwitch {
        pub cancel:bool,pub unload:bool,pub provider_changed:bool,
    }
    pub struct ModelTransfer {pub action:String,pub offset:i64,pub whole:Option<i64>,pub range:Option<String>}
    pub struct ModelManagement {
        pub name:String,pub action:String,pub installed:bool,pub inference:bool,pub supported:bool,pub busy:bool,
        pub selected:ModelSelection,pub ollama_here:bool,
    }
    pub struct ModelChange {
        pub action:String,pub write:Option<String>,pub summaries:bool,pub next:ModelSelection,
    }
    pub struct ModelError {pub reason:String,pub retry_at:Option<i64>,pub hold:bool}
    pub struct AssistantOptions {
        pub models:Vec<String>,pub efforts:Vec<String>,pub budgets:Vec<f64>,pub run:bool,pub local:bool,pub budget:f64,
    }
    pub struct PictureReview {
        pub provider:Option<String>,pub id:String,pub version:String,pub digest:String,pub icon:bool,pub reviewed:bool,pub paused:bool,
        pub approved_id:Option<String>,pub approved_version:Option<String>,pub approved_digest:Option<String>,
    }
    pub struct AssistantTaskItem {pub status:TaskStatus,pub latest:i64,pub at:i64}
    pub struct TaskArrangement {
        pub layout:String,pub filter:String,pub featured:Option<u32>,pub order:Vec<u32>,pub lanes:Vec<Vec<u32>>,
        pub updated:Vec<i64>,pub show_filters:bool,
    }
}

fn model(name: &str) -> Option<&'static Model> {
    MODELS.iter().find(|m| m.name == name)
}

fn management(input: ModelManagement) -> Option<ModelChange> {
    let m = model(&input.name)?;
    if input.busy || !input.supported {
        return None;
    }
    let mut next = input.selected;
    let mut write = None;
    let mut summaries = false;
    let action = match input.action.as_str() {
        "delete" => {
            if !next.ollama && next.summaries.as_deref() == Some(m.name) {
                write = Some(String::new());
                summaries = true;
                next.summaries = None;
            }
            if next.general.as_deref() == Some(m.name) {
                next.general = None;
            }
            "delete"
        }
        "clear" if next.summaries.is_some() => {
            next.summaries = None;
            next.ollama = false;
            summaries = true;
            write = Some(String::new());
            "switch"
        }
        _ if !input.inference => return None,
        "ollama" if input.ollama_here && m.name == "qwen35TwentySeven" => {
            next.summaries = Some(m.name.into());
            next.ollama = true;
            summaries = true;
            write = Some(OLLAMA.into());
            "switch"
        }
        "summaries" => {
            if input.installed && !next.ollama && next.summaries.as_deref() == Some(m.name) {
                return None;
            }
            next.summaries = Some(m.name.into());
            next.ollama = false;
            summaries = true;
            write = Some(m.file.into());
            if input.installed { "switch" } else { "download" }
        }
        "download" if !m.summary && !input.installed => {
            next.general = Some(m.name.into());
            write = Some(m.file.into());
            "download"
        }
        "use" if !m.summary && input.installed && next.general.as_deref() != Some(m.name) => {
            next.general = Some(m.name.into());
            write = Some(m.file.into());
            "switch"
        }
        _ => return None,
    };
    Some(ModelChange { action: action.into(), write, summaries, next })
}

pub(super) fn stats(chat: &super::dm::Chat) -> AssistantStats {
    let mut out = AssistantStats { total: 0, needs_you: 0, running: 0, cost: 0.0, runners: vec![], archived: false };
    let mut seen = std::collections::HashSet::new();
    for task in chat.tasks() {
        out.total += 1;
        out.archived |= chat.is_away(&task.id);
        if let Some(state) = chat.states.get(&task.id) {
            out.cost += state.cost;
            out.running += u32::from(state.status == TaskStatus::Running);
            out.needs_you += u32::from(state.status == TaskStatus::Asking && !chat.is_away(&task.id));
            if !state.runner.is_empty() && seen.insert(&state.runner) {
                out.runners.push(state.runner.clone());
            }
        }
    }
    out
}

pub(super) fn task_filter(filter: &str) -> &str {
    match filter {
        "you" | "working" | "done" | "archived" => filter,
        _ => "all",
    }
}

calls! {
    now {
        /// A task that stops sending progress may be on a sleeping computer.
        pub fn assistant_quiet(status:TaskStatus,seen:Option<i64>,now:i64)->Option<i64> {
            let elapsed=now.saturating_sub(seen?);
            (status==TaskStatus::Running && elapsed>super::dm::QUIET).then_some(elapsed)
        }
        /// Which lines of a conversation are a question for the reply model.
        pub fn model_question(lines:Vec<ModelLine>)->Option<ReplyQuestion> {
            let mut indices=vec![];
            let mut key=String::new();
            let mut transcript=String::new();
            for (index,line) in lines.iter().enumerate().skip(lines.len().saturating_sub(12)) {
                if units::trim(&line.text).is_empty(){continue;}
                if !indices.is_empty(){key.push('\0');transcript.push('\n');}
                indices.push(index as u32);
                key.push(if line.mine {'1'} else {'0'});
                key.push_str(&line.who);
                key.push('\x01');
                key.push_str(&line.text);
                transcript.push_str(if line.mine {"You"} else if line.who.is_empty() {"Them"} else {&line.who});
                transcript.push_str(": ");
                transcript.push_str(&line.text);
            }
            if lines[*indices.last()? as usize].mine {return None;}
            Some(ReplyQuestion{indices,key,transcript})
        }
        /// A phone uses only already installed translation packs for a summary.
        pub fn model_translation(state:&str,answer:&str,translated:Option<String>)->Option<String> {
            match state {"same"=>Some(answer.into()),"done"=>translated,_=>None}
        }
        /// The stable catalogue, including file names stored by earlier versions.
        pub fn model_table(os:&str)->ModelTable {
            let inference=matches!(os,"windows"|"linux");
            let desktop=inference || os=="macos";
            let models=MODELS.iter().map(|m|DeviceModel{name:m.name.into(),file:m.file.into(),bytes:m.size,
                url:format!("https://huggingface.co/{}/{}",m.source,m.file),sha:m.sha.into(),summary_only:m.summary,supported:!m.summary||desktop}).collect();
            ModelTable{models,inference,manage:desktop||os=="android",ollama:OLLAMA.into(),retry_ms:2*MINUTE,idle_ms:3*MINUTE}
        }
        /// A missing general choice denotes the original model. An empty choice explicitly selects none.
        pub fn model_selected(installed:Vec<String>,general:Option<&str>,summaries:Option<&str>,inference:bool,desktop:bool)->ModelSelection {
            let find=|file:Option<&str>,summary:bool| MODELS.iter().find(|m|inference && file==Some(m.file) && (!m.summary || (summary && desktop))
                && installed.iter().any(|s|s==m.name)).map(|m|m.name.to_owned());
            let ollama=inference && desktop && summaries==Some(OLLAMA);
            ModelSelection{general:find(general.or(Some(MODELS[0].file)),false),summaries:if ollama {Some("qwen35TwentySeven".into())} else {find(summaries,true)},ollama}
        }
        /// A change is applied only once the host has written the choice and, for a download, verified and renamed its file.
        pub fn model_manage(input:ModelManagement)->Option<ModelChange> {management(input)}
        /// Resume an incomplete file. A 416 starts over once. A 200 in reply to a range replaces the old bytes.
        pub fn model_transfer(have:i64,most:Option<i64>,status:Option<i64>,length:i64)->ModelTransfer {
            let mut offset=have.max(0);
            let action=match status {
                None if most==Some(offset)=>"verify",
                None if most.is_some_and(|max|offset>max)=>{offset=0;"restart"},
                None=>"fetch",
                Some(416) if offset>0=>{offset=0;"restart"},
                Some(206)=>"append",
                Some(200)=>{offset=0;"replace"},
                _=>"refuse",
            };
            let whole=(length>=0).then(||offset.checked_add(length)).flatten();
            ModelTransfer{action:action.into(),offset,whole,range:(status.is_none() && action=="fetch" && offset>0).then(||format!("bytes={offset}-"))}
        }
        /// A cancelled download keeps its partial file. A wrong digest cannot activate a model.
        pub fn model_finish(name:&str,stopped:bool,digest:&str)->String {
            if stopped {"stop"} else if model(name).is_some_and(|m|m.sha==digest) {"keep"} else {"discard"}.into()
        }
        /// Switching providers cancels work for the affected selection alone.
        pub fn model_switch(old:ModelSelection,next:ModelSelection,active_summary:bool,loaded:Option<&str>,loaded_paced:bool,pace:bool)->ModelSwitch {
            let provider_changed=old.ollama!=next.ollama;
            let cancel=if active_summary {old.summaries!=next.summaries || provider_changed} else {old.general!=next.general};
            let keep=loaded.is_some() && loaded==next.general.as_deref() && loaded_paced==(!next.ollama && next.general==next.summaries && pace);
            ModelSwitch{cancel,unload:!keep,provider_changed}
        }
        /// Parameters for a resident engine on this device.
        pub fn model_settings(processors:i64)->ModelSettings{
            ModelSettings{threads:(processors/2).clamp(1,2),context_size:2048,batch:256,micro_batch:64}
        }
        /// Recheck the request when it reaches the front of the queue.
        pub fn model_run(input:ModelRun)->Option<ModelJob> {
            let r=input;
            let name=if r.summary {r.selected.summaries.as_deref()} else {r.selected.general.as_deref()}?;
            let ollama=r.summary && r.selected.ollama;
            if !r.wanted || (r.summary && r.failed) || (!ollama && r.cooling) || (!r.summary && model(name)?.summary) {return None;}
            let paced=r.paced && (ollama || (!r.selected.ollama && r.selected.summaries.as_deref()==Some(name)));
            let unload=!ollama && r.loaded.as_deref().is_some_and(|s|s!=name || r.loaded_paced!=paced);
            let (tokens,temp,penalty)=if r.recap {(if r.brief {80}else{160},0.0,Some(1.05))} else if r.json {(90,0.5,None)} else {(70,0.2,None)};
            let params=model_settings(r.processors);
            Some(ModelJob{model:name.into(),ollama,unload,paced,threads:params.threads,tokens,temp,context_size:params.context_size,batch:params.batch,micro_batch:params.micro_batch,penalty})
        }
        /// A load failure rests that model for two minutes. A summary failure waits for an explicit retry.
        pub fn model_failure(reason:&str,ollama:bool,summary:bool,loaded:bool,now:i64)->ModelError {
            let message=reason.to_ascii_lowercase();
            let memory=["memory","model requires","allocate"].iter().any(|s|message.contains(s));
            ModelError{reason:if memory {"memory"} else if ollama {"ollama"} else {"load"}.into(),
                retry_at:(!ollama && !loaded).then(||now.saturating_add(2*MINUTE)),hold:summary && (ollama||!loaded)}
        }
        /// The provider that may answer a request on this device.
        pub fn local_provider(method:&str,inference:bool,ollama:bool,general:bool,summaries:bool,apple:bool,remote:bool,wanted:bool)->String {
            if !wanted {"skip"}
            else if inference && method=="status" && ollama {"ollama"}
            else if inference && (if matches!(method,"summarize"|"status"){summaries}else{general}) {"model"}
            else if apple && remote && method!="status" {"serial"}
            else {"system"}.into()
        }
        /// At most three suggestions from the on-device model.
        pub fn model_replies(answer:&str)->Option<Vec<String>> {
            let data=Json::read(answer)?;
            let out:Vec<_>=data.get("replies")?.list()?.iter().filter_map(Json::str).map(units::trim).filter(|s|!s.is_empty()).take(3).map(|s|{
                if s.get(..4).is_some_and(|start|start.eq_ignore_ascii_case("you:")) {s[4..].trim_start_matches(crate::text::is_gap).into()} else {s.into()}
            }).collect();
            (!out.is_empty()).then_some(out)
        }
        /// Which devices can answer, and the budget read from this computer's saved setup.
        pub fn assistant_options(who:Assistant,settings:&str,enabled:bool,desktop:bool)->AssistantOptions {
            let setup=Setup::read(who,&Json::read(settings).unwrap_or_default());
            AssistantOptions{models:who.models().iter().map(|s|s.to_string()).collect(),efforts:who.efforts().iter().map(|s|s.to_string()).collect(),
                budgets:vec![5.,10.,20.,50.,100.],budget:setup.budget,run:enabled && desktop && who!=Assistant::Local && setup.runs_here,local:enabled && who==Assistant::Local}
        }
        /// The reviewed package, version and digest have to describe this exact image service.
        pub fn picture_reviewed(review:PictureReview)->bool {
            let r=review;
            r.provider.as_ref()==Some(&r.id) && r.icon && r.reviewed && !r.paused && r.approved_id.as_ref()==Some(&r.id)
                && r.approved_version.as_ref()==Some(&r.version) && r.approved_digest.as_ref()==Some(&r.digest)
        }
        /// Arrange only the tasks present in this thread view, given oldest first. Indices refer to that list.
        pub fn assistant_arrange(items:Vec<AssistantTaskItem>,layout:&str,filter:&str,total:u32,archived:bool)->TaskArrangement {
            let layout=match layout {"timeline"|"board"|"terminal"=>layout,_=>"focus"};
            let filter=task_filter(filter);
            let mut order:Vec<_>=(0..items.len() as u32).rev().collect();
            let updated:Vec<i64>=items.iter().map(|m|m.at.max(m.latest)).collect();
            let mut lanes=vec![vec![],vec![],vec![]];
            let mut featured=None;
            if layout=="timeline" {order.sort_by_key(|&i|std::cmp::Reverse(updated[i as usize]));}
            if layout=="board" {
                for &i in &order {
                    let s=items[i as usize].status;
                    lanes[if s==TaskStatus::Asking {0} else if s.is_open(){1} else {2}].push(i);
                }
            }
            if layout=="focus" && filter!="archived" {
                for which in [TaskStatus::Asking,TaskStatus::Running,TaskStatus::Waiting] {
                    if let Some(at)=order.iter().position(|&i|items[i as usize].status==which){
                        featured=Some(order[at]);
                        order[..=at].rotate_right(1);
                        break;
                    }
                }
            }
            TaskArrangement{layout:layout.into(),filter:filter.into(),featured,order,lanes,updated,show_filters:filter!="all"||total>5||archived}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_files_an_older_version_installed() {
        let known = Json::read(include_str!("../../vectors/assistant_models_v1.json")).unwrap();
        let table = model_table("linux");
        let rows = known.list().unwrap();
        assert_eq!(rows.len(), table.models.len());
        for (model, row) in table.models.iter().zip(rows) {
            assert_eq!(*row, crate::json!([&*model.name, &*model.file, model.bytes, &*model.url, &*model.sha, model.summary_only]));
        }
        assert!(!model_table("android").models[4].supported);
        let installed = vec!["qwen25".into(), "qwen35Nine".into()];
        let first = model_selected(installed.clone(), None, Some(OLLAMA), true, true);
        assert!(first.ollama);
        assert_eq!(first.general.as_deref(), Some("qwen25"));
        let second = model_selected(installed, Some(MODELS[3].file), Some(MODELS[3].file), true, true);
        assert_eq!(second.general, None);
        assert_eq!(second.summaries.as_deref(), Some("qwen35Nine"));
    }
    #[test]
    fn resume_replace_or_discard() {
        assert_eq!(model_transfer(20, Some(100), None, -1).range.as_deref(), Some("bytes=20-"));
        assert_eq!(model_transfer(20, Some(100), Some(200), 80).offset, 0);
        assert_eq!(model_transfer(20, Some(100), Some(206), 80).whole, Some(100));
        assert_eq!(model_transfer(20, None, Some(416), 0).action, "restart");
        assert_eq!(model_transfer(0, None, Some(416), 0).action, "refuse");
        assert_eq!(model_finish("qwen25", false, MODELS[0].sha), "keep");
        assert_eq!(model_finish("qwen25", false, MODELS[1].sha), "discard");
        assert_eq!(model_finish("qwen25", true, ""), "stop");
    }
    #[test]
    fn no_charge_or_repeated_load_for_a_stopped_request() {
        let model = ModelRun {
            selected: model_selected(vec!["qwen25".into()], None, None, true, true),
            summary: false,
            failed: false,
            cooling: true,
            wanted: true,
            paced: false,
            loaded: None,
            loaded_paced: false,
            processors: 8,
            recap: false,
            brief: false,
            json: false,
        };
        assert!(model_run(model.clone()).is_none());
        assert!(model_run(ModelRun { wanted: false, cooling: false, ..model }).is_none());
        let failure = model_failure("Cannot allocate", false, true, false, 100);
        assert_eq!(failure.retry_at, Some(120_100));
        assert!(failure.hold);
        let setup = Setup::read(Assistant::Claude, &crate::json!({"budget":5.0,"run":false}));
        let after = assistant_options(Assistant::Claude, &setup.json().to_string(), true, true);
        assert_eq!(after.budget, 5.0);
        assert!(!after.run);
    }
    #[test]
    fn one_question_first_then_the_remaining_inbox() {
        let items = [TaskStatus::Asking, TaskStatus::Waiting, TaskStatus::Running]
            .into_iter()
            .enumerate()
            .map(|(i, status)| AssistantTaskItem { status, latest: i as i64, at: 0 })
            .collect::<Vec<_>>();
        let focus = assistant_arrange(items.clone(), "inbox", "", 3, false);
        assert_eq!(focus.order, [0, 2, 1]);
        assert_eq!(assistant_arrange(items.clone(), "focus", "archived", 3, true).featured, None);
        assert_eq!(assistant_arrange(items, "board", "all", 3, false).lanes, [vec![0], vec![2, 1], vec![]]);
        assert_eq!(model_replies(r#"{"replies":[" You: Yes ","",null,"why","ok","four"]}"#).unwrap(), ["Yes", "why", "ok"]);
    }
    #[test]
    fn only_the_reviewed_install_is_a_provider() {
        let reviewed = PictureReview {
            provider: Some("paint".into()),
            id: "paint".into(),
            version: "1".into(),
            digest: "a".into(),
            icon: true,
            reviewed: true,
            paused: false,
            approved_id: Some("paint".into()),
            approved_version: Some("1".into()),
            approved_digest: Some("a".into()),
        };
        assert!(picture_reviewed(reviewed.clone()));
        assert!(!picture_reviewed(PictureReview { paused: true, ..reviewed.clone() }));
        assert!(!picture_reviewed(PictureReview { digest: "b".into(), ..reviewed }));
    }
}
