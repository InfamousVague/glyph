//! One desktop request. The host owns the processes, files and keys, never the
//! decision about which command is next. Each host reply resumes one await.
use super::{Assistant, circle_next_version, circle_sign_in_failed, circle_work, tools::circle_tools};
use crate::{calls, json, json::Json, names, running::Core, wire};
use std::{
    collections::{BTreeMap, HashMap},
    future::{Future, poll_fn},
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

const SOURCE: &str = "https://github.com/Satellite-im/Uplink.git";
const RELEASE_MIN: f64 = 50.;
names! {
    pub enum FixRequest { Check, Find, Fix, Land, Release, Branches }
    pub enum FixAction { Read, Mkdir, Git, Remember, Say, Key, Claude, Codex, Done }
}

wire! {
    pub struct FixWaiting {pub id:String, pub name:String}
    pub struct FixSettings {
        pub on:bool, pub repo:String, pub space:String, pub budget:f64, pub allowed:Vec<String>, pub asked:Vec<FixWaiting>,
    }
    pub struct CircleFixRead {pub available:bool, pub settings:FixSettings}
    pub struct FixEnvironment {
        pub home:String, pub shell:String, pub wait:i64, pub program:String,
    }
    pub struct FixInput {
        pub who:Assistant, pub request:FixRequest, pub home:String, pub repo:String, pub message:String,
        pub asked:String, pub quote:Option<String>, pub budget:f64, pub now:i64,
    }
    pub struct FixRun {pub code:i64,pub out:String,pub err:String}
    pub struct FixLanding {pub landed:Vec<String>,pub held:Vec<String>,pub commits:String,pub error:Option<String>}
    pub struct FixTask {pub title:String,pub branch:String,pub failure:String}
    pub struct FixReport {pub words:String,pub failed:bool}
    pub struct FixStep {
        pub id:u32,pub action:FixAction,pub value:String,pub args:Vec<String>,pub answer:Option<String>,pub landing:Option<FixLanding>,
        pub release:bool,pub budget:f64,pub limit:i64,pub version:String,pub commit:String,pub holder:Option<String>,
        pub repo:String,pub key:bool,
    }
}

fn first(s: &str) -> &str {
    s.trim().split('\n').next().unwrap_or_default()
}

impl FixRun {
    fn text(&self) -> (String, Option<String>, bool) {
        let j = Json::read(&self.out).unwrap_or_default();
        let failed = self.code != 0 || j.get("is_error") == Some(&Json::Bool(true));
        let said = j.get_str("result").unwrap_or_default().trim();
        let text = if failed && said.is_empty() { first(&self.err) } else { said };
        (text.into(), j.get("total_cost_usd").and_then(Json::real).map(|n| format!("${n:.2}")), failed)
    }
}

fn list(text: &str, n: usize) -> impl Iterator<Item = String> + '_ {
    text.split('\n').take(n).filter(move |_| !text.is_empty()).map(|s| format!("- {s}"))
}
fn land_report(l: &FixLanding) -> String {
    if let Some(error) = &l.error {
        return format!("I couldn't move main: {error} The fixes are still on their branches.");
    }
    if l.landed.is_empty() && l.held.is_empty() {
        return "There are no fixes of mine to land.".into();
    }
    let mut lines = vec![];
    let n = l.landed.len();
    if n > 0 {
        let label = if n == 1 { format!("`{}`", l.landed[0]) } else { format!("{n} fixes") };
        lines.push(if !l.commits.is_empty() {
            format!("On main now, from {label}:")
        } else if n == 1 {
            format!("Main had {label} already; its branch is gone now.")
        } else {
            format!("Main had all {label} already; their branches are gone now.")
        });
    }
    lines.extend(list(&l.commits, 20));
    lines.extend(l.held.iter().map(|b| format!("Left `{b}` as it is: it doesn't apply to main cleanly any more.")));
    if !l.commits.is_empty() {
        lines.push("\nNothing is pushed; it goes out with the next release.".into());
    }
    lines.join("\n")
}

fn release_report(version: &str, dir: &str, result: &FixRun, stopped: bool) -> FixReport {
    let (text, cost, failed) = result.text();
    let mut lines = vec![];
    if stopped {
        lines.push(format!("Stopped the release of {version}."))
    } else if failed {
        lines.push(format!("The release of {version} didn't finish."))
    }
    if !text.is_empty() {
        lines.push(text)
    } else if lines.is_empty() {
        lines.push(format!("Uplink {version} is out."))
    }
    if stopped || failed {
        lines.push(format!("\nIts clean copy is kept at {dir}."))
    }
    if let Some(cost) = cost {
        lines.push(if stopped || failed { cost } else { format!("\n{cost}") })
    }
    FixReport { words: lines.join("\n"), failed: failed || stopped }
}

