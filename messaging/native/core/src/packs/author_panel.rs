//! The form's running checks, submission groups, and moderator actions.
//! The app owns the pending HTTP futures and the text fields.
use super::{
    author::author_version,
    browse::{ShelfConsent, plugin_consent},
    device::{PluginDisclosure, plugin_disclosed},
    names::version,
    words::is_plain,
};
use crate::{calls, text::units, wire};
use std::collections::{HashMap, HashSet};

wire! {
    pub struct AuthorProbeInput<'a> {
        pub loaded: bool,
        pub identity: bool,
        pub other: bool,
        pub value: &'a str,
        pub previous: Option<&'a str>,
        pub hash: &'a str,
        pub checked_hash: Option<&'a str>,
        pub refusal: Option<&'a str>,
        pub incomplete: bool,
        pub clean: bool,
        pub force: bool,
    }
    pub struct ReviewLogin {
        pub direction:String,
        pub user:String,
    }
    pub struct ReviewQueueView {
        pub empty:bool,
        pub reports:bool,
        pub people:bool,
        pub decided:bool,
    }
    pub struct ReviewHistoryView {
        pub current:Option<u32>,
        pub note:Option<u32>,
        pub differences:Vec<String>,
    }
    pub struct AuthorTab {
        pub key:String,
        pub kind:String,
        pub leaves:bool,
    }
    pub struct AuthorSections {
        pub first:Option<u32>,
        pub extra:bool,
        pub tabs:u32,
        pub kinds:u32,
    }
    pub struct AuthorTally {
        pub updated: u32,
        pub first_failure: Option<u32>,
        pub more: u32,
    }
    pub struct AuthorUpdates {
        pub quiet:Vec<u32>,
        pub offer:bool,
    }
    pub struct AuthorProbe {
        pub version: String,
        pub clear_refusal: bool,
        pub clear_offline: bool,
    }
    pub struct AuthorAnswer {
        pub incomplete: bool,
        pub refused: bool,
        pub checked: bool,
        pub offline: bool,
    }
    pub struct AuthorGroup {
        pub id: String,
        pub plugin: Option<u32>,
        pub submissions: Vec<u32>,
    }
    pub struct AuthorCounts {
        pub waiting: u32,
        pub changes: u32,
    }
    pub struct AuthorPictures {
        pub submission: u32,
        pub shot: u32,
    }
    pub struct AddedPlugin {
        pub setting: bool,
        pub circle: bool,
        pub enabled: bool,
    }
    pub struct AddedSummary {
        pub added: u32,
        pub stuck: u32,
    }
    pub struct PluginIssues {
        pub problems: u32,
        pub warnings: u32,
    }
}

fn groups(ids: Vec<String>, statuses: Vec<&str>, plugins: Vec<&str>) -> Vec<AuthorGroup> {
    let mut places = HashMap::new();
    let mut out = Vec::new();
    for id in ids.iter().zip(statuses).filter(|(_, s)| *s == "changes_requested").map(|(id, _)| id).chain(&ids) {
        places.entry(id).or_insert_with(|| {
            let at = out.len();
            out.push(AuthorGroup { id: id.clone(), plugin: plugins.iter().position(|p| *p == id.as_str()).map(|i| i as u32), submissions: vec![] });
            at
        });
    }
    for (i, id) in ids.iter().enumerate() {
        out[places[id]].submissions.push(i as u32);
    }
    out
}

