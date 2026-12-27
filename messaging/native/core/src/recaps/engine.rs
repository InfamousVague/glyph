//! A single queue of answers for an account. The host runs inference and reports the outcome by ticket.
use super::asked::Kind;
use super::kept::{Choices, Do, Kept, Why};
use crate::json::Json;
use crate::running::{Core, Engine};
use crate::{calls, wire};
use std::collections::{BTreeMap, BTreeSet};

wire! {
    pub struct RecapConfig {
        pub summaries: bool,
        pub maps: bool,
        pub shared: bool,
        pub rests: bool,
        pub code: String,
        pub language: String,
        pub model: String,
        pub front: bool,
    }
    pub struct RecapAdmission {
        pub hit: bool,
        pub waiting: bool,
    }
    pub struct RecapTask {
        pub session: u32,
        pub id: u32,
        pub kind: String,
        pub text: String,
        pub why: String,
        pub refresh: bool,
    }
    pub struct RecapJob {
        pub session: u32,
        pub ticket: i64,
        pub name: String,
        pub kind: String,
        pub text: String,
        pub instructions: Option<String>,
        pub language: String,
        pub pressed: bool,
    }
    pub struct RecapRow {
        pub name: String,
        pub kind: String,
        pub answer: Option<String>,
        pub received: bool,
    }
    pub struct RecapRows {
        pub session: u32,
        pub reset: bool,
        pub rows: Vec<RecapRow>,
        pub removed: Vec<String>,
        pub received: bool,
        pub maps: bool,
        pub busy: bool,
        pub notify: bool,
        pub working: Option<String>,
        pub queued: u32,
        pub waiting: bool,
    }
}

impl RecapConfig {
    fn choices(self) -> Choices {
        Choices { summaries: self.summaries, maps: self.maps, shared: self.shared, rests: self.rests, language: (self.code, self.language) }
    }
}

struct Session {
    id: u32,
    owner: String,
    kept: Kept,
    requests: BTreeMap<u32, (String, Why)>,
    reset: bool,
    changed: BTreeSet<String>,
    progress: (Option<String>, usize, bool),
    dirty: bool,
}

#[derive(Default)]
pub struct Recaps(Option<Session>);

impl Engine for Recaps {
    fn settle(&mut self) {
        if let Some(it) = &mut self.0 {
            it.reset = false;
            it.dirty = false;
            it.changed.clear();
        }
    }
}

pub(super) fn current(core: &mut Core, id: u32) -> Option<&mut Kept> {
    Some(&mut core.recaps.0.as_mut().filter(|it| it.id == id)?.kept)
}

fn time(core: &mut Core) {
    let now = core.now;
    if let Some(it) = &mut core.recaps.0 {
        it.kept.expire(now);
        it.kept.go_on(now);
    }
    finish(core);
}

pub(super) fn finish(core: &mut Core) {
    let Some(it) = &mut core.recaps.0 else { return };
    let now = core.now;
    let id = it.id;
    let mut posts = Vec::new();
    let mut made = Vec::new();
    let mut jobs = Vec::new();
    let mut stop = Vec::new();
    for action in it.kept.todo() {
        match action {
            Do::Keep(name, row) => {
                #[cfg(not(target_family = "wasm"))]
                if let Some(file) = &core.database {
                    super::database::keep(file, &it.owner, &name, row.as_ref());
                }
                #[cfg(target_family = "wasm")]
                let _ = row;
                it.changed.insert(name);
            }
            Do::Said(name) => {
                it.changed.insert(name);
            }
            Do::Send(body) => posts.push(body),
            Do::Stop(ticket) => stop.push(ticket),
            Do::Ask { ticket, kind, text, told, language, pressed } => {
                let name = it.kept.name(kind, &text);
                jobs.push(RecapJob {
                    session: id,
                    ticket: ticket as i64,
                    name,
                    kind: kind.word().into(),
                    text,
                    instructions: told,
                    language,
                    pressed,
                });
            }
        }
    }
    it.requests.retain(|number, (name, why)| {
        if it.kept.waits(name) {
            return true;
        }
        made.push((*number, it.kept.said(*why, name, now).map(str::to_owned)));
        false
    });
    let (working, queued) = it.kept.local_progress(now);
    let progress = (working.map(str::to_owned), queued, it.kept.waiting_for_cpu(now));
    it.dirty |= it.progress != progress;
    it.progress = progress;
    let next = it.kept.wake().into_iter().chain(it.kept.next_expiry()).min();
    if let Some(at) = next {
        core.later("recaps", at.saturating_sub(now).max(1), time);
    } else {
        core.not_later("recaps");
    }
    for ticket in stop {
        crate::running::recap_stop(core, id, ticket as i64);
    }
    for (number, answer) in made {
        crate::running::recap_result(core, id, number, answer.as_deref());
    }
    for job in jobs {
        crate::running::recap_model(core, job);
    }
    for post in posts {
        super::outside::send(core, id, post);
    }
}

