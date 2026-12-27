//! Work service conversations. Only the device holds the token, runs the HTTP
//! jobs and owns memoized futures. A cursor belongs to one operation. Optional
//! answers never replace a required answer or change the order of a batch.
use crate::json::Json;
use crate::work::answers::{self, Trouble};
use crate::work::notion::personal::{self, WorkBoard, WorkPage};
use crate::work::services::{self, WorkChoice, WorkDeployment, WorkDesign, WorkExpoCard, WorkIdentity, WorkIssueCard};
use crate::work::{Link, api};
use crate::{json, wire};

wire! {
    pub struct WorkTarget {
        pub service: String, pub operation: String, pub url: String, pub who: String, pub places: String,
        pub key: String, pub value: String, pub label: String, pub words: String,
    }
    pub struct WorkCursor {
        pub stage: String, pub index: u32, pub saved: String, pub other: String,
    }
    pub struct WorkFetch {
        pub method: String, pub path: String, pub host: Option<String>, pub query: Option<String>,
        pub body: Option<String>, pub memo: Option<String>,
    }
    pub struct WorkReceived { pub body: String, pub error: Option<String> }
    pub struct WorkMoment { pub text: String, pub millis: Option<i64> }
    pub struct WorkUpdate {
        pub message: String, pub app: String, pub branch: String,
        pub platforms: Vec<String>, pub actor: String, pub runtime: String,
    }
    pub struct WorkLinear {
        pub title: String, pub url: String, pub description: String, pub due: String, pub identifier: String,
        pub status: Option<WorkChoice>, pub states: Vec<WorkChoice>, pub priority: Option<WorkChoice>,
        pub owner: Option<String>, pub owner_id: String, pub assign: bool, pub needs: bool,
        pub project: String, pub team: String, pub progress: Option<f64>, pub percent: Option<i64>,
    }
    pub struct WorkPlan {
        pub cursor: Option<WorkCursor>, pub requests: Vec<WorkFetch>, pub error: Option<String>,
        pub identity: Option<WorkIdentity>, pub page: Option<WorkPage>, pub board: Option<WorkBoard>,
        pub issue: Option<WorkIssueCard>, pub deployment: Option<WorkDeployment>, pub build: Option<WorkExpoCard>,
        pub update: Option<WorkUpdate>, pub linear: Option<WorkLinear>, pub design: Option<WorkDesign>,
        pub at: Option<WorkMoment>, pub started: Option<WorkMoment>, pub made: Option<WorkMoment>,
    }
}

type Answer = Result<WorkPlan, Trouble>;

fn done() -> WorkPlan {
    WorkPlan {
        cursor: None,
        requests: vec![],
        error: None,
        identity: None,
        page: None,
        board: None,
        issue: None,
        deployment: None,
        build: None,
        update: None,
        linear: None,
        design: None,
        at: None,
        started: None,
        made: None,
    }
}

fn next(stage: &str, index: u32, saved: String, other: String, requests: Vec<WorkFetch>) -> WorkPlan {
    let cursor = WorkCursor { stage: stage.into(), index, saved, other };
    WorkPlan { cursor: Some(cursor), requests, ..done() }
}

fn single(stage: &str, request: WorkFetch) -> WorkPlan {
    next(stage, 0, String::new(), String::new(), vec![request])
}

fn get(path: impl Into<String>) -> WorkFetch {
    WorkFetch { method: "GET".into(), path: path.into(), host: None, query: None, body: None, memo: None }
}

fn graph(query: &str, variables: Json) -> WorkFetch {
    WorkFetch { method: "POST".into(), body: Some(json!({"query": query, "variables": variables}).to_string()), ..get("/graphql") }
}

fn field<'a>(row: &'a Json, key: &str) -> &'a Json {
    row.get(key).unwrap_or(&Json::Null)
}

fn word(row: &Json, key: &str, most: u32) -> String {
    api::work_words(row.get_str(key).unwrap_or_default(), most)
}

fn time(row: &Json, key: &str) -> Option<WorkMoment> {
    let value = row.get(key)?;
    if let Some(text) = value.text().map(|s| s.into_owned()) {
        return Some(WorkMoment { text, millis: None });
    }
    value
        .whole()
        .filter(|n| value.real().is_some_and(|v| v > 0.0) && *n <= 8_640_000_000_000_000)
        .map(|n| WorkMoment { text: String::new(), millis: Some(n) })
}

