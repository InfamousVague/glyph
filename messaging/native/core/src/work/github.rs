//! GitHub's vault format, device authorization and repository previews.
use super::api::{WorkRepo, words};
use super::units;
use crate::json::Json;
use crate::time::SECOND;
use crate::{calls, json, wire};

wire! {
    pub struct WorkGitAccount {
        pub id: i64, pub login: String, pub token: String, pub refresh_token: Option<String>,
    }
    pub struct WorkGitVault { pub accounts: Vec<WorkGitAccount>, pub data: String, pub invalidate:bool }
    pub struct WorkGitCode { pub code: String, pub user: String, pub expires: i64, pub interval: i64 }
    pub struct WorkGitNext {
        pub interval: i64, pub token: Option<String>, pub refresh_token: Option<String>, pub problem: Option<String>,
    }
    pub struct WorkGitPreview {
        pub title: String, pub summary: String, pub facts: Vec<String>, pub visibility: String, pub state: String,
    }
}

fn short(text: &str) -> String {
    if units::length(text) <= 600 { words(text) } else { words(&format!("{}…", units::start(text, 600))) }
}

impl WorkGitAccount {
    fn read(data: &Json) -> Option<Self> {
        let refresh_token = match data.get("refreshToken") {
            None | Some(Json::Null) => None,
            Some(value) => Some(value.str()?.to_owned()),
        };
        Some(Self { id: data.get("id")?.int()?, login: data.get_text("login")?, token: data.get_text("token")?, refresh_token })
    }

    fn write(&self) -> Json {
        json!({"id": self.id, "login": self.login.as_str(), "token": self.token.as_str()}).and("refreshToken", self.refresh_token.as_deref())
    }
}

fn add_count(facts: &mut Vec<String>, source: &Json, key: &str, unit: &str) {
    if let Some(n) = source.get(key).and_then(Json::int) {
        facts.push(format!("{n} {unit}{}", if n == 1 { "" } else { "s" }));
    }
}

fn preview(link: WorkRepo, repo: Json, item: Json, date: Option<&str>) -> Option<WorkGitPreview> {
    let visibility = match repo.get_str("visibility") {
        Some("internal") => "Internal",
        Some("private") => "Private",
        _ if repo.get("private") == Some(&Json::Bool(false)) => "Public",
        _ => "Private",
    };
    let mut facts = vec![];
    let mut state = "";
    let field = |row: &Json, key: &str| short(row.get_str(key).unwrap_or_default());
    let title;
    let summary;
    if link.kind == "repository" {
        title = link.repo;
        summary = field(&repo, "description");
        let language = field(&repo, "language");
        if !language.is_empty() {
            facts.push(language);
        }
        add_count(&mut facts, &repo, "stargazers_count", "star");
        add_count(&mut facts, &repo, "forks_count", "fork");
        let branch = field(&repo, "default_branch");
        if !branch.is_empty() {
            facts.push(branch);
        }
        if repo.get("archived") == Some(&Json::Bool(true)) {
            state = "Archived";
        }
    } else {
        let commit = link.kind == "commit";
        let user = item.get("user").filter(|j| !j.is_null()).or_else(|| item.get("author"));
        let author = user.map(|v| field(v, "login")).unwrap_or_default();
        if commit {
            let mut lines = units::trim(item.get("commit")?.get_str("message")?).split('\n');
            title = short(lines.next()?);
            summary = short(&lines.collect::<Vec<_>>().join(" "));
            facts.push(format!("Commit {}", link.reference.get(..7)?));
        } else {
            title = field(&item, "title");
            if title.is_empty() {
                return None;
            }
            summary = field(&item, "body");
            let pull = item.get("pull_request").filter(|j| !j.is_null());
            state = if item.get("merged") == Some(&Json::Bool(true)) || pull.and_then(|p| p.get("merged_at")).is_some_and(|j| !j.is_null()) {
                "Merged"
            } else if item.get_str("state") == Some("closed") {
                "Closed"
            } else if item.get("draft") == Some(&Json::Bool(true)) {
                "Draft"
            } else {
                "Open"
            };
            let kind = if link.kind == "pull" || pull.is_some() { "Pull request" } else { "Issue" };
            facts.push(format!("{kind} #{}", link.reference));
        }
        if !author.is_empty() {
            facts.push(format!("@{author}"));
        }
        if !commit {
            add_count(&mut facts, &item, "comments", "comment");
        }
        let stats = if commit { item.get("stats").unwrap_or(&Json::Null) } else { &item };
        if let Some(a) = stats.get("additions").and_then(Json::int)
            && let Some(d) = stats.get("deletions").and_then(Json::int)
        {
            facts.push(format!("+{a} −{d}"));
        }
    }
    if link.kind != "commit"
        && let Some(d) = date
    {
        facts.push(format!("Updated {d}"));
    }
    Some(WorkGitPreview { title, summary, facts, visibility: visibility.into(), state: state.into() })
}

