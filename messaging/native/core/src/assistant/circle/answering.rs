//! One answering device: admission, advertised identity and the exchange with
//! a provider. Only the host sees a secret or opens a room.
use super::{Assistant, CircleAnswerer, CircleCandidate, CircleResponse, circle_candidates, circle_hosts, circle_pieces, circle_quota, cut};
use crate::{
    calls,
    crypto::random,
    files::{hex, is_hex},
    json,
    json::Json,
    names,
    text::units,
    wire,
};
use std::collections::HashSet;

names! {
    pub enum CircleAsk { Allowed, Role, Limit }
    pub enum CircleSetup { Role, Browser, Ready }
    pub enum CircleCheck { Accepted, Refused, Failed }
}
wire! {
    pub struct CirclePastReply<'a> {
        pub reply: Option<&'a str>,
        pub from: &'a str,
        pub plugin: Option<&'a str>,
    }
    pub struct CircleInboxInput<'a> {
        pub who: Assistant,
        pub now: i64,
        pub config: CircleAnswerer,
        pub me: Option<&'a str>,
        pub agents: bool,
        pub store: bool,
        pub seen: Vec<String>,
        pub replied: Vec<CirclePastReply<'a>>,
        pub items: Vec<CircleIncoming>,
    }
    pub struct CircleAsked {pub by:String,pub times:Vec<i64>}
    pub struct CircleAllowance {pub decision:CircleAsk,pub asked:Vec<CircleAsked>}
    pub struct CircleInbox {pub seen:Vec<String>,pub answer:Vec<u32>}
    pub struct CircleIncoming {pub id:String,pub asks:bool,pub at:i64,pub from_circle:bool}
    pub struct CircleExchange {pub messages:String,pub left:u32}
    pub struct CirclePiece {pub text:String,pub reply:bool,pub thread:String,pub note:String}
    pub struct CircleSecrets {pub key:String,pub device:String,pub identity:String}
    pub struct CircleInstall {pub value:String,pub save:bool}
    pub struct CircleProvider {pub url:String,pub header:String,pub prefix:String,pub headers:String}
    pub struct CircleLimits {pub rounds:u32,pub per_hour:u32,pub history:u32,pub fresh:i64,pub join:i64,pub poll:i64,pub connect:i64,pub read:i64,pub bytes:u32}
}
const ROUNDS: u32 = 8;
fn asker(s: &str) -> &str {
    match units::trim(s) {
        "" => "Someone",
        name => name,
    }
}