fn reply(received: &[WorkReceived], i: usize) -> Result<Json, Trouble> {
    let r = received.get(i).ok_or(Trouble::Odd)?;
    if let Some(error) = &r.error {
        return Err(Trouble::of(error));
    }
    Json::read(&r.body).ok_or(Trouble::Odd)
}

fn object(received: &[WorkReceived], i: usize) -> Result<Json, Trouble> {
    let value = reply(received, i)?;
    value.map().ok_or(Trouble::Odd)?;
    Ok(value)
}

fn data(received: &[WorkReceived], query: &str) -> Result<Json, Trouble> {
    answers::graph(query, &object(received, 0)?)
}

const VIEWER: &str = "query { viewer { id name displayName } organization { id name urlKey } }";
const ACTOR: &str = "query { meActor { id displayName accounts { id name } } }";

fn identify(service: &str, state: &WorkCursor, received: &[WorkReceived]) -> Answer {
    use Trouble::*;
    let empty = json!({});
    let found = |me: &Json, places: &Json, missing| {
        let identity = services::who(service, me, places).ok_or(missing)?;
        Ok(WorkPlan { identity: Some(identity), ..done() })
    };
    match (service, state.stage.as_str()) {
        ("notion", "") => Ok(single("me", get("/v1/users/me"))),
        ("figma", "") => Ok(single("me", get("/v1/me"))),
        ("linear", "") => Ok(single("me", graph(VIEWER, json!({})))),
        ("expo", "") => Ok(single("me", graph(ACTOR, json!({})))),
        ("sentry", "") => Ok(single("orgs", get("/api/0/organizations/"))),
        ("vercel", "") => Ok(single("user", get("/v2/user"))),
        ("figma" | "notion", "me") => {
            let me = match object(received, 0) {
                Err(Hidden) if service == "figma" => return Err(SignedOut),
                answer => answer?,
            };
            found(&me, &empty, Odd)
        }
        ("linear", "me") => {
            let d = data(received, VIEWER)?;
            found(field(&d, "viewer"), field(&d, "organization"), Odd)
        }
        ("expo", "me") => found(field(&data(received, ACTOR)?, "meActor"), &empty, SignedOut),
        ("sentry", "orgs") => {
            let orgs = reply(received, 0)?;
            if !orgs.list().is_some_and(|all| all.iter().any(|org| org.get_str("slug").is_some())) {
                return Err(Hidden);
            }
            Ok(next("me", 0, orgs.to_string(), String::new(), vec![get("/api/0/users/me/")]))
        }
        ("sentry", "me") => {
            // A token without access to the user's name can still read issues.
            let me = object(received, 0).unwrap_or_default();
            found(&me, &Json::read(&state.saved).ok_or(Odd)?, Hidden)
        }
        ("vercel", "user") => {
            let user = match object(received, 0) {
                Ok(answer) => field(&answer, "user").to_string(),
                Err(Hidden) => String::new(),
                Err(error) => return Err(error),
            };
            let teams = WorkFetch { query: Some(json!({"limit":"60"}).to_string()), ..get("/v2/teams") };
            Ok(next("teams", 0, user, String::new(), vec![teams]))
        }
        ("vercel", "teams") => {
            let user = Json::read(&state.saved).unwrap_or_default();
            let mut refused = state.saved.is_empty();
            let teams = match object(received, 0) {
                Ok(answer) => answer.get("teams").filter(|v| v.list().is_some()).cloned().unwrap_or_else(|| json!([])),
                Err(Hidden) => {
                    refused = true;
                    json!([])
                }
                Err(error) => return Err(error),
            };
            found(&user, &teams, if refused { Hidden } else { Odd })
        }
        _ => Err(Odd),
    }
}

fn source(id: &str) -> WorkFetch {
    WorkFetch { memo: Some(format!("source/{id}")), ..get(format!("/v1/data_sources/{id}")) }
}

fn board_source(db: &Json) -> Result<String, Trouble> {
    let first = field(db, "data_sources").list().and_then(|rows| rows.first()).ok_or(Trouble::Hidden)?;
    let id = word(first, "id", 300);
    services::work_source(&id).then_some(id).ok_or(Trouble::Hidden)
}

