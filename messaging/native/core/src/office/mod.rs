//! Office adapters. The installed helper holds the sockets, loopback listener, file handles and timers.
//! Each provider runs here. HTTP requests can overlap (e.g. a send while an older page is loading).
//! Its v1 views and replies still use the same JSON as the original, independently shipped helper.
mod auth;
mod bridge;
use bridge::{OfficeBoot, OfficeFrame, OfficeLetter, OfficePlan, OfficeTarget};
mod directory;
mod messages;
mod social;
#[cfg(test)]
mod tests;
mod text;

use crate::{
    calls,
    relays::address::form,
    running::{Core, Engine},
    text::{base64, units},
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    future::{Future, poll_fn},
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard},
    task::{Context, Poll, Waker},
};
use text::{seg, stamp};

const VERSION: i64 = 1;
const READY: &str = "ready";
const SIGNING: &str = "signingIn";
const OUT: &str = "signedOut";

fn field<'a>(obj: &'a Value, key: &str) -> &'a str {
    obj[key].as_str().unwrap_or("")
}
fn items<'a>(obj: &'a Value, key: &str) -> &'a [Value] {
    obj[key].as_array().map(Vec::as_slice).unwrap_or_default()
}
fn number(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str()?.parse().ok())
}
fn read(s: &str) -> Value {
    serde_json::from_str(s).unwrap_or(Value::Null)
}

#[derive(Default)]
pub struct Offices(HashMap<u32, Office>);
impl Engine for Offices {}

type Task = Pin<Box<dyn Future<Output = ()> + Send>>;
#[derive(Default)]
struct Office {
    client: Client,
    work: Vec<(Value, Task)>,
    shown: HashSet<String>,
}

/// A poll runs synchronously on a core turn. Only an adapter result can wake a suspended request.
impl Office {
    fn turn(&mut self, now: i64, request: Value) -> Vec<Value> {
        let op = field(&request, "op");
        let id = request["id"].clone();
        self.client.state().now = now;
        if let Some(ticket) = request["ticket"].as_u64() {
            let mut s = self.client.state();
            let Some(waiting) = s.waiting.get_mut(&ticket) else {
                // A download that finished after sign-out must not re-create a deleted picture.
                if request["stream"] == ticket {
                    return vec![json!({"io":{"what":"discard","stream":ticket}})];
                }
                return vec![];
            };
            *waiting = Some(request);
        } else {
            let cancel = matches!(op, "signOut" | "start" | "begin") || (matches!(op, "cancel" | "expire") && self.client.state().state == SIGNING);
            if cancel {
                let mut s = self.client.state();
                for (id, _) in self.work.drain(..) {
                    if !id.is_null() {
                        s.out.push(json!({"reply":id,"failed":true}));
                    }
                }
                s.waiting.clear();
            }
            let client = self.client.clone();
            self.work.push((id, Box::pin(async move { client.dispatch(request).await })));
        }
        let mut cx = Context::from_waker(Waker::noop());
        self.work.retain_mut(|(_, f)| f.as_mut().poll(&mut cx).is_pending());
        let mut s = self.client.state();
        if s.state == OUT && s.waiting.is_empty() {
            // Revocation invalidates pending operations, as does a deliberate sign-out.
            for (id, _) in self.work.drain(..) {
                if !id.is_null() {
                    s.out.push(json!({"reply":id,"failed":true}));
                }
            }
        }
        std::mem::take(&mut s.out)
    }
}