fn fix_report(who: Assistant, branch: &str, dir: &str, result: &FixRun, commits: &str, stat: &str, stopped: bool) -> String {
    let (text, cost, failed) = result.text();
    let head = match (stopped, commits.is_empty(), failed) {
        (true, _, _) => "Stopped.".into(),
        (_, true, true) => "The fix didn't finish, and changed nothing.".into(),
        (_, true, false) => "Done, with nothing committed.".into(),
        (_, false, true) => format!("The fix didn't finish; what it committed is on `{branch}`:"),
        (_, false, false) => format!("Done, on `{branch}`:"),
    };
    let mut lines = vec![head];
    lines.extend(list(commits, 10));
    if !stat.is_empty() {
        lines.push(stat.into())
    }
    if !text.is_empty() {
        lines.push(format!("\n{text}"))
    }
    if !commits.is_empty() && !failed && !stopped {
        lines.push(format!("\nSay @{} land to put it on main.", who.label()))
    }
    lines.push(format!("\nWorktree: {dir}{}", cost.map(|c| format!(" · {c}")).unwrap_or_default()));
    lines.join("\n")
}

impl FixStep {
    fn new(action: FixAction, value: &str) -> Self {
        Self {
            id: 0,
            action,
            value: value.into(),
            args: vec![],
            answer: None,
            landing: None,
            release: false,
            budget: 0.,
            limit: 0,
            version: String::new(),
            commit: String::new(),
            holder: None,
            repo: String::new(),
            key: false,
        }
    }
}

type Reply = Result<FixRun, String>;
#[derive(Default)]
struct Mailbox {
    request: Option<FixStep>,
    reply: Option<Reply>,
    stopped: bool,
}

#[derive(Default, Clone)]
struct Desktop(Arc<Mutex<Mailbox>>);

impl Desktop {
    async fn ask(&self, step: FixStep) -> Reply {
        self.0.lock().unwrap().request = Some(step);
        poll_fn(|_| self.0.lock().unwrap().reply.take().map_or(Poll::Pending, Poll::Ready)).await
    }

    fn stopped(&self) -> bool {
        self.0.lock().unwrap().stopped
    }

    async fn read(&self, path: String) -> Result<Option<String>, String> {
        let r = self.ask(FixStep::new(FixAction::Read, &path)).await?;
        Ok((r.code == 0).then_some(r.out))
    }
    async fn say(&self, text: &str) -> Result<(), String> {
        self.ask(FixStep::new(FixAction::Say, text)).await?;
        Ok(())
    }
    async fn git(&self, dir: &str, args: &[&str]) -> Reply {
        let mut step = FixStep::new(FixAction::Git, dir);
        step.args = ["-C", dir].iter().chain(args.iter()).map(|s| s.to_string()).collect();
        self.ask(step).await
    }

    async fn check(&self, repo: &str) -> Result<Option<String>, String> {
        let dir = repo.trim();
        Ok(if dir.is_empty() {
            Some("There is no folder there.".into())
        } else if self.read(format!("{dir}/pubspec.yaml")).await?.is_none() {
            Some("That folder has no pubspec.yaml: it isn't Uplink's code.".into())
        } else if self.git(dir, &["rev-parse", "--is-inside-work-tree"]).await?.code != 0 {
            Some("That folder isn't a git checkout.".into())
        } else {
            None
        })
    }

