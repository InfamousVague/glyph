//! A browser's short-lived state. A session belongs to one page. Target ids and the
//! numbers reported to a model are different, and a closed number is never reused.
use super::{BrowserTab, driver_clip, driver_state};
use crate::json::Json;
use crate::text::units;
use crate::{calls, json, wire};
use std::collections::HashSet;

wire! {
    pub struct BrowserPage {pub id:String,pub target:String,pub session:String,pub title:String,pub url:String,pub loading:bool,pub world:Option<i64>}
    pub struct BrowserRegistry {pub pages:Vec<BrowserPage>,pub active:Option<String>,pub opened:Vec<String>,pub notes:Vec<String>,pub count:i64}
    pub struct BrowserSource {pub target:String,pub title:String,pub url:String}
    pub struct BrowserInventory {pub registry:BrowserRegistry,pub missing:Vec<BrowserSource>}
    pub struct BrowserChoice {pub page:Option<BrowserPage>,pub error:Option<String>}
    pub struct BrowserSignal {pub registry:BrowserRegistry,pub session:String,pub saw:Option<String>,pub accept:Option<String>}
    pub struct BrowserOutcome {pub registry:BrowserRegistry,pub content:String}
    pub struct BrowserCall {pub method:String,pub params:String}
    pub struct BrowserEvaluation {pub retry:bool,pub error:Option<String>,pub value:String}
    pub struct BrowserSettings {pub given:Option<String>,pub places:Vec<String>,pub cache:Option<String>,pub interval:i64,pub timeout:i64,pub attempts:i64,pub retry:i64}
    pub struct BrowserShot {pub name:String,pub number:i64}
    pub struct BrowserFile {pub path:String,pub modified:i64}
}

impl BrowserRegistry {
    fn focus(&mut self) {
        if !self.pages.iter().any(|p| Some(&p.id) == self.active.as_ref()) {
            self.active = self.pages.last().map(|p| p.id.clone());
        }
    }
    fn attach(&mut self, source: BrowserSource, session: &str, opened: bool) -> BrowserPage {
        self.count += 1;
        let page = BrowserPage {
            id: format!("tab-{}", self.count),
            target: source.target,
            title: source.title,
            url: source.url,
            session: session.into(),
            loading: false,
            world: None,
        };
        if opened {
            self.opened.push(page.id.clone());
        }
        self.active = Some(page.id.clone());
        self.pages.push(page.clone());
        page
    }
    fn finish(&mut self, blocks: Option<&str>, opened: Option<String>, changes: bool) -> String {
        let tabs = self.pages.iter().map(|p| BrowserTab { id: p.id.clone(), title: p.title.clone(), url: p.url.clone() }).collect();
        let state = driver_state(tabs, self.active.as_deref(), std::mem::take(&mut self.opened), opened, changes);
        self.opened = state.pending;
        let mut content = blocks.map(|s| s.trim_end_matches(']').to_owned()).unwrap_or_else(|| "[".into());
        if blocks.is_some() {
            content.push(',');
            if !self.notes.is_empty() {
                let text = std::mem::take(&mut self.notes).join("\n");
                json!({"type":"text","text":text}).write(&mut content);
                content.push(',');
            }
        }
        content.push_str(&state.block);
        content.push(']');
        content
    }
}
fn call(method: &str, p: Json) -> BrowserCall {
    BrowserCall { method: method.into(), params: p.to_string() }
}

wire! {
    pub struct DriverFrame {pub signal:Option<BrowserSignal>,pub id:Option<i64>,pub result:String,pub error:Option<String>}
    pub struct DriverLimits {pub start:i64,pub close:i64,pub call:i64}
}