fn notion(target: &WorkTarget, link: &Link<'_>, state: &WorkCursor, received: &[WorkReceived]) -> Answer {
    let id = &link.id;
    let i = state.index;
    match state.stage.as_str() {
        "" => {
            let (stage, path) = if (link.kind == "board") == (i == 0) { ("db", "databases") } else { ("page", "pages") };
            Ok(next(stage, i, String::new(), String::new(), vec![get(format!("/v1/{path}/{id}"))]))
        }
        "db" => {
            let db = object(received, 0)?;
            let id = board_source(&db)?;
            Ok(next("columns", i, db.to_string(), String::new(), vec![source(&id)]))
        }
        "columns" => {
            let db = Json::read(&state.saved).ok_or(Trouble::Odd)?;
            let id = board_source(&db)?;
            let columns = object(received, 0)?;
            let body = json!({"page_size": 60, "sorts": json!([json!({"timestamp":"last_edited_time","direction":"descending"})])});
            let query = WorkFetch { method: "POST".into(), body: Some(body.to_string()), ..get(format!("/v1/data_sources/{id}/query")) };
            Ok(next("rows", i, state.saved.clone(), columns.to_string(), vec![query]))
        }
        "rows" => {
            let db = Json::read(&state.saved).ok_or(Trouble::Odd)?;
            let source = Json::read(&state.other).ok_or(Trouble::Odd)?;
            let board = personal::board(&db, &source, &object(received, 0)?);
            let at = board.edited.clone().map(|text| WorkMoment { text, millis: None });
            Ok(WorkPlan { board: Some(board), at, ..done() })
        }
        "page" => {
            let row = object(received, 0)?;
            let id_source = word(field(&row, "parent"), "data_source_id", 300);
            let mut requests = Vec::new();
            if services::work_source(&id_source) {
                requests.push(source(&id_source));
            }
            requests.push(WorkFetch { query: Some(json!({"page_size":"12"}).to_string()), ..get(format!("/v1/blocks/{id}/children")) });
            Ok(next("details", i, row.to_string(), String::new(), requests))
        }
        "details" => {
            let row = Json::read(&state.saved).ok_or(Trouble::Odd)?;
            let columns = if received.len() == 2 { object(received, 0).unwrap_or_default() } else { Json::Null };
            let blocks = object(received, usize::from(received.len() == 2)).unwrap_or_default();
            let page = personal::show(&row, &columns, &blocks, &target.who);
            Ok(WorkPlan { page: Some(page), at: time(&row, "last_edited_time"), ..done() })
        }
        _ => Err(Trouble::Odd),
    }
}

fn vercel(target: &WorkTarget, link: &Link<'_>, state: &WorkCursor, received: &[WorkReceived]) -> Answer {
    let teams = services::work_scopes(&target.places, &link.place, &link.id);
    let team = teams.get(state.index as usize).ok_or(Trouble::Hidden)?;
    let scope = || json!({}).and("teamId", (!team.is_empty()).then_some(team.as_str()));
    let deployment = |id: &str| {
        let query = scope().and("withGitRepoInfo", Some("true"));
        let request = WorkFetch { query: Some(query.to_string()), ..get(format!("/v13/deployments/{id}")) };
        next("deployment", state.index, String::new(), String::new(), vec![request])
    };
    match state.stage.as_str() {
        "" if link.kind == "project" => {
            let query = scope().and("projectId", Some(link.part.as_str())).and("limit", Some("1"));
            let request = WorkFetch { query: Some(query.to_string()), ..get("/v7/deployments") };
            Ok(next("latest", state.index, String::new(), String::new(), vec![request]))
        }
        "" => Ok(deployment(&link.id)),
        "latest" => {
            let rows = object(received, 0)?;
            let last = field(&rows, "deployments").list().and_then(|all| all.first()).ok_or(Trouble::Hidden)?;
            let name = if field(last, "uid").is_null() { "id" } else { "uid" };
            let id = last.get_str(name).filter(|s| services::work_deployment(s)).ok_or(Trouble::Hidden)?;
            Ok(deployment(id))
        }
        "deployment" => {
            let row = object(received, 0)?;
            let card = services::work_deploy(&row.to_string(), team);
            Ok(WorkPlan {
                deployment: Some(card),
                at: time(&row, "ready"),
                started: time(&row, "buildingAt"),
                made: time(&row, "createdAt"),
                ..done()
            })
        }
        _ => Err(Trouble::Odd),
    }
}

