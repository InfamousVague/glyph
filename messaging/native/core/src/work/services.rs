//! What each work service says about the signed-in person and the state of the linked item.
use super::{Address, api};
use crate::json::{Json, Map};
use crate::{calls, json, patterns, wire};
use std::collections::HashSet;

wire! {
    pub struct WorkIssueCard {
        pub status: WorkIssue, pub events:i64, pub people:i64, pub owner:Option<String>,pub owner_id:String,
        pub version:String,pub url:String,pub title:String,pub project:String,pub culprit:String,
    }
    pub struct WorkExpoCard {
        pub status:WorkBuild,pub platform:String,pub version:String,pub app:String,pub actor:String,
        pub profile:String,pub queue:Option<i64>,pub finished:bool,pub error:String,pub words:String,pub note:String,
    }
    pub struct WorkDesign {
        pub picture:Option<WorkImage>,pub author:String,pub folder:String,pub title:String,
    }
    pub struct WorkIdentity {
        pub id: String, pub name: String, pub more: u32, pub who: String, pub who_id: String, pub places: String,
    }
    pub struct WorkBuild {
        pub name: String, pub tone: String, pub needs: bool, pub moving: bool, pub waiting: bool, pub install: bool,
        pub redeploy: bool, pub visit: bool,
    }
    pub struct WorkIssue {
        pub name: String, pub tone: String, pub needs: bool, pub open: bool, pub assign: bool, pub bars: Vec<i64>,
    }
    pub struct WorkChoice { pub id: String, pub name: String, pub tone: String, pub colour: String }
    pub struct WorkChange { pub body: String, pub team: Option<String> }
    pub struct WorkDeployment {
        pub title: String, pub live: bool, pub branch: String, pub url: String, pub user: String,
        pub words: String, pub error: String, pub action: Option<String>, pub status: WorkBuild, pub finished: bool,
    }
    pub struct WorkImage { pub url: String, pub own: bool, pub name: String }
}

patterns! {
    REGION = r"^(?:[a-z0-9-]+\.)?sentry\.io$";
    TEAM = r"^team_[A-Za-z0-9]{8,60}$";
    DEPLOY = r"^dpl_[A-Za-z0-9]{10,60}$";
    SITE = r"^[a-z0-9.-]+$";
    PICTURE = r"(?i)\.(?:png|jpe?g|webp|gif)$";
    SOURCE = r"^[0-9a-fA-F-]{32,36}$";
}

fn get<'a>(r: &'a Json, k: &str) -> &'a Json {
    r.get(k).unwrap_or(&Json::Null)
}
fn list<'a>(r: &'a Json, k: &str) -> &'a [Json] {
    get(r, k).list().unwrap_or_default()
}
fn word(r: &Json, k: &str, n: u32) -> String {
    api::work_words(r.get_str(k).unwrap_or_default(), n)
}
fn fallback(a: String, b: &str) -> String {
    if a.is_empty() { b.into() } else { a }
}

