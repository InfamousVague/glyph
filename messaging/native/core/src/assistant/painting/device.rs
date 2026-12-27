//! Device operations for the reviewed image service. No socket, credential
//! store, native image codec or Codex subprocess is opened here.
use super::{PictureAction, PictureKind, PictureProblem, PictureService, pictures};
use crate::{
    calls, json,
    json::{Json, Map},
    names, wire,
};

const VIA_CODEX: &str = "via-codex";

names! {pub enum PictureUse { Direct, Codex, Refresh, Reconnect }}
names! {pub enum PictureFrameKind { Ignore, Reject, Login, Answer, Error, Close }}
names! {pub enum PictureCommand { Initialize, Initialized, Thread, Status, Login, Call }}
names! {
    pub enum PictureTransport { Direct, Discover, Known, Auth }
    pub enum PicturePhase { Start, Rpc, Browse, Waiting, Done, Login, Auth, Codex }
}
wire! {
    pub struct PictureHeader {
        pub key: String,
        pub value: String,
    }
    pub struct PictureHttpPlan {
        pub method: String,
        pub headers: Vec<PictureHeader>,
        pub bearer: bool,
        pub redirect: bool,
        pub wait: i64,
        pub read: i64,
        pub drain: bool,
    }
    pub struct PictureResponse {
        pub problem: Option<PictureProblem>,
        pub content_type: String,
        pub session: Option<String>,
    }
    pub struct PictureProgram {
        pub supported: bool,
        pub locations: Vec<String>,
        pub binary: String,
    }
    pub struct PictureVisit {
        pub phase: PicturePhase,
        pub command: PictureCommand,
        pub thread: String,
        pub text: String,
        pub auth: String,
    }
    pub struct PictureRpc {
        pub text: String,
        pub wait: bool,
    }
}
wire! {
    pub struct PictureCommandInput<'a> {
        pub command: PictureCommand,
        pub id: i64,
        pub service: PictureService,
        pub server: &'a str,
        pub thread: &'a str,
        pub dir: &'a str,
        pub tool: &'a str,
        pub args: &'a str,
    }
    pub struct PictureGrantData {pub access:String,pub refresh:Option<String>,pub expires:Option<i64>}
    pub struct PictureAccess {pub grant:Option<PictureGrantData>,pub mode:PictureUse}
    pub struct PictureSize {pub width:Option<u32>,pub height:Option<u32>,pub cutout:bool}
    pub struct PictureFrame {pub kind:PictureFrameKind,pub id:Option<i64>,pub text:String}
    pub struct PictureServer {pub ready:bool,pub authorize:bool,pub tools:String}
    pub struct AssistantPictureLimits {
        pub connect:i64,pub generate:i64,pub open:i64,pub callback:i64,pub exchange:i64,pub chunk:i64,
        pub post:i64,pub fetch:i64,pub read:i64,pub rpc:i64,pub login:i64,pub max_bytes:i64,pub grant_bytes:i64,
    }
}

fn limits() -> AssistantPictureLimits {
    AssistantPictureLimits {
        connect: 45,
        generate: 240,
        open: 15,
        callback: 300,
        exchange: 20,
        chunk: 10,
        post: 90,
        fetch: 30,
        read: 40,
        rpc: 100,
        login: 240,
        max_bytes: pictures::MOST as i64,
        grant_bytes: 65536,
    }
}
fn grants(raw: &str) -> Option<Map> {
    if raw.is_empty() {
        return Some(Map::default());
    }
    let Json::Map(grants) = Json::read(raw)? else { return None };
    grants.0.iter().all(|(_, s)| s.str().is_some()).then_some(grants)
}

fn attachment(kind: PictureKind, bytes: [u8; 12]) -> String {
    let prefix = match kind {
        PictureKind::Image => "mcp-image",
        PictureKind::Sticker => "ghost-sticker-mcp-sticker",
        PictureKind::Reaction => "ghost-sticker-mcp-reaction",
    };
    format!("{prefix}-{}.png", crate::files::hex(&bytes))
}

fn frame(kind: PictureFrameKind, id: Option<i64>, body: Option<&Json>) -> PictureFrame {
    PictureFrame { kind, id, text: body.map(ToString::to_string).unwrap_or_default() }
}