fn issue_request(link: &Link<'_>, host: &str) -> WorkFetch {
    WorkFetch { host: Some(services::sentry_host(host).into()), ..get(format!("/api/0/organizations/{}/issues/{}/", link.place, link.id)) }
}

fn sentry(target: &WorkTarget, link: &Link<'_>, state: &WorkCursor, received: &[WorkReceived]) -> Answer {
    if state.stage.is_empty() {
        let places = Json::read(&target.places).unwrap_or_default();
        return Ok(single("issue", issue_request(link, places.get_str(&link.place).ok_or(Trouble::Hidden)?)));
    }
    let row = object(received, 0)?;
    let issue = services::work_issue_card(&row.to_string(), &target.who, &link.id);
    Ok(WorkPlan { issue: Some(issue), at: time(&row, "lastSeen"), ..done() })
}

fn figma(link: &Link<'_>, state: &WorkCursor, received: &[WorkReceived]) -> Answer {
    if state.stage.is_empty() {
        let mut requests = vec![get(format!("/v1/files/{}/meta", link.id))];
        if !link.part.is_empty() {
            let query = json!({"ids":link.part.as_str(),"format":"png","scale":"1"});
            requests.push(WorkFetch { query: Some(query.to_string()), ..get(format!("/v1/images/{}", link.id)) });
        }
        return Ok(next("file", 0, String::new(), String::new(), requests));
    }
    let row = object(received, 0)?;
    let file = field(&row, "file");
    let frame = object(received, 1).ok().and_then(|it| field(&it, "images").get_text(&link.part));
    let design = services::work_design(&file.to_string(), frame.as_deref().unwrap_or_default()).ok_or(Trouble::Odd)?;
    Ok(WorkPlan { design: Some(design), at: time(file, "last_touched_at"), ..done() })
}

const BUILD: &str = "query ($id: ID!) { builds { byId(buildId: $id) { id status platform appVersion appBuildVersion buildProfile distribution createdAt completedAt workerStartedAt queuePosition gitCommitMessage message error { message } artifacts { applicationArchiveUrl } initiatingActor { displayName } app { name slug ownerAccount { name } } } } }";
const SUBMISSION: &str = "query ($id: ID!) { submissions { byId(submissionId: $id) { id status platform createdAt completedAt error { message } initiatingActor { displayName } submittedBuild { appVersion appBuildVersion } app { name slug ownerAccount { name } } } } }";
const UPDATE: &str = "query ($id: ID!) { updatesByGroup(group: $id) { id message platform createdAt runtimeVersion actor { displayName } branch { name } app { name slug ownerAccount { name } } } }";

fn expo(link: &Link<'_>, state: &WorkCursor, received: &[WorkReceived]) -> Answer {
    let (query, kind) = match link.kind {
        "build" => (BUILD, "builds"),
        "submission" => (SUBMISSION, "submissions"),
        _ => (UPDATE, "updatesByGroup"),
    };
    if state.stage.is_empty() {
        return Ok(single("expo", graph(query, json!({"id":link.id.as_str()}))));
    }
    let answer = data(received, query)?;
    let result = field(&answer, kind);
    if link.kind == "update" {
        let all = result.list().unwrap_or_default();
        let row = all.first().ok_or(Trouble::Hidden)?;
        let update = WorkUpdate {
            message: word(row, "message", 300),
            app: word(field(row, "app"), "name", 60),
            branch: word(field(row, "branch"), "name", 60),
            actor: word(field(row, "actor"), "displayName", 60),
            runtime: word(row, "runtimeVersion", 30),
            platforms: services::work_platforms(all.iter().filter_map(|v| v.get_text("platform")).collect()),
        };
        return Ok(WorkPlan { update: Some(update), at: time(row, "createdAt"), ..done() });
    }
    let row = field(result, "byId");
    let build = services::work_expo_card(link.kind, &row.to_string()).ok_or(Trouble::Hidden)?;
    Ok(WorkPlan { build: Some(build), at: time(row, "completedAt"), started: time(row, "workerStartedAt"), made: time(row, "createdAt"), ..done() })
}

const ISSUE: &str = "query ($id: String!) { issue(id: $id) {
  id identifier title description priority dueDate updatedAt url
  state { id name type } assignee { id displayName } project { name }
  team { name states(first: 60) { nodes { id name type position } } }
} }";
const PROJECT: &str = "query ($id: String!) { project(id: $id) {
  name description progress targetDate updatedAt url status { name type } lead { id displayName }
} }";
const CHANGE: &str = "mutation ($id: String!, $input: IssueUpdateInput!) { issueUpdate(id: $id, input: $input) { success } }";
const COMMENT: &str = "mutation ($input: CommentCreateInput!) { commentCreate(input: $input) { success } }";

