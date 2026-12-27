//! The installed pack host supplies file handles, live SDK objects and call tokens.
//! Choose which handles to use here. No pending operation grants future access.
use super::{
    device::{DevelopmentSource, plugin_developer_change, plugin_source_read},
    drafts::developer_problem,
    format::MOST,
    messages::{PackCost, PackField, PackTag, pack_cost},
    names::{is_apps_id, is_id, listed, section_of, tag_of, version},
};
use crate::{calls, names, talk::songs::song_id, wire};

names! {
    pub enum PackToolStep { Blocked, Local, Call }
    pub enum PackQueueStep { Stale, Invalid, Preview, Send }
    pub enum PackPreviewPress { Add, Skip, Toggle }
}

wire! {
    pub struct PackHostLoad {
        pub start: bool,
        pub wait_us: i64,
    }
    pub struct PackHostFiles {
        pub store: Option<String>,
        pub drafts: Option<String>,
        pub package: String,
        pub approval: String,
        pub listing: String,
        pub source: String,
        pub revoked: String,
        pub unverified: String,
    }
    pub struct PackHostMounts {
        pub store: Vec<u32>,
        pub drafts: Vec<u32>,
    }
    pub struct PackHostControls {
        pub choose: bool,
        pub warn: bool,
        pub stop: bool,
        pub lift_from: Option<u32>,
    }
    pub struct PackHostSection {
        pub key: String,
        pub kind: String,
    }
    pub struct PackHostSetting {
        pub key: Option<String>,
        pub kind: String,
    }
    pub struct PackHostManifest {
        pub id: String,
        pub sections: Vec<PackHostSection>,
        pub settings: Vec<PackHostSetting>,
        pub slots: Vec<Vec<String>>,
        pub incoming: Vec<String>,
        pub remote: bool,
        pub tool: bool,
        pub calls: bool,
    }
    pub struct PackHostLayout {
        pub circle: bool,
        pub ids: Vec<String>,
        pub tabs: Vec<u32>,
        pub filters: Vec<u32>,
        pub settings: Vec<String>,
        pub phone_only: Vec<u32>,
        pub toggles: Vec<String>,
        pub menu: bool,
        pub header: bool,
        pub message: bool,
        pub incoming: bool,
        pub tool: PackToolStep,
    }
    pub struct PackHostCharge {
        pub count: u32,
        pub cost: Option<PackCost>,
    }
    pub struct PackHostDraft {
        pub running: bool,
        pub effects: bool,
    }
    pub struct PackHostTrial {
        pub seen: bool,
        pub tags: Vec<PackTag>,
        pub section: Option<String>,
        pub actions: Vec<u32>,
        pub compare: bool,
    }
    pub struct PackHostMedia {
        pub held: bool,
        pub eligible: bool,
        pub sounds: bool,
        pub music: bool,
    }
    pub struct PackHostGrants {
        pub allowed: Vec<u32>,
        pub changed: bool,
        pub sounds: bool,
        pub music: bool,
    }
    pub struct PackHostPad {
        pub digest: String,
        pub eligible: bool,
        pub sounds: bool,
        pub count: u32,
    }
    pub struct PackHostQueue {
        pub step: PackQueueStep,
        pub track: Option<String>,
    }
    pub struct PackPreviewState {
        pub playing: bool,
        pub queue: Vec<String>,
    }
}

fn positions(items: impl IntoIterator<Item = bool>) -> Vec<u32> {
    items.into_iter().enumerate().filter_map(|(i, yes)| yes.then_some(i as u32)).collect()
}