    async fn locate(&self, input: &FixInput) -> Result<Option<String>, String> {
        let repo = &input.repo;
        if !repo.is_empty() {
            if let Some(why) = self.check(repo).await? {
                self.say(&format!("I couldn't use {repo} for Uplink's code: {why}")).await?;
                return Ok(None);
            }
            return Ok(Some(repo.clone()));
        }
        for dir in circle_fix_places(&input.home) {
            if !self.read(format!("{dir}/pubspec.yaml")).await?.is_some_and(|s| s.contains("name: ghost_messaging")) {
                continue;
            }
            if self.git(&dir, &["rev-parse", "--is-inside-work-tree"]).await?.code != 0 {
                continue;
            }
            self.ask(FixStep::new(FixAction::Remember, &dir)).await?;
            return Ok(Some(dir));
        }
        let to = circle_fix_folder(input.who, &input.home);
        if self.read(format!("{to}/pubspec.yaml")).await?.is_some() {
            self.git(&to, &["pull", "--ff-only", "-q"]).await?;
            return Ok(Some(to));
        }
        self.say("I don't have Uplink's code on this computer yet, so I'm getting it from github.com/Satellite-im/Uplink first.").await?;
        let parent = to.rsplit_once('/').unwrap().0;
        self.ask(FixStep::new(FixAction::Mkdir, parent)).await?;
        let mut step = FixStep::new(FixAction::Git, parent);
        step.args = vec!["clone".into(), "-q".into(), SOURCE.into(), to.clone()];
        let r = self.ask(step).await?;
        if r.code == 0 {
            return Ok(Some(to));
        }
        self.say(&format!("I couldn't get Uplink's code: {}", first(&r.err))).await?;
        Ok(None)
    }
    async fn parts(&self, dir: &str) -> Result<(), String> {
        if self.read(format!("{dir}/.gitmodules")).await?.is_some_and(|s| s.contains("path = packages/")) {
            self.git(dir, &["submodule", "update", "--init", "-q", "--", "native", "packages", "services"]).await?;
        }
        Ok(())
    }
    async fn worktrees(&self, repo: &str) -> Result<HashMap<String, String>, String> {
        let list = self.git(repo, &["worktree", "list", "--porcelain"]).await?;
        let mut path = None;
        let mut at = HashMap::new();
        for line in list.out.lines() {
            if let Some(p) = line.strip_prefix("worktree ") {
                path = Some(p.trim())
            }
            if let (Some(p), Some(b)) = (path, line.strip_prefix("branch refs/heads/")) {
                at.insert(b.trim().into(), p.into());
            }
        }
        Ok(at)
    }

    async fn land(&self, input: &FixInput, repo: &str) -> Result<FixLanding, String> {
        let id = input.who.name();
        let heads = self.git(repo, &["for-each-ref", "--format=%(refname:short)", &format!("refs/heads/{id}/fix-*")]).await?;
        let branches: Vec<String> = heads.out.lines().map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect();
        let blocked = |msg: &str| FixLanding { landed: vec![], held: branches.clone(), commits: String::new(), error: Some(msg.into()) };
        let mut result = FixLanding { landed: vec![], held: vec![], commits: String::new(), error: None };
        if branches.is_empty() {
            return Ok(result);
        }
        let at = self.worktrees(repo).await?;
        let mut held = Vec::new();
        for b in &branches {
            let Some(dir) = at.get(b) else { continue };
            let st = self.git(dir, &["status", "--porcelain"]).await?;
            // A failed save must never be followed by removal of the worktree.
            if st.code != 0
                || (!st.out.trim().is_empty()
                    && (self.git(dir, &["add", "-A"]).await?.code != 0
                        || self.git(dir, &["commit", "-q", "-m", &format!("What {} left uncommitted on {b}", input.who.label())]).await?.code != 0))
            {
                held.push(b);
            }
        }
        let base = self.git(repo, &["rev-parse", "refs/heads/main"]).await?;
        let tip = base.out.trim();
        if tip.is_empty() {
            return Ok(blocked("there is no main branch here."));
        }
        let tmp = format!("{repo}/.{id}/worktrees/{id}-land-{}", input.now);
        let add = self.git(repo, &["worktree", "add", "-q", "--detach", &tmp, tip]).await?;
        if add.code != 0 {
            return Ok(blocked(first(&add.err)));
        }
        let moved: Result<(), String> = async {
            for b in &branches {
                if held.contains(&b) {
                    result.held.push(b.clone());
                    continue;
                }
                let cherry = self.git(&tmp, &["cherry", "HEAD", b]).await?;
                if cherry.code != 0 {
                    result.held.push(b.clone());
                    continue;
                }
                let mut picks = vec!["cherry-pick"];
                picks.extend(cherry.out.lines().filter_map(|l| l.strip_prefix("+ ").map(str::trim)));
                if picks.len() == 1 || self.git(&tmp, &picks).await?.code == 0 {
                    result.landed.push(b.clone());
                } else {
                    self.git(&tmp, &["cherry-pick", "--abort"]).await?;
                    result.held.push(b.clone());
                }
            }
            let current = self.git(&tmp, &["rev-parse", "HEAD"]).await?;
            let now = current.out.trim();
            if now.is_empty() || current.code != 0 {
                return Err(first(&current.err).into());
            }
            if now != tip {
                let moved = if let Some(holder) = at.get("main") {
                    self.git(holder, &["merge", "--ff-only", "-q", now]).await?
                } else {
                    self.git(repo, &["update-ref", "refs/heads/main", now, tip]).await?
                };
                if moved.code != 0 {
                    return Err(first(if moved.err.is_empty() { &moved.out } else { &moved.err }).into());
                }
                result.commits = self.git(repo, &["log", "--oneline", &format!("{tip}..{now}")]).await?.out.trim().into();
            }
            Ok(())
        }
        .await;
        self.git(repo, &["worktree", "remove", "--force", &tmp]).await?;
        if let Err(msg) = moved {
            return Ok(blocked(&msg));
        }
        for b in &result.landed {
            if let Some(dir) = at.get(b) {
                self.git(repo, &["worktree", "remove", "--force", dir]).await?;
            }
            self.git(repo, &["branch", "-D", b]).await?;
        }
        Ok(result)
    }