#[derive(Default, Clone)]
struct Client(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    config: Value,
    google: bool,
    now: i64,
    next: u64,
    waiting: HashMap<u64, Option<Value>>,
    out: Vec<Value>,
    state: &'static str,
    error: Option<String>,
    visible: bool,
    watch: Option<String>,
    signed: auth::Session,
    social: social::Session,
    code: Value,
    login: Value,
    access: Option<String>,
    until: i64,
    paused: Option<i64>,
    wait: i64,
    chats: Vec<Value>,
    messages: HashMap<String, Vec<Value>>,
    older: HashMap<String, Option<String>>,
    threads: HashMap<String, String>,
    last: HashMap<String, Value>,
    direct: HashMap<String, String>,
    names: HashMap<String, String>,
    photos: HashMap<String, String>,
    active: HashMap<String, String>,
    titles: HashMap<String, String>,
    avatars: HashMap<String, String>,
    read: HashMap<String, i64>,
    colleagues: Vec<Value>,
    hidden: HashSet<String>,
    hosted: HashMap<i64, String>,
    files: HashMap<i64, String>,
    sent: u64,
}

impl State {
    fn config(&self, key: &str) -> &str {
        field(&self.config, key)
    }
    fn site(&self) -> &str {
        self.config(if self.google { "chatBase" } else { "graph" })
    }
    fn mine(&self) -> String {
        format!("users/{}", self.signed.me.as_deref().unwrap_or("null"))
    }
    fn ready(&self) -> bool {
        self.state == READY
    }
    fn asleep(&self) -> bool {
        !self.ready() || self.paused.is_some_and(|until| self.now < until)
    }
    fn sorted(&mut self) {
        self.chats.sort_by_key(|c| std::cmp::Reverse(c["date"].as_i64().unwrap_or(0)));
    }
    fn io(&mut self, mut task: Value) {
        if matches!(field(&task, "what"), "http" | "download") {
            bridge::http(&mut task);
            task["connect"] = json!(10_000);
            task["empty"] = json!(!self.google && !self.is_social() && task["method"] == "POST" && task["form"].is_null() && task["body"].is_null());
        }
        self.out.push(json!({"io":task}));
    }
    fn timer(&mut self, name: &str, ms: Option<i64>, periodic: bool) {
        self.io(json!({"what":"timer","name":name,"ms":ms,"periodic":periodic}));
    }
    fn timers(&mut self) {
        let interval = if !self.visible {
            180000
        } else if self.bluesky() {
            20000
        } else {
            30000
        };
        self.timer("refresh", self.ready().then_some(interval), true);
        self.watch_timer();
    }
    fn watch_timer(&mut self) {
        self.timer("watching", (self.ready() && self.visible && self.watch.is_some()).then_some(if self.bluesky() { 4000 } else { 6000 }), true);
    }
    fn snapshot(&mut self, chats: bool, chat: Option<&str>) {
        let step = if self.state == SIGNING && (self.google || !self.code.is_null()) { "elsewhere" } else { "none" };
        let identity = self
            .signed
            .me
            .as_ref()
            .map(|id| if self.google { id.clone() } else { format!("{}:{id}", self.signed.tenant.as_deref().unwrap_or("null")) });
        let mut event =
            json!({"state":self.state,"step":step,"account":self.signed.account,"identity":identity,"error":self.error,"paused":self.paused});
        if self.is_social() {
            self.social_view(&mut event);
        }
        if !self.code.is_null() {
            event["code"] = self.code.clone();
        }
        if chats {
            event["chats"] = json!(self.chats);
        }
        if let Some(chat) = chat {
            let messages = self.messages.get(chat).map(Vec::as_slice).unwrap_or_default();
            event["messages"][chat] = json!(messages);
            for row in messages {
                let id = field(row, "senderId");
                if let Some(url) = self.photos.get(id) {
                    event["faces"][id] = json!(url);
                }
            }
        }
        self.out.push(event);
    }
}

#[derive(Debug)]
enum Fail {
    Said(String),
    Permission(&'static str),
    Http(i64, Option<String>, Option<i64>),
    Revoked,
    Offline,
    Refused,
}
type Result<T> = std::result::Result<T, Fail>;
impl Client {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    fn config(&self, key: &str) -> String {
        self.state().config(key).into()
    }
    fn site(&self) -> String {
        self.state().site().into()
    }
    fn google(&self) -> bool {
        self.state().google
    }