calls! {
    now{
        pub fn circle_setup_access(me:Option<&str>, permitted:bool, web:bool) -> CircleSetup {
            if me.is_none() || !permitted {CircleSetup::Role} else if web {CircleSetup::Browser} else {CircleSetup::Ready}
        }
        /// A legacy manifest only named the account. Don't create or read a device identity for an unrelated account.
        pub fn circle_needs_device(config: CircleAnswerer, me: Option<&str>) -> bool {
            me.is_some() && me==config.host.as_deref() && config.device.is_some()
        }
        pub fn circle_speaker_update(config: CircleAnswerer, speaker: &str) -> Option<String> {
            (config.speaker.as_deref()!=Some(speaker)).then(||json!({"ci":speaker}).to_string())
        }
        pub fn circle_key_check(who:Assistant, key:&str) -> Option<String> {
            let key=units::trim(key);
            who.accepts(key).then(||key.to_owned())
        }
        pub fn circle_board_choice(link:&str, id:Option<&str>) -> Option<String> {
            let id = if units::trim(link).is_empty() {""} else {id?};
            Some(json!({"fb":id}).to_string())
        }
        pub fn circle_model_choice(id:&str) -> String {
            json!({"m":id}).to_string()
        }
        /// A website visitor may have written a prompt in an open room.
        pub fn circle_private_tools(web:bool) -> bool { !web }
        /// Published limits, including the native transport deadlines.
        pub fn circle_assistant_limits()->CircleLimits{
            CircleLimits{rounds:ROUNDS,per_hour:super::PER_HOUR as u32,history:super::HISTORY as u32,fresh:super::FRESH,
                join:15000,poll:200,connect:15000,read:120000,bytes:2<<20}
        }
        /// State retained in this installation's secure store.
        pub fn circle_secrets(who:Assistant,seed:&str)->CircleSecrets{
            let name=who.name();
            CircleSecrets{key:format!("{name}_key_{seed}"),device:format!("{name}_device"),identity:format!("{name}_identity")}
        }
        pub fn circle_secret(kept:Option<&str>)->Option<String>{kept.map(units::trim).filter(|s|!s.is_empty()).map(Into::into)}
        pub fn circle_installation(kept:Option<&str>)->CircleInstall{
            let value=circle_secret(kept);
            CircleInstall{save:value.is_none(),value:value.unwrap_or_else(||hex(&random::<16>()))}
        }
        pub fn circle_voice_scalar(kept:Option<&str>)->bool{kept.is_some_and(|s|is_hex(s,64))}
        pub fn circle_wait_for_voice(reached:bool,elapsed:i64)->Option<i64>{
            let limits=circle_assistant_limits();
            (!reached && elapsed<limits.join).then_some(limits.poll)
        }
        pub fn circle_may_answer(config:CircleAnswerer,me:Option<&str>,device:Option<&str>,agents:bool,key:bool)->bool{
            agents&&key&&circle_hosts(config,me,device)
        }
        pub fn circle_provider(who:Assistant,fallback:bool)->CircleProvider{
            let codex=who==Assistant::Codex;
            let (header,prefix)=who.key_header();
            let url=if codex{"https://api.openai.com/v1/models"}else{"https://api.anthropic.com/v1/models?limit=1"};
            let headers=json!({"content-type":"application/json"}).and("anthropic-version",(!codex).then_some("2026-10-21"))
                .and("anthropic-beta",(!codex&&fallback).then_some("server-side-fallback-2026-07-01"));
            CircleProvider{url:url.into(),header:header.into(),prefix:prefix.into(),headers:headers.to_string()}
        }
        pub fn circle_checked(status:i64)->CircleCheck{
            match status{200=>CircleCheck::Accepted,401|403=>CircleCheck::Refused,_=>CircleCheck::Failed}
        }
        pub fn circle_plugin_setup(host:&str,device:&str,speaker:&str,name:&str,model:&str)->String{
            json!({"h":host,"hd":device,"ci":speaker,"hn":name,"m":model}).to_string()
        }
        pub fn circle_plugin_clear()->String{json!({"h":"","hd":"","hn":""}).to_string()}
        pub fn circle_inbox(input: CircleInboxInput) -> CircleInbox {
            let CircleInboxInput { who, now, config, me, agents, store, seen, replied, items } = input;
            if !agents || store || me.is_none() || config.host.as_deref()!=me{return CircleInbox{seen,answer:vec![]}}
            let replies:HashSet<_>=replied.into_iter().filter_map(|row| {
                let id=row.reply?;
                super::spoke(who,&config,row.from,row.plugin).then_some(id)
            }).collect();
            let mut marked:HashSet<_>=seen.into_iter().collect();
            let choices=circle_candidates(now,true,agents,store,items.iter().map(|it|CircleCandidate{
                asks:it.asks,at:it.at,answered:marked.contains(&it.id),replied:replies.contains(it.id.as_str()),from_circle:it.from_circle
            }).collect());
            let mut answer=vec![];
            for (i,(item,choice)) in items.into_iter().zip(choices).enumerate(){
                if choice.mark && marked.insert(item.id) && choice.answer{answer.push(i as u32);}
            }
            CircleInbox{seen:marked.into_iter().collect(),answer}
        }
        pub fn circle_allowance(asked:Vec<CircleAsked>,by:&str,now:i64,permitted:bool)->CircleAllowance{
            let mut asked=asked;
            if !permitted{return CircleAllowance{decision:CircleAsk::Role,asked}}
            let times=asked.iter().position(|q|q.by==by).map(|i|asked.swap_remove(i).times).unwrap_or_default();
            let q=circle_quota(times,now,true);
            asked.push(CircleAsked{by:by.into(),times:q.times});
            CircleAllowance{decision:if q.allowed{CircleAsk::Allowed}else{CircleAsk::Limit},asked}
        }
        pub fn circle_asker(name:&str)->String{asker(name).into()}
        pub fn circle_question(who:Assistant,lines:Vec<String>,name:&str,question:&str)->CircleExchange{
            let ask=if question.is_empty(){format!("(only \"@{}\", nothing more)",who.label())}else{cut(question,4000)};
            let chat=if lines.is_empty(){String::new()}else{format!("<chat>\n{}\n</chat>\n\n",lines.join("\n"))};
            let content=format!("{chat}{} asks you: {ask}",asker(name));
            CircleExchange{messages:json!([json!({"role":"user","content":content})]).to_string(),left:ROUNDS}
        }
        /// Pair tool results with their original ids in provider order.
        pub fn circle_follow_up(exchange:CircleExchange,reply:CircleResponse,results:Vec<String>)->Option<CircleExchange>{
            if exchange.left<=1 || results.len()!=reply.tools.len(){return None}
            let Json::List(mut messages)=Json::read(&exchange.messages)?else{return None};
            messages.push(json!({"role":"assistant","content":Json::read(&reply.content)?}));
            let content:Vec<_>=reply.tools.into_iter().zip(results).map(|(t,r)|json!({"type":"tool_result","tool_use_id":t.id,"content":r})).collect();
            messages.push(json!({"role":"user","content":content}));
            Some(CircleExchange{messages:Json::List(messages).to_string(),left:exchange.left-1})
        }
        /// Private pieces each carry a reply, ordinary ones only on the first.
        pub fn circle_answer_parts(words:&str,id:&str,thread:Option<&str>,private:bool)->Vec<CirclePiece>{
            let note=json!({"q":id}).to_string();
            circle_pieces(words,3900).into_iter().enumerate().map(|(i,text)|CirclePiece{
                text,reply:private||i==0,thread:thread.unwrap_or(id).into(),note:note.clone()
            }).collect()
        }
    }
}