    async fn agent(&self, input: &FixInput, mut step: FixStep) -> Result<Option<FixRun>, String> {
        let key = self.ask(FixStep::new(FixAction::Key, "")).await?.code == 0;
        if self.stopped() {
            return Ok(None);
        }
        step.limit = circle_tools(step.release).limit_ms;
        step.budget = if step.release { input.budget.max(RELEASE_MIN) } else { input.budget };
        step.key = key;
        if input.who == Assistant::Codex {
            if !key {
                return Ok(None);
            }
            step.action = FixAction::Codex;
            return self.ask(step).await.map(Some);
        }
        loop {
            let r = self.ask(step.clone()).await?;
            if self.stopped() || !circle_sign_in_failed(&format!("{}\n{}", r.out, r.err)) {
                return Ok(Some(r));
            }
            if step.key {
                step.key = false;
                continue;
            }
            self.say(if key{"The circle's Anthropic key was refused, and so was Claude Code's own sign-in on this computer. Check the key in Circle settings › Plugins › Claude, or run claude in a terminal and sign in with /login, then ask again."}
                     else{"Claude Code couldn't sign in on this computer, and the circle has no Anthropic key here. Set one in Circle settings › Plugins › Claude, or run claude in a terminal and sign in with /login, then ask again."}).await?;
            return Ok(None);
        }
    }

    async fn fix(&self, input: &FixInput, repo: &str) -> Result<(), String> {
        let work = circle_work(input.who, &input.message, &input.asked, input.quote.as_deref(), repo);
        let (branch, dir) = (work.branch, work.dir);
        let base = self.git(repo, &["rev-parse", "HEAD"]).await?;
        let add = self.git(repo, &["worktree", "add", "-b", &branch, &dir, "HEAD"]).await?;
        if base.code != 0 || add.code != 0 {
            return self.say(&format!("I couldn't make a worktree for it: {}", first(if add.err.is_empty() { &base.err } else { &add.err }))).await;
        }
        self.parts(&dir).await?;
        self.say(&format!("On it, on branch `{branch}` in {repo}. I'll write here when it's done.")).await?;
        if self.stopped() {
            return Ok(());
        }
        let Some(r) = self.agent(input, FixStep::new(FixAction::Claude, &dir)).await? else { return Ok(()) };
        let range = format!("{}..HEAD", base.out.trim());
        let log = self.git(&dir, &["log", "--oneline", &range]).await?;
        let stat = self.git(&dir, &["diff", "--shortstat", &range]).await?;
        self.say(&fix_report(input.who, &branch, &dir, &r, log.out.trim(), stat.out.trim(), self.stopped())).await
    }