    async fn ask(&self, mut effect: Value) -> Result<Value> {
        let ticket = {
            let mut s = self.state();
            s.next += 1;
            let ticket = s.next;
            effect["ticket"] = json!(ticket);
            s.waiting.insert(ticket, None);
            s.io(effect);
            ticket
        };
        let response = poll_fn(|_| {
            let mut s = self.state();
            if let Some(Some(_)) = s.waiting.get(&ticket) { Poll::Ready(s.waiting.remove(&ticket).flatten().unwrap()) } else { Poll::Pending }
        })
        .await;
        if response["error"].is_string() {
            return Err(Fail::Offline);
        }
        Ok(response)
    }

    async fn dispatch(&self, q: Value) {
        let op = field(&q, "op");
        let social = if op == "start" { social::provider(field(&q, "provider")) } else { self.state().is_social() };
        if social && !matches!(op, "watch" | "visible") {
            return self.social_dispatch(&q).await;
        }
        let result = self.execute(&q).await;
        let mut s = self.state();
        let mut reply = json!({"reply":q["id"],"result":null});
        match result {
            Ok(value) => reply["result"] = value,
            Err(Fail::Permission(message)) => reply["permission"] = json!(message),
            Err(e) => {
                if matches!(op, "begin" | "poll" | "redirect" | "expire" | "refresh" | "load" | "watching" | "delete" | "reply" | "send") {
                    s.failed(&e, op);
                }
                if !matches!(op, "begin" | "refresh" | "load" | "watching" | "delete" | "read" | "file") || matches!(e, Fail::Refused) {
                    reply["failed"] = json!(true);
                }
            }
        }
        if !q["id"].is_null() {
            s.out.push(reply);
        }
    }

    async fn execute(&self, q: &Value) -> Result<Value> {
        let op = field(q, "op");
        let chat = field(q, "chat");
        let message = field(q, "message");
        if q["hidden"].is_array() {
            self.state().hidden = items(q, "hidden").iter().filter_map(|v| v.as_str().map(String::from)).collect();
        }
        match op {
            "start" => return self.start(q).await,
            "begin" => return self.begin().await,
            "cancel" => self.state().cancel(),
            "expire" => {
                if self.state().state == SIGNING {
                    return Err(Fail::Said("The sign-in waited too long. Try again.".into()));
                }
            }
            "redirect" => self.redirect(q).await?,
            "poll" => self.poll().await?,
            "signOut" => self.sign_out().await,
            "clearLeft" => {
                if !self.google() && field(q, "session").is_empty() {
                    self.erase().await;
                }
            }
            "visible" => {
                let visible = q["visible"] == true;
                let mut s = self.state();
                if s.visible != visible {
                    s.visible = visible;
                    s.timers();
                    // A visibility probe is acknowledged before waiting on either service.
                    if s.ready() && visible {
                        s.io(json!({"what":"wake","name":"refresh"}));
                        if s.watch.is_some() {
                            s.io(json!({"what":"wake","name":"watching"}));
                        }
                    }
                }
            }
            "watch" => {
                let mut s = self.state();
                s.watch = q["chat"].as_str().map(Into::into);
                s.watch_timer();
            }
            "watching" => self.watching().await?,
            "refresh" => self.refresh().await?,
            "load" => self.load(chat, q["older"] == true).await?,
            "read" => self.mark_read(chat).await?,
            "send" | "reply" => self.send(chat, message, field(q, "text")).await?,
            "delete" => self.delete(chat, message, q["everyone"] == true).await?,
            "react" => self.react(chat, message, field(q, "emoji"), q["remove"] == true).await?,
            "file" => return self.file(q["file"].as_i64().ok_or(Fail::Refused)?).await,
            "lookup" => return self.lookup(field(q, "query")).await,
            "find" => return Ok(self.state().find(field(q, "query"))),
            "chat" => return self.open(&q["contact"]).await,
            _ => return Err(Fail::Refused),
        }
        Ok(Value::Null)
    }

