//! What an assistant hears in a circle and what a named computer may answer.
pub mod answering;
pub mod driver;
pub mod fixes;
pub mod notion;
pub mod tools;
use super::{Assistant, jobs};
use crate::json::{Json, Map};
use crate::text::units;
use crate::time::{HOUR, MINUTE};
use crate::{calls, json, patterns, wire};
use std::collections::HashSet;

const FRESH: i64 = 5 * MINUTE;
const PER_HOUR: usize = 15;
const HISTORY: usize = 60000;

patterns! {
    CLAUDE=r"(?i)(^|[^\w@.])@claude\b";
    CODEX=r"(?i)(^|[^\w@.])@codex\b";
    FIX=r"(?i)^fix\b[:,]?";
    STOP=r"(?i)^stop\b";
    LAND=r"(?i)^(land|merge|commit)( (it|them|all|everything|(all |the |your )?(fixes|worktrees|branches|work)))?( (to|into|onto|on) main)?[.!]*$";
    RELEASE=r"(?i)^(release|ship)( (it|now|uplink|a new version|v?(\d+\.\d+\.\d+)))?( now)?[.!]*$";
    VERSION=r"\d+\.\d+\.\d+";
    NUMBER=r"(?m)^version:\s*\d+\.\d+\.\d+";
}

wire! {
    pub struct CircleAnswerer {
        pub host:Option<String>,pub device:Option<String>,pub name:String,pub speaker:Option<String>,pub board:Option<String>,pub model:String,
    }
    pub struct CircleMention {pub id:String,pub start:u32,pub end:u32}
    pub struct CirclePrompt {
        pub asks:bool,pub question:String,pub stop:bool,pub land:bool,pub release:Option<String>,pub fix:Option<String>,
    }
    pub struct CircleCandidate {
        pub asks:bool,pub at:i64,pub answered:bool,pub replied:bool,pub from_circle:bool,
    }
    pub struct CircleAdmission {pub mark:bool,pub answer:bool}
    pub struct CircleQuota {pub allowed:bool,pub times:Vec<i64>}
    pub struct CircleContextLine {
        pub id:String,pub at:i64,pub date:String,pub thread:Option<String>,pub asks:bool,pub private:bool,
        pub extras:bool,pub from:String,pub plugin:Option<String>,pub name:String,pub text:String,pub summary:String,pub cards:Vec<String>,
    }
    pub struct CircleFixPolicy {
        pub computer:bool,pub space:String,pub me:String,pub owner:String,pub from:String,pub name:String,
        pub current_circle:String,pub active_circle:Option<String>,
    }
    pub struct CircleFixPlan {pub action:String,pub setup:Option<String>}
    pub struct CircleWork {pub branch:String,pub dir:String,pub title:String,pub timeout:i64}
    pub struct CircleHttp {
        pub url:String,pub body:String,pub fallback:bool,
    }
    pub struct CircleTool {pub id:String,pub name:String,pub input:String}
    pub struct CircleResponse {pub outcome:String,pub words:String,pub content:String,pub tools:Vec<CircleTool>}
}

impl CircleContextLine {
    fn empty(&self) -> bool {
        units::trim(&self.text).is_empty() && !self.extras
    }

    fn words(&self) -> String {
        if self.cards.is_empty() { self.summary.clone() } else { format!("{}\n{}", self.cards.join("\n"), self.text) }
    }
}

fn spoke(who: Assistant, config: &CircleAnswerer, from: &str, plugin: Option<&str>) -> bool {
    config.speaker.as_deref() == Some(from) || (plugin == Some(who.name()) && config.host.as_deref() == Some(from))
}

fn cut(text: &str, most: usize) -> String {
    if units::length(text) <= most { text.into() } else { units::start(text, most.saturating_sub(1)) + "…" }
}

