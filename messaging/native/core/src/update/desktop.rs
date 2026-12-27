//! Desktop installer policy. Paths returned to the host are names under the
//! host's cache. Cleanup only refers to entries the host enumerated itself.
use super::MAX_FILE;
use super::plan::{FEED_MAX, UpdateAction, UpdateRelease, UpdateStatus, update_check, update_installed, update_offer};
use crate::text::units;
use crate::{calls, names, wire};

names! {
    pub enum DeskMapRead { Rejected, TooLong, Read, Short, Verify }
    pub enum DeskRangeStart { Whole, Done, Probe, Fail }
    pub enum DeskFeed { Read, Absent, Rejected, TooLong }
    pub enum DeskTransfer { Verify, Cached, Incremental, Ranges, Sequential, Complete }
    pub enum DeskPackage { Size, Hash, Discard, Accepted }
    pub enum DeskDeb { Launch, Cancelled, Failed }
    pub enum DeskLayout { Deb, Probe, Folder, ReadOnly }
    pub enum DeskSignal { Check, Offer, Installed, Failed, Restart, Restarted }
    pub enum DeskSelection { Keep, Clear, Select }
    pub enum DeskStage { Ready, Manual, Unpack, ReadOnly }
    pub enum DeskElevation { Missing, Hash, Discard, Install }
}
wire! {
    pub struct DeskTarget {
        pub signature:Option<String>,pub part:Option<String>,
        pub every:i64,pub connect:i64,pub timeout:i64,
    }
    pub struct DeskStagePlan {
        pub action:DeskStage,pub stage:String,pub app:String,pub executable:String,
        pub aside:String,pub launch:String,pub cleanup:bool,
    }
    pub struct DeskReport {
        pub signal:DeskSignal,pub state:UpdateStatus,pub item:Option<UpdateRelease>,
        pub kind:Option<String>,pub keys:Vec<String>,pub answer:String,pub minimum_only:bool,
    }
    pub struct DeskTransition {
        pub action:UpdateAction,pub phase:Option<String>,pub selection:DeskSelection,
        pub problem:Option<String>,pub prune:bool,pub reset_progress:bool,
    }
    pub struct DeskFileState {
        pub found:Option<i64>,pub bytes:i64,pub digest:Option<String>,pub expected:String,
        pub chunks:bool,pub bases:bool,pub assembled:Option<bool>,pub no_ranges:bool,
    }
    pub struct DeskFilePlan {pub step:DeskTransfer,pub discard:bool,pub fetch:bool,pub ranges:bool}
    pub struct DeskRangeCall {
        pub probe:bool,
        pub header:String,
    }
    pub struct DeskChunkSettings {
        pub expected:String,
        pub gap:i64,
        pub least:f64,
    }
    pub struct DeskAssembly<'a> {
        pub expected:&'a str,
        pub bytes:i64,
        pub reused:i64,
        pub ranges:u32,
        pub size:Option<i64>,
        pub digest:Option<&'a str>,
        pub failure:Option<&'a str>,
    }
    pub struct DeskAssembled {
        pub hash:bool,
        pub reason:Option<String>,
        pub retry_without_ranges:bool,
        pub downloaded:i64,
    }
    pub struct DeskConfig {
        pub feed:String,
        pub restart:bool,
        pub own:Option<String>,
    }
    pub struct DeskEnvironment {
        pub build:String, pub setting:String, pub scheme:bool, pub host:String, pub restart:String,
        pub windows:bool, pub linux:bool, pub runtime:String,
        pub windows_feed:String, pub linux_feed:String, pub mac_feed:String,
    }
    pub struct DeskEntry {
        pub path:String,
        pub file:bool,
        pub bytes:Option<i64>,
        pub modified:Option<i64>,
    }
    pub struct DeskCache {
        pub discard:Vec<u32>,
        pub bases:Vec<u32>,
    }
    pub struct DeskProgress {
        pub fraction:f64,
        pub announce:bool,
    }
}