calls! {
    now {
        /// All callers wait on the first scan. A timed-out view never cancels the scan.
        pub fn pack_host_load(loading: bool, within_us: Option<i64>) -> PackHostLoad {
            PackHostLoad { start: !loading, wait_us: within_us.unwrap_or(3_000_000) }
        }
        /// File names stay compatible with copies that predate the app rename.
        pub fn pack_host_files(store:bool,drafts:bool)->PackHostFiles{
            PackHostFiles{
                store:store.then(||"store".into()),drafts:drafts.then(||"dev".into()),
                package:"package.ghostplugin".into(),approval:"approval.json".into(),listing:"listing.json".into(),
                source:"source.json".into(),revoked:"revoked.json".into(),unverified:"unverified.json".into(),
            }
        }
        /// Select directories before opening any package files or considering
        /// their approvals. Keep pack discovery order and visit newest versions first.
        pub fn pack_host_folders(names: Vec<&str>, versions: bool) -> Vec<u32> {
            if !versions {
                return positions(names.into_iter().map(|name| is_id(name) && !is_apps_id(name)));
            }
            let mut selected: Vec<_> = names.into_iter().enumerate().filter_map(|(i, name)| {
                version(name).map(|v| (std::cmp::Reverse(v), i as u32))
            }).collect();
            selected.sort_unstable();
            selected.into_iter().map(|(_, i)| i).collect()
        }
        /// A too-large file must be reported as such, without allocating the file's actual size.
        pub fn pack_host_oversize(length:i64)->Option<u32>{(length>MOST as i64).then_some(MOST as u32+1)}
        pub fn pack_host_date(ms:i64)->i64{ms.clamp(-8640000000000000,8640000000000000)}
        pub fn pack_host_preload(allowed:bool,loading:bool,prepared:bool)->bool{allowed&&!loading&&!prepared}
        pub fn pack_host_roster(loading:bool,ask:bool)->bool{!loading&&ask}
        pub fn pack_host_ready(loaded:bool,gone:bool)->bool{loaded&&!gone}
        pub fn pack_host_development(attached:bool,gone:bool,allowed:bool,on:bool)->Option<String>{
            if !pack_host_ready(attached,gone){return Some("not_loaded".into())}
            developer_problem(allowed,on).map(Into::into)
        }
        pub fn pack_host_draft(mounted:bool,running:bool,valid:bool,effects:bool)->PackHostDraft{
            PackHostDraft{running:mounted&&running,effects:valid&&effects}
        }
        pub fn pack_host_mounts(store:Vec<bool>,drafts:Vec<bool>)->PackHostMounts{
            PackHostMounts{store:positions(store),drafts:positions(drafts)}
        }
        pub fn pack_host_source(raw:&str)->DevelopmentSource{
            plugin_source_read(raw).unwrap_or_else(||DevelopmentSource{kind:"paste".into(),url:None,path:None,name:None})
        }
        pub fn pack_host_change(allowed:bool,on:bool,previous:bool,running:Vec<bool>)->Option<Vec<u32>>{
            if on==previous{return None}
            plugin_developer_change(allowed,on,running)
        }
        pub fn pack_host_diagnostic(source:&str,same:bool)->bool{source=="dev"&&same}
        pub fn pack_host_notice(what:&str)->Option<String>{
            match what{"withdrawn"|"paused"=>Some(what.to_owned()),"loaded"=>Some("api_loaded".into()),_=>None}
        }
        /// A rejected action can also yield no result. Only send package bytes for a cache miss.
        pub fn pack_host_needs_bytes(digest:&str)->bool{super::messages::program(digest,None).is_none()}
        pub fn pack_host_controls(live:bool,choose:Option<bool>,mine:bool,waiting:u32)->PackHostControls{
            let stop=live&&choose.is_some()&&mine;
            PackHostControls{
                choose:live&&choose!=Some(false),warn:live&&choose==Some(false),stop,
                lift_from:(stop&&waiting>1).then_some(1),
            }
        }
        pub fn pack_host_place(remote:bool,ios:bool)->String{
            if !remote{"phone"}else if ios{"iPhone"}else{"computer"}.into()
        }
        pub fn pack_host_contacts(by_name:bool,readable:bool)->bool{!by_name||readable}
        /// Compute all registry slots together, retaining manifest order for sections and settings.
        pub fn pack_host_layout(pack:PackHostManifest)->PackHostLayout{
            let slot=|name:&str|pack.slots.iter().flatten().any(|s|s==name);
            let toggles=pack.settings.iter().filter(|s|s.kind=="toggle").filter_map(|s|s.key.clone()).collect();
            let phone_only=positions(pack.settings.iter().map(|s|pack.remote&&s.kind=="toggle"&&s.key.as_ref().is_some_and(|key|pack.incoming.contains(key))));
            PackHostLayout{
                circle:pack.calls,
                ids:pack.sections.iter().map(|s|section_of(&pack.id,&s.key)).collect(),
                tabs:positions(pack.sections.iter().map(|s|s.kind=="tab")),
                filters:positions(pack.sections.iter().map(|s|s.kind=="filter")),
                settings:pack.settings.iter().filter_map(|s|s.key.clone()).collect(),phone_only,toggles,
                menu:slot("list.conversation.menu"),header:slot("conversation.header"),message:slot("conversation.message.menu"),
                incoming:!pack.incoming.is_empty(),
                tool:if !pack.tool{PackToolStep::Blocked}else if pack.calls{PackToolStep::Call}else{PackToolStep::Local},
            }
        }
        pub fn pack_host_menu(has_section:bool,section:Option<&str>)->Option<String>{
            has_section.then(||section.unwrap_or_default().to_owned())
        }
        pub fn pack_host_space(voice:bool,in_call:bool)->bool{voice&&in_call}
        pub fn pack_host_tool(step:PackToolStep,paused:bool,session:bool)->PackToolStep{
            if paused||!session{PackToolStep::Blocked}else{step}
        }
        pub fn pack_host_offered(step:PackToolStep,bound:bool)->bool{
            match step{PackToolStep::Blocked=>false,PackToolStep::Local=>true,PackToolStep::Call=>bound}
        }
        /// An ordinary message action has no call grant. A scoped tool always needs the bound one.
        pub fn pack_host_action(paused:bool,device:Option<bool>,grant:Option<bool>)->bool{
            !paused&&device!=Some(false)&&grant!=Some(false)
        }
        pub fn pack_host_charge(expected:u32,seen:Vec<bool>,compiled:bool,had:Option<PackCost>,at:i64,took:i64)->Option<PackHostCharge>{
            if seen.len()!=expected as usize{return None}
            let count=seen.into_iter().filter(|s|*s).count() as u32;
            (count!=0).then(||PackHostCharge{count,cost:compiled.then(||pack_cost(had,at,took,count,None))})
        }
        /// Explicit choices are written last so they override the trial's optional switch defaults.
        pub fn pack_host_defaults(id:&str,switch_key:&str,toggles:Vec<String>,enabled:bool,prefs:Vec<PackField>)->Vec<PackField>{
            let prefix=format!("plugin_{}_",listed(id));
            let mut values=vec![PackField{name:switch_key.into(),value:"on".into()}];
            if enabled{
                values.extend(toggles.into_iter().map(|key|PackField{name:format!("{prefix}{key}"),value:"on".into()}));
            }
            for field in prefs{
                let name=format!("{prefix}{}",field.name);
                if let Some(found)=values.iter_mut().find(|p|p.name==name){found.value=field.value}
                else{values.push(PackField{name,value:field.value});}
            }
            values
        }
        pub fn pack_host_trial(id:&str,sorts:bool,eligible:bool,tags:Vec<PackTag>,section:Option<&str>,labels:Vec<bool>,store:bool)->PackHostTrial{
            let prefix=tag_of(id,"");
            let tags=tags.into_iter().filter_map(|tag|{
                let name=tag.name.strip_prefix(&prefix)?.to_owned();
                Some(PackTag{name,detail:tag.detail})
            }).collect();
            let compare=section.is_some()&&store;
            PackHostTrial{seen:sorts&&eligible,tags,section:section.and_then(|s|s.strip_prefix(&section_of(id,"")).map(Into::into)),actions:positions(labels),compare}
        }
        pub fn pack_host_builtins(sources:Vec<&str>)->Vec<u32>{positions(sources.into_iter().map(|source|source=="builtIn"))}
        /// Keep identical installations' tokens. A replacement of equal length is still a change.
        pub fn pack_host_grants(plugins:Vec<PackHostMedia>,previous:u32)->PackHostGrants{
            let allowed=positions(plugins.iter().map(|p|p.eligible));
            let changed=allowed.len()!=previous as usize||plugins.iter().any(|p|p.eligible&&!p.held);
            let sounds=plugins.iter().any(|p|p.eligible&&p.sounds);
            let music=plugins.iter().any(|p|p.eligible&&p.music);
            PackHostGrants{allowed,changed,sounds,music}
        }
        pub fn pack_host_bind(space:&str,current:&str,token:bool,eligible:bool,active:bool)->bool{
            space==current&&token&&eligible&&active
        }
        pub fn pack_host_bound(ended:bool,same:bool,device:bool,eligible:bool)->bool{!ended&&same&&device&&eligible}
        pub fn pack_host_permission(active:bool,allowed:bool)->bool{active&&allowed}
        pub fn pack_host_pad(current:bool,may_speak:bool,digest:&str,index:u32,plugins:Vec<PackHostPad>)->Option<u32>{
            if !current||!may_speak{return None}
            let (i,plugin)=plugins.iter().enumerate().find(|(_,p)|p.digest==digest&&p.eligible&&p.sounds)?;
            (index<plugin.count).then_some(i as u32)
        }
        pub fn pack_host_playback(active:bool,busy:bool)->bool{active&&!busy}
        pub fn pack_host_song(text:&str)->Option<String>{song_id(text).map(|id|format!("spotify:track:{id}"))}
        pub fn pack_host_enqueue(active:bool,busy:bool,preview:&str,shown:&str,live:bool)->PackHostQueue{
            use PackQueueStep::*;
            let track=song_id(shown);
            let step=if !active||preview!=shown{Stale}else if track.is_none(){Invalid}else if !live{Preview}else if busy{Stale}else{Send};
            PackHostQueue{step,track}
        }
        pub fn pack_host_preview(before:PackPreviewState,press:PackPreviewPress,track:Option<String>,limit:u32)->PackPreviewState{
            let mut state=before;
            match press{
                PackPreviewPress::Toggle => state.playing = !state.playing,
                PackPreviewPress::Skip if !state.queue.is_empty()=>{state.queue.remove(0);}
                PackPreviewPress::Add if state.queue.len()<limit as usize=>state.queue.extend(track),
                _=>{}
            }
            state
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{json, json::Json};

    fn layout(kinds: Vec<String>, tool: bool, calls: bool) -> PackHostLayout {
        pack_host_layout(PackHostManifest {
            id: "try".into(),
            sections: kinds.into_iter().enumerate().map(|(i, kind)| PackHostSection { key: format!("s{i}"), kind }).collect(),
            settings: vec![
                PackHostSetting { key: Some("flag".into()), kind: "toggle".into() },
                PackHostSetting { key: Some("note".into()), kind: "words".into() },
            ],
            slots: vec![vec!["conversation.header".into()]],
            incoming: vec!["flag".into()],
            remote: true,
            tool,
            calls,
        })
    }

    #[test]
    fn scan_ignores_unrelated_folders_before_reading_packages() {
        assert_eq!(pack_host_folders(vec!["github", "12", "Upper", "ghoststuff", "bills", "abc"], false), [4, 5]);
        let versions = vec!["01.0.0", "0.11.1", "1.2.1", "1.10.0", "0.0.0", "100000.1.1", "backup", "1.1"];
        assert_eq!(pack_host_folders(versions, true), [3, 2, 1, 4]);
    }

    #[test]
    fn dart_host_answers_before_switch() {
        let samples = Json::read(include_str!("../../vectors/pack_host_v1.json")).unwrap();
        let indices = |v: Vec<u32>| v.into_iter().map(i64::from).collect::<Vec<_>>();
        let track = "1234567890123456789012";
        let url = format!("spotify:track:{track}");
        for case in samples.list().unwrap() {
            let row = case.list().unwrap();
            let bit = |n: i64| row[1].int().unwrap() & n != 0;
            let strings = || row[1].list().unwrap().iter().map(|s| s.str().unwrap().to_owned()).collect::<Vec<_>>();
            let got = match row[0].str().unwrap() {
                "call" => {
                    let bind = pack_host_bind("space", if bit(2) { "space" } else { "other" }, bit(16), bit(1), bit(8));
                    let live = pack_host_bound(bit(4), bit(16), bit(8), bit(1));
                    let candidates = vec![PackHostPad { digest: "hash".into(), eligible: bit(1), sounds: bit(64), count: 1 }];
                    let pad = pack_host_pad(pack_host_ready(bit(2), bit(4)), bit(32), "hash", 0, candidates);
                    json!([bind, live, pad.is_some(), pack_host_permission(bit(8), bit(64)), pack_host_permission(bit(8), bit(2))])
                }
                "tool" => {
                    let step = pack_host_tool(layout(vec![], bit(4), bit(8)).tool, bit(1), bit(2));
                    let ready = step != PackToolStep::Blocked;
                    let offered = pack_host_offered(step, bit(16));
                    let active = pack_host_action(bit(1), Some(bit(32)), Some(bit(16)));
                    let action = pack_host_action(bit(1), bit(2).then_some(bit(32)), None);
                    json!([ready, offered, active, action, pack_host_space(bit(64), bit(8))])
                }
                "load" => {
                    let ready = pack_host_ready(bit(1), bit(2));
                    let preload = pack_host_preload(bit(4), bit(16), bit(32));
                    let ask = pack_host_roster(bit(16), bit(64));
                    let dev = pack_host_development(true, false, bit(4), bit(8));
                    let draft = pack_host_draft(bit(1), bit(8), true, false);
                    json!([ready, preload, ask, dev.is_none(), draft.running, pack_host_ready(bit(8), bit(2))])
                }
                "context" => {
                    let draft = pack_host_draft(bit(16), !bit(64), bit(16), bit(32));
                    json!([pack_host_place(bit(1), bit(2)), pack_host_contacts(bit(4), bit(8)), draft.effects, draft.running])
                }
                "charge" => {
                    let charge = pack_host_charge(if bit(16) { 3 } else { 2 }, vec![bit(1), bit(2), bit(4)], bit(8), None, 1000, 10);
                    Json::from(charge.map(|p| json!([i64::from(p.count), p.cost.is_some()])))
                }
                "preview" => {
                    let shown = if bit(8) { url.as_str() } else { "not a song" };
                    let queue = pack_host_enqueue(bit(1), bit(2), if bit(4) { shown } else { "changed" }, shown, bit(16));
                    Json::from(match queue.step {
                        PackQueueStep::Send => "send",
                        PackQueueStep::Stale => "stale",
                        PackQueueStep::Invalid => "invalid",
                        PackQueueStep::Preview => "preview",
                    })
                }
                "queue" => {
                    let press = match row[2].str().unwrap() {
                        "skip" => PackPreviewPress::Skip,
                        "toggle" => PackPreviewPress::Toggle,
                        _ => PackPreviewPress::Add,
                    };
                    let state = pack_host_preview(PackPreviewState { playing: true, queue: strings() }, press, Some("new".into()), 100);
                    json!([state.playing, state.queue])
                }
                "at" => Json::from(pack_host_date(row[1].int().unwrap())),
                "bytes" => Json::from(pack_host_oversize(row[1].int().unwrap()).map(i64::from)),
                "prefs" => {
                    let prefs =
                        row[2].map().unwrap().0.iter().map(|(k, v)| PackField { name: k.to_owned(), value: v.str().unwrap().into() }).collect();
                    let defaults = pack_host_defaults("try", "switch", layout(vec![], false, false).toggles, row[1].bool().unwrap(), prefs);
                    Json::List(defaults.into_iter().map(|f| json!([f.name, f.value])).collect())
                }
                "tags" => {
                    let tags = strings().into_iter().map(|name| PackTag { name, detail: None }).collect();
                    let p = pack_host_trial("try", true, true, tags, Some("xtry0one"), vec![], true);
                    assert_eq!(p.section.as_deref(), Some("one"));
                    assert!(p.compare && p.seen);
                    Json::from(p.tags.into_iter().map(|tag| tag.name).collect::<Vec<_>>())
                }
                "sections" => {
                    let shape = layout(strings(), false, false);
                    assert!(shape.header && !shape.menu && !shape.message && shape.incoming);
                    assert_eq!(shape.phone_only, vec![0]);
                    json!([indices(shape.tabs), indices(shape.filters)])
                }
                "actions" => {
                    let p = pack_host_trial("try", false, true, vec![], None, vec![!strings().is_empty(), false, true], true);
                    assert!(!p.compare && !p.seen);
                    let slots = ["row", "conversation.header", "conversation.message.menu"];
                    Json::from(p.actions.into_iter().map(|i| slots[i as usize].to_owned()).collect::<Vec<_>>())
                }
                _ => panic!("unrecorded host choice {case}"),
            };
            assert_eq!(&got, row.last().unwrap(), "{case}");
        }
    }

    #[test]
    fn mounted_and_live_controls() {
        let samples = Json::read(include_str!("../../vectors/pack_mounts_v1.json")).unwrap();
        let indices = |v: Vec<u32>| v.into_iter().map(i64::from).collect::<Vec<_>>();
        for case in samples.list().unwrap() {
            let row = case.list().unwrap();
            let bit = |n: i64| row[1].int().unwrap() & n != 0;
            let got = match row[0].str().unwrap() {
                "mode" => {
                    let stop = pack_host_change(bit(1), bit(2), bit(4), vec![bit(8), bit(16), bit(32)]).map(indices);
                    let heard = pack_host_diagnostic(if bit(8) { "dev" } else { "reviewed" }, bit(32) && bit(16));
                    json!([stop, heard])
                }
                "mounts" => {
                    let mounted = pack_host_mounts(vec![bit(1), bit(2), bit(4)], vec![bit(8), bit(16), bit(32)]);
                    json!([indices(mounted.store), indices(mounted.drafts)])
                }
                "controls" => {
                    let waiting = (row[1].int().unwrap() >> 4) as u32;
                    let controls = pack_host_controls(bit(1), bit(2).then_some(bit(4)), bit(8), waiting);
                    let movable = indices((controls.lift_from.unwrap_or(waiting)..waiting).collect());
                    json!([controls.choose, controls.warn, controls.stop, movable])
                }
                "notice" => Json::from(pack_host_notice(row[1].str().unwrap())),
                "fallback" => {
                    let source = json!({"kind":row[1].clone()});
                    Json::from(pack_host_source(&source.to_string()).kind)
                }
                _ => panic!("unrecorded mount choice {case}"),
            };
            assert_eq!(&got, row.last().unwrap(), "{case}");
        }
        assert!(pack_host_needs_bytes("unloaded"));
    }

    #[test]
    fn only_the_first_waiter_starts_a_scan_and_only_call_tools_request_circle_scope() {
        let first = pack_host_load(false, None);
        assert!(first.start);
        assert_eq!(first.wait_us, 3_000_000);
        let next = pack_host_load(true, Some(0));
        assert!(!next.start);
        assert_eq!(next.wait_us, 0);
        assert_eq!(pack_host_load(true, Some(1_234_567)).wait_us, 1_234_567);
        assert!(!layout(vec![], true, false).circle);
        assert!(layout(vec![], true, true).circle);
    }

    #[test]
    fn replacement_rebinds_even_with_the_same_count() {
        let snapshot = |held, eligible| PackHostMedia { held, eligible, sounds: true, music: false };
        assert!(!pack_host_grants(vec![snapshot(true, true)], 1).changed);
        let granted = pack_host_grants(vec![snapshot(true, false), snapshot(false, true)], 1);
        assert!(granted.changed && granted.sounds && !granted.music);
        assert_eq!(granted.allowed, vec![1]);
        let pad = |count| PackHostPad { digest: "hash".into(), eligible: true, sounds: true, count };
        assert!(pack_host_pad(true, true, "hash", 1, vec![pad(1), pad(2)]).is_none());
        assert!(pack_host_pad(true, true, "old", 0, vec![pad(1)]).is_none());
        assert_eq!(pack_host_builtins(vec!["dev", "builtIn", "reviewed"]), vec![1]);
        assert_eq!(pack_host_development(true, true, true, true).as_deref(), Some("not_loaded"));
        let files = pack_host_files(false, true);
        assert!(files.store.is_none());
        assert_eq!(files.drafts.as_deref(), Some("dev"));
        assert_eq!(files.package, "package.ghostplugin");
        assert!(pack_host_song("spotify:track:not-a-track").is_none());
        assert!(pack_host_menu(false, Some("elsewhere")).is_none());
        assert_eq!(pack_host_menu(true, None).as_deref(), Some(""));
        assert!(!pack_host_playback(true, true));
    }
}