calls! {
    now {
        pub fn author_probe(input: AuthorProbeInput) -> Option<AuthorProbe> {
            let AuthorProbeInput { loaded, identity, other, value, previous, hash, checked_hash, refusal, incomplete, clean, force } = input;
            if !loaded || !identity || other { return None; }
            let value = units::trim(value);
            version(value)?;
            let changed = refusal == Some("duplicate") && checked_hash != Some(hash);
            let repeat = incomplete && clean || changed || force;
            if previous == Some(value) && !repeat { return None; }
            Some(AuthorProbe { version: value.to_owned(), clear_refusal: changed || force, clear_offline: force })
        }
        /// An unjudged form is checked again once it is clean. A service outage
        /// cannot prevent a full submission. Daily quota refusals still stand.
        pub fn author_answer(code: Option<&str>, status: i64) -> AuthorAnswer {
            let incomplete = matches!(code,Some("invalid_package"|"not_canonical"|"bad_shot"));
            let offline = code.is_some_and(|c| matches!(c,"unreachable"|"busy"|"broken") || status>=500);
            let checked = !incomplete && !offline;
            AuthorAnswer { incomplete, refused: checked && code.is_some_and(|c| c!="no_identity"), checked, offline }
        }
        pub fn author_ready(ready:bool, sending:bool, sent:bool, refused:bool, valid:bool, other:bool, identity:bool) -> bool {
            ready && !sending && !sent && !refused && valid && !other && identity
        }
        pub fn author_bump(loaded:bool, current:Option<&str>, changed:Vec<&str>, value:&str) -> Option<String> {
            let current = current?;
            if !loaded || changed.contains(&"version") { return None; }
            let plan = author_version(units::trim(value), Some(current),false);
            plan.bump.then_some(plan.suggested)
        }
        pub fn author_label(labels:Vec<String>, key:&str) -> Option<Vec<String>> {
            let mut labels = labels;
            if let Some(i) = labels.iter().position(|l| l==key) {
                labels.remove(i);
            } else if labels.len()>=4 {
                return None;
            } else {
                labels.push(key.into());
            }
            Some(labels)
        }
        pub fn author_shot(busy:bool, hashes:Vec<&str>, incoming:Option<&str>) -> bool {
            !busy && hashes.len()<4 && incoming.is_none_or(|s| !hashes.contains(&s))
        }
        pub fn author_pictures(hash:&str, earlier:Vec<Vec<&str>>) -> Vec<AuthorPictures> {
            earlier.into_iter().enumerate().filter_map(|(i,shots)| Some(AuthorPictures{
                submission:i as u32, shot:shots.iter().position(|s| *s==hash)? as u32
            })).collect()
        }
        pub fn author_groups(ids:Vec<String>, statuses:Vec<&str>, plugins:Vec<&str>) -> Vec<AuthorGroup> {
            groups(ids,statuses,plugins)
        }
        pub fn author_counts(statuses:Vec<&str>) -> AuthorCounts {
            AuthorCounts {
                waiting: statuses.iter().filter(|s| matches!(**s, "submitted"|"in_review")).count() as u32,
                changes: statuses.iter().filter(|s| **s=="changes_requested").count() as u32,
            }
        }
        pub fn author_unlisted(id:Option<&str>, entries:Vec<AuthorListing>) -> bool {
            entries.iter().any(|p|Some(p.id.as_str())==id && p.listing=="unlisted" && p.by.as_deref()==Some("owner"))
        }
        pub fn plugin_added(plugins:Vec<AddedPlugin>, running:Vec<bool>, iphone:bool) -> AddedSummary {
            AddedSummary {
                added: plugins.iter().filter(|p| !p.setting && !p.circle && p.enabled).count() as u32,
                stuck: if iphone { 0 } else { running.iter().filter(|on| !**on).count() as u32 },
            }
        }
        pub fn plugin_issues(errors:Vec<bool>, extra:u32) -> PluginIssues {
            let problems = errors.iter().filter(|e| **e).count() as u32;
            PluginIssues { problems: problems.saturating_add(extra), warnings: errors.len() as u32 - problems }
        }
        pub fn plugin_dev_status(pack:bool, draft:bool, present:bool, problem:Option<&str>, consent:bool, running:bool) -> Option<String> {
            if !pack && !draft && !present { return None; }
            Some(if problem==Some("paused") { "paused" } else if consent { "consent" } else if present && running { "running" } else { "off" }.into())
        }
        pub fn review_previous(chosen:bool, previous:bool, hash:Option<&str>) -> Option<String> {
            hash.filter(|_|chosen && previous).map(str::to_owned)
        }
        pub fn author_text(raw:&str)->String {units::trim(raw).into()}
        pub fn author_paste(raw:Option<&str>)->Option<Vec<u8>>{
            raw.map(units::trim).filter(|text|!text.is_empty()).map(|s|s.as_bytes().to_vec())
        }
        pub fn author_failure(code:Option<&str>,issues:u32,original:Vec<bool>)->String{
            if code!=Some("invalid")||issues==0{"problem"}else if original.contains(&false){"row"}else{"issues"}.into()
        }
        pub fn author_sections(rows:Vec<AuthorTab>,chosen:Option<&str>)->AuthorSections{
            let tabs=rows.iter().filter(|t|t.kind=="tab").count() as u32;
            AuthorSections{
                first: rows.iter().position(|t|t.kind=="tab").map(|i|i as u32),
                extra:rows.iter().any(|t|Some(t.key.as_str())==chosen&&t.kind=="tab"&&!t.leaves),
                tabs,kinds:rows.len() as u32-tabs,
            }
        }
        /// Compare the same wording saved with a developer installation.
        pub fn author_consent(reaches:Vec<PluginDisclosure>,adds:Vec<String>,previous:Vec<String>)->ShelfConsent{
            plugin_consent(plugin_disclosed(reaches,vec![]),adds,previous)
        }
        /// Report the first failure in attempted order even when later updates succeeded.
        pub fn author_tally(success:Vec<bool>)->AuthorTally{
            let mut failed = success.iter().enumerate().filter_map(|(i,&ok)| (!ok).then_some(i as u32));
            let first_failure = failed.next();
            let more = failed.count() as u32;
            let updated = success.len() as u32 - more - u32::from(first_failure.is_some());
            AuthorTally { updated, first_failure, more }
        }
        pub fn author_updates(query:&str,ask:Vec<bool>)->AuthorUpdates{
            let quiet:Vec<_>=ask.iter().enumerate().filter_map(|(i,&a)|(!a).then_some(i as u32)).collect();
            let offer=units::trim(query).is_empty()&&ask.len()>1&&!quiet.is_empty();
            AuthorUpdates{quiet,offer}
        }
        pub fn author_disabled(running:Vec<bool>)->u32{ running.into_iter().filter(|on|!*on).count() as u32 }
        /// Passwords stay in the host credential field.
        pub fn review_login(user:&str)->ReviewLogin{ReviewLogin{direction:"admin-login".into(),user:author_text(user)}}
        pub fn review_login_error(ok:bool,reason:Option<&str>)->Option<String>{
            (!ok).then(||reason.unwrap_or("That isn't right.").into())
        }
        pub fn review_clear(code:Option<&str>)->bool{ matches!(code,Some("review_denied"|"team_unavailable")) }
        pub fn review_queue_view(team:bool,view:&str,groups:Vec<bool>,recent:bool,trusted:bool)->ReviewQueueView{
            let open=groups.contains(&true);
            ReviewQueueView{
                empty:team&&view!="reports"&&!(if view=="open"{open}else{recent}),
                reports:!team||view=="reports",people:!team||trusted,decided:(!team||view=="recent")&&recent,
            }
        }
        pub fn review_history_view(listed:Vec<bool>,notes:Vec<&str>,previous:Option<Vec<String>>,current:Vec<String>)->ReviewHistoryView{
            let mut differences=vec![];
            if let Some(before)=previous{
                let old:HashSet<_>=before.iter().collect();
                let now:HashSet<_>=current.iter().collect();
                differences.extend(current.iter().filter(|v|!old.contains(*v)).map(|s|format!("+ {s}")));
                let mut seen=HashSet::new();
                differences.extend(before.iter().filter(|v|!now.contains(*v)&&seen.insert(*v)).map(|s|format!("- {s}")));
            }
            ReviewHistoryView{current:listed.iter().position(|b|*b).map(|i|i as u32),note:notes.iter().position(|s|*s=="developer").map(|i|i as u32),differences}
        }
        pub fn review_retry(code:Option<&str>) -> bool { code==Some("not_admin") }
        pub fn review_admin(wallet: Option<&str>, admins:Vec<&str>) -> bool {
            wallet.is_some_and(|w| admins.contains(&w))
        }
        /// Even a retired pin is good for a withdrawal. Only the exact copy
        /// seen by the reviewer is eligible, also after asking for consent.
        pub fn review_withdraw(
            listed: Option<&str>, plugin: Option<&str>, identity: Option<&str>, delegated: bool,
            keys:Vec<&str>, hash:Option<&str>, package:Option<&str>
        ) -> Option<String> {
            let refusal = if listed.is_none() { "unread" }
            else if identity.is_none() { "identity" }
            else if !delegated && !identity.is_some_and(|k| keys.contains(&k)) { "trust" }
            else if hash!=listed || package!=plugin { "listing" }
            else { return None };
            Some(refusal.into())
        }
        pub fn review_same(listed:&str, plugin:&str, hash:Option<&str>, current:Option<&str>) -> bool {
            Some(listed)==hash && Some(plugin)==current
        }
        pub fn review_reason(words:&str) -> bool {
            !words.is_empty() && units::length(words)<=200 && is_plain(words,false)
        }
    }
}