wire! {

    pub struct WorkGitGrant { pub path: String, pub form: String }
    pub struct WorkGitLogin { pub account: Option<WorkGitAccount>, pub problem: Option<String> }
    pub struct WorkGitCache {
        pub reuse: bool, pub until: i64, pub repo_until: i64, pub remove: Vec<u32>,
    }
    pub struct WorkGitRead {
        pub status: i64, pub renew: bool, pub keep: bool, pub item: bool,
    }
    pub struct WorkGitHttp {
        pub method: String, pub accept: String, pub timeout_ms: u32, pub most: u32, pub retry: bool,
    }

}

calls! {
    now {

        /// The device grant requires no application secret or extra scopes.
        pub fn work_git_grant(client:&str, code:Option<&str>, refresh:Option<&str>) -> Option<WorkGitGrant> {
            if client.is_empty() { return None; }
            let (path,form)=match (code,refresh) {
                (None,None)=>("/login/device/code",json!({"client_id":client})),
                (Some(device),None)=>("/login/oauth/access_token",json!({"client_id":client,"device_code":device,"grant_type":"urn:ietf:params:oauth:grant-type:device_code"})),
                (None,Some(token))=>("/login/oauth/access_token",json!({"client_id":client,"grant_type":"refresh_token","refresh_token":token})),
                _=>return None,
            };
            Some(WorkGitGrant{path:path.into(),form:form.to_string()})
        }
        pub fn work_git_install(client: &str, slug: &str) -> Option<String> {
            let slug = if client == "Iv23liB8tBnY1fzFQMh7" {"uplink-link-previews"} else {slug};
            (!slug.is_empty()).then(||format!("https://github.com/apps/{slug}/installations/new"))
        }
        pub fn work_git_user(status: i64, data: &str, token: &str, refresh: Option<&str>) -> WorkGitLogin {
            let row = Json::read(data).unwrap_or_default();
            let failed = |why:&str|WorkGitLogin { account:None, problem:Some(why.into()) };
            if status == 429 { return failed("limited"); }
            if status != 200 { return failed("refused"); }
            let Some(id) = row.get("id").and_then(Json::int) else { return failed("refused"); };
            let Some(login) = row.get_text("login").filter(|it| !it.is_empty()) else { return failed("refused"); };
            WorkGitLogin { account:Some(WorkGitAccount { id, login, token:token.into(), refresh_token:refresh.map(Into::into) }), problem:None }
        }
        /// No account and no problem means the old authorization was revoked.
        pub fn work_git_renew(old: WorkGitAccount, data: &str) -> WorkGitLogin {
            let row = Json::read(data).unwrap_or_default();
            if matches!(row.get_str("error"), Some("invalid_grant"|"bad_refresh_token")) {
                return WorkGitLogin { account:None, problem:None };
            }
            let text = |field| row.get_text(field).filter(|it| !it.is_empty());
            let (Some(token),Some(refresh_token)) = (text("access_token"),text("refresh_token")) else {
                return WorkGitLogin { account:None, problem:Some("offline".into()) };
            };
            WorkGitLogin { account:Some(WorkGitAccount { token, refresh_token:Some(refresh_token), ..old }), problem:None }
        }
        pub fn work_git_accounts(accounts: Vec<i64>, invalid: Vec<i64>) -> Vec<Option<u32>> {
            accounts.iter().enumerate().filter(|(_,id)| !invalid.contains(id)).map(|(i,_)|Some(i as u32)).chain([None]).collect()
        }
        pub fn work_git_http(post:bool, reused:bool) -> WorkGitHttp {
            WorkGitHttp {
                method:if post {"POST"} else {"GET"}.into(),
                accept:if post {"application/json"} else {"application/vnd.github+json"}.into(),
                timeout_ms:15_000, most:2 << 20, retry:reused,
            }
        }
        pub fn work_git_read(status:i64, left:Option<&str>, retry:bool, refresh:bool, client:&str, repository:bool) -> WorkGitRead {
            let status = if status == 403 && (left == Some("0") || retry) {429} else {status};
            WorkGitRead { status, renew:status==401 && refresh && !client.is_empty(), keep:status==200, item:status==200 && !repository }
        }
        pub fn work_git_expired(now:i64, expires:i64) -> bool { now >= expires }
        /// A card never outlives the repository answer that authorized it. Times are in microseconds.
        pub fn work_git_cache(repo:bool, now:i64, cached:Option<i64>, times:Vec<i64>, parent:Option<i64>) -> WorkGitCache {
            let reuse = cached.is_some_and(|time|now<time);
            let mut remove = Vec::new();
            if !reuse {
                let mut first = None;
                for (i,time) in times.iter().enumerate() {
                    if repo && *time <= now { remove.push(i as u32); }
                    else if first.is_none() { first = Some(i as u32); }
                }
                if times.len() - remove.len() >= if repo {32} else {96} && let Some(i) = first {remove.push(i);}
            }
            let end = cached.filter(|_|reuse).unwrap_or_else(||now.saturating_add(180_000_000));
            WorkGitCache { reuse, until:parent.map_or(end,|at|at.min(end)), repo_until:end, remove }
        }

        pub fn work_git_key(address: &str) -> String {
            format!("github_accounts_{}", if address.is_empty() { "local".into() } else { address.to_lowercase() })
        }
        pub fn work_git_load(data: &str) -> Option<Vec<WorkGitAccount>> {
            if data.is_empty() { return Some(vec![]); }
            Json::read(data)?.list()?.iter().map(WorkGitAccount::read).collect()
        }
        pub fn work_git_change(previous: Vec<WorkGitAccount>, id: i64, account: Option<WorkGitAccount>, rotating: bool) -> WorkGitVault {
            let mut accounts = vec![];
            if !rotating && let Some(value) = &account { accounts.push(value.clone()); }
            for old in previous {
                if old.id != id { accounts.push(old); }
                else if rotating && let Some(value) = &account { accounts.push(value.clone()); }
            }
            let data = if accounts.is_empty() { String::new() } else { Json::from(accounts.iter().map(WorkGitAccount::write).collect::<Vec<_>>()).to_string() };
            WorkGitVault { accounts, data, invalidate:!rotating }
        }
        pub fn work_git_start(body: &str, now: i64) -> Option<WorkGitCode> {
            let start = Json::read(body)?;
            let duration = start.get("expires_in").and_then(Json::int).unwrap_or(900);
            Some(WorkGitCode {
                code: start.get_text("device_code")?, user: start.get_text("user_code")?,
                expires: now.saturating_add(duration.saturating_mul(SECOND)), interval: start.get("interval").and_then(Json::int).unwrap_or(5),
            })
        }
        pub fn work_git_wait(interval: i64) -> i64 { if interval < 1 { 5 } else { interval } }
        pub fn work_git_next(body: &str, interval: i64) -> WorkGitNext {
            let data = Json::read(body).unwrap_or_default();
            let mut next = WorkGitNext { interval, token: data.get_text("access_token"), refresh_token: data.get_text("refresh_token"), problem: None };
            if next.token.is_none() {
                match data.get_str("error") {
                    Some("authorization_pending") => {}
                    Some("slow_down") => next.interval = interval.saturating_add(5),
                    Some("expired_token") => next.problem = Some("expired".into()),
                    Some("access_denied") => next.problem = Some("denied".into()),
                    _ => next.problem = Some("offline".into()),
                }
            }
            next
        }
        pub fn work_git_step(status: i64, account: bool, private: Option<bool>) -> String {
            match status {
                200 if private == Some(false) || (private == Some(true) && account) => "show",
                200 => "missing", 401 if account => "expire", 429 => "limited",
                401 | 403 | 404 | 410 | 422 => "next", _ => "offline",
            }.into()
        }
        pub fn work_git_preview(link: WorkRepo, repo: &str, item: &str, date: Option<&str>) -> Option<WorkGitPreview> {
            preview(link, Json::read(repo)?, Json::read(item)?, date)
        }
    }
}

