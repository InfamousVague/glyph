//! Decisions where the running account meets the device's model and preferences.
//! A host keeps listeners, file and inference handles, and invokes callbacks.
use super::device::{RecapConnection, RecapProducer, RecapRead, recap_connection, recap_visible, recap_waiters};
use super::engine::RecapConfig;
use super::local::{RecapMailbox, RecapUnreadPlan, RecapUnreadState, recap_ignore, recap_mailbox, recap_unread_plan};
use crate::assistant::models::{self, ModelChange, ModelJob, ModelManagement, ModelRun, ModelSelection};
use crate::text::units;
use crate::{calls, names, wire};

wire! {
    pub struct RecapUnreadInput {
        pub unread:bool,pub muted:bool,pub blocked:bool,pub people:Vec<bool>,
        pub enabled:bool,pub front:bool,pub reading:bool,pub newest:i64,pub held:Option<i64>,pub status:String,
    }
    pub struct RecapUnreadCache {
        pub current:bool,pub model:bool,pub receiving:bool,pub kind:String,pub received:bool,pub answered:bool,
    }
    pub struct RecapDigest { pub name:String, pub reset:bool, pub drop:u32 }
    pub struct RecapRetry { pub model:String, pub until:i64 }
    pub struct RecapInference {
        pub selected:ModelSelection,pub summary:bool,pub failed:bool,pub retry:Option<RecapRetry>,pub now:i64,
        pub wanted:Option<bool>,pub paced:bool,pub loaded:Option<String>,pub loaded_paced:bool,pub processors:i64,
        pub recap:bool,pub brief:bool,pub json:bool,
    }
    pub struct RecapGeneration {
        pub job:Option<ModelJob>,pub retry:Option<RecapRetry>,pub watch:bool,pub idle:bool,pub threads:Option<i64>,
    }
    pub struct RecapProviderInput {
        pub method:String, pub inference:bool, pub ollama:bool, pub general:bool,
        pub summaries:bool, pub apple:bool, pub remote:bool, pub wanted:bool,
    }
    pub struct RecapRoute { pub backend:RecapBackend, pub serial:bool }
    pub struct RecapTrial { pub end:Option<String>, pub message:Option<String> }
    pub struct RecapPreferences {
        pub summaries:String, pub maps:String, pub share:String, pub default_share:bool,
        pub retired:Vec<String>,
    }
    pub struct RecapSetup {
        pub owner:Option<String>, pub old:Option<String>, pub attached:bool,
        pub desktop:bool, pub prior:Option<RecapConfig>,
        pub summaries:Option<bool>, pub maps:Option<bool>, pub shared:Option<bool>,
        pub rests:bool, pub front:bool, pub code:String, pub language:Option<String>, pub model:Option<String>,
    }
    pub struct RecapBinding {
        pub config:RecapConfig, pub connection:RecapConnection, pub mailbox:RecapMailbox,
    }
    pub struct RecapDispatch {
        pub selected:Option<u32>, pub cancelled:Vec<u32>, pub poll:bool,
        pub queued:i64, pub waiting:i64,
    }
}

names! {
    pub enum RecapBackend { Skip, Ollama, Replies, Summarize, Available, PlatformReplies, PlatformSummary, PlatformStatus }
    pub enum RecapFileEvent { Reserve, Fetch, FetchSummaries, Kept, Removed, Failed, Finished }
    pub enum RecapFileOp { Fetch, Notify, Write, Select, Delete }
}
wire! {
    pub struct RecapInventory {
        pub supported:bool, pub busy:bool, pub installed:Vec<String>,
        pub downloading:Option<String>, pub failed:Option<String>, pub summary:Option<String>,
    }
    pub struct RecapDiscovery { pub files:RecapInventory, pub selected:Option<ModelSelection> }
    pub struct RecapFilePlan { pub ops:Vec<RecapFileOp>, pub change:ModelChange }
}