    async fn watching(&self) -> Result<()> {
        let watch = self.state().watch.clone();
        if let Some(chat) = watch {
            self.load(&chat, false).await?;
        }
        Ok(())
    }
}

calls! {
    now{
        pub fn mastodon_server(said:&str)->String{social::server(said)}
        pub fn social_delete(id:&str,mine:bool)->bool{id=="mastodon"&&mine}
        pub fn office_plan(id:&str,client:&str,temp:&str)->OfficePlan{bridge::plan(id,client,temp)}
        pub fn office_version()->u32{ VERSION as u32 }
        pub fn office_compatible(reply:&str)->bool{read(reply)==VERSION}
        pub fn office_boot(input:OfficeBoot)->String{bridge::boot(input)}
        pub fn office_beside(id:&str,release:bool,pinned:bool,windows:bool,cwd:&str)->Vec<String>{
            if release || pinned { return vec![]; }
            let suffix=if windows{".exe"}else{""};
            vec![format!("{cwd}/build/adapters/{id}-sidecar{suffix}")]
        }
        pub fn office_letter(seq:u32,op:&str,args:&str)->OfficeLetter{bridge::letter(seq,op,args)}
        pub fn office_target(id:&str,network:&str,contact:&str,hidden:bool)->OfficeTarget{
            if !contact.starts_with("users/"){OfficeTarget::Existing}
            else if id!=network||hidden{OfficeTarget::Refused}else{OfficeTarget::Directory}
        }
        pub fn office_failed_write(op:&str)->bool{matches!(op,"send"|"reply")}
        pub fn office_saved(kept:&str)->bool{!kept.is_empty()}
        pub fn office_wanted(disposed:bool,enabled:&str,kept:&str)->bool{!disposed&&enabled=="on"&&office_saved(kept)}
        pub fn office_people(result:&str,hidden:Vec<String>)->Vec<String>{
            let blocked:HashSet<_>=hidden.into_iter().collect();
            read(result).as_array().into_iter().flatten().filter(|p|!blocked.contains(field(p,"id"))).map(Value::to_string).collect()
        }
        pub fn office_file(folder:Option<&str>,id:i64,path:Option<&str>)->Option<String>{
            let file=format!("{}/{id}.img",folder?);
            (path?==file).then_some(file)
        }
        pub fn office_answered(ready:bool,fault:Option<&str>)->bool{ready&&fault.is_none()}
        pub fn office_probe(now:bool,first:Option<&str>)->Option<String>{now.then(||first.map(Into::into)).flatten()}
        pub fn office_challenge(verifier:&str)->String{auth::challenge(verifier)}
        pub fn office_scopes(google:bool)->Vec<String>{auth::scopes(google)}
        pub fn office_delete(mine:bool,sent:bool,google_adapter:bool)->bool{mine&&(sent||google_adapter)}
        pub fn office_threads(google:bool,group:bool)->bool{google&&group}
    }
    turn{
        /// Pipe frames are checked and classified here, including v1 permission replies.
        pub fn office_frames(core:&mut Core, seat:u32, input:&str)->Vec<OfficeFrame>{
            let now=core.now;
            core.office.0.entry(seat).or_default().frames(now,read(input)).into_iter().map(bridge::frame).collect()
        }
        /// A v1 command or a socket, timer or file result. Replies, changes and work for this adapter only.
        pub fn office_turn(core:&mut Core, seat:u32, input:&str)->Vec<String>{
            let q=read(input);
            let now=core.now;
            let slots=&mut core.office.0;
            if field(&q,"op")=="end"{slots.remove(&seat);return vec![];}
            slots.entry(seat).or_default().incoming(now,q)
        }
    }
}