pub(super) fn who(service: &str, me: &Json, extra: &Json) -> Option<WorkIdentity> {
    let mut out = WorkIdentity {
        id: word(me, "id", 300),
        name: String::new(),
        more: 0,
        who: word(me, "name", 60),
        who_id: word(me, "id", 300),
        places: String::new(),
    };
    let mut places = Map::default();
    let mut names = vec![];
    match service {
        "figma" => {
            out.who = word(me, "handle", 60);
            out.name = fallback(out.who.clone(), "Figma");
        }
        "sentry" => {
            let orgs = extra.list()?.iter().filter(|o| o.get_str("slug").is_some()).collect::<Vec<_>>();
            if out.id.is_empty() {
                out.id = orgs.first()?.get_text("slug")?;
            }
            for (i, org) in orgs.iter().enumerate() {
                let slug = org.get_str("slug")?;
                names.push(fallback(word(org, "name", 40), slug));
                if i < 60 {
                    let region = get(org, "links")
                        .get_str("regionUrl")
                        .and_then(|u| Address::read(u, false))
                        .map(|a| a.host)
                        .filter(|h| REGION.is_in(h))
                        .unwrap_or_else(|| "sentry.io".into());
                    places.set(&slug.to_lowercase(), region);
                }
            }
            if names.is_empty() {
                return None;
            }
        }
        "expo" => {
            out.who = word(me, "displayName", 60);
            for account in list(me, "accounts") {
                let name = word(account, "name", 60);
                if name.is_empty() {
                    continue;
                }
                places.set(&name.to_lowercase(), "");
                if name.to_lowercase() != out.who.to_lowercase() {
                    names.push(name);
                }
            }
            out.name = fallback(out.who.clone(), "Expo");
        }
        "linear" => {
            let place = word(extra, "urlKey", 300).to_lowercase();
            if out.id.is_empty() || place.is_empty() {
                return None;
            }
            out.id = format!("{}/{}", extra.get_str("id").unwrap_or("null"), out.id);
            out.name = fallback(word(extra, "name", 60), &place);
            places.set(&place, "");
        }
        "notion" => {
            let bot = get(me, "bot");
            let owner = get(get(bot, "owner"), "user");
            out.who_id = word(owner, "id", 300);
            let user = fallback(out.who_id.clone(), &out.id);
            if user.is_empty() {
                return None;
            }
            out.id = format!("{}/{user}", word(bot, "workspace_id", 300));
            let space = word(bot, "workspace_name", 60);
            if !space.is_empty() {
                let place = space.to_lowercase().chars().filter(char::is_ascii_alphanumeric).collect::<String>();
                places.set(&place, "");
            }
            out.name = fallback(space, &fallback(out.who.clone(), "Notion"));
            out.who = fallback(word(owner, "name", 60), if out.who_id.is_empty() { &out.who } else { "" });
        }
        "vercel" => {
            if get(me, "id").is_null() {
                out.who_id = word(me, "uid", 300);
            }
            out.id = out.who_id.clone();
            let name = word(me, "username", 60);
            if !name.is_empty() {
                places.set(&name.to_lowercase(), "");
            }
            out.who = fallback(out.who, &name);
            out.name = fallback(out.who.clone(), "Vercel");
            for team in extra.list()? {
                let Some(id) = team.get_str("id").filter(|id| TEAM.is_in(id)) else { continue };
                if out.id.is_empty() {
                    out.id = id.into();
                }
                let name = word(team, "name", 40);
                if !name.is_empty() {
                    names.push(name);
                }
                if let Some(slug) = team.get_str("slug") {
                    places.set(&slug.to_lowercase(), id);
                }
            }
        }
        _ => return None,
    }
    if out.id.is_empty() {
        return None;
    }
    if let Some(first) = names.first() {
        out.name = first.clone();
        out.more = names.len() as u32 - 1;
    }
    out.places = Json::from(places).to_string();
    Some(out)
}

pub(super) fn sentry_host(name: &str) -> &str {
    if REGION.is_in(name) { name } else { "sentry.io" }
}

fn version(row: &Json) -> String {
    let v = word(row, "appVersion", 30);
    let n = word(row, "appBuildVersion", 30);
    if v.is_empty() {
        n
    } else if n.is_empty() {
        v
    } else {
        format!("{v} ({n})")
    }
}

fn deployment_state(row: &Json) -> &str {
    match row.get("readyState") {
        None | Some(Json::Null) => row.get_str("status"),
        Some(state) => state.str(),
    }
    .unwrap_or_default()
}

fn build(kind: &str, row: &Json) -> WorkBuild {
    let vercel = kind == "vercel";
    // The two APIs reuse some words but do not share a status vocabulary.
    let state = if vercel { deployment_state(row) } else { row.get_str("status").unwrap_or_default() };
    let (name, tone) = match (kind, state) {
        ("vercel", "READY") => ("Ready", "good"),
        ("vercel", "BUILDING") => ("Building", "going"),
        ("vercel", "QUEUED" | "INITIALIZING") => ("Queued", "quiet"),
        ("vercel", "ERROR") => ("Failed", "bad"),
        ("vercel", "BLOCKED") => ("Blocked", "attention"),
        ("vercel", "CANCELED") => ("Canceled", "quiet"),
        ("vercel", _) => ("", ""),
        (_, "FINISHED") => ("Finished", "good"),
        ("submission", "IN_PROGRESS") => ("Sending", "going"),
        (_, "IN_PROGRESS") => ("Building", "going"),
        ("build", "NEW") | ("submission", "AWAITING_BUILD") | (_, "IN_QUEUE") => ("Queued", "quiet"),
        (_, "ERRORED") => ("Failed", "bad"),
        _ => ("Canceled", "quiet"),
    };
    let artifact = get(row, "artifacts").get_str("applicationArchiveUrl").unwrap_or_default();
    let install = kind == "build" && state == "FINISHED" && row.get_str("distribution") == Some("INTERNAL") && !api::work_url(artifact).is_empty();
    let redeploy = vercel && matches!(state, "ERROR" | "CANCELED") && row.get_str("id").is_some_and(|s| DEPLOY.is_in(s));
    let visit = vercel && state == "READY" && SITE.is_in(&word(row, "url", 300));
    WorkBuild {
        name: name.into(),
        tone: tone.into(),
        needs: tone == "bad",
        moving: tone == "going" || name == "Queued",
        waiting: name == "Queued",
        install,
        redeploy,
        visit,
    }
}