fn identifier(row: &Json) -> String {
    let value = field(row, "id");
    value.text().map_or_else(|| value.to_string(), |s| s.into_owned())
}

fn linear(target: &WorkTarget, link: &Link<'_>, state: &WorkCursor, received: &[WorkReceived]) -> Answer {
    let project = link.kind == "project";
    let query = if project { PROJECT } else { ISSUE };
    if state.stage.is_empty() {
        return Ok(single("linear", graph(query, json!({"id":link.id.as_str()}))));
    }
    let answer = data(received, query)?;
    let row = field(&answer, link.kind);
    if row.members().is_empty() {
        return Err(Trouble::Hidden);
    }
    let status = field(row, if project { "status" } else { "state" });
    let kind = status.get_str("type").unwrap_or_default();
    let who = field(row, if project { "lead" } else { "assignee" });
    let team = field(row, "team");
    let n = if project || field(row, "priority").is_null() { 0 } else { field(row, "priority").whole().ok_or(Trouble::Odd)? };
    let progress = if !project || field(row, "progress").is_null() {
        None
    } else {
        Some(field(row, "progress").real().filter(|v| v.is_finite()).ok_or(Trouble::Odd)?)
    };
    let owner = (!who.members().is_empty()).then(|| word(who, "displayName", 60));
    let owner_id = identifier(who);
    let linear = WorkLinear {
        title: word(row, if project { "name" } else { "title" }, 200),
        url: api::work_url(row.get_str("url").unwrap_or_default()),
        description: word(row, "description", 280),
        identifier: word(row, "identifier", 300),
        due: word(row, if project { "targetDate" } else { "dueDate" }, 300),
        status: (!status.members().is_empty()).then(|| WorkChoice {
            id: if project { String::new() } else { identifier(status) },
            name: word(status, "name", 60),
            tone: services::work_linear_tone(kind),
            colour: String::new(),
        }),
        states: services::work_linear_states(&field(field(team, "states"), "nodes").to_string()),
        priority: services::work_priorities().into_iter().find(|p| p.id == n.to_string()),
        assign: !project && (owner.is_none() || owner_id != target.who),
        needs: !project && services::work_linear_needs(kind, owner.is_some(), n),
        owner,
        owner_id,
        team: word(team, "name", 60),
        project: word(field(row, "project"), "name", 60),
        progress: progress.map(|p| p.clamp(0.0, 1.0)),
        percent: progress.map(|p| (p * 100.0).round() as i64),
    };
    Ok(WorkPlan { linear: Some(linear), at: time(row, "updatedAt"), ..done() })
}

fn read(target: &WorkTarget, link: &Link<'_>, state: &WorkCursor, received: &[WorkReceived]) -> Answer {
    if matches!(link.service, "expo" | "linear") && Json::read(&target.places).and_then(|v| v.get_text(&link.place)).is_none() {
        return Err(Trouble::Hidden);
    }
    match link.service {
        "expo" => expo(link, state, received),
        "linear" => linear(target, link, state, received),
        "figma" => figma(link, state, received),
        "vercel" => vercel(target, link, state, received),
        "notion" => notion(target, link, state, received),
        "sentry" => sentry(target, link, state, received),
        _ => Err(Trouble::Hidden),
    }
}