fn handle_signal(mut registry: BrowserRegistry, event: Json) -> BrowserSignal {
    let method = event.get_str("method").unwrap_or_default();
    let session = event.get_str("sessionId").unwrap_or_default().to_owned();
    let params = event.get("params").unwrap_or(&Json::Null);
    let mut saw = None;
    let mut accept = None;
    if method == "Target.detachedFromTarget" {
        registry.pages.retain(|p| Some(p.session.as_str()) != params.get_str("sessionId"));
        registry.focus();
    } else if let Some(page) = registry.pages.iter_mut().find(|p| p.session == session) {
        let main = params.get_str("frameId") == Some(page.target.as_str());
        let val = |key| params.get_str(key).unwrap_or("null");
        match method {
            "Page.lifecycleEvent" if main => saw = Some(format!("{}:{}", val("loaderId"), val("name"))),
            "Page.frameStartedLoading" if main => page.loading = true,
            "Page.frameStoppedLoading" if main => page.loading = false,
            "Page.frameNavigated" => {
                if let Some(frame) = params.get("frame").filter(|f| f.map().is_some() && f.get("parentId").is_none_or(Json::is_null)) {
                    page.world = None;
                    if let Some(url) = frame.get_text("url") {
                        page.url = url;
                    }
                }
            }
            "Page.javascriptDialogOpening" => {
                let kind = params.get_str("type").unwrap_or("alert");
                let article = if kind == "alert" { "an" } else { "a" };
                let note = driver_clip(params.get_str("message").unwrap_or(""), 200);
                registry.notes.push(format!("The page in {} showed {article} {kind} (\"{note}\"), which was accepted.", page.id));
                accept = Some(json!({"accept":true,"promptText":params.get_str("defaultPrompt").unwrap_or("")}).to_string());
            }
            _ => {}
        }
    }
    BrowserSignal { registry, session, saw, accept }
}