calls! {
    now {
        /// Each digest has one entry. Check it against its actual source,
        /// avoiding separate remote and local reads and never copying the answer.
        pub fn recap_unread_view(input:RecapUnreadInput,digest:bool,cache:Option<RecapUnreadCache>)->RecapUnreadPlan {
            let saved=cache.is_some_and(|row|row.answered && recap_visible(RecapRead {
                current:row.current,model:row.model,receiving:row.receiving,remote:row.received,
                received:row.received,kind:Some(row.kind),expected:super::asked::Kind::Unread.word().into(),
            }));
            recap_unread_plan(RecapUnreadState{
                unread:input.unread,ignored:recap_ignore(input.muted,input.blocked,input.people),
                enabled:input.enabled,front:input.front,newest:input.newest,held:input.held,reading:input.reading,
                digest,saved,available:input.status=="available",
            })
        }
        /// Resolve a miss in the isolate's transcript cache. A hit can be
        /// promoted locally without sending a transcript across the bridge.
        pub fn recap_digest(kind:&str,text:&str,code:&str,previous:Option<&str>,count:u32)->RecapDigest {
            let reset=previous!=Some(code);
            let retained=if reset {0} else {count};
            RecapDigest {
                name:super::requests::recap_name(kind,text,code), reset,
                drop:super::device::recap_trim_cache(retained.saturating_add(1),true),
            }
        }
        /// Review the current selection only when its turn reaches the engine.
        /// An expired failure is forgotten only by a request for that model.
        pub fn recap_inference(input:RecapInference)->RecapGeneration {
            let selected=if input.summary{&input.selected.summaries}else{&input.selected.general};
            let wait=selected.as_ref().zip(input.retry.as_ref()).map(|(name,prior)|
                super::device::recap_load_wait(name,Some(&prior.model),Some(prior.until),input.now));
            let job=models::model_run(ModelRun{
                selected:input.selected,summary:input.summary,failed:input.failed,
                cooling:wait.as_ref().is_some_and(|plan|plan.cooling),wanted:input.wanted.unwrap_or(true),
                paced:input.paced,loaded:input.loaded,loaded_paced:input.loaded_paced,processors:input.processors,
                recap:input.recap,brief:input.brief,json:input.json,
            });
            let retry=input.retry.filter(|_|!wait.is_some_and(|plan|plan.clear));
            let watch=job.is_some() && input.wanted.is_some();
            let idle=job.as_ref().is_some_and(|job|!job.ollama);
            let threads=job.as_ref().filter(|job|job.ollama && job.paced).map(|job|job.threads);
            RecapGeneration{job,retry,watch,idle,threads}
        }
        pub fn recap_route(input:RecapProviderInput)->RecapRoute {
            use RecapBackend::*;
            let method=input.method.as_str();
            let provider=models::local_provider(method,input.inference,input.ollama,input.general,
                input.summaries,input.apple,input.remote,input.wanted);
            let backend=match provider.as_str() {
                "skip"=>Skip,
                "ollama"=>Ollama,
                "model"=>match method {"replies"=>Replies,"summarize"=>Summarize,_=>Available},
                _=>match method {"replies"=>PlatformReplies,"summarize"=>PlatformSummary,_=>PlatformStatus},
            };
            RecapRoute{backend,serial:provider=="serial"}
        }
        /// Check for a changed provider even after the final trial.
        pub fn recap_benchmark(status:&str,live:bool,completed:u32)->RecapTrial {
            let end=if status!="available"{Some("unavailable")}
                else if !live{Some("changedModel")}
                else if completed>=crate::look::meter::meter_policy().trials{Some("completed")}
                else{None};
            RecapTrial{end:end.map(str::to_owned),message:end.is_none().then(||super::device::recap_trial_message(completed))}
        }
        pub fn recap_preferences(desktop:bool)->RecapPreferences {
            RecapPreferences {
                summaries:"summaries".into(), maps:"chat_map_summaries".into(),
                share:if desktop {"send_phone_summaries"} else {"use_desktop_summaries"}.into(),
                default_share:!desktop,
                retired:["summary_","tldr_summaries_","tldr_week_","map_summaries_"].map(String::from).into(),
            }
        }
        pub fn recap_setup(input:RecapSetup)->RecapBinding {
            let config=RecapConfig {
                summaries:input.summaries.unwrap_or(true), maps:input.maps.unwrap_or(true),
                shared:input.shared.unwrap_or(false), rests:input.rests, front:input.front,
                code:input.code, language:input.language.unwrap_or_default(),
                model:input.model.unwrap_or_else(|| "system".into()),
            };
            let mailbox=recap_mailbox(input.owner.as_deref().unwrap_or_default(),input.desktop,config.summaries,config.shared);
            let connection=recap_connection(RecapProducer{
                old:input.old, owner:input.owner, attached:input.attached,
                same:input.prior.as_ref()==Some(&config), model:input.prior.map(|it|it.model),
                next:config.model.clone(),
            });
            RecapBinding { config, mailbox, connection }
        }
        pub fn recap_dispatch(live:Vec<bool>,pressed:bool,pending:u32)->RecapDispatch {
            let waiters=recap_waiters(live);
            let waiting=i64::from(pending);
            RecapDispatch {selected:waiters.selected,cancelled:waiters.cancelled,
                poll:waiters.selected.is_some() && !pressed, queued:waiting-1, waiting}
        }
        pub fn recap_discover(installed:Vec<String>,general:Option<&str>,summaries:Option<&str>,inference:bool,desktop:bool)->RecapDiscovery {
            let selected=inference.then(||models::model_selected(
                installed.clone(),general.map(units::trim),summaries.map(units::trim),inference,desktop,
            ));
            let files=RecapInventory{supported:true,busy:false,installed,downloading:None,failed:None,summary:None};
            RecapDiscovery {files,selected}
        }
        /// Only one operation can touch the directory at a time, including the
        /// async check for a running provider. Keep a failed download's purpose
        /// until that model is removed or another download replaces it.
        pub fn recap_files(prior:RecapInventory,event:RecapFileEvent,model:&str)->Option<RecapInventory> {
            use RecapFileEvent::*;
            let mut files=prior;
            match event {
                Reserve=>{
                    if files.busy || !files.supported {return None;}
                    files.busy=true;
                    files.failed=None;
                }
                Fetch|FetchSummaries=>{
                    files.downloading=Some(model.into());
                    files.summary=(event==FetchSummaries).then(||model.into());
                }
                Kept=>{
                    if !files.installed.iter().any(|m|m==model) {files.installed.push(model.into());}
                    files.summary=None;
                }
                Removed=>{
                    if files.summary.as_deref()==Some(model){files.summary=None;}
                    files.installed.retain(|m|m!=model);
                }
                Failed|Finished=>{
                    if event==Failed {files.failed=Some(model.into());}
                    files.downloading=None;
                    files.busy=false;
                }
            }
            Some(files)
        }
        /// Persistence has to finish before changing selections. A deletion
        /// releases the resident engine before the host unlinks the weights.
        pub fn recap_file_plan(request:ModelManagement)->Option<RecapFilePlan> {
            use RecapFileOp::*;
            let install=super::device::recap_install(request)?;
            let change=install.change;
            let mut ops=Vec::new();
            if change.action=="download"{ops.push(Fetch);}
            if install.announce{ops.push(Notify);}
            if change.write.is_some(){ops.push(Write);}
            if install.switch_model{ops.push(Select);}
            if change.action=="delete"{ops.push(Delete);}
            Some(RecapFilePlan{ops,change})
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;

    #[test]
    fn setup_and_generation_match_recorded_callback_state() {
        let cases = Json::read(include_str!("../../vectors/recap_setup_v7.json")).unwrap();
        for row in cases.get("setup").unwrap().list().unwrap() {
            let values = row.list().unwrap();
            let bit = |n: u32| values[0].int().unwrap() & (1_i64 << n) != 0;
            let desktop = bit(1);
            let preferences = recap_preferences(desktop);
            let input = RecapSetup {
                old: Some("me".into()),
                owner: Some("me".into()),
                attached: true,
                desktop,
                prior: None,
                summaries: bit(0).then(|| bit(2)),
                maps: bit(0).then(|| bit(3)),
                shared: bit(0).then(|| if preferences.share == "send_phone_summaries" { bit(4) } else { bit(5) }),
                rests: true,
                front: true,
                code: String::new(),
                language: None,
                model: None,
            };
            let plan = recap_setup(input.clone());
            assert_eq!(plan.connection, RecapConnection::Open);
            let config = plan.config;
            assert_eq!(config.model, "system");
            let actual = [config.summaries, config.maps, config.shared, plan.mailbox.sending, plan.mailbox.receiving];
            assert_eq!(actual.map(Json::from).as_slice(), &values[1..]);
            let same = RecapSetup { prior: Some(config), ..input };
            assert_eq!(recap_setup(same.clone()).connection, RecapConnection::Same);
            assert_eq!(recap_setup(RecapSetup { front: false, ..same }).connection, RecapConnection::Choose);
        }
        for row in cases.get("dispatch").unwrap().list().unwrap() {
            let values = row.list().unwrap();
            let mask = values[0].int().unwrap();
            let plan = recap_dispatch((0..3).map(|n| mask & (1_i64 << n) != 0).collect(), mask & 8 != 0, 3);
            assert_eq!(Json::from(plan.cancelled.into_iter().map(i64::from).collect::<Vec<_>>()), values[1]);
            assert_eq!(plan.selected.map(i64::from), values[2].int());
            assert_eq!(Some(plan.poll), values[3].bool());
            assert_eq!(Some(plan.queued), values[4].int());
            assert_eq!(Some(plan.waiting), values[5].int());
        }
    }
    #[test]
    fn model_inventory_and_write_order_match_dart() {
        use RecapFileEvent::*;
        let cases = Json::read(include_str!("../../vectors/recap_files_v7.json")).unwrap();
        for row in cases.get("rows").unwrap().list().unwrap() {
            let values = row.list().unwrap();
            let mask = values[0].int().unwrap();
            let end = values[1].str().unwrap();
            let files = RecapInventory {
                supported: mask & 1 != 0,
                busy: mask & 2 != 0,
                installed: vec!["other".into()],
                downloading: None,
                failed: Some("old".into()),
                summary: Some("other".into()),
            };
            let mut states = Vec::new();
            let capture =
                |f: &RecapInventory| crate::json!([f.busy, f.failed.clone(), f.downloading.clone(), f.summary.clone(), f.installed.clone()]);
            if let Some(mut files) = recap_files(files, Reserve, "model") {
                states.push(capture(&files));
                assert!(recap_files(files.clone(), Reserve, "other").is_none());
                if matches!(end, "delete" | "unrelated") {
                    files = recap_files(files, Removed, if end == "delete" { "other" } else { "model" }).unwrap();
                } else {
                    files = recap_files(files, if mask & 4 != 0 { FetchSummaries } else { Fetch }, "model").unwrap();
                    states.push(capture(&files));
                    if end == "kept" {
                        files = recap_files(files, Kept, "model").unwrap();
                    }
                }
                let finish = if matches!(end, "failed" | "wrong") { Failed } else { Finished };
                files = recap_files(files, finish, "model").unwrap();
                states.push(capture(&files));
            }
            assert_eq!(Json::from(states), values[2]);
        }
        for row in cases.get("steps").unwrap().list().unwrap() {
            let values = row.list().unwrap();
            let setup = values[0].list().unwrap();
            let action = setup[0].str().unwrap();
            let name = if action == "ollama" { "qwen35TwentySeven" } else { "qwen25" };
            let chosen = action == "clear" || (action == "delete" && !setup[3].bool().unwrap());
            let plan = recap_file_plan(ModelManagement {
                name: name.into(),
                action: action.into(),
                installed: setup[1].bool().unwrap(),
                inference: true,
                supported: true,
                busy: false,
                ollama_here: true,
                selected: ModelSelection { general: None, summaries: chosen.then(|| name.into()), ollama: false },
            })
            .unwrap();
            let expected: Vec<_> = values[1].list().unwrap().iter().map(|v| RecapFileOp::named(v.str().unwrap()).unwrap()).collect();
            assert_eq!(plan.ops, expected, "{action}");
        }
        let input = vec!["qwen25".to_string()];
        let desktop = recap_discover(input.clone(), None, Some(" \tollama:qwen3.5:27b\n"), true, true);
        let selection = desktop.selected.unwrap();
        assert!(selection.ollama);
        assert_eq!(selection.general.as_deref(), Some("qwen25"));
        assert!(recap_discover(input, None, None, false, true).selected.is_none());
    }
    #[test]
    fn provider_and_benchmark_match_recordings() {
        let cases = Json::read(include_str!("../../vectors/recap_provider_v7.json")).unwrap();
        for row in cases.get("routes").unwrap().list().unwrap() {
            let values = row.list().unwrap();
            let bit = |n: u32| values[1].int().unwrap() & (1_i64 << n) != 0;
            let route = recap_route(RecapProviderInput {
                method: values[0].str().unwrap().into(),
                inference: bit(0),
                ollama: bit(1),
                general: bit(2),
                summaries: bit(3),
                apple: bit(4),
                remote: bit(5),
                wanted: !bit(7),
            });
            assert_eq!(Some(route.backend), RecapBackend::named(values[2].str().unwrap()));
            assert_eq!(Some(route.serial), values[3].bool());
        }
        for row in cases.get("benchmark").unwrap().list().unwrap() {
            let values = row.list().unwrap();
            let mut calls = 0;
            loop {
                let plan = recap_benchmark(values[0].str().unwrap(), i64::from(calls) < values[1].int().unwrap(), calls);
                if let Some(end) = plan.end {
                    assert_eq!(Some(i64::from(calls)), values[2].int());
                    assert_eq!(Some(end.as_str()), values[3].str());
                    break;
                }
                assert_eq!(plan.message.unwrap(), super::super::device::recap_trial_message(calls));
                calls += 1;
                assert!(calls <= 3);
            }
        }
    }
    #[test]
    fn engine_cooldown_and_timer_plans_match_host() {
        let cases = Json::read(include_str!("../../vectors/recap_inference_v7.json")).unwrap();
        for row in cases.list().unwrap() {
            let v = row.list().unwrap();
            let bit = |n: u32| v[0].int().unwrap() & (1_i64 << n) != 0;
            let input = RecapInference {
                selected: ModelSelection { general: Some("qwen35Two".into()), summaries: bit(2).then(|| "qwen25".into()), ollama: bit(1) },
                summary: bit(0),
                failed: bit(4),
                retry: Some(RecapRetry { model: "qwen25".into(), until: 100 }),
                now: if bit(3) { 100 } else { 99 },
                wanted: bit(5).then_some(true),
                paced: bit(6),
                loaded: None,
                loaded_paced: false,
                processors: 8,
                recap: false,
                brief: false,
                json: false,
            };
            let plan = recap_inference(input.clone());
            assert_eq!(Some(plan.retry.is_none()), v[1].bool());
            assert_eq!(plan.job.as_ref().map(|job| job.model.as_str()), v[2].str());
            assert_eq!(Some(plan.watch), v[3].bool());
            assert_eq!(Some(plan.idle), v[4].bool());
            assert_eq!(plan.threads, v[5].int());
            let stale = recap_inference(RecapInference { wanted: Some(false), ..input });
            assert!(stale.job.is_none() && !stale.watch && !stale.idle);
        }
    }
    #[test]
    fn digest_misses_invalidate_language_and_evict_oldest() {
        use std::collections::VecDeque;
        let rows = Json::read(include_str!("../../vectors/recap_digests_v7.json")).unwrap();
        let mut keys = VecDeque::new();
        let mut previous = None;
        for row in rows.list().unwrap() {
            let v = row.list().unwrap();
            let code = v[0].str().unwrap();
            let n = v[1].int().unwrap();
            let hit = keys.iter().position(|k| *k == (code, n));
            assert_eq!(Some(hit.is_some()), v[3].bool());
            if let Some(index) = hit {
                keys.remove(index);
            } else {
                let text = format!("message{n}");
                let plan = recap_digest("tldr", &text, code, previous, keys.len() as u32);
                assert_eq!(Some(plan.reset), v[2].bool());
                assert_eq!(Some(plan.drop != 0), v[4].bool());
                assert_eq!(plan.name, super::super::requests::recap_name("tldr", &text, code));
                if plan.reset {
                    keys.clear();
                }
                for _ in 0..plan.drop {
                    keys.pop_front();
                }
                previous = Some(code);
            }
            keys.push_back((code, n));
            assert_eq!(Some(keys.len() as i64), v[5].int());
        }
    }
    #[test]
    fn unread_visibility_read_and_retry_match_the_recorded_host() {
        let traces = Json::read(include_str!("../../vectors/recap_unread_v8.json")).unwrap();
        for row in traces.list().unwrap() {
            let v = row.list().unwrap();
            let mask = v[0].int().unwrap();
            let bit = |i: u32| mask & (1_i64 << i) != 0;
            let input = RecapUnreadInput {
                unread: bit(0),
                muted: bit(1),
                blocked: bit(2),
                people: vec![bit(3)],
                enabled: bit(4),
                front: bit(5),
                reading: bit(6),
                newest: 100,
                held: Some(if bit(7) { 100 } else { 50 }),
                status: if bit(9) { "available" } else { "downloadable" }.into(),
            };
            let mut outcomes = 0;
            for i in 0..4 {
                let cache = (i != 0 && bit(8)).then(|| RecapUnreadCache {
                    current: bit(10),
                    model: bit(11),
                    receiving: bit(12),
                    kind: if bit(13) { "conversation" } else { "message" }.into(),
                    received: i == 1,
                    answered: i != 3,
                });
                let plan = recap_unread_view(input.clone(), bit(8), cache);
                let flags = i64::from(plan.display) | (i64::from(plan.generate) << 1) | (i64::from(plan.read) << 2);
                outcomes |= flags << (3 * i);
            }
            assert_eq!(Some(outcomes), v[1].int(), "{mask}");
        }
    }
}