    async fn release(&self, input: &FixInput, repo: &str, landing: &FixLanding) -> Result<(), String> {
        if landing.error.is_some() {
            return self.say(&format!("{} So no release: it would go out without them.", land_report(landing))).await;
        }
        if !landing.landed.is_empty() || !landing.held.is_empty() {
            self.say(&land_report(landing)).await?;
        }
        if self.stopped() {
            return Ok(());
        }
        let main = self.git(repo, &["rev-parse", "refs/heads/main"]).await?;
        let tip = main.out.trim();
        let version = if input.asked.is_empty() {
            circle_next_version(&self.git(repo, &["show", &format!("{tip}:pubspec.yaml")]).await?.out)
        } else {
            Some(input.asked.clone())
        };
        let who = input.who.label();
        let Some(version) = version.filter(|_| !tip.is_empty()) else {
            return self
                .say(&format!("I couldn't tell which version comes next from main's pubspec.yaml. Say @{who} release and the version."))
                .await;
        };
        let id = input.who.name();
        let dir = format!("{repo}/.{id}/worktrees/{id}-release-{version}");
        let add = self.git(repo, &["worktree", "add", "-q", "--detach", &dir, tip]).await?;
        if add.code != 0 {
            return self.say(&format!("I couldn't make a clean copy of main for the release: {}", first(&add.err))).await;
        }
        self.parts(&dir).await?;
        let holder = self.worktrees(repo).await?.remove("main");
        self.say(&format!(
            "Releasing Uplink {version} from main ({tip:.8}), in {dir}. It takes an hour or two; I'll write here when it's out, or say @{who} stop."
        ))
        .await?;
        if self.stopped() {
            return Ok(());
        }
        let cmd = FixStep {
            release: true,
            version: version.clone(),
            commit: tip.into(),
            holder,
            repo: repo.into(),
            ..FixStep::new(FixAction::Claude, &dir)
        };
        let Some(r) = self.agent(input, cmd).await? else { return Ok(()) };
        let report = release_report(&version, &dir, &r, self.stopped());
        if !report.failed {
            self.git(repo, &["worktree", "remove", "--force", &dir]).await?;
        }
        self.say(&report.words).await
    }
    async fn run(self, input: FixInput) -> Result<FixStep, String> {
        let mut done = FixStep::new(FixAction::Done, "");
        if input.request == FixRequest::Check {
            done.answer = self.check(&input.repo).await?;
            return Ok(done);
        }
        let repo = if input.request == FixRequest::Branches {
            input.repo.clone()
        } else {
            let Some(repo) = self.locate(&input).await? else { return Ok(done) };
            repo
        };
        if self.stopped() {
            return Ok(done);
        }
        match input.request {
            FixRequest::Check => unreachable!(),
            FixRequest::Find => done.answer = Some(repo),
            FixRequest::Fix => self.fix(&input, &repo).await?,
            FixRequest::Land | FixRequest::Branches => {
                let landing = self.land(&input, &repo).await?;
                // Chat requests need a reply even when there were no branches.
                // The programmatic caller consumes the structured result alone.
                if input.request == FixRequest::Land {
                    self.say(&land_report(&landing)).await?;
                }
                done.landing = Some(landing);
            }
            FixRequest::Release => {
                let landing = self.land(&input, &repo).await?;
                self.release(&input, &repo, &landing).await?;
            }
        }
        Ok(done)
    }
}

// This future never waits on a runtime, timer or socket. The only suspension
// point is ask(). A turn polls once, returning either that request or Done.
struct Job {
    host: Desktop,
    work: Pin<Box<dyn Future<Output = Result<FixStep, String>> + Send>>,
}
impl Job {
    fn start(input: FixInput) -> Self {
        let host = Desktop::default();
        Self { work: Box::pin(host.clone().run(input)), host }
    }
    fn next(&mut self, reply: Option<Reply>, stopped: bool) -> FixStep {
        {
            let mut state = self.host.0.lock().unwrap();
            state.reply = reply;
            state.stopped = stopped;
        }
        match self.work.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(Ok(done)) => done,
            Poll::Ready(Err(msg)) => FixStep::new(FixAction::Done, &msg),
            Poll::Pending => self.host.0.lock().unwrap().request.take().unwrap(),
        }
    }
}

#[derive(Default)]
pub(in crate::assistant) struct Fixes {
    last: u32,
    active: BTreeMap<u32, Job>,
}
impl Fixes {
    fn next(&mut self, id: u32, result: Option<Reply>, stopped: bool) -> FixStep {
        let Some(job) = self.active.get_mut(&id) else { return FixStep::new(FixAction::Done, "") };
        let mut step = job.next(result, stopped);
        step.id = id;
        if step.action == FixAction::Done {
            self.active.remove(&id);
        }
        step
    }
}