#[cfg(test)]
mod second_pass_blends {
    use super::*;
    #[test]
    fn circle_phone_assistant_setup_history_and_desktop_match_dart() {
        let old = Json::read(include_str!("../../../vectors/circle_assist_v3.json")).unwrap();
        let rows = |key| old.get(key).unwrap().list().unwrap();
        for mask in 0usize..16 {
            let f = |i: usize| mask & (1usize << i) != 0;
            let me = f(0).then_some("me");
            let host = if f(1) { "me" } else { "other" };
            let device = if f(2) { "abc" } else { "" };
            let config = super::super::circle_answerer(Assistant::Claude, true, &json!({"h":host,"hd":device}).to_string());
            let row = rows("access")[mask].list().unwrap();
            assert_eq!(Some(circle_needs_device(config, me)), row[0].bool());
            assert_eq!(format!("{:?}", circle_setup_access(me, f(1), f(3))).to_lowercase(), row[1].str().unwrap());
            assert_eq!(Some(super::super::fixes::circle_fix_here(f(3), f(0), f(1), f(2))), row[2].bool());
            let mut cards = vec![];
            if f(2) {
                cards.push("Title".into())
            }
            if f(3) {
                cards.push("Card".into())
            }
            let line = super::super::CircleContextLine {
                id: "id".into(),
                at: 0,
                date: "".into(),
                thread: None,
                asks: false,
                private: false,
                extras: f(1),
                from: "me".into(),
                plugin: None,
                name: "".into(),
                text: if f(0) { " Hi ".into() } else { " ".into() },
                summary: "Line".into(),
                cards,
            };
            let row = rows("history")[mask].list().unwrap();
            assert_eq!(Some(line.empty()), row[0].bool());
            assert_eq!(line.words(), row[1].str().unwrap());
        }
        for ((out, err), row) in [("ok", ""), ("", "hi"), (" stdout ", " stderr ")].into_iter().zip(rows("reports")) {
            assert_eq!(super::super::fixes::circle_fix_output(out, err), row.str().unwrap());
        }
        assert!(!circle_private_tools(true));
        assert_eq!(circle_board_choice("bad", None), None);
        assert_eq!(circle_board_choice(" ", None).as_deref(), Some(r#"{"fb":""}"#));
    }
    #[test]
    fn questions_match_the_dart_transcript() {
        let rows = Json::read(include_str!("../../../vectors/circle_questions_old_dart.json")).unwrap();
        for row in rows.list().unwrap() {
            let get = |key| row.get_str(key).unwrap();
            let lines = row.get("lines").unwrap().list().unwrap().iter().map(|s| s.str().unwrap().into()).collect();
            let exchange = circle_question(Assistant::named(get("name")).unwrap(), lines, get("who"), get("question"));
            assert_eq!(Json::read(&exchange.messages).as_ref(), row.get("messages"));
        }
    }
    #[test]
    fn permission_and_budget_are_distinct() {
        let mut asked = vec![];
        for _ in 0..super::super::PER_HOUR {
            let q = circle_allowance(asked, "A", 0, true);
            assert_eq!(q.decision, CircleAsk::Allowed);
            asked = q.asked;
        }
        assert_eq!(circle_allowance(asked.clone(), "A", 1, true).decision, CircleAsk::Limit);
        assert_eq!(circle_allowance(asked.clone(), "B", 1, false).decision, CircleAsk::Role);
        assert_eq!(circle_allowance(asked, "A", 3_600_001, true).decision, CircleAsk::Allowed);
    }
}