fn edit(target: &WorkTarget, link: &Link<'_>, state: &WorkCursor, received: &[WorkReceived]) -> Answer {
    use Trouble::*;
    let id = link.id.as_str();
    let action = target.key.as_str();
    let page = || get(format!("/v1/pages/{id}"));
    let patch = |body| single("saved", WorkFetch { method: "PATCH".into(), body: Some(body), ..page() });
    match state.stage.as_str() {
        "saved" => {
            object(received, 0)?;
            return Ok(done());
        }
        "resolved" => {
            // Sentry accepts a change without a response body.
            reply(received, 0)?;
            return Ok(done());
        }
        "assign" => {
            let latest = object(received, 0)?;
            return Ok(patch(personal::work_notion_assign(&latest.to_string(), action, &target.who).ok_or(ReadOnly)?));
        }
        op @ ("issueUpdate" | "commentCreate") => {
            let result = data(received, if op == "issueUpdate" { CHANGE } else { COMMENT })?;
            return if field(&result, op).get("success") == Some(&Json::Bool(true)) { Ok(done()) } else { Err(Odd) };
        }
        "" => {}
        _ => return Err(Odd),
    }
    match (link.service, target.operation.as_str()) {
        ("notion", "change") => Ok(patch(personal::work_notion_change(action, &target.value, &target.label).ok_or(ReadOnly)?)),
        ("notion", "act") if action == "comment" => Ok(single(
            "saved",
            WorkFetch { method: "POST".into(), body: Some(personal::work_notion_comment(id, &target.words)), ..get("/v1/comments") },
        )),
        ("notion", "act") => Ok(single("assign", page())),
        ("linear", "act") if action != "assign" => {
            let variables = json!({"input":json!({"issueId":id,"body":target.words.as_str()})});
            Ok(single("commentCreate", graph(COMMENT, variables)))
        }
        ("linear", "change" | "act") => {
            let value = if target.operation == "act" { &target.who } else { &target.value };
            let body = services::work_linear_change(action, value, &target.label).ok_or(ReadOnly)?;
            let variables = json!({"id":id,"input":Json::read(&body).ok_or(Odd)?});
            Ok(single("issueUpdate", graph(CHANGE, variables)))
        }
        ("sentry", "act") => {
            let body = services::work_issue_change(action, &target.who).ok_or(ReadOnly)?;
            let places = Json::read(&target.places).unwrap_or_default();
            let host = places.get_str(&link.place).unwrap_or("sentry.io");
            Ok(single("resolved", WorkFetch { method: "PUT".into(), body: Some(body), ..issue_request(link, host) }))
        }
        ("vercel", "act") => {
            let change = services::work_redeploy(action, &target.label).ok_or(ReadOnly)?;
            let query = json!({}).and("teamId", change.team);
            Ok(single(
                "saved",
                WorkFetch { method: "POST".into(), query: Some(query.to_string()), body: Some(change.body), ..get("/v13/deployments") },
            ))
        }
        _ => Err(ReadOnly),
    }
}

fn first(index: u32) -> WorkCursor {
    WorkCursor { stage: String::new(), index, saved: String::new(), other: String::new() }
}

fn advance(target: &WorkTarget, state: &WorkCursor, received: &[WorkReceived]) -> Answer {
    if target.operation == "who" {
        return identify(&target.service, state, received);
    }
    let link = Link::parse(&target.url).filter(|l| l.service == target.service).ok_or(Trouble::Hidden)?;
    if target.operation != "read" {
        return edit(target, &link, state, received);
    }
    match read(target, &link, state, received) {
        // Only an inaccessible target warrants trying another interpretation
        // or scope. Never turn a busy, malformed or expired answer into a miss.
        Err(Trouble::Hidden) if link.service == "notion" && state.index == 0 => read(target, &link, &first(1), &[]),
        Err(Trouble::Hidden) if link.service == "vercel" && !state.stage.is_empty() => {
            read(target, &link, &first(state.index.saturating_add(1)), &[])
        }
        result => result,
    }
}