fn transition(report: DeskReport) -> DeskTransition {
    use DeskSignal::*;
    use UpdateAction as A;
    let mut step =
        DeskTransition { action: A::Wait, phase: None, problem: None, selection: DeskSelection::Keep, prune: false, reset_progress: false };
    let state = report.state;
    step.action = match report.signal {
        Check => update_check(state),
        Restart if state.phase == "ready" => A::Restarting,
        Restart => A::Wait,
        Failed if report.minimum_only => A::Wait,
        Failed => {
            step.problem = Some(report.answer);
            A::Failed
        }
        Installed | Restarted => {
            let answer = update_installed(state, &report.answer, report.signal == Restarted);
            step.prune = answer.prune;
            step.problem = answer.problem;
            answer.action
        }
        Offer => {
            let action = update_offer(state, report.item, report.kind.as_deref(), report.keys);
            if report.minimum_only {
                return DeskTransition { action: if action == A::Restart { A::Restart } else { A::Wait }, ..step };
            }
            match action {
                A::Current => step.selection = DeskSelection::Clear,
                A::Manual => {
                    step.selection = DeskSelection::Select;
                    step.problem = Some(report.answer);
                }
                A::Download => {
                    step.selection = DeskSelection::Select;
                    step.reset_progress = true;
                }
                _ => {}
            }
            action
        }
    };
    let phase = match step.action {
        A::Read => "checking",
        A::Current => "idle",
        A::Manual => "manual",
        A::Download => "downloading",
        A::Ready | A::Restart => "ready",
        A::Restarting if report.signal == Restart => "restarting",
        A::Failed => "failed",
        _ => return step,
    };
    step.phase = Some(phase.into());
    step
}

fn package_name(name: &str, build: i64) -> String {
    let name = if name.is_empty() { "update" } else { name };
    match name.rfind('.') {
        Some(dot) if dot > 0 => format!("{}-{build}{}", &name[..dot], &name[dot..]),
        _ => format!("{name}-{build}"),
    }
}

fn cache(entries: Vec<DeskEntry>, keep: &str, prune: bool) -> DeskCache {
    let mut discard = vec![];
    let mut bases = vec![];
    for (i, e) in entries.iter().enumerate() {
        if prune {
            if e.path != keep {
                discard.push(i as u32);
            }
        } else if !e.file || e.path.ends_with(".part") {
            discard.push(i as u32);
        } else if e.path != keep && e.bytes.is_some_and(|b| (1..=MAX_FILE as i64).contains(&b)) {
            bases.push(i as u32);
        }
    }
    // Unreadable timestamps compare equal in the old adapter. Keep their
    // enumeration position rather than inventing a date.
    for group in bases.split_mut(|i| entries[*i as usize].modified.is_none()) {
        group.sort_by_key(|i| std::cmp::Reverse(entries[*i as usize].modified));
    }
    bases.truncate(2);
    DeskCache { discard, bases }
}

fn windows_dir(root: &str, exe: &str, build: i64) -> Option<String> {
    if build <= 0 || root.is_empty() {
        return None;
    }
    let home = format!("{root}\\Programs\\Ghost Messaging\\").to_lowercase();
    exe.to_lowercase().starts_with(&home).then(|| format!("{root}\\Ghost Messaging\\updates"))
}

fn apt(path: &str) -> String {
    let clean = !path.is_empty() && path.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b));
    let arg = if clean { path.to_owned() } else { format!("'{}'", path.replace('\'', "'\\''")) };
    format!("sudo apt install {arg}")
}