calls! {
    now {
        pub fn picture_transport(bridge: bool, known: bool, token: &str) -> PictureTransport {
            use PictureTransport::*;
            match (bridge, known) {
                (true, false) => Discover,
                (true, true) => Known,
                _ if pictures::is_token(token) => Direct,
                _ => Auth,
            }
        }
        pub fn picture_count(previous: i64, chunk: i64) -> Option<i64> {
            previous.checked_add(chunk).filter(|n| (0..=limits().max_bytes).contains(n))
        }
        pub fn picture_image_fits(size: i64) -> bool {
            (1..=limits().max_bytes).contains(&size)
        }
        pub fn picture_response(status: u32, length: Option<i64>, headers: Vec<PictureHeader>) -> PictureResponse {
            let header = |name: &str| {
                headers.iter().find(|h| h.key == name).or_else(|| headers.iter().find(|h| h.key.eq_ignore_ascii_case(name))).map(|h| h.value.clone())
            };
            let problem =
                super::picture_refusal(status).or_else(|| length.is_some_and(|size| size > limits().max_bytes).then_some(PictureProblem::Invalid));
            PictureResponse { problem, content_type: header("content-type").unwrap_or_default(), session: header("mcp-session-id") }
        }
        /// The download must never inherit credentials from the MCP service.
        /// The device supplies the bearer value only on the service request.
        pub fn picture_http_plan(action: PictureAction, headers: Vec<String>) -> Option<PictureHttpPlan> {
            let times = limits();
            if action == PictureAction::Fetch {
                return Some(PictureHttpPlan {
                    method: "GET".into(), headers: vec![], bearer: false, redirect: false,
                    wait: times.fetch, read: times.read, drain: false,
                });
            }
            if !matches!(action, PictureAction::Post | PictureAction::Notify) || !headers.len().is_multiple_of(2) {
                return None;
            }
            let drain = action == PictureAction::Notify;
            let headers = headers.chunks_exact(2).map(|h| PictureHeader { key: h[0].clone(), value: h[1].clone() }).collect();
            Some(PictureHttpPlan {
                method: "POST".into(), headers, bearer: true, redirect: false,
                wait: times.post, read: if drain { times.chunk } else { times.post }, drain,
            })
        }
        pub fn picture_executable(os: &str, found: Vec<bool>) -> String {
            let program = picture_program(os);
            program.locations.into_iter().zip(found).find_map(|(path, exists)| exists.then_some(path)).unwrap_or(program.binary)
        }
        pub fn picture_program(os: &str) -> PictureProgram {
            let locations = if os == "macos" {
                [
                    "/opt/homebrew/bin/codex",
                    "/usr/local/bin/codex",
                    "/Applications/Codex.app/Contents/Resources/codex",
                    "/Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex",
                ]
                .map(String::from)
                .into()
            } else {
                vec![]
            };
            PictureProgram {
                supported: matches!(os, "macos" | "linux" | "windows"),
                locations,
                binary: if os == "windows" { "codex.exe" } else { "codex" }.into(),
            }
        }
        pub fn picture_rpc(input: PictureCommandInput) -> Option<PictureRpc> {
            let wait = input.command != PictureCommand::Initialized;
            Some(PictureRpc { text: picture_command(input)?, wait })
        }
        /// Only discovery and sign-in go through this sequence. No failure repeats a tool call.
        pub fn picture_visit(
            service: PictureService,
            server: &str,
            endpoint: &str,
            login: bool,
            previous: Option<PictureVisit>,
            reply: &str,
        ) -> PictureVisit {
            use PicturePhase::*;
            let Some(mut it) = previous else {
                let phase = if login && service.codex_client.is_empty() { Login } else { Start };
                return PictureVisit { phase, command: PictureCommand::Initialize, thread: String::new(), text: String::new(), auth: String::new() };
            };
            match it.phase {
                Start => it.phase = Rpc,
                Rpc => match it.command {
                    PictureCommand::Initialize => it.command = PictureCommand::Initialized,
                    PictureCommand::Initialized => it.command = PictureCommand::Thread,
                    PictureCommand::Thread => match picture_thread(reply) {
                        Some(id) => {
                            it.thread = id;
                            it.command = PictureCommand::Status;
                        }
                        None => it.phase = Codex,
                    },
                    PictureCommand::Status => match picture_server(reply, service, server, endpoint) {
                        None => it.phase = Codex,
                        Some(s) if login && !s.ready => it.command = PictureCommand::Login,
                        Some(s) if !login && s.authorize => it.phase = Auth,
                        Some(s) => {
                            it.phase = Done;
                            it.text = s.tools;
                        }
                    },
                    PictureCommand::Login => match picture_login_page(service, reply) {
                        None => it.phase = Login,
                        Some(url) => {
                            it.phase = Browse;
                            it.text = url;
                            it.auth = reply.into();
                        }
                    },
                    PictureCommand::Call => it.phase = Codex,
                },
                Browse => it.phase = if reply == "true" { Waiting } else { Login },
                Waiting => it.phase = if picture_logged_in(&it.auth, reply) { Done } else { Login },
                _ => {}
            }
            it
        }
        /// Timeouts in seconds, and byte ceilings before and after decoding.
        /// Attachment readers distinguish a sticker or reaction by this name.
        pub fn picture_attachment(kind: PictureKind) -> String {
            attachment(kind, crate::crypto::random())
        }
        pub fn picture_limits()->AssistantPictureLimits{limits()}
        pub fn picture_callback_url(service:PictureService)->String{format!("http://{}/{}/callback",pictures::HERE,service.name)}
        /// Size is bounded on both axes and by pixel count before a codec is instantiated.
        pub fn picture_size(width:u32,height:u32,kind:PictureKind)->Option<PictureSize>{
            let side=width.max(height);
            if side>8192 || width*height>24_000_000{return None}
            let resize=side>kind.side();
            Some(PictureSize{width:(resize&&width>=height).then_some(kind.side()),height:(resize&&height>width).then_some(kind.side()),
                cutout:kind==PictureKind::Sticker})
        }
        pub fn picture_enabled(web:bool,store:bool,active:bool)->bool{!web&&!store&&active}
        pub fn picture_current(granted:bool,same_install:bool,owner:&str,current:&str)->bool{granted&&same_install&&owner==current}
        /// A direct token must never select the companion process.
        pub fn picture_direct(access:&str)->Option<String>{
            let token=access.trim();
            (token!=VIA_CODEX).then(||token.into())
        }
        pub fn picture_bridge_marker()->String{VIA_CODEX.into()}
        pub fn picture_grant_text(grant:PictureGrantData)->String{
            json!({"access":grant.access,"refresh":grant.refresh,"expires":grant.expires}).to_string()
        }
        pub fn picture_grant_data(raw:&str)->Option<PictureGrantData>{
            let j=Json::read(raw)?;
            let expires=match j.get("expires"){None|Some(Json::Null)=>None,Some(v)=>Some(v.int()?)};
            Some(PictureGrantData{access:j.get_text("access")?,refresh:j.maybe_str("refresh")?,expires})
        }
        /// Distinguish a missing grant from a damaged vault and an expired grant without renewal.
        pub fn picture_access(raw:&str,identity:&str,now:i64)->Option<PictureAccess>{
            let grants=grants(raw)?;
            let Some(text)=grants.get(identity).and_then(Json::str).filter(|s|!s.is_empty()) else{
                return Some(PictureAccess{grant:None,mode:PictureUse::Reconnect})
            };
            let grant=picture_grant_data(text)?;
            let mode=if pictures::is_stale(text,now){
                if grant.refresh.is_some(){PictureUse::Refresh}else{PictureUse::Reconnect}
            }else if grant.access==VIA_CODEX{PictureUse::Codex}else{PictureUse::Direct};
            Some(PictureAccess{grant:Some(grant),mode})
        }
        /// Never discard another provider's grant after a failed read.
        pub fn picture_save(raw:&str,identity:&str,grant:Option<PictureGrantData>)->Option<String>{
            let mut saved=grants(raw)?;
            if let Some(grant)=grant{saved.set(identity,picture_grant_text(grant));}else{saved.remove(identity);}
            Some(if saved.0.is_empty(){String::new()}else{Json::Map(saved).to_string()})
        }
        pub fn picture_retire(owner:&str,other:&str,identity:Option<&str>,peer:Option<&str>)->bool{
            pictures::vault_name(owner)==pictures::vault_name(other) && identity==peer
        }
        /// This process sees one isolated Codex home.
        pub fn picture_home(service:PictureService,owner:&str)->String{
            let name=service.codex_name(owner);
            let scope=name.rsplit('_').next().unwrap_or_default();
            format!("mcp-images/{}/{scope}",service.name)
        }
        /// Read a single JSON-RPC frame, refusing unsupported server requests.
        pub fn picture_frame(line:&str,server:&str)->PictureFrame{
            use PictureFrameKind::*;
            let Some(data@Json::Map(_))=Json::read(line)else{return frame(Close,None,None)};
            let id=data.get("id").filter(|v|**v!=Json::Null);
            if data.get("method").is_some_and(|v|*v!=Json::Null){
                if let Some(id)=id{
                    let reply=json!({"id":id.clone(),"error":json!({"code":-32601,"message":"Unsupported request"})});
                    return frame(Reject,None,Some(&reply))
                }
                if data.get_str("method")==Some("mcpServer/oauthLogin/completed")
                    && let Some(params)=data.get("params").filter(|p|p.get_str("name")==Some(server)){
                    return frame(Login,None,Some(params))
                }
                return frame(Ignore,None,None)
            }
            let Some(id)=id.and_then(Json::int)else{return frame(Ignore,None,None)};
            match data.get("result"){
                Some(body@Json::Map(_))=>frame(Answer,Some(id),Some(body)),
                _=>frame(Error,Some(id),None)
            }
        }
        /// Only operations and tools in the reviewed service are callable.
        pub fn picture_command(input: PictureCommandInput) -> Option<String> {
            let PictureCommandInput { command, id, service, server, thread, dir, tool, args } = input;
            use PictureCommand::*;
            let (method,params)=match command{
                Initialize=>("initialize",json!({"clientInfo":json!({"name":"uplink","version":"1.0"}),"capabilities":json!({"experimentalApi":true,"requestAttestation":false})})),
                Initialized=>("initialized",Json::Map(Map::default())),
                Thread=>("thread/start",json!({"cwd":dir,"ephemeral":true,"sandbox":"read-only","approvalPolicy":"never"})),
                Status=>("mcpServerStatus/list",json!({"serverName":server,"threadId":thread})),
                Login=>("mcpServer/oauth/login",json!({"name":server,"threadId":thread,"timeoutSecs":limits().login})),
                Call=>{
                    if tool!=service.tool && !service.status_tools.iter().any(|s|s==tool){return None}
                    ("mcpServer/tool/call",json!({"threadId":thread,"server":server,"tool":tool,"arguments":Json::read(args)?}))
                }
            };
            let mut body=Map::default();
            if command!=Initialized{body.set("id",id)}
            body.set("method",method);
            body.set("params",params);
            Some(Json::Map(body).to_string())
        }
        pub fn picture_thread(raw:&str)->Option<String>{Json::read(raw)?.get("thread")?.get_text("id")}
        pub fn picture_server(raw:&str,service:PictureService,server:&str,endpoint:&str)->Option<PictureServer>{
            let status=Json::read(raw)?;
            let found=status.get("data")?.list()?.iter().find(|s|s.get_str("name")==Some(server))?;
            if found.get_str("httpUrl")!=Some(endpoint){return None}
            let tools=found.get("tools");
            let authorized=tools.is_some_and(|t|t.get(&service.tool).is_some_and(|v|*v!=Json::Null));
            let ready=authorized && found.get_str("runtimeStatus")==Some("connected");
            let authorize=found.get_str("authStatus")==Some("notLoggedIn") || found.get_str("runtimeStatus")==Some("authenticationRequired");
            let mut filtered=Map::default();
            for name in std::iter::once(&service.tool).chain(&service.status_tools){
                if let Some(tool@Json::Map(_))=tools.and_then(|t|t.get(name)){filtered.set(name,tool.clone())}
            }
            Some(PictureServer{ready,authorize,tools:Json::Map(filtered).to_string()})
        }
        pub fn picture_login_page(service:PictureService,raw:&str)->Option<String>{
            Json::read(raw)?.get_text("authorizationUrl").filter(|url|service.may_open(url))
        }
        pub fn picture_logged_in(request:&str,reply:&str)->bool{
            let (Some(auth),Some(done))=(Json::read(request),Json::read(reply))else{return false};
            done.get("success")==Some(&Json::Bool(true))&&auth.get("loginId")==done.get("loginId")
        }
    }
}