calls! {
    now {
        /// The pause between requests for a model.
        pub fn recap_rest(work: i64, unseen: bool) -> i64 {
            super::kept::rest(work, unseen)
        }
    }
    turn {
        /// Start a new account and take over previously received answers.
        pub fn recap_open(core: &mut Core, session: u32, owner: &str, desktop: bool, config: RecapConfig, inbox: &str) -> String {
            #[cfg(not(target_family="wasm"))]
            let saved=core.database.as_ref().map(|db| super::database::open(db,owner)).unwrap_or_default();
            #[cfg(target_family="wasm")]
            let saved=Vec::new();
            let model=config.model.clone();
            let front=config.front;
            let mut kept=Kept::new(desktop,owner,config.choices(),saved);
            kept.set_model(&model,true,core.now);
            kept.set_front(front,core.now);
            kept.expire(core.now);
            kept.resume_posts(core.now);
            let remaining = kept.take_over(inbox, core.now);
            // Without durable storage keep the original desktop copy for the next launch.
            #[cfg(not(target_family="wasm"))]
            let durable = core.database.is_some();
            #[cfg(target_family="wasm")]
            let durable = false;
            let remaining = if desktop && !durable && kept.pending_posts() { inbox.to_owned() } else { remaining };
            core.recaps.0=Some(Session{id:session,owner:owner.into(),kept,requests:BTreeMap::new(),changed:BTreeSet::new(),reset:true,dirty:true,progress:(None,0,false)});
            finish(core);
            remaining
        }
        pub fn recap_close(core: &mut Core, session: u32) {
            if current(core,session).is_some() {
                core.recaps.0=None;
                core.not_later("recaps");
            }
        }
        pub fn recap_choose(core: &mut Core, session: u32, config: RecapConfig) {
            let now=core.now;
            let Some(it)=core.recaps.0.as_mut().filter(|it|it.id==session) else {return};
            let front = config.front;
            it.kept.configure(config.choices(),front,now);
            it.reset=true;
            finish(core);
        }
        /// A request stays live until its caller leaves or an answer arrives.
        pub fn recap_want(core: &mut Core, request: RecapTask) -> Option<RecapAdmission> {
            let now=core.now;
            let it=core.recaps.0.as_mut().filter(|it|it.id==request.session)?;
            let kind=Kind::of(&request.kind)?;
            let why=match request.why.as_str(){
                "unread"=>Why::Unread, "dashboard"=>Why::Day, "map"=>Why::Reading, "prefetch"=>Why::Ahead, "week"=>Why::Week,
                "trial"=>Why::Trial, _=>Why::Pressed,
            };
            let name=it.kept.name(kind,&request.text);
            if request.refresh {it.kept.forget(std::slice::from_ref(&name));}
            let hit=it.kept.said(why,&name,now).is_some();
            it.requests.insert(request.id,(name.clone(),why));
            it.kept.want(&request.id.to_string(),why,vec![(kind,request.text)],now);
            let waiting=it.kept.waiting_for_desktop(why,&name,now);
            finish(core);
            Some(RecapAdmission{hit,waiting})
        }
        pub fn recap_cancel(core: &mut Core, session: u32, id: u32) {
            let now=core.now;
            if let Some(it)=core.recaps.0.as_mut().filter(|it|it.id==session)
                && let Some((_,why))=it.requests.remove(&id) {
                it.kept.want(&id.to_string(),why,vec![],now);
                finish(core);
            }
        }
        pub fn recap_answer(core: &mut Core, session: u32, ticket: i64, answer: Option<&str>, delay: Option<i64>) {
            let now=core.now;
            if let Some(it)=current(core,session) {
                if let Some(ms)=delay {it.put_off(ticket as u64,now.saturating_add(ms),now);}
                else {it.answered(ticket as u64,answer,now);}
                finish(core);
            }
        }
        pub fn recap_save(core: &mut Core, session: u32, kind: &str, name: &str, answer: &str) {
            let now=core.now;
            if let (Some(it),Some(kind))=(current(core,session),Kind::of(kind)) {
                it.save(name,kind,answer,now);
                finish(core);
            }
        }
        pub fn recap_heard(core: &mut Core, session: u32, from: &str, body: Option<&str>) {
            let now=core.now;
            if let Some(it)=current(core,session) {
                if let Some(body)=body {if let Some(value)=Json::read(body){it.heard(from,&value,now);}}
                else {it.hello(now);}
                finish(core);
            }
        }
        pub fn recap_flush(core: &mut Core, session: u32) {
            let now=core.now;
            if let Some(it)=current(core,session) {
                it.flush(now);
                finish(core);
            }
        }
    }
    feed {
        /// Answers on this device for the current account.
        pub fn recap_rows(core: &Core, first: bool) -> Option<RecapRows> {
            let it=core.recaps.0.as_ref()?;
            let reset=first || it.reset;
            if !reset && !it.dirty && it.changed.is_empty(){return None;}
            let names=if reset {it.kept.said.keys().cloned().collect()} else {it.changed.clone()};
            let mut removed=Vec::new();
            let notify=reset || !names.is_empty();
            let rows=names.into_iter().filter_map(|name|{
                let answer=it.kept.said(Why::Ahead,&name,core.now).map(str::to_owned);
                if answer.is_none() {removed.push(name);return None}
                let stored=it.kept.said.get(&name)?;
                Some(RecapRow{name,kind:stored.kind.word().into(),received:stored.came,answer})
            }).collect();
            let mut received=false;
            let mut maps=false;
            for (name,row) in &it.kept.said {
                if !row.came || it.kept.said(Why::Ahead,name,core.now).is_none(){continue}
                received=true;
                if row.kind==Kind::Section {maps=true;break}
            }
            let busy=it.progress.1!=0 || it.progress.0.is_some();
            Some(RecapRows{session:it.id,reset,rows,removed,received,maps,busy,notify,
                working:it.progress.0.clone(),queued:it.progress.1 as u32,waiting:it.progress.2})
        }
    }
}