calls! {
    now {
        pub fn desk_chunk_settings(bases:u32,expected:&str,gap:Option<i64>,least:Option<f64>) -> Option<DeskChunkSettings> {
            (bases>0).then(||DeskChunkSettings{expected:expected.to_lowercase(),gap:gap.unwrap_or(32768),least:least.unwrap_or(0.05)})
        }
        /// Check the declared and protocol limits on each frame. A short
        /// download cannot reach the digest check.
        pub fn desk_map_read(status:i64,declared:i64,received:i64,finished:bool) -> DeskMapRead {
            use DeskMapRead::*;
            if status!=200 {Rejected}
            else if received>declared || received>super::MAX_MAP as i64 {TooLong}
            else if !finished {Read}
            else if received!=declared {Short}
            else {Verify}
        }
        pub fn desk_map_digest(bytes:&[u8],expected:&str) -> bool {
            crate::files::hex(&crate::crypto::sha256(bytes))==expected
        }
        /// An unsuccessful incremental transfer that attempted ranges falls
        /// back to one full response. Failed local-only reuse can try ranges.
        pub fn desk_assembled(input:DeskAssembly) -> DeskAssembled {
            let DeskAssembly{expected,bytes,reused,ranges,size,digest,failure}=input;
            let mut hash=false;
            let reason=if let Some(why)=failure {
                Some(format!("incremental transfer failed: {why}"))
            } else {
                match update_desktop_package(size,bytes,expected,digest) {
                    DeskPackage::Size=>Some("assembled file size mismatch".into()),
                    DeskPackage::Hash=>{hash=true;None}
                    DeskPackage::Discard=>Some("assembled file SHA-256 mismatch".into()),
                    DeskPackage::Accepted=>None,
                }
            };
            let downloaded=if hash || reason.is_some() {0} else {bytes.saturating_sub(reused)};
            DeskAssembled{hash,retry_without_ranges:reason.is_some() && ranges>0,reason,downloaded}
        }
        pub fn desk_range_start(incremental:bool,ranges:u32,rejected:bool) -> DeskRangeStart {
            use DeskRangeStart::*;
            match (rejected,incremental,ranges) {
                (true,true,_)=>Fail,
                (true,false,_) | (false,false,0)=>Whole,
                (false,true,0)=>Done,
                _=>Probe,
            }
        }
        /// The first block consumes the already opened probe. Every retry
        /// resumes at the first byte that has not finished writing.
        pub fn desk_range_call(index:u32,attempt:u32,offset:i64,end:i64) -> Option<DeskRangeCall> {
            (offset<=end).then(||DeskRangeCall{probe:index==0 && attempt==0,header:format!("bytes={offset}-{end}")})
        }
        pub fn update_desktop_target(platform:&str)->DeskTarget{
            let (signature,part)=match platform{
                "windows"=>(Some("windows".into()),None),
                "deb"=>(Some("linux-deb".into()),None),
                "folder"|"readOnly"=>(Some("linux-tar".into()),Some("tar".into())),
                _=>(None,None),
            };
            DeskTarget{signature,part,every:3_600_000,connect:15_000,timeout:20_000}
        }
        pub fn update_desktop_step(report:DeskReport)->DeskTransition{transition(report)}
        pub fn update_desktop_file(state:DeskFileState)->DeskFilePlan{
            use DeskTransfer::*;
            let matching=state.digest.map(|hash|hash==state.expected);
            let step=update_desktop_transfer(state.found,state.bytes,matching,state.chunks,state.bases,state.assembled,state.no_ranges);
            let fetch=matches!(step,Ranges|Sequential);
            DeskFilePlan{step,fetch,discard:fetch && state.assembled==Some(false),ranges:step==Ranges}
        }
        pub fn update_windows_args()->Vec<String>{
            ["/VERYSILENT","/SUPPRESSMSGBOXES","/NORESTART","/CLOSEAPPLICATIONS","/RELAUNCH"].into_iter().map(String::from).collect()
        }
        pub fn update_linux_stage(kind:&str,folder:&str,parent:&str,tool:bool)->DeskStagePlan{
            let action=match kind {
                "deb" if tool=>DeskStage::Ready,
                "deb"=>DeskStage::Manual,
                "folder"=>DeskStage::Unpack,
                _=>DeskStage::ReadOnly,
            };
            let stage=format!("{parent}/.ghost-messaging-update");
            let app=format!("{stage}/ghost-messaging");
            let executable=format!("{app}/ghost-messaging");
            let launch=if kind=="deb"{"/opt/ghost-messaging/ghost-messaging".into()}else{format!("{folder}/ghost-messaging")};
            DeskStagePlan{action,stage,app,executable,aside:format!("{folder}.old"),launch,cleanup:kind=="folder"}
        }
        pub fn update_deb_elevation(tool:bool,exists:bool,expected:Option<&str>,digest:Option<&str>)->DeskElevation{
            use DeskElevation::*;
            if !tool || !exists{return Missing}
            match digest {None=>Hash,Some(_) if digest==expected=>Install,_=>Discard}
        }
        pub fn update_mac_kind(runtime:&str)->String {
            if runtime.contains("arm64") {"arm64".into()} else {"x64".into()}
        }
        pub fn update_desktop_config(env:DeskEnvironment)->Option<DeskConfig>{
            let value=units::trim(&env.setting);
            if env.build=="off" || value=="off" {return None}
            let feed=if env.scheme && !env.host.is_empty() {
                value.to_owned()
            } else if env.windows {
                env.windows_feed
            } else if env.linux {
                env.linux_feed
            } else {
                env.mac_feed
            };
            let own=(!env.windows && !env.linux).then(||update_mac_kind(&env.runtime));
            Some(DeskConfig{feed,restart:env.restart=="now",own})
        }
        pub fn update_desktop_feed(status:i64,bytes:i64)->DeskFeed {
            match status {404=>DeskFeed::Absent,200 if bytes>FEED_MAX as i64=>DeskFeed::TooLong,200=>DeskFeed::Read,_=>DeskFeed::Rejected}
        }
        pub fn update_desktop_name(name:&str,build:i64)->String {package_name(name,build)}
        pub fn update_desktop_cache(entries:Vec<DeskEntry>,keep:&str,prune:bool)->DeskCache {cache(entries,keep,prune)}
        pub fn update_desktop_progress(got:i64,bytes:i64,said:f64)->DeskProgress{
            let fraction=got as f64/bytes as f64;
            DeskProgress{fraction,announce:fraction-said>=0.01}
        }
        pub fn update_desktop_transfer(found:Option<i64>,bytes:i64,matching:Option<bool>,chunks:bool,bases:bool,assembled:Option<bool>,no_ranges:bool)->DeskTransfer{
            use DeskTransfer::*;
            if let Some(done)=assembled {
                return if done {Complete}else if no_ranges{Sequential}else{Ranges}
            }
            if found==Some(bytes) {
                match matching {None=>return Verify,Some(true)=>return Cached,Some(false)=>{}}
            }
            if chunks && bases {Incremental} else {Ranges}
        }
        pub fn update_desktop_package(size:Option<i64>,bytes:i64,expected:&str,digest:Option<&str>)->DeskPackage{
            if size!=Some(bytes){return DeskPackage::Size}
            match digest {None=>DeskPackage::Hash,Some(actual) if actual==expected.to_lowercase()=>DeskPackage::Accepted,_=>DeskPackage::Discard}
        }
        pub fn update_windows_dir(root:&str,exe:&str,build:i64)->Option<String>{windows_dir(root,exe,build)}
        pub fn update_linux_layout(exe:&str,writable:Option<bool>)->DeskLayout {
            if exe.starts_with("/opt/ghost-messaging/"){return DeskLayout::Deb}
            match writable {Some(true)=>DeskLayout::Folder,Some(false)=>DeskLayout::ReadOnly,None=>DeskLayout::Probe}
        }
        pub fn update_linux_dir(cache:&str,home:&str,build:i64)->Option<String>{
            if build<=0 {return None}
            let base=if cache.is_empty(){format!("{home}/.cache")}else{cache.to_owned()};
            Some(format!("{base}/ghost-messaging/updates"))
        }
        pub fn update_apt_command(path:&str)->String{apt(path)}
        pub fn update_install_args(tool:&str,path:&str)->Vec<String>{vec![tool.into(),"/usr/bin/apt-get".into(),"install".into(),"-y".into(),path.into()]}
        pub fn update_deb_result(code:i64)->DeskDeb{
            match code {0=>DeskDeb::Launch,126=>DeskDeb::Cancelled,_=>DeskDeb::Failed}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;

    fn report(signal: DeskSignal, phase: &str) -> DeskReport {
        DeskReport {
            signal,
            state: UpdateStatus { phase: phase.into(), installed: 3, busy: false, stopped: false, required: false, restart: false, password: false },
            item: None,
            kind: None,
            keys: vec![],
            answer: String::new(),
            minimum_only: false,
        }
    }

    #[test]
    fn only_a_ready_installer_restarts_and_background_failures_leave_it_alone() {
        let data = Json::read(include_str!("../../vectors/desktop_flow_v1.json")).unwrap();
        for row in data.get("restart").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let step = transition(report(DeskSignal::Restart, r[0].str().unwrap()));
            assert_eq!(step.action == UpdateAction::Restarting, r[1].bool().unwrap());
        }
        let mut failure = report(DeskSignal::Failed, "ready");
        failure.minimum_only = true;
        assert_eq!(transition(failure).phase, None);
        let mut answer = report(DeskSignal::Installed, "downloading");
        answer.answer = "ready".into();
        answer.state.restart = true;
        answer.state.password = true;
        assert_eq!(transition(answer.clone()).action, UpdateAction::Ready);
        answer.state.password = false;
        assert_eq!(transition(answer).action, UpdateAction::Restart);
    }

    #[test]
    fn packaging_and_elevation_match_the_platform_host() {
        let data = Json::read(include_str!("../../vectors/desktop_flow_v1.json")).unwrap();
        assert_eq!(&Json::from(update_windows_args()), data.get("installer").unwrap());
        for row in data.get("platform").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let target = update_desktop_target(r[0].str().unwrap());
            assert_eq!(target.signature.as_deref(), r[1].str());
            assert_eq!(target.part.as_deref(), r[2].str());
        }
        for row in data.get("linux").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let stage = update_linux_stage(r[0].str().unwrap(), "/home/app", "/home", r[1].bool().unwrap());
            assert_eq!(Some(stage.action), DeskStage::named(r[2].str().unwrap()));
            assert_eq!(stage.executable, "/home/.ghost-messaging-update/ghost-messaging/ghost-messaging");
        }
        for row in data.get("deb").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let digest = r[2].bool().map(|same| if same { "abc" } else { "def" });
            let step = update_deb_elevation(r[0].bool().unwrap(), r[1].bool().unwrap(), Some("abc"), digest);
            assert_eq!(Some(step), DeskElevation::named(r[3].str().unwrap()));
        }
    }

    #[test]
    fn build_opt_out_precedes_custom_urls_and_platform_defaults() {
        let data = Json::read(include_str!("../../vectors/desktop_flow_v1.json")).unwrap();
        for row in data.get("environment").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let text = |i: usize| r[i].str().unwrap().to_owned();
            let config = update_desktop_config(DeskEnvironment {
                build: text(0),
                setting: text(1),
                scheme: r[2].bool().unwrap(),
                host: text(3),
                windows: r[4].bool().unwrap(),
                linux: r[5].bool().unwrap(),
                runtime: text(6),
                restart: text(7),
                windows_feed: "windows".into(),
                linux_feed: "linux".into(),
                mac_feed: "mac".into(),
            });
            assert_eq!(config.as_ref().map(|c| c.feed.as_str()), r[8].str());
            assert_eq!(config.as_ref().and_then(|c| c.own.as_deref()), r[9].str());
            assert_eq!(config.map(|c| c.restart), r[10].bool());
        }
    }

    #[test]
    fn platform_hosts_match_dart() {
        let rows = Json::read(include_str!("../../vectors/desktop_install_v1.json")).unwrap();
        for (i, row) in rows.list().unwrap().iter().enumerate() {
            let r = row.list().unwrap();
            let input = r[0].str().unwrap();
            match i {
                0..=4 => {
                    assert_eq!(apt(input), r[1].str().unwrap());
                    assert_eq!(
                        update_install_args("/usr/bin/pkexec", input),
                        r[2].list().unwrap().iter().map(|s| s.str().unwrap()).collect::<Vec<_>>()
                    );
                }
                5..=10 => {
                    assert_eq!(windows_dir(input, r"c:\users\one\Programs\Ghost Messaging\uplink.exe", r[1].int().unwrap()).as_deref(), r[2].str())
                }
                11..=12 => assert_eq!(update_linux_dir(input, "/tmp/home", 2).as_deref(), r[3].str()),
                _ => {
                    let choice = update_desktop_config(DeskEnvironment {
                        build: String::new(),
                        setting: input.into(),
                        scheme: input.starts_with("http"),
                        host: "example.test".into(),
                        windows: false,
                        linux: false,
                        runtime: String::new(),
                        restart: "now".into(),
                        windows_feed: String::new(),
                        linux_feed: String::new(),
                        mac_feed: r[1].str().unwrap_or_default().into(),
                    });
                    assert_eq!(choice.as_ref().map(|c| c.feed.as_str()), r[1].str());
                    assert_eq!(choice.map(|c| c.restart), r[2].bool());
                }
            }
        }
    }
    #[test]
    fn retain_two_latest_bases_and_verify_first() {
        let entry = |s: &str, t: i64| DeskEntry { path: s.into(), file: true, bytes: Some(11), modified: Some(t) };
        let c = cache(vec![entry("a", 1), entry("b", 3), entry("c", 2), entry("z.part", 5), entry("keep", 9)], "keep", false);
        assert_eq!(c.discard, [3]);
        assert_eq!(c.bases, [1, 2]);
        assert_eq!(package_name("app.tar.gz", 4), "app.tar-4.gz");
        assert!(matches!(update_desktop_transfer(Some(11), 11, None, true, true, None, false), DeskTransfer::Verify));
        assert!(matches!(update_desktop_transfer(Some(11), 11, Some(false), true, true, None, false), DeskTransfer::Incremental));
        assert!(matches!(update_desktop_transfer(None, 11, None, true, true, Some(false), true), DeskTransfer::Sequential));
        assert!(matches!(update_desktop_package(Some(11), 11, "ab", Some("ac")), DeskPackage::Discard));
    }
}