calls! {
    now{
        pub fn circle_fix_here(web:bool, linux:bool, windows:bool, mac:bool) -> bool {
            !web && (linux || windows || mac)
        }
        pub fn circle_fix_environment(home:Option<&str>, profile:Option<&str>, shell:Option<&str>) -> FixEnvironment {
            FixEnvironment {home:home.or(profile).unwrap_or_default().into(), shell:shell.unwrap_or("/bin/zsh").into(), wait:10000, program:"claude".into()}
        }
        pub fn circle_fix_output(out:&str,err:&str)->String {
            crate::text::units::trim(&format!("{out}\n{err}")).to_owned()
        }
        pub fn circle_fix_settings(who:Assistant, raw:&str)->FixSettings {
            let value=super::setup(who,raw);
            FixSettings {
                on:value.get("on").and_then(Json::bool).unwrap_or_default(),
                repo:value.get_text("repo").unwrap_or_default(),
                space:value.get_text("space").unwrap_or_default(),
                budget:value.get("budget").and_then(Json::real).unwrap_or(10.),
                allowed:value.get("allowed").and_then(Json::list).unwrap_or_default().iter().filter_map(Json::str).map(str::to_owned).collect(),
                asked:value.get("asked").map(Json::members).unwrap_or_default().iter().filter_map(|(id,v)|Some(FixWaiting{id:id.clone(),name:v.str()?.into()})).collect(),
            }
        }
        /// An empty entry uses the initial choices. No read result leaves
        /// fixes off and the settings read-only until the next successful read.
        pub fn circle_fix_read(who:Assistant, raw:Option<&str>)->CircleFixRead {
            let mut settings = circle_fix_settings(who, raw.unwrap_or_default());
            let available = raw.is_some();
            settings.on &= available;
            CircleFixRead { available, settings }
        }
        /// Storage name shared with older installations.
        pub fn circle_fix_name(who:Assistant,seed:&str)->String{format!("{}_fix_{seed}",who.name())}
        /// Choices, in the same order and format on disk.
        pub fn circle_fix_save(on:bool,repo:&str,space:&str,budget:f64,allowed:Vec<String>,asked:&str)->String{
            json!({"on":on,"repo":repo,"space":space,"budget":budget,"allowed":allowed,"asked":Json::read(asked).unwrap_or_default()}).to_string()
        }
        /// The choices offered for a fix.
        pub fn circle_fix_budgets()->Vec<f64>{vec![5.,10.,25.,RELEASE_MIN]}
        /// Where a first checkout comes from.
        pub fn circle_fix_source()->String{SOURCE.into()}
        /// Job label and working branch, visible before the first device operation.
        pub fn circle_fix_task(who:Assistant,request:FixRequest,id:&str,what:&str,reply:Option<&str>)->FixTask{
            match request{
                FixRequest::Release=>FixTask{branch:"main".into(),title:"the release".into(),failure:"The release stopped".into()},
                FixRequest::Land=>FixTask{branch:"main".into(),title:"landing the fixes".into(),failure:"Landing stopped".into()},
                _=>{let task=circle_work(who,id,what,reply,"");FixTask{branch:task.branch,title:task.title,failure:"The fix stopped".into()}}
            }
        }
        /// The local checkout search order, ahead of making a private checkout.
        pub fn circle_fix_places(home:&str)->Vec<String>{
            ["Development/Apps/Uplink","Development/Uplink","Developer/Uplink","Projects/Uplink","code/Uplink","src/Uplink","Uplink"]
                .iter().map(|p|format!("{home}/{p}")).collect()
        }
        /// Private checkout owned by this assistant.
        pub fn circle_fix_folder(who:Assistant,home:&str)->String{format!("{home}/.uplink/{}/Uplink",who.name())}
        /// The report of moving local branches.
        pub fn circle_land_report(landing:FixLanding)->String{land_report(&landing)}
        /// What to tell the owner, including the cost reported by the CLI.
        pub fn circle_fix_report(who:Assistant,branch:&str,dir:&str,result:FixRun,commits:&str,stat:&str,stopped:bool)->String{
            fix_report(who,branch,dir,&result,commits,stat,stopped)
        }
        /// Whether a detached worktree must be retained along with the report.
        pub fn circle_release_report(version:&str,dir:&str,result:FixRun,stopped:bool)->FixReport{release_report(version,dir,&result,stopped)}
        /// Launch arguments for the local CLI. Credentials never appear on the command line.
        pub fn circle_fix_args(prompt:&str,system:&str,budget:f64,release:bool)->Vec<String>{
            let tools=circle_tools(release);
            vec!["-p".into(),prompt.into(),"--allowedTools".into(),tools.allowed.join(" "),"--disallowedTools".into(),tools.denied.join(" "),
                "--append-system-prompt".into(),system.into(),"--max-budget-usd".into(),format!("{budget:.2}"),
                "--output-format".into(),"json".into(),"--permission-mode".into(),"dontAsk".into(),"--model".into(),"opus".into(),"--no-session-persistence".into()]
        }
        /// The in-app runner's reply expressed as the equivalent desktop process outcome.
        pub fn circle_fix_result(text:&str,cost:f64,error:bool,over:bool,refused:bool,stopped:bool)->FixRun{
            FixRun{code:i64::from(error||over||refused||stopped),out:json!({"result":text,"total_cost_usd":cost}).to_string(),err:String::new()}
        }
        /// How a clean checkout moves main once the version commit is ready.
        pub fn circle_fix_advance(repo:&str,holder:Option<&str>,commit:&str)->String{
            if let Some(dir)=holder{format!("git -C {dir} merge --ff-only <version commit>")}
            else{format!("git -C {repo} update-ref refs/heads/main <version commit> {commit}")}
        }
        /// Where to look for the desktop program, in order.
        pub fn circle_fix_programs(home:&str)->Vec<String>{
            vec!["/opt/homebrew/bin/claude".into(),"/usr/local/bin/claude".into(),format!("{home}/.local/bin/claude"),format!("{home}/.claude/local/claude")]
        }
        /// PATH from a login shell, excluding any startup messages.
        pub fn circle_fix_path(out:&str,path:Option<&str>)->String{
            out.rsplit_once("__PATH__").map(|(_,p)|p.trim().into()).unwrap_or_else(||format!("/opt/homebrew/bin:/usr/local/bin:{}",path.unwrap_or("/usr/bin:/bin")))
        }
    }
    turn{
        /// Start a request without handing the host any policy.
        pub fn circle_fix_start(core:&mut Core,input:FixInput)->FixStep{
            let jobs=&mut core.assistants.fixes;
            jobs.last=jobs.last.wrapping_add(1);
            let id=jobs.last;
            jobs.active.insert(id,Job::start(input));
            jobs.next(id,None,false)
        }
        /// A completed device operation or a host exception.
        pub fn circle_fix_next(core:&mut Core,id:u32,reply:FixRun,stopped:bool,exception:Option<String>)->FixStep{
            core.assistants.fixes.next(id,Some(exception.map_or(Ok(reply),Err)),stopped)
        }
        /// Drop an interrupted request.
        pub fn circle_fix_close(core:&mut Core,id:u32){core.assistants.fixes.active.remove(&id);}
    }
}