#[cfg(test)]
mod device_adapter {
    use super::*;
    #[test]
    fn credential_and_cache_answers_match_the_host() {
        let cases: serde_json::Value = serde_json::from_str(include_str!("../../vectors/device_adapters_v1.json")).unwrap();
        for row in cases["vaultChange"].as_array().unwrap() {
            let next = work_git_change(vec![], 1, None, row[0].as_bool().unwrap());
            assert_eq!(next.invalidate, row[1].as_bool().unwrap());
        }
        for row in cases["users"].as_array().unwrap() {
            let info = work_git_user(row[0].as_i64().unwrap(), &row[1].to_string(), "value", None);
            let got = match info.account {
                Some(a) => serde_json::json!([a.id, a.login]),
                None => serde_json::json!(info.problem),
            };
            assert_eq!(got, row[2]);
        }
        for row in cases["renew"].as_array().unwrap() {
            let old = WorkGitAccount { id: 1, login: "me".into(), token: "old".into(), refresh_token: None };
            let info = work_git_renew(old, &row[0].to_string());
            let got = match info.account {
                Some(a) => serde_json::json!([a.token, a.refresh_token]),
                None => serde_json::json!(info.problem),
            };
            assert_eq!(got, row[1]);
        }
        for row in cases["statuses"].as_array().unwrap() {
            let read = work_git_read(row[0].as_i64().unwrap(), row[1].as_str(), !row[2].is_null(), false, "", false);
            assert_eq!(read.status, row[3].as_i64().unwrap());
        }
        assert!(work_git_grant("", None, None).is_none());
        let start = work_git_grant("id", None, None).unwrap();
        assert_eq!(start.path, "/login/device/code");
        assert_eq!(start.form, r#"{"client_id":"id"}"#);
        let renewal = work_git_grant("id", None, Some("token")).unwrap();
        assert_eq!(Json::read(&renewal.form).unwrap().get_str("grant_type"), Some("refresh_token"));
        assert_eq!(work_git_accounts(vec![2, 7, 4], vec![7]), vec![Some(0), Some(2), None]);
        assert_eq!(work_git_cache(false, 0, None, vec![], None).until, cases["expiry"].as_i64().unwrap());
        assert_eq!(work_git_cache(true, 5, Some(7), vec![], Some(6)).until, 6);
        assert_eq!(work_git_cache(false, 5, None, vec![10; 96], None).remove, [0]);
        assert_eq!(work_git_cache(true, 5, Some(5), vec![9, 5, 1], None).remove, [1, 2]);
    }
}