#[cfg(test)]
mod transfers {
    use super::*;
    #[test]
    fn map_boundaries_partial_assembly_and_fallback_match_the_device() {
        let mut rows = include_str!("../../vectors/desktop_download_v1.txt").lines();
        for status in [200, 206, 401] {
            for declared in [0, 8, 4 << 20, (4 << 20) + 1] {
                for length in [0, 7, 8, 9, 4 << 20, (4 << 20) + 1] {
                    for finished in [false, true] {
                        assert_eq!(format!("{:?}", desk_map_read(status, declared, length, finished)), rows.next().unwrap());
                    }
                }
            }
        }
        for ranges in [0, 3] {
            for failure in [None, Some("oops")] {
                for size in [None, Some(99), Some(100)] {
                    for digest in [None, Some("ab"), Some("AB"), Some("wrong")] {
                        let out = desk_assembled(DeskAssembly { expected: "AB", bytes: 100, reused: 66, ranges, size, digest, failure });
                        let result = if out.hash { "hash" } else { out.reason.as_deref().unwrap_or_default() };
                        assert_eq!(format!("{result}|{}|{}", out.retry_without_ranges, out.downloaded), rows.next().unwrap());
                    }
                }
            }
        }
        for incremental in [false, true] {
            for ranges in [0, 3] {
                for rejected in [false, true] {
                    assert_eq!(format!("{:?}", desk_range_start(incremental, ranges, rejected)), rows.next().unwrap());
                }
            }
        }
        for index in [0, 1] {
            for attempt in [0, 1] {
                for offset in [2, 7, 8] {
                    let request = desk_range_call(index, attempt, offset, 7);
                    let got = request.map_or_else(|| "-".into(), |r| format!("{}|{}", r.probe, r.header));
                    assert_eq!(got, rows.next().unwrap());
                }
            }
        }
        let http = crate::look::host::desk_http();
        let options = desk_chunk_settings(1, "AB", None, None).unwrap();
        assert_eq!(format!("{}|{}|{}|{}", options.gap, options.least, http.request, http.read), rows.next().unwrap());
        assert_eq!(options.expected, "ab");
        assert!(desk_chunk_settings(0, "ab", None, None).is_none());
        assert!(rows.next().is_none());
        let digest = crate::files::hex(&crate::crypto::sha256(b"map"));
        assert!(desk_map_digest(b"map", &digest));
        assert!(!desk_map_digest(b"map!", &digest));
    }
}