fn issue(row: &Json, who: &str) -> WorkIssue {
    let loud = matches!(row.get_str("level"), Some("error" | "fatal"));
    let (name, tone) = match row.get_str("status") {
        Some("resolved") => ("Resolved", "good"),
        Some("ignored" | "muted") => ("Archived", "quiet"),
        _ => match row.get_str("substatus") {
            Some("regressed") => ("Came back", "bad"),
            Some("escalating") => ("Getting worse", "bad"),
            status => (if status == Some("new") { "New" } else { "Unresolved" }, if loud { "bad" } else { "attention" }),
        },
    };
    let open = !matches!(name, "Resolved" | "Archived");
    let owner = get(row, "assignedTo");
    let assign = open && !who.is_empty() && owner.get_str("id") != Some(who);
    let mut bars = list(get(row, "stats"), "24h").iter().filter_map(|b| b.list()?.get(1)?.whole()).rev().take(24).collect::<Vec<_>>();
    bars.reverse();
    WorkIssue { name: name.into(), tone: tone.into(), open, assign, needs: open && loud && owner.members().is_empty(), bars }
}

fn linear_tone(kind: &str) -> &'static str {
    match kind {
        "started" => "going",
        "completed" => "good",
        "triage" | "paused" => "attention",
        _ => "quiet",
    }
}

fn choice(row: &Json, tone: &str, n: u32) -> WorkChoice {
    WorkChoice {
        id: row.get_text("id").unwrap_or_default(),
        name: word(row, "name", n),
        colour: row.get_text("color").unwrap_or_default(),
        tone: tone.into(),
    }
}

pub(super) fn options(column: &Json, field: &str) -> Vec<WorkChoice> {
    let Some(kind @ ("status" | "select")) = column.get_str("type") else { return vec![] };
    let inner = get(column, kind);
    let groups = list(inner, "groups");
    list(inner, "options")
        .iter()
        .take(40)
        .filter_map(|row| {
            let mut value = choice(row, "", 80);
            if value.name.is_empty() {
                return None;
            }
            value.tone = if super::cards::field(field, "priority") {
                super::cards::importance(&value.name).into()
            } else if let Some(i) = groups.iter().position(|g| list(g, "option_ids").contains(get(row, "id"))) {
                (if i == 0 {
                    "quiet"
                } else if i + 1 == groups.len() {
                    "good"
                } else {
                    "going"
                })
                .into()
            } else {
                super::notion::work_notion_colour(&value.colour)
            };
            Some(value)
        })
        .collect()
}

const RANKS: [(&str, &str); 5] = [("No priority", "quiet"), ("Urgent", "bad"), ("High", "attention"), ("Medium", "quiet"), ("Low", "quiet")];

fn git(meta: &Json, what: &str) -> String {
    ["github", "gitlab", "bitbucket", "git"].iter().map(|from| word(meta, &format!("{from}{what}"), 160)).find(|s| !s.is_empty()).unwrap_or_default()
}