#[cfg(test)]
mod second_pass_blends {
    use super::*;
    fn old() -> Json {
        Json::read(include_str!("../../../vectors/blends_old_dart.json")).unwrap()
    }

    #[test]
    fn chat_settings_follow_the_latest_read() {
        for who in [Assistant::Claude, Assistant::Codex] {
            let new = circle_fix_read(who, Some(""));
            assert!(new.available);
            assert_eq!(new.settings.on, who == Assistant::Claude);
            let waiting = circle_fix_read(who, None);
            assert!(!waiting.available && !waiting.settings.on);
            let saved = r#"{"space":"one","on":true,"budget":25,"allowed":["other"]}"#;
            let loaded = circle_fix_read(who, Some(saved));
            assert!(loaded.available && loaded.settings.on);
            assert_eq!(loaded.settings, circle_fix_settings(who, saved));
        }
    }

    #[test]
    fn reports_and_settings_match_dart() {
        let old = old();
        let rows = |key| old.get(key).unwrap().list().unwrap();
        assert_eq!(Json::from(circle_fix_places("/home/me")), old.get("places").unwrap().clone());
        for row in rows("reports") {
            let get = |key| row.get_str(key).unwrap();
            let result = FixRun { code: row.get("code").unwrap().int().unwrap(), out: get("out").into(), err: get("err").into() };
            let stopped = row.get("stopped").unwrap().bool().unwrap();
            assert_eq!(get("fix"), fix_report(Assistant::Claude, "claude/fix-1", "dir", &result, get("commits"), "stat", stopped));
            assert_eq!(get("release"), release_report("1.2.3", "dir", &result, stopped).words);
        }
        for row in rows("landing") {
            let n = row.get("n").unwrap().int().unwrap() as usize;
            let l = FixLanding {
                landed: ["first", "second"].iter().take(n).map(|s| s.to_string()).collect(),
                held: vec!["other".into()],
                commits: row.get_text("commits").unwrap(),
                error: row.get_text("error"),
            };
            assert_eq!(land_report(&l), row.get_str("words").unwrap());
        }
        for row in rows("setups") {
            assert_eq!(super::super::setup(Assistant::Claude, &row.get("in").unwrap().to_string()), row.get("out").unwrap().clone());
        }
    }