fn prompt(who: Assistant, text: &str, speaker: Option<&str>, mentions: Vec<CircleMention>, from: &str, note: bool, reply: bool) -> CirclePrompt {
    let pattern = if who == Assistant::Codex { &CODEX } else { &CLAUDE };
    let mut matched = mentions.into_iter().filter(|m| m.id == who.name() || Some(m.id.as_str()) == speaker).collect::<Vec<_>>();
    let asks = !note && speaker != Some(from) && (!matched.is_empty() || pattern.is_in(text));
    matched.sort_by_key(|m| std::cmp::Reverse(m.start));
    let mut chars: Vec<_> = text.encode_utf16().collect();
    for m in matched {
        if m.start <= m.end && m.end as usize <= chars.len() {
            chars.drain(m.start as usize..m.end as usize);
        }
    }
    let plain = String::from_utf16_lossy(&chars);
    let mut question = String::new();
    let mut start = 0;
    for span in pattern.all(&plain) {
        let at = span.end - who.name().len() - 1;
        question.push_str(&plain[start..at]);
        start = span.end;
    }
    question.push_str(&plain[start..]);
    let mut space = false;
    let mut question = units::trim(&question).to_owned();
    question.retain(|c| {
        let before = space;
        space = c == ' ' || c == '\t';
        !(space && before)
    });
    let question = question.replace('\t', " ");
    let fix = FIX.first(&question).and_then(|span| {
        let rest = units::trim(&question[span.end..]);
        (!rest.is_empty() || reply).then(|| rest.to_owned())
    });
    let release = RELEASE.is_in(&question).then(|| VERSION.first(&question).map(|span| question[span].to_owned()).unwrap_or_default());
    CirclePrompt { asks, stop: STOP.is_in(&question), land: LAND.is_in(&question), release, fix, question }
}

fn setup(who: Assistant, raw: &str) -> Json {
    let mut old = Json::read(raw).unwrap_or_default();
    if who == Assistant::Codex && old.get("on").and_then(Json::bool).is_none() {
        old = json!({"on":false});
    }
    let allowed: Vec<_> = old.get("allowed").and_then(Json::list).unwrap_or_default().iter().filter_map(Json::str).collect();
    let asked = Map(old.get("asked").map(Json::members).unwrap_or_default().iter().filter(|(_, v)| v.str().is_some()).cloned().collect());
    json!({"on":old.get("on")!=Some(&Json::Bool(false)),"repo":old.get_str("repo").unwrap_or_default(),
           "space":old.get_str("space").unwrap_or_default(),"budget":old.get("budget").and_then(Json::real).unwrap_or(10.0),"allowed":allowed,"asked":asked})
}

fn plan(who: Assistant, q: &CirclePrompt, p: CircleFixPolicy, raw: Option<&str>) -> CircleFixPlan {
    let result = |action: &str| CircleFixPlan { action: action.into(), setup: None };
    if !q.stop && !q.land && q.release.is_none() && q.fix.is_none() {
        return result("question");
    }
    if !p.computer {
        return result("computer");
    }
    let here = p.active_circle.as_ref() == Some(&p.current_circle);
    let in_charge = !p.from.is_empty() && (p.from == p.me || p.from == p.owner);
    let Some(raw) = raw else {
        return result(if q.stop && here && in_charge { "stop" } else { "off" });
    };
    let saved = setup(who, raw);
    if saved.get("on") != Some(&Json::Bool(true)) || (who == Assistant::Codex && p.me != p.owner) {
        return result("off");
    }
    if saved.get_str("space").is_some_and(|s| !s.is_empty() && s != p.space) {
        return result("space");
    }
    let allowed = saved.get("allowed").and_then(Json::list).is_some_and(|ids| ids.iter().any(|v| v.str() == Some(&p.from)));
    if !in_charge && !allowed {
        let mut asked = saved.get("asked").cloned().unwrap_or_default().into_map();
        asked.remove(&p.from);
        let name = units::trim(&p.name);
        asked.set(&p.from, if name.is_empty() { "Someone" } else { name });
        asked.0.drain(..asked.0.len().saturating_sub(10));
        return CircleFixPlan { action: "ask".into(), setup: Some(saved.and("asked", Some(asked)).to_string()) };
    }
    result(if q.stop {
        if here { "stop" } else { "idle" }
    } else if p.active_circle.is_some() {
        "busy"
    } else if q.land {
        "land"
    } else if q.release.is_some() {
        "release"
    } else {
        "fix"
    })
}

/// Whether a local program reported that its sign-in failed.
fn circle_sign_in_failed(said: &str) -> bool {
    ["Not logged in", "authentication_error", "OAuth access token", "Invalid API key", "API Error: 401"].iter().any(|word| said.contains(word))
}