#[cfg(test)]
mod second_pass_blends {
    use super::*;
    fn fixture() -> PictureService {
        PictureService {
            name: "mock".into(),
            developer: None,
            title: "Example".into(),
            endpoint: "https://example.invalid".into(),
            domain: "example.invalid".into(),
            issuer: "".into(),
            codex_client: "".into(),
            client_id: "".into(),
            tool: "paint".into(),
            status_tools: vec!["status".into()],
        }
    }
    #[test]
    fn headers_and_waits_are_scoped_to_the_service() {
        let dart: serde_json::Value = serde_json::from_str(include_str!("../../../vectors/direct_stream_choices_v1.json")).unwrap();
        for row in dart["http"].as_array().unwrap() {
            let action = match row[0].as_str().unwrap() {
                "post" => PictureAction::Post,
                "notify" => PictureAction::Notify,
                "fetch" => PictureAction::Fetch,
                _ => unreachable!(),
            };
            let plan = picture_http_plan(action, vec!["session".into(), "example".into()]).unwrap();
            assert_eq!(row[1], plan.method);
            assert_eq!(row[2], plan.bearer);
            assert_eq!(row[3], plan.redirect);
            assert_eq!(row[4], plan.wait);
            assert_eq!(row[5], plan.read);
            assert_eq!(plan.headers.is_empty(), !plan.bearer);
        }
        assert!(picture_http_plan(PictureAction::Post, vec!["key".into()]).is_none());
        for row in dart["exe"].as_array().unwrap() {
            let program = picture_program("macos");
            let expected = program.locations.get(row[1].as_i64().unwrap() as usize).unwrap_or(&program.binary);
            assert_eq!(&picture_executable("macos", serde_json::from_value(row[0].clone()).unwrap()), expected);
        }
    }