calls! {
    now {
        pub fn driver_limits() -> DriverLimits {
            DriverLimits { start: 20000, close: 3000, call: 30000 }
        }
        /// Replies finish an outstanding command. Unsolicited frames update page state.
        pub fn driver_frame(registry: BrowserRegistry, data: &str) -> Option<DriverFrame> {
            let frame = Json::read(data)?;
            frame.map()?;
            if let Some(id) = frame.get("id").and_then(Json::int) {
                let error = frame
                    .get("error")
                    .filter(|e| e.map().is_some())
                    .map(|e| e.get_str("message").map(str::to_owned).unwrap_or_else(|| e.get("message").unwrap_or(&Json::Null).to_string()));
                let result = frame.get("result").filter(|v| v.map().is_some()).map_or_else(|| "{}".into(), ToString::to_string);
                return Some(DriverFrame { signal: None, id: Some(id), result, error });
            }
            Some(DriverFrame { signal: Some(handle_signal(registry, frame)), id: None, result: String::new(), error: None })
        }
        pub fn driver_poll(open: bool, waiting: bool, left_us: i64) -> bool {
            open && waiting && left_us > 0
        }

        /// Reject unsupported members before launching the browser.
        pub fn driver_problem(name:&str,closed:bool)->Option<String>{
            if !super::browser::MEMBERS.contains(&name){
                Some(format!("Error: {name} is not enabled in this environment."))
            }else{closed.then(||"Error: The browser was closed.".to_string())}
        }
        /// Local installations in search order. Only browser-related environment entries are needed.
        pub fn driver_settings(os:&str,environment:&str)->BrowserSettings{
            let env=Json::read(environment).unwrap_or_default();
            let home=env.get_str("HOME").or_else(||env.get_str("USERPROFILE")).unwrap_or_default();
            let mut places=vec![];
            let cache=(os=="macos").then(||format!("{home}/Library/Caches/ms-playwright"));
            match os {
                "macos"=>for dir in ["/Applications".to_string(),format!("{home}/Applications")]{
                    for name in ["Google Chrome","Chromium","Microsoft Edge","Brave Browser","Google Chrome Canary"]{
                        places.push(format!("{dir}/{name}.app/Contents/MacOS/{name}"));
                    }
                }
                "windows"=>for base in ["PROGRAMFILES","PROGRAMFILES(X86)","LOCALAPPDATA"].iter().filter_map(|k|env.get_str(k)){
                    for path in [r"Google\Chrome\Application\chrome.exe",r"Microsoft\Edge\Application\msedge.exe",r"BraveSoftware\Brave-Browser\Application\brave.exe",r"Chromium\Application\chrome.exe"]{
                        places.push(format!(r"{base}\{path}"));
                    }
                }
                _=>{
                    for dir in env.get_str("PATH").unwrap_or("/usr/bin:/usr/local/bin").split(':'){
                        for name in ["google-chrome","google-chrome-stable","chromium","chromium-browser","microsoft-edge","brave-browser"]{
                            places.push(format!("{dir}/{name}"));
                        }
                    }
                    places.push("/snap/bin/chromium".into());
                }
            }
            let given=env.get_text("CHROME_PATH").filter(|p|!p.is_empty());
            BrowserSettings{given,places,cache,interval:100,timeout:10000,attempts:10,retry:200}
        }
        /// The latest local Chromium installations for tests, newest first.
        pub fn driver_cached(dirs:Vec<String>)->Vec<String>{
            let mut dirs:Vec<_>=dirs.into_iter().filter(|d|d.rsplit('/').next().is_some_and(|s|s.starts_with("chromium-"))).collect();
            dirs.sort_by(|a,b|units::order(b,a));
            let mut places=vec![];
            for dir in dirs{
                for sub in ["chrome-mac-arm64","chrome-mac","chrome-mac-x64"]{
                    for name in ["Chromium","Google Chrome for Testing"]{
                        places.push(format!("{dir}/{sub}/{name}.app/Contents/MacOS/{name}"));
                    }
                }
            }
            places
        }
        /// Always a temporary profile with an ephemeral debugging port.
        pub fn driver_args(profile:&str,os:&str,user:Option<&str>)->Vec<String>{
            let mut args=vec!["--headless=new".into(),"--remote-debugging-port=0".into(),format!("--user-data-dir={profile}")];
            args.extend(["--no-first-run","--no-default-browser-check","--disable-background-networking","--disable-extensions","--disable-sync",
                "--disable-component-update","--disable-default-apps","--mute-audio","--hide-scrollbars","--window-size=1280,800","--force-device-scale-factor=1"].map(String::from));
            if os=="linux"&&user==Some("root"){args.push("--no-sandbox".into());}
            args.push("about:blank".into());
            args
        }
        /// The active debugging endpoint from a complete profile file.
        pub fn driver_endpoint(contents:&str)->Option<String>{
            let mut lines=contents.split('\n');
            let port=units::trim(lines.next()?);
            let path=units::trim(lines.next()?);
            port.parse::<i64>().ok()?;
            (!path.is_empty()).then(||format!("ws://127.0.0.1:{port}{path}"))
        }
        /// Discard the old sessions, including on a failed launch.
        pub fn driver_reset(count:i64)->BrowserRegistry{
            BrowserRegistry{pages:vec![],active:None,opened:vec![],notes:vec![],count}
        }
        /// Only pages a person can visit get a tab. The order is when we first saw them.
        pub fn driver_inventory(registry:BrowserRegistry,reply:&str)->BrowserInventory{
            let mut registry=registry;
            let targets=Json::read(reply).unwrap_or_default();
            let mut missing=vec![];
            let mut ids=HashSet::new();
            for it in targets.get("targetInfos").and_then(Json::list).unwrap_or_default(){
                let Some(target)=it.get_str("targetId")else{continue};
                let url=it.get_str("url").unwrap_or_default();
                if it.get_str("type")!=Some("page")||url.starts_with("devtools://")||url.starts_with("chrome-extension://")||!ids.insert(target){continue;}
                let title=it.get_text("title").unwrap_or_default();
                if let Some(page)=registry.pages.iter_mut().find(|p|p.target==target){
                    page.title=title;
                    page.url=url.into();
                }else{
                    missing.push(BrowserSource{target:target.into(),title,url:url.into()});
                }
            }
            registry.pages.retain(|p|ids.contains(p.target.as_str()));
            registry.focus();
            BrowserInventory{registry,missing}
        }
        /// An attached page has a target and a live DevTools session.
        pub fn driver_attach(registry:BrowserRegistry,source:BrowserSource,session:&str,opened:bool)->BrowserRegistry{
            let mut registry=registry;
            registry.attach(source,session,opened);
            registry
        }
        /// The page events and emulation every browser tool needs.
        pub fn driver_enable()->Vec<BrowserCall>{
            vec![call("Page.enable",json!({})),call("Page.setLifecycleEventsEnabled",json!({"enabled":true})),
                 call("Emulation.setDeviceMetricsOverride",json!({"width":1280,"height":800,"deviceScaleFactor":1,"mobile":false})),
                 call("Emulation.setFocusEmulationEnabled",json!({"enabled":true}))]
        }
        /// A missing current tab asks for a new one. An explicit id never does.
        pub fn driver_choose(registry:BrowserRegistry,input:&str)->BrowserChoice{
            let data=Json::read(input).unwrap_or_default();
            let id=data.get("tab_id").filter(|v|!v.is_null());
            let requested=id.map(Json::displayed);
            let tab=requested.as_ref().or(registry.active.as_ref());
            let page=registry.pages.iter().find(|p|Some(&p.id)==tab).cloned();
            let error=requested.filter(|_|page.is_none()).map(|id|{
                let list=if registry.pages.is_empty(){"No tabs are open.".into()}else{
                    format!("Open tabs: {}.",registry.pages.iter().map(|p|p.id.as_str()).collect::<Vec<_>>().join(", "))
                };
                format!("Error: There is no tab {id}. {list}")
            });
            BrowserChoice{page,error}
        }
        /// Close or bring forward the tab the tool chose.
        pub fn driver_change(registry:BrowserRegistry,tab:&str,forget:bool)->BrowserRegistry{
            let mut registry=registry;
            if forget{registry.pages.retain(|p|p.id!=tab);registry.focus();}
            else{registry.active=Some(tab.to_owned());}
            registry
        }
        /// One event from a session, including ones arriving while its tool is waiting.
        pub fn driver_signal(registry:BrowserRegistry,event:&str)->BrowserSignal{
            handle_signal(registry,Json::read(event).unwrap_or_default())
        }
        /// Save or invalidate a page's isolated execution context.
        pub fn driver_world(registry:BrowserRegistry,session:&str,world:Option<i64>)->BrowserRegistry{
            let mut registry=registry;
            if let Some(page)=registry.pages.iter_mut().find(|p|p.session==session){page.world=world;}
            registry
        }
        /// A context lost to navigation may be made again once.
        pub fn driver_evaluation(result:&str,failure:Option<&str>,attempt:i64)->BrowserEvaluation{
            let mut out=BrowserEvaluation{retry:false,error:None,value:String::new()};
            if let Some(error)=failure {
                if attempt==0&&error.to_ascii_lowercase().contains("context"){out.retry=true;}else{out.error=Some(error.to_owned());}
                return out;
            }
            let raw=Json::read(result).unwrap_or_default();
            if let Some(details)=raw.get("exceptionDetails").filter(|d|d.map().is_some()){
                let reason=details.get("exception").and_then(|e|e.get_str("description")).or_else(||details.get_str("text")).unwrap_or("null");
                out.error=Some(format!("Error: The page could not be read: {}",driver_clip(reason,300)));
            }
            out.value=raw.get("result").and_then(|r|r.get("value")).unwrap_or(&Json::Null).to_string();
            out
        }
        /// The final content blocks. Tab-only results leave dialog announcements for the next tool.
        pub fn driver_finish(registry:BrowserRegistry,blocks:Option<&str>,opened:Option<String>,changes:bool)->BrowserOutcome{
            let mut registry=registry;
            let content=registry.finish(blocks,opened,changes);
            BrowserOutcome{registry,content}
        }
        /// The name in the task folder, including a sequence for shots in the same millisecond.
        pub fn driver_shot(last:i64,now:i64,suffix:&str)->BrowserShot{
            let number=last.saturating_add(1);
            BrowserShot{name:format!("screenshot-{now}-{number}.{suffix}"),number}
        }
        /// The oldest images exceeding this task's retention limit.
        pub fn driver_discard(files:Vec<BrowserFile>,separator:&str)->Vec<String>{
            let mut shots:Vec<_>=files.into_iter().filter(|f|f.path.rsplit(separator).next().is_some_and(|s|s.starts_with("screenshot-"))).collect();
            shots.sort_by_key(|f|f.modified);
            let count=shots.len().saturating_sub(40);
            shots.into_iter().take(count).map(|f|f.path).collect()
        }
    }
}

#[cfg(test)]
mod frame_examples {
    use super::*;
    #[test]
    fn events_and_replies_are_distinct() {
        let read = |text| driver_frame(driver_reset(0), text);
        assert!(read("[").is_none());
        assert!(read("{}").unwrap().signal.is_some());
        let reply = read(r#"{"id":3,"error":{"message":"failed"},"result":{}}"#).unwrap();
        assert_eq!((reply.id, reply.error.as_deref()), (Some(3), Some("failed")));
        assert!(reply.signal.is_none());
        assert_eq!(read(r#"{"id":1}"#).unwrap().result, "{}");
        assert!(!driver_poll(true, true, 0));
    }
}