wire! {
    pub struct AuthorListing {
        pub id: String,
        pub listing: String,
        pub by: Option<String>,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{json, json::Json};

    #[test]
    fn recorded_disclosures_and_update_results() {
        let cases: serde_json::Value = serde_json::from_str(include_str!("../../vectors/market_review_v9.json")).unwrap();
        for r in cases["bulk"].as_array().unwrap() {
            let tally = author_tally(serde_json::from_value(r[0].clone()).unwrap());
            assert_eq!(serde_json::json!(tally.updated), r[1]);
            assert_eq!(serde_json::json!(tally.first_failure), r[2]);
            assert_eq!(serde_json::json!(tally.more), r[3]);
        }
        for r in cases["consent"].as_array().unwrap() {
            let reaches = vec![
                PluginDisclosure { label: "Read".into(), hint: r[0].as_str().map(String::from) },
                PluginDisclosure { label: "All".into(), hint: None },
            ];
            let result = author_consent(reaches, vec!["Setting".into(), "Other".into()], serde_json::from_value(r[1].clone()).unwrap());
            assert_eq!(serde_json::json!(result.reaches), r[2]);
            assert_eq!(serde_json::json!(result.adds), r[3]);
        }
    }

    #[test]
    fn released_author_panel() {
        assert_eq!(review_previous(true, false, Some("old")), None);
        assert_eq!(review_previous(true, true, Some("old")).as_deref(), Some("old"));
        assert!(!review_same("old", "app", Some("new"), Some("app")));
        assert!(!review_same("old", "app", Some("old"), Some("other")));
        assert!(!review_reason(""));
        assert!(!author_shot(false, vec!["a", "b", "c", "d"], None));
        assert!(!author_shot(false, vec!["a"], Some("a")));
        assert!(!author_ready(true, false, false, false, true, false, false));
        let cases = Json::read(include_str!("../../vectors/author_panel_v1.json")).unwrap();
        for case in cases.list().unwrap() {
            let row = case.list().unwrap();
            let strings = |i: usize| row[i].list().unwrap().iter().map(|s| s.str().unwrap()).collect::<Vec<_>>();
            let got = match row[0].str().unwrap() {
                "result" => {
                    let p = author_answer(row[1].str(), row[2].int().unwrap());
                    json!([p.incomplete, p.refused, p.checked, p.offline])
                }
                "preflight" => {
                    let bit = |n: i64| row[2].int().unwrap() & n != 0;
                    let p = author_probe(AuthorProbeInput {
                        loaded: true,
                        identity: true,
                        other: false,
                        value: row[1].str().unwrap(),
                        previous: Some("1.0.0"),
                        hash: "new",
                        checked_hash: Some(if bit(4) { "old" } else { "new" }),
                        refusal: bit(2).then_some("duplicate"),
                        incomplete: bit(8),
                        clean: bit(16),
                        force: bit(1),
                    });
                    Json::from(p.map(|p| json!([p.version, p.clear_refusal, p.clear_offline])))
                }
                "label" => Json::from(author_label(strings(1).into_iter().map(String::from).collect(), row[2].str().unwrap())),
                "order" => {
                    let order = author_groups(strings(1).into_iter().map(String::from).collect(), strings(2), strings(3));
                    Json::List(
                        order
                            .into_iter()
                            .map(|g| json!([g.id, g.plugin.map(i64::from), g.submissions.into_iter().map(i64::from).collect::<Vec<_>>()]))
                            .collect(),
                    )
                }
                "withdraw" => {
                    let bit = |n: i64| row[1].int().unwrap() & n != 0;
                    Json::from(review_withdraw(
                        bit(1).then_some("known"),
                        Some("app"),
                        bit(2).then_some("me"),
                        bit(4),
                        if bit(8) { vec!["me"] } else { vec![] },
                        bit(16).then_some("known"),
                        Some("app"),
                    ))
                }
                _ => panic!("unrecorded {case}"),
            };
            assert_eq!(&got, row.last().unwrap(), "{case}");
        }
    }
}