    #[test]
    fn grant_storage_is_scoped_and_damaged_data_is_retained() {
        let old = Json::read(include_str!("../../../vectors/blends_old_dart.json")).unwrap();
        let mut raw = String::new();
        for v in old.get("grants").unwrap().list().unwrap() {
            let text = v.str().unwrap();
            let grant = picture_grant_data(text).unwrap();
            assert_eq!(picture_grant_text(grant.clone()), text);
            let name = grant.access.clone();
            raw = picture_save(&raw, &name, Some(grant)).unwrap();
        }
        assert_eq!(picture_access(&raw, "access", 50).unwrap().mode, PictureUse::Direct);
        assert_eq!(picture_access(&raw, "a", 50).unwrap().mode, PictureUse::Refresh);
        let left = picture_save(&raw, "a", None).unwrap();
        assert_eq!(picture_access(&left, "a", 50).unwrap().mode, PictureUse::Reconnect);
        assert_eq!(picture_save(&left, "access", None).as_deref(), Some(""));
        assert!(picture_save("broken", "a", None).is_none());
        assert!(picture_direct(" via-codex ").is_none());
    }
    #[test]
    fn recorded_picture_attachment_names() {
        let cases = Json::read(include_str!("../../../vectors/picture_attachment_v9.json")).unwrap();
        for row in cases.list().unwrap() {
            let r = row.list().unwrap();
            let kind = PictureKind::named(r[0].str().unwrap()).unwrap();
            let name = attachment(kind, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 173, 255]);
            assert_eq!(Some(name.as_str()), r[1].str());
            let sticker = crate::shared_files::screen::files_sticker(&name);
            assert_eq!(sticker.as_deref(), r[0].str().filter(|_| kind != PictureKind::Image));
        }
    }
    #[test]
    fn recorded_sizes_frames_and_tools_match_dart() {
        let old = Json::read(include_str!("../../../vectors/mcp_old_dart.json")).unwrap();
        for row in old.get("sizes").unwrap().list().unwrap() {
            let side = |k| row.get(k).unwrap().int().unwrap() as u32;
            let got = picture_size(side("width"), side("height"), PictureKind::Sticker);
            let wanted = row.get("want").unwrap();
            assert_eq!(got.is_none(), wanted.is_null());
            if let Some(size) = got {
                assert_eq!(size.width.map(i64::from), wanted.get("w").and_then(Json::int));
                assert_eq!(size.height.map(i64::from), wanted.get("h").and_then(Json::int));
                assert!(size.cutout);
            }
        }
        for row in old.get("frames").unwrap().list().unwrap() {
            let frame = picture_frame(&row.get("in").unwrap().to_string(), "uplink_mock");
            for (k, kind) in [("reply", PictureFrameKind::Reject), ("login", PictureFrameKind::Login), ("answer", PictureFrameKind::Answer)] {
                let wanted = row.get(k).unwrap();
                assert_eq!(frame.kind == kind, !wanted.is_null());
                if frame.kind == kind {
                    assert_eq!(Json::read(&frame.text).as_ref(), Some(wanted));
                }
            }
        }
        for row in old.get("statuses").unwrap().list().unwrap() {
            let status = picture_server(&row.get("in").unwrap().to_string(), fixture(), "uplink_mock", "https://example.invalid");
            let result = match status {
                None => Json::from("codex"),
                Some(s) if s.authorize => Json::from("auth"),
                Some(s) => Json::read(&s.tools).unwrap(),
            };
            assert_eq!(Some(&result), row.get("want"));
        }
    }
    #[test]
    fn recorded_host_handshakes_and_bounds() {
        use serde_json::{Value, json as value};
        let rows: Value = serde_json::from_str(include_str!("../../../vectors/picture_host_v1.json")).unwrap();
        for row in rows["headers"].as_array().unwrap() {
            let headers =
                row[0].as_object().unwrap().iter().map(|(k, v)| PictureHeader { key: k.clone(), value: v.as_str().unwrap().into() }).collect();
            let response = picture_response(200, None, headers);
            assert_eq!(response.content_type, row[1]);
            assert_eq!(value!(response.session), row[2]);
        }
        for row in rows["sizes"].as_array().unwrap() {
            let n = row[0].as_i64().unwrap();
            assert_eq!(picture_count(0, n).is_none(), row[1]);
            assert_eq!(picture_response(200, Some(n), vec![]).problem.is_some(), row[1]);
            assert_eq!(!picture_image_fits(n), row[2]);
        }
        assert_eq!(picture_response(401, Some(i64::MAX), vec![]).problem, Some(PictureProblem::Auth));
        assert!(picture_count(1, i64::MAX).is_none());
        assert_eq!(picture_program("macos").locations[0], "/opt/homebrew/bin/codex");
        assert_eq!(picture_program("windows").binary, "codex.exe");
        assert!(!picture_program("ios").supported);
        for row in rows["steps"].as_array().unwrap() {
            use PicturePhase::*;
            let mut service = fixture();
            service.issuer = "https://example.org".into();
            service.codex_client = row[1].as_str().unwrap().into();
            let next =
                |previous, reply: &str| picture_visit(service.clone(), "mock", "https://example.invalid", row[0].as_bool().unwrap(), previous, reply);
            let mut visit = next(None, "");
            let mut seen = vec![];
            for _ in 0..12 {
                let response = match visit.phase {
                    Start => String::new(),
                    Rpc => {
                        seen.push(format!("{:?}", visit.command).to_lowercase());
                        match visit.command {
                            PictureCommand::Thread => value!({"thread":{"id":"test"}}),
                            PictureCommand::Status => value!({"data":[{"name":"mock","httpUrl":"https://example.invalid",
                                "runtimeStatus": if row[2]==true {"connected"} else {"offline"},
                                "authStatus": if row[3]==true {"notLoggedIn"} else {"ok"}, "tools":{"paint":{}}}]}),
                            PictureCommand::Login => value!({"authorizationUrl":row[4],"loginId":"here"}),
                            _ => value!({}),
                        }
                        .to_string()
                    }
                    Browse => {
                        seen.push("browse".to_owned());
                        row[5].to_string()
                    }
                    Waiting => value!({"success":row[6],"loginId":"here"}).to_string(),
                    phase => {
                        seen.push(format!("{phase:?}").to_lowercase());
                        break;
                    }
                };
                visit = next(Some(visit), &response);
            }
            assert_eq!(value!(seen), value!(&row.as_array().unwrap()[7..]));
        }
    }
}