calls! {
    now {
        /// Named account and device from the circle manifest. Earlier manifests did not name a device.
        pub fn circle_answerer(who:Assistant,on:bool,choices:&str)->CircleAnswerer {
            let raw=Json::read(choices).unwrap_or_default();
            let read=|key|raw.get_text(key).filter(|s|!s.is_empty());
            let enabled=|key|read(key).filter(|_|on);
            let models=if who==Assistant::Codex {who.models()} else {&["claude-opus-5-5","claude-sonnet-5-5","claude-haiku-5-5"]};
            let default=if who==Assistant::Codex {who.default_model()} else {models[0]};
            CircleAnswerer{host:enabled("h"),device:enabled("hd"),name:raw.get_text("hn").unwrap_or_default(),speaker:enabled("ci"),board:read("fb"),
                model:raw.get_str("m").filter(|s|models.contains(s)).unwrap_or(default).into()}
        }
        /// Whether this is the installation that answers.
        pub fn circle_hosts(config:CircleAnswerer,me:Option<&str>,device:Option<&str>)->bool {
            me.is_some() && me==config.host.as_deref() && (config.device.is_none()||config.device.as_deref()==device)
        }
        /// Recognizes both a separate speaker and a note written by the named host.
        pub fn circle_spoke(who:Assistant,config:CircleAnswerer,from:&str,plugin:Option<&str>)->bool {
            spoke(who,&config,from,plugin)
        }
        /// Typed names and mentions, followed by any command in the question.
        pub fn circle_prompt(who:Assistant,text:&str,speaker:Option<&str>,mentions:Vec<CircleMention>,from:&str,note:bool,reply:bool)->CirclePrompt {
            prompt(who,text,speaker,mentions,from,note,reply)
        }
        /// The first sighting counts even if it is not a circle member's message.
        pub fn circle_candidates(now:i64,host:bool,agents:bool,store:bool,items:Vec<CircleCandidate>)->Vec<CircleAdmission>{
            items.into_iter().map(|it|{
                let mark=host && agents && !store && it.asks && !it.answered && !it.replied && now.saturating_sub(it.at)<=FRESH;
                CircleAdmission{mark,answer:mark && it.from_circle}
            }).collect()
        }
        /// A person's rolling hour. A refused question uses none of it.
        pub fn circle_quota(times:Vec<i64>,now:i64,permitted:bool)->CircleQuota {
            let mut times:Vec<_>=times.into_iter().filter(|t|now.saturating_sub(*t)<=HOUR).take(PER_HOUR).collect();
            let allowed=permitted && times.len()<PER_HOUR;
            if allowed {times.push(now);}
            CircleQuota{allowed,times}
        }
        /// Select the visible history first, then keep its newest complete lines.
        pub fn circle_context(who:Assistant,reader:Option<CircleAnswerer>,items:Vec<CircleContextLine>,id:&str,at:i64,thread:Option<&str>,private:bool)->Vec<String> {
            let asked:HashSet<_>=items.iter().filter(|it|it.thread.is_none() && it.asks).map(|it|it.id.as_str()).collect();
            let mut out=vec![];
            let mut size=0;
            for it in items.iter().rev() {
                if it.empty() || it.at>at || it.id==id || (it.private && !private) {continue;}
                if let Some(t)=it.thread.as_deref() && Some(t)!=thread && !asked.contains(t){continue;}
                let answer=reader.as_ref().is_some_and(|c|spoke(who,c,&it.from,it.plugin.as_deref()));
                let name=match (answer,units::trim(&it.name)){(true,_)=>who.label(),(_,"")=>"Someone",(_,s)=>s};
                let suffix=if it.thread.is_some() {" (in the thread)"} else {""};
                let line=format!("[{}] {name}{suffix}: {}",it.date,cut(&it.words(),1500));
                size+=units::length(&line);
                if size>HISTORY {break;}
                size+=1;
                out.push(line);
            }
            out.reverse();out
        }
        /// Split at paragraphs, then lines and spaces, never more than four messages.
        pub fn circle_pieces(words:&str,most:u32)->Vec<String> {
            let most=(most as usize).max(1);
            let mut out=vec![];
            let mut rest=units::trim(words);
            while !rest.is_empty() && out.len()<4 {
                let front=units::cut(rest,most);
                if front.len()==rest.len(){out.push(rest.into());break;}
                let mut end=front.len();
                for sep in ["\n\n","\n"," "] {
                    let window=units::cut(rest,most+sep.len());
                    if let Some(at)=window.rfind(sep) && units::length(&rest[..at])>=most/2 && at>0 {end=at;break;}
                }
                if end==0 {end=rest.chars().next().map_or(0,char::len_utf8);}
                out.push(units::trim(&rest[..end]).into());
                rest=units::trim(&rest[end..]);
            }
            out
        }
        /// Check device, space and person before acting on any command, including a stop.
        pub fn circle_fix_plan(who:Assistant,prompt:CirclePrompt,policy:CircleFixPolicy,raw:Option<&str>)->CircleFixPlan {
            plan(who,&prompt,policy,raw)
        }
        /// Which people the person at the answering computer has allowed.
        pub fn circle_fix_allow(ids:Vec<String>,id:String,on:bool)->Vec<String>{
            let mut list=ids;
            if on {
                let mut seen=HashSet::new();
                list.push(id);list.retain(|s|seen.insert(s.clone()));
            } else if let Some(at)=list.iter().position(|s|s==&id){list.remove(at);}
            list
        }
        /// A separate branch and folder for the request.
        pub fn circle_work(who:Assistant,id:&str,what:&str,reply:Option<&str>,repo:&str)->CircleWork {
            let code:String=id.chars().filter(char::is_ascii_alphanumeric).chain(std::iter::repeat('0')).take(6).collect::<String>().to_ascii_lowercase();
            let name=who.name();
            let title=if what.is_empty(){reply.unwrap_or("the message above")}else{what};
            CircleWork{branch:format!("{name}/fix-{code}"),dir:format!("{repo}/.{name}/worktrees/{name}-fix-{code}"),title:cut(title,60),timeout:HOUR}
        }
        /// The next patch number from the project's version line.
        pub fn circle_next_version(text:&str)->Option<String> {
            let line=&text[NUMBER.first(text)?];
            let (base,n)=line[VERSION.first(line)?].rsplit_once('.')?;
            Some(format!("{base}.{}",n.parse::<u64>().ok()?.checked_add(1)?))
        }
        /// A request contains no credential. The host adds the header when it sends it.
        pub fn circle_http(who:Assistant,model:&str,system:&str,messages:&str,tools:Option<&str>)->CircleHttp {
            if who==Assistant::Codex {
                return CircleHttp{url:"https://api.openai.com/v1/responses".into(),fallback:false,
                    body:jobs::codex_question(model,"low",system,messages,tools.unwrap_or("[]"),8000)};
            }
            let fallback=model!="claude-haiku-5-5";
            let body=json!({"model":model,"max_tokens":8000,"system":system,"messages":Json::read(messages).unwrap_or_default()})
                .and("tools",tools.and_then(Json::read)).and("output_config",Some(json!({"effort":"low"}))).and("fallbacks",fallback.then_some("default"));
            CircleHttp{url:"https://api.anthropic.com/v1/messages".into(),body:body.to_string(),fallback}
        }
        /// What the service said or wants next.
        pub fn circle_response(who:Assistant,status:i64,body:&str,tools:bool)->CircleResponse {
            reply(who,status,body,tools)
        }
    }
}