calls! {
    now {
        pub fn work_deploy(body: &str, team: &str) -> WorkDeployment {
            let d = Json::read(body).unwrap_or_default();
            let status = build("vercel", &d);
            let live = d.get_str("target") == Some("production");
            let meta = get(&d, "meta");
            let branch = fallback(word(get(&d, "gitSource"), "ref", 60), &git(meta, "CommitRef"));
            let site = word(&d, "url", 300);
            let title = fallback(word(&d, "name", 80), &fallback(word(get(&d, "project"), "name", 80), &site));
            let error = if status.needs { word(&d, "errorMessage", 300) } else { String::new() };
            let words = fallback(error.clone(), &git(meta, "CommitMessage"));
            let action = status.redeploy.then(|| format!("redeploy/{}/{}/{}", d.get_str("id").unwrap_or_default(), if live { "production" } else { "" }, team));
            WorkDeployment {
                title, live, branch, finished: deployment_state(&d)=="READY", url: if status.visit { format!("https://{site}") } else { String::new() },
                user: word(get(&d, "creator"), "username", 60), words, error: api::work_words(&error, 90), action, status,
            }
        }
        pub fn work_redeploy(action: &str, title: &str) -> Option<WorkChange> {
            let parts = action.split('/').collect::<Vec<_>>();
            let ["redeploy", id, target, team] = parts.as_slice() else { return None };
            if !DEPLOY.is_in(id) || !matches!(*target, "" | "production") || !team.is_empty() && !TEAM.is_in(team) { return None; }
            let body = json!({"name": title, "deploymentId": *id}).and("target", (!target.is_empty()).then_some(*target));
            Some(WorkChange { body: body.to_string(), team: (!team.is_empty()).then(|| (*team).into()) })
        }
        pub fn work_issue_change(action: &str, who: &str) -> Option<String> {
            Some(match action {
                "resolve" => json!({"status": "resolved"}),
                "unresolve" => json!({"status": "unresolved"}),
                "assign" if !who.is_empty() => json!({"assignedTo": who}),
                _ => return None,
            }.to_string())
        }
        pub fn work_priorities() -> Vec<WorkChoice> {
            [4, 3, 2, 1, 0].into_iter().map(|id| {
                let (name, tone) = RANKS[id];
                WorkChoice { id: id.to_string(), name: name.into(), tone: tone.into(), colour: String::new() }
            }).collect()
        }
        pub fn work_linear_change(key: &str, id: &str, name: &str) -> Option<String> {
            Some(match key {
                "priority" => json!({"priority": RANKS.iter().position(|(label, _)| *label == name)? as i64}),
                "state" => json!({"stateId": id}), "assign" => json!({"assigneeId": id}),
                _ => return None,
            }.to_string())
        }
        pub fn work_expo_card(kind:&str, body:&str)->Option<WorkExpoCard> {
            let row=Json::read(body)?;
            if row.members().is_empty(){return None}
            let status=build(kind,&row);
            let submission=kind=="submission";
            let platform=work_platforms(vec![row.get_text("platform").unwrap_or_default()]).pop().unwrap_or_default();
            let version=version(if submission {get(&row,"submittedBuild")} else {&row});
            let error=word(get(&row,"error"),"message",300);
            let failed=row.get_str("status")==Some("ERRORED");
            let finished=row.get_str("status")==Some("FINISHED");
            let queue=get(&row,"queuePosition").whole().filter(|n|status.waiting && *n>0);
            let words=if failed || submission {error.clone()} else {fallback(word(&row,"message",300),&word(&row,"gitCommitMessage",300))};
            let note=if failed && !error.is_empty(){error.clone()}else{version.clone()};
            Some(WorkExpoCard {
                status, platform, version, app:word(get(&row,"app"),"name",60), actor:word(get(&row,"initiatingActor"),"displayName",60),
                profile:word(&row,"buildProfile",40), queue, finished, error:if failed{error}else{String::new()},words,note,
            })
        }
        pub fn work_issue_card(body:&str,who:&str,id:&str)->WorkIssueCard {
            let row=Json::read(body).unwrap_or_default();
            let to=get(&row,"assignedTo");
            let release=get(&row,"firstRelease");
            let field=if get(release,"shortVersion").is_null(){"version"}else{"shortVersion"};
            let count=get(&row,"count");
            let events=count.int().or_else(||crate::text::units::integer(count.str()?)).unwrap_or(0);
            WorkIssueCard {
                status:issue(&row,who),events,people:get(&row,"userCount").whole().unwrap_or(0),
                owner:(!to.members().is_empty()).then(||word(to,"name",60)),
                owner_id:match to.get("id"){None|Some(Json::Null)=>String::new(),Some(v)=>v.text().map_or_else(||v.to_string(),Into::into)},
                version:word(release,field,40),url:api::work_url(row.get_str("permalink").unwrap_or_default()),
                title:fallback(word(&row,"title",160),id),project:word(get(&row,"project"),"name",60),culprit:word(&row,"culprit",140),
            }
        }
        pub fn work_design(body:&str,frame:&str)->Option<WorkDesign>{
            let file=Json::read(body)?;
            if file.members().is_empty(){return None}
            Some(WorkDesign{
                picture:work_image(body,Some(&api::work_url(frame))),author:word(get(&file,"last_touched_by"),"handle",60),
                folder:word(&file,"folder_name",60),title:word(&file,"name",200),
            })
        }
        pub fn work_platforms(values: Vec<String>) -> Vec<String> {
            let mut names = values.into_iter().filter_map(|s| match s.to_ascii_lowercase().as_str() {
                "ios" => Some("iOS".into()), "android" => Some("Android".into()), _ => None,
            }).collect::<Vec<String>>();
            names.sort();
            names.dedup();
            names
        }
        pub fn work_scopes(places: &str, place: &str, host: &str) -> Vec<String> {
            let rows = Json::read(places).unwrap_or_default();
            if !place.is_empty() { return rows.get_text(place).into_iter().collect(); }
            let named = rows.members().iter().filter(|(k, _)| host.ends_with(&format!("-{k}.vercel.app"))).filter_map(|(_, v)| v.str());
            let mut seen = HashSet::new();
            named.chain([""]).chain(rows.members().iter().filter_map(|(_, v)| v.str())).filter(|s| seen.insert(*s)).take(5).map(str::to_owned).collect()
        }
        pub fn work_deployment(id: &str) -> bool { DEPLOY.is_in(id) }
        pub fn work_build(kind: &str, body: &str) -> WorkBuild { build(kind, &Json::read(body).unwrap_or_default()) }
        pub fn work_issue(body: &str, who: &str) -> WorkIssue { issue(&Json::read(body).unwrap_or_default(), who) }
        pub fn work_linear_tone(kind: &str) -> String { linear_tone(kind).into() }
        pub fn work_linear_states(body: &str) -> Vec<WorkChoice> {
            let mut states = Json::read(body).and_then(|r| r.list().map(<[Json]>::to_vec)).unwrap_or_default();
            let place = |s: &Json| {
                let kinds = ["triage", "backlog", "unstarted", "started", "completed", "canceled", "duplicate"];
                let n = kinds.iter().position(|&k| Some(k) == s.get_str("type")).map_or(-1.0, |i| i as f64);
                n * 100_000.0 + get(s, "position").real().unwrap_or(0.0)
            };
            states.sort_by(|a, b| place(a).total_cmp(&place(b)));
            states.iter().map(|s| choice(s, linear_tone(s.get_str("type").unwrap_or_default()), 60)).collect()
        }
        pub fn work_linear_needs(state: &str, owner: bool, priority: i64) -> bool {
            !matches!(state, "completed" | "canceled" | "duplicate") && !owner && matches!(priority, 1 | 2)
        }

        pub fn work_source(id: &str) -> bool { SOURCE.is_in(id) }
        pub fn work_image(body: &str, frame: Option<&str>) -> Option<WorkImage> {
            let f = Json::read(body)?;
            let figma = frame.is_some();
            let kind = f.get_str("type").unwrap_or_default();
            let (url, name) = if let Some(frame) = frame {
                let url = fallback(api::work_url(frame), &api::work_url(f.get_str("thumbnail_url").unwrap_or_default()));
                (url, String::new())
            } else {
                let name = word(&f, "name", 120);
                let url = api::work_url(get(&f, kind).get_str("url")?);
                (url, name)
            };
            let address = Address::read(&url, false)?;
            if !figma && !PICTURE.is_in(&name) && !address.path.last().is_some_and(|s| PICTURE.is_in(s)) { return None; }
            let amazon = address.host.ends_with(".amazonaws.com");
            let own = if figma { amazon || address.host.ends_with(".figma.com") } else {
                kind == "file" && (amazon || [".notion.so", ".notion.com", ".notionusercontent.com"].iter().any(|s| address.host.ends_with(s)))
            };
            Some(WorkImage { url, own, name })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_card_fields_match_the_recorded_reads() {
        let recording = Json::read(include_str!("../../vectors/work_device_v1.json")).unwrap();
        let cards: Vec<_> = recording.list().unwrap().iter().filter_map(Json::list).filter(|r| r.len() == 9).collect();
        assert_eq!(cards.len(), 5);
        for (i, state) in ["FINISHED", "ERRORED", "IN_QUEUE"].into_iter().enumerate() {
            let input = r#"{"status":"STATE","platform":"IOS","appVersion":"2","buildProfile":"preview","gitCommitMessage":"Small fix","error":{"message":"Oops"},"queuePosition":7,"app":{"name":"Harbor"},"initiatingActor":{"displayName":"Lee"}}"#;
            let card = work_expo_card("build", &input.replace("STATE", state)).unwrap();
            let row = cards[i];
            assert_eq!(Some(format!("{} build {}", card.platform, card.version).as_str()), row[1].str());
            assert_eq!(Some(card.app.as_str()), row[2].str());
            assert_eq!(Some(card.words.as_str()), row[4].str());
            assert_eq!(Some(card.actor.as_str()), row[5].str());
            assert_eq!(Some(card.status.needs), row[7].bool());
            assert_eq!(Some(card.status.moving), row[8].bool());
            assert_eq!(card.queue, (state == "IN_QUEUE").then_some(7));
        }
        let issue = work_issue_card(
            r#"{"title":"Oops","count":"22","userCount":2,"firstRelease":{"version":"v2"},"assignedTo":{"id":"2","name":"R"},"project":{"name":"Sample"},"status":"unresolved"}"#,
            "",
            "4509",
        );
        assert_eq!(Some(issue.title.as_str()), cards[3][1].str());
        assert_eq!(Some(issue.project.as_str()), cards[3][2].str());
        assert_eq!(issue.owner.as_deref(), cards[3][5].str());
        assert_eq!((issue.events, issue.people, issue.version.as_str()), (22, 2, "v2"));
        let design = work_design(r#"{"name":"Plan","folder_name":"Test","last_touched_by":{"handle":"Fran"}}"#, "").unwrap();
        assert_eq!(Some(design.title.as_str()), cards[4][1].str());
        assert_eq!(Some(design.folder.as_str()), cards[4][2].str());
        assert_eq!(Some(design.author.as_str()), cards[4][5].str());
        assert!(work_design("{}", "").is_none());
        assert!(work_expo_card("build", "null").is_none());
    }

    #[test]
    fn a_vercel_preview_prefers_its_team_and_production_stays_production() {
        let team = "team_abcdefgh";
        let places = json!({"first": "team_12345678", "demo": team});
        assert_eq!(work_scopes(&places.to_string(), "", "website-demo.vercel.app"), [team, "", "team_12345678"]);
        let row = json!({"readyState": "ERROR", "target": "production", "name": "Demo", "id": "dpl_123456789abc"});
        let deploy = work_deploy(&row.to_string(), team);
        assert!(deploy.status.needs && !deploy.status.moving);
        let change = work_redeploy(&deploy.action.unwrap(), &deploy.title).unwrap();
        assert_eq!(change.team.as_deref(), Some(team));
        assert_eq!(Json::read(&change.body).unwrap().get_str("target"), Some("production"));
    }

    #[test]
    fn deployment_and_build_states_follow_each_service() {
        let before = Json::read(include_str!("../../vectors/work_status_v1.json")).unwrap();
        for entry in before.get("states").unwrap().list().unwrap() {
            let r = entry.list().unwrap();
            let kind = r[0].str().unwrap();
            let status = r[1].str().unwrap();
            let (card, done) = if kind == "vercel" {
                let d = work_deploy(&json!({"readyState": status, "status": "READY"}).to_string(), "");
                (d.status, d.finished)
            } else {
                let d = work_expo_card(kind, &json!({"readyState": "READY", "status": status}).to_string()).unwrap();
                (d.status, d.finished)
            };
            assert_eq!(json!([kind, status, card.name, card.tone, card.moving, card.needs, done]), *entry);
        }
        assert!(work_deploy(r#"{"status":"READY","readyState":null}"#, "").finished);
    }

    #[test]
    fn issue_and_build_buttons_follow_the_service_answer() {
        let sentry = work_issue(r#"{"level":"error","substatus":"new"}"#, "me");
        assert!(sentry.assign && sentry.needs);
        let resolved = work_issue(r#"{"level":"error","status":"resolved"}"#, "me");
        assert!(!resolved.open && !resolved.assign && !resolved.needs);
        let internal = r#"{"status":"FINISHED","distribution":"INTERNAL","artifacts":{"applicationArchiveUrl":"https://example.test/app"}}"#;
        assert!(work_build("build", internal).install);
        assert!(!work_build("submission", internal).install);
        assert!(work_build("submission", r#"{"status":"AWAITING_BUILD"}"#).moving);
        assert!(!work_linear_needs("completed", false, 1));
        assert!(work_linear_needs("started", false, 2));
    }

    #[test]
    fn a_notion_status_group_comes_before_its_own_colour() {
        let column =
            Json::read(r#"{"type":"status","status":{"groups":[{},{"option_ids":["a"]},{}],"options":[{"name":"Doing","id":"a","color":"pink"}]}}"#)
                .unwrap();
        assert_eq!(options(&column, "Status")[0].tone, "going");
    }
}