    fn request(kind: FixRequest) -> FixInput {
        FixInput {
            request: kind,
            who: Assistant::Claude,
            repo: "/code".into(),
            home: String::new(),
            message: "a12345".into(),
            asked: "bug".into(),
            quote: None,
            budget: 10.,
            now: 5,
        }
    }

    #[test]
    fn a_rejected_key_retries_once_and_never_after_a_stop() {
        for stop in [false, true] {
            let mut job = Job::start(request(FixRequest::Fix));
            let mut step = job.next(None, false);
            let mut launches = vec![];
            let mut steps = 0;
            while step.action != FixAction::Done {
                steps += 1;
                assert!(steps < 24);
                let text = match step.action {
                    FixAction::Read => "name: ghost_messaging",
                    FixAction::Claude => {
                        launches.push(step.key);
                        "Invalid API key"
                    }
                    _ => "abc",
                };
                step = job.next(Some(Ok(FixRun { code: 0, out: text.into(), err: "".into() })), stop && !launches.is_empty());
            }
            assert_eq!(launches, if stop { vec![true] } else { vec![true, false] });
        }
    }
    #[test]
    fn empty_landing_reports_once_to_chat_and_stays_silent_for_the_api() {
        for request_kind in [FixRequest::Land, FixRequest::Branches] {
            let mut job = Job::start(request(request_kind));
            let mut step = job.next(None, false);
            let mut messages = Vec::new();
            let mut listed = false;
            for _ in 0..5 {
                let answer = match step.action {
                    FixAction::Read => "name: ghost_messaging",
                    FixAction::Git if step.args[2] == "rev-parse" => "true",
                    FixAction::Git if step.args[2] == "for-each-ref" => {
                        assert!(!listed);
                        listed = true;
                        ""
                    }
                    FixAction::Say => {
                        assert!(listed);
                        messages.push(step.value.clone());
                        ""
                    }
                    FixAction::Done => break,
                    _ => panic!("unexpected operation {:?}", step.action),
                };
                step = job.next(Some(Ok(FixRun { code: 0, out: answer.into(), err: String::new() })), false);
            }
            assert!(listed);
            assert_eq!(step.action, FixAction::Done);
            assert!(step.value.is_empty());
            assert!(step.landing.unwrap().landed.is_empty());
            if request_kind == FixRequest::Land {
                assert_eq!(messages, ["There are no fixes of mine to land."]);
            } else {
                assert!(messages.is_empty());
            }
        }
    }

    #[test]
    fn a_failed_fast_forward_discards_only_the_temporary_copy() {
        let mut job = Job::start(request(FixRequest::Branches));
        let mut step = job.next(None, false);
        let mut removed = vec![];
        while step.action != FixAction::Done {
            assert_eq!(step.action, FixAction::Git);
            let args = &step.args;
            let (code, out) = match args[2].as_str() {
                "for-each-ref" => (0, "claude/fix-1"),
                "worktree" if args[3] == "list" => (0, "worktree /code\nbranch refs/heads/main\n"),
                "worktree" if args[3] == "remove" => {
                    removed.push(args.last().unwrap().clone());
                    (0, "")
                }
                "worktree" | "cherry-pick" => (0, ""),
                "rev-parse" if args[3] == "HEAD" => (0, "new"),
                "rev-parse" => (0, "old"),
                "cherry" => (0, "+ abc"),
                "merge" => (1, "blocked"),
                _ => panic!("unexpected {args:?}"),
            };
            step = job.next(Some(Ok(FixRun { code, out: out.into(), err: String::new() })), false);
        }
        assert_eq!(removed, ["/code/.claude/worktrees/claude-land-5"]);
        let l = step.landing.unwrap();
        assert!(l.landed.is_empty());
        assert_eq!(l.held, ["claude/fix-1"]);
        assert_eq!(l.error.as_deref(), Some("blocked"));
    }
}