pub(super) fn plan(target: WorkTarget, cursor: Option<WorkCursor>, received: &[WorkReceived]) -> WorkPlan {
    advance(&target, &cursor.unwrap_or_else(|| first(0)), received).unwrap_or_else(|error| WorkPlan { error: Some(error.name().into()), ..done() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_that_fit_device_dates() {
        for (value, millis) in [
            ("-1", None),
            ("0", None),
            ("0.5", Some(0)),
            ("3.5", Some(3)),
            ("8640000000000000", Some(8_640_000_000_000_000)),
            ("8640000000000001", None),
        ] {
            let input = Json::read(&format!(r#"{{"time":{value}}}"#)).unwrap();
            assert_eq!(time(&input, "time").and_then(|v| v.millis), millis);
        }
    }

    fn target(service: &str, url: &str) -> WorkTarget {
        WorkTarget {
            service: service.into(),
            url: url.into(),
            operation: "read".into(),
            who: "me".into(),
            places: r#"{"other":"team_12345678","harbor":"team_abcdefgh12"}"#.into(),
            key: String::new(),
            value: String::new(),
            label: String::new(),
            words: String::new(),
        }
    }

    fn yes(body: &str) -> WorkReceived {
        WorkReceived { body: body.into(), error: None }
    }

    fn no(why: &str) -> WorkReceived {
        WorkReceived { body: String::new(), error: Some(why.into()) }
    }

    #[test]
    fn notion_hidden_changes_interpretation_only_once_and_details_are_optional() {
        let t = target("notion", "https://www.notion.so/The-map-page-0123456789abcdef0123456789abcdef?v=x");
        let first = plan(t.clone(), None, &[]);
        assert!(first.requests[0].path.starts_with("/v1/databases/"));
        let second = plan(t.clone(), first.cursor, &[yes(r#"{"data_sources":[{"id":"bad"}]}"#)]);
        assert!(second.requests[0].path.starts_with("/v1/pages/"));
        assert_eq!(plan(t.clone(), second.cursor.clone(), &[no("hidden")]).error.as_deref(), Some("hidden"));
        let id = "d".repeat(32);
        let row = json!({"parent": json!({"data_source_id": id.as_str()})});
        let details = plan(t.clone(), second.cursor, &[yes(&row.to_string())]);
        assert_eq!(details.requests.len(), 2);
        assert_eq!(details.requests[0].memo, Some(format!("source/{id}")));
        assert_eq!(details.requests[1].query.as_deref(), Some(r#"{"page_size":"12"}"#));
        assert!(plan(t, details.cursor, &[no("offline"), no("busy")]).page.is_some());
    }

    #[test]
    fn vercel_scope_fallback_stops_on_any_other_failure() {
        let t = target("vercel", "https://web-git-main-harbor.vercel.app/pricing");
        let mut cursor = None;
        for team in [Some("team_abcdefgh12"), None, Some("team_12345678")] {
            let p = plan(t.clone(), cursor, &[no("hidden")]);
            let query = Json::read(p.requests[0].query.as_ref().unwrap()).unwrap();
            assert_eq!(query.get_str("teamId"), team);
            assert_eq!(query.get_str("withGitRepoInfo"), Some("true"));
            cursor = p.cursor;
            for error in ["signedOut", "offline", "busy", "odd"] {
                assert_eq!(plan(t.clone(), cursor.clone(), &[no(error)]).error.as_deref(), Some(error));
            }
        }
        assert_eq!(plan(t, cursor, &[no("hidden")]).error.as_deref(), Some("hidden"));
    }

    #[test]
    fn actual_graph_queries_keep_the_recorded_service_fields_and_failures() {
        let mut t = target("linear", "https://linear.app/harbor/issue/mob-412");
        let ask = plan(t.clone(), None, &[]);
        let body = Json::read(ask.requests[0].body.as_ref().unwrap()).unwrap();
        assert!(body.get_str("query").unwrap().contains("states(first: 60)"));
        assert_eq!(field(&body, "variables").get_str("id"), Some("MOB-412"));
        let partial = yes(r#"{"data":{"issue":{"title":"Partial"}},"errors":[{"message":"authentication"}]}"#);
        assert_eq!(plan(t.clone(), ask.cursor, &[partial]).error.as_deref(), Some("signedOut"));
        t.operation = "act".into();
        t.key = "comment".into();
        t.words = "Hello".into();
        let ask = plan(t.clone(), None, &[]);
        let refused = yes(r#"{"errors":[{"message":"forbidden"}]}"#);
        assert_eq!(plan(t.clone(), ask.cursor.clone(), &[refused]).error.as_deref(), Some("readOnly"));
        assert_eq!(plan(t, ask.cursor, &[yes(r#"{"data":{"commentCreate":{"success":false}}}"#)]).error.as_deref(), Some("odd"));
    }

    #[test]
    fn assignment_reads_the_latest_notion_people_before_writing() {
        let mut t = target("notion", "https://www.notion.so/The-map-page-0123456789abcdef0123456789abcdef");
        t.operation = "act".into();
        t.key = "assign/Assignee".into();
        let latest = plan(t.clone(), None, &[]);
        assert_eq!(latest.requests[0].method, "GET");
        let row = yes(r#"{"properties":{"Assignee":{"people":[{"id":"other"}]}}}"#);
        let patch = plan(t, latest.cursor, &[row]);
        assert_eq!(patch.requests[0].method, "PATCH");
        assert_eq!(patch.requests[0].body.as_deref(), Some(r#"{"properties":{"Assignee":{"people":[{"id":"other"},{"id":"me"}]}}}"#));
    }
}