fn reply(who: Assistant, status: i64, body: &str, tools: bool) -> CircleResponse {
    let result = |outcome: &str| CircleResponse { outcome: outcome.into(), words: String::new(), content: String::new(), tools: vec![] };
    if matches!(status, 401 | 403) {
        return result("key");
    }
    let codex = who == Assistant::Codex;
    if (codex && status == 429 && body.contains("insufficient_quota")) || (!codex && status == 400 && body.contains("credit")) {
        return result("credit");
    }
    if status == 429 {
        return result("busy");
    }
    if status != 200 {
        return result("failed");
    }
    let raw = if codex { jobs::codex_reply(body).as_deref().and_then(Json::read) } else { Json::read(body) };
    let Some(raw) = raw.filter(|v| v.map().is_some()) else { return result("unreadable") };
    let why = raw.get_str("stop_reason");
    if why == Some("refusal") {
        return result("refusal");
    }
    let content = raw.get("content").and_then(Json::list).unwrap_or_default();
    if why == Some("tool_use") && tools {
        let mut out = result("tools");
        for item in content.iter().filter(|v| v.get_str("type") == Some("tool_use")) {
            let input = item.get("input").cloned().unwrap_or_default();
            let parsed = match input {
                Json::Text(s) => Json::read(&s).unwrap_or_default(),
                v => v,
            };
            out.tools.push(CircleTool {
                id: item.get_text("id").unwrap_or_default(),
                name: item.get_text("name").unwrap_or_default(),
                input: Json::Map(parsed.into_map()).to_string(),
            });
        }
        if !out.tools.is_empty() {
            out.content = Json::List(content.to_vec()).to_string();
            return out;
        }
    }
    let words = content.iter().filter(|v| v.get_str("type") == Some("text")).filter_map(|v| v.get_str("text")).collect::<Vec<_>>().join("\n\n");
    let words = units::trim(&words);
    if words.is_empty() {
        return result("empty");
    }
    CircleResponse { words: words.into(), ..result("answer") }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn answers_fit_in_four_messages() {
        let cases = Json::read(include_str!("../../../vectors/circle_answers_v1.json")).unwrap();
        for case in cases.list().unwrap() {
            let row = case.list().unwrap();
            assert_eq!(Json::from(circle_pieces(row[0].str().unwrap(), row[1].int().unwrap() as u32)), row[2]);
        }
    }
    #[test]
    fn answerer_and_mentions() {
        let config = circle_answerer(Assistant::Claude, true, r#"{"h":"owner","hd":"computer","ci":"speaker"}"#);
        assert!(!circle_hosts(config.clone(), Some("owner"), Some("phone")));
        assert!(circle_hosts(config, Some("owner"), Some("computer")));
        let ask = |text| circle_prompt(Assistant::Claude, text, None, vec![], "a", false, false);
        assert!(!ask("me@claude.com").asks);
        assert_eq!(ask("🎈@Claude   hi").question, "🎈 hi");
        assert_eq!(ask("@claude release v1.2.3!").release.as_deref(), Some("1.2.3"));
        assert_eq!(ask("@claude release notes?").release, None);
        assert_eq!(circle_next_version("name: test\nversion: 1.2.3+8").as_deref(), Some("1.2.4"));
    }
    #[test]
    fn permission_before_busy_and_stop() {
        let q = prompt(Assistant::Codex, "@codex stop", None, vec![], "other", false, false);
        let mut policy = CircleFixPolicy {
            computer: true,
            space: "s".into(),
            me: "me".into(),
            owner: "me".into(),
            from: "other".into(),
            name: "Alex".into(),
            current_circle: "one".into(),
            active_circle: Some("one".into()),
        };
        assert_eq!(plan(Assistant::Codex, &q, policy.clone(), Some("{}")).action, "off");
        assert_eq!(plan(Assistant::Codex, &q, policy.clone(), Some(r#"{"on":true}"#)).action, "ask");
        policy.from = "me".into();
        assert_eq!(plan(Assistant::Codex, &q, policy, Some(r#"{"on":true}"#)).action, "stop");
        assert!(!circle_quota(vec![0; 15], HOUR, true).allowed);
        assert!(circle_quota(vec![0; 15], HOUR + 1, true).allowed);
    }
    #[test]
    fn the_host_and_owner_can_stop_the_current_fix() {
        let who = Assistant::Claude;
        let mut policy = CircleFixPolicy {
            computer: true,
            current_circle: "one".into(),
            active_circle: Some("one".into()),
            space: "general".into(),
            me: "host".into(),
            owner: "owner".into(),
            from: "other".into(),
            name: "Alex".into(),
        };
        let stop = prompt(who, "@claude stop", None, vec![], "other", false, false);
        assert_eq!(plan(who, &stop, policy.clone(), None).action, "off");
        for by in ["host", "owner"] {
            policy.from = by.into();
            assert_eq!(plan(who, &stop, policy.clone(), None).action, "stop");
            assert_eq!(plan(who, &stop, policy.clone(), Some(r#"{"on":false}"#)).action, "off");
            for text in ["@claude fix the dock", "@claude land", "@claude release"] {
                let request = prompt(who, text, None, vec![], by, false, false);
                assert_eq!(plan(who, &request, policy.clone(), None).action, "off");
            }
        }
        policy.active_circle = Some("two".into());
        assert_eq!(plan(who, &stop, policy.clone(), None).action, "off");
        assert_eq!(plan(who, &stop, policy.clone(), Some("{}")).action, "idle");
        policy.active_circle = None;
        assert_eq!(plan(who, &stop, policy, None).action, "off");
    }

    #[test]
    fn tool_rounds_need_a_reader() {
        let body = r#"{"stop_reason":"tool_use","content":[{"type":"tool_use","name":"notion_read","input":"{}","id":"a"}]}"#;
        assert_eq!(reply(Assistant::Claude, 200, body, false).outcome, "empty");
        assert_eq!(reply(Assistant::Claude, 200, body, true).tools[0].input, "{}");
        assert_eq!(reply(Assistant::Codex, 429, "insufficient_quota", false).outcome, "credit");
    }
}
