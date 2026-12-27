//! Choosing a reader and a place for a link before anyone is asked for it.
#![expect(clippy::too_many_arguments, reason = "work_translation accepts borrowed source text and the named state of the card controls")]
use crate::{calls, names, text::units, wire};
use std::collections::BTreeSet;

names! {
    pub enum WorkWatchAction { Ignore, Read, Idle, Item, Error }
}
wire! {
    pub struct WorkWatchReply { pub action: WorkWatchAction, pub refresh: Option<u32> }
    pub struct WorkSettingsAccount { pub service: String, pub name: String, pub expired: bool }
    pub struct WorkSettingsRow {
        pub service: String, pub off: bool, pub public_only: bool, pub expired: bool, pub names: Vec<String>,
    }
    pub struct WorkInsertion {pub start:u32,pub end:u32}
    pub struct WorkEntrySource {pub service:String,pub still:bool,pub copy:bool,pub supplied:bool}
    pub struct WorkEmbedPlan {pub observe:bool,pub check_loaded:bool,pub readers:Vec<u32>}
    pub struct WorkCardCandidate { pub url:String, pub service:String, pub key:String, pub supplied:bool, pub embed:bool }
    pub struct WorkCardOrder { pub work:Vec<u32>, pub plain:Vec<u32>, pub place:u32 }
    pub struct WorkOfferRow {
        pub service:String, pub host:String, pub unsure:bool, pub still:bool, pub copy:bool,
        pub supplied:bool, pub reads:bool, pub open:bool, pub skipped:bool, pub plain:bool,
    }
    pub struct WorkCardRow { pub index:u32,pub kind:String }
    pub struct WorkRunInput {pub day:i64,pub post:bool,pub boundary:bool}
    pub struct WorkPostRun {pub oldest:u32,pub newest:u32}
    pub struct WorkPagePrefs {pub look:String,pub skipped:String,pub skips:bool}
    pub struct WorkWatchPlan {pub next:String,pub waiting:bool,pub clear:bool}
    pub struct WorkTranslation {pub can_flip:bool, pub swapped:bool, pub bubble:String, pub heading:Option<String>,pub word:String}
}

fn reader(service: &str, web: bool, github: bool) -> &'static str {
    match service {
        "github" if github => "github",
        "github" | "" => "none",
        _ if web => "none",
        _ => "mine",
    }
}

fn public(service: &str, host: &str, unsure: bool) -> bool {
    unsure || service == "figma" || service == "notion" && host.ends_with(".notion.site")
}

fn blend(url: &str) -> bool {
    ["uplinkmessenger.com/join/#b.", "satellite.im/join/#b.", "gogho.st/join/#b."].iter().any(|s| url.contains(s))
}

const SERVICES: [&str; 7] = ["notion", "sentry", "vercel", "expo", "linear", "figma", "github"];

calls! {
    now {
        /// Account order follows the reader list. GitHub's plugin has a separate
        /// source and works with public repositories before a sign-in.
        pub fn work_settings_rows(accounts: Vec<WorkSettingsAccount>, github: bool, logins: Vec<String>) -> Vec<WorkSettingsRow> {
            SERVICES.into_iter().map(|service| {
                let mine = accounts.iter().filter(|a| a.service == service);
                let expired = mine.clone().any(|a| a.expired);
                let off = service == "github" && !github;
                let names = match service {
                    "github" if off => vec![],
                    "github" => logins.iter().map(|login| format!("@{login}")).collect(),
                    _ => mine.map(|a| a.name.clone()).collect(),
                };
                let public_only = service == "github" && !off && names.is_empty();
                WorkSettingsRow { service: service.into(), off, public_only, expired, names }
            }).collect()
        }

        /// The two saved preferences. Unknown apps and duplicate names go away on the next change.
        pub fn work_page_preferences(look:&str, skipped:&str, service:&str, skip:Option<bool>)->WorkPagePrefs {
            let mut names:BTreeSet<_>=skipped.split(',').filter(|s|SERVICES.contains(s)).collect();
            if SERVICES.contains(&service) {
                match skip {
                    Some(true)=>{names.insert(service);}
                    Some(false)=>{names.remove(service);}
                    None=>{}
                }
            }
            WorkPagePrefs {look:if look=="card" {"card"} else {"ledger"}.into(),skips:names.contains(service),skipped:names.into_iter().collect::<Vec<_>>().join(",")}
        }
        /// A pasted GitHub link deserves a suggestion, typing one character at a time does not.
        pub fn work_github_insertion(focus:bool,collapsed:bool,start:i64,end:i64,length:i64)->Option<WorkInsertion>{
            let start=start.max(0);
            (focus&&collapsed&&end<=length&&end.saturating_sub(start)>=14).then_some(WorkInsertion{start:start as u32,end:end as u32})
        }
        pub fn work_github_offer(dismissed:bool,decided:bool)->bool{!dismissed&&!decided}
        /// Cheap rejection before unpacking every URL in an ordinary message.
        pub fn work_may_link(text:&str)->bool {
            text.contains('.') && (text.contains("://") || {
                let s=text.to_ascii_lowercase();
                s.contains("www.") || s.contains("github.com/")
            })
        }
        /// One renderer per distinct destination. All work links occupy one place, even when mixed with ordinary cards.
        pub fn work_card_order(links:Vec<WorkCardCandidate>,web:bool,github:bool,others:Option<bool>)->WorkCardOrder {
            let mut seen=BTreeSet::new();
            let mut out=WorkCardOrder{work:vec![],plain:vec![],place:0};
            for (i,l) in links.into_iter().enumerate() {
                if blend(&l.url){continue}
                if !l.service.is_empty() && (l.supplied || reader(&l.service,web,github)!="none"){
                    if out.work.len()==12 || !seen.insert(l.key){continue}
                    if out.work.is_empty(){out.place=out.plain.len() as u32;}
                    out.work.push(i as u32);
                } else if out.plain.len()<2 && seen.insert(l.url) && others.is_some_and(|all|all||l.embed){
                    out.plain.push(i as u32);
                }
            }
            out
        }
        /// Copies supplied by an inbox have no link-preview cap. Preserve all plain cards in order.
        pub fn work_inbox_order(keys:Vec<Option<&str>>)->WorkCardOrder{
            let mut seen=BTreeSet::new();
            let mut out=WorkCardOrder{work:vec![],plain:vec![],place:0};
            for (i,key) in keys.into_iter().enumerate(){
                if let Some(k)=key{
                    if !seen.insert(k){continue}
                    if out.work.is_empty(){out.place=out.plain.len() as u32;}
                    out.work.push(i as u32);
                }else{
                    out.plain.push(i as u32);
                }
            }
            out
        }
        pub fn work_embed_plan(web:bool,entries:Vec<WorkEntrySource>)->WorkEmbedPlan{
            let observe=!web&&entries.iter().any(|e|e.service!="github"&&!e.still);
            let readers:Vec<_>=entries.iter().enumerate().filter_map(|(i,e)|(!e.still&&!e.copy&&!e.supplied).then_some(i as u32)).collect();
            WorkEmbedPlan{observe,check_loaded:!web&&!readers.is_empty(),readers}
        }
        /// A supplied account or a bot's copy needs no offer. The host may have no widget for a plain result.
        pub fn work_card_rows(entries:Vec<WorkOfferRow>,offer:bool,web:bool,loaded:bool)->Vec<WorkCardRow> {
            let mut shown=vec![];
            let mut rest=vec![];
            let mut offered=BTreeSet::new();
            for (i,e) in entries.into_iter().enumerate() {
                let row=|kind:&str|WorkCardRow{index:i as u32,kind:kind.into()};
                if e.still||e.copy||e.supplied||e.reads&&!e.open{
                    shown.push(row("work"));
                }else if offer&&!web&&e.service!="github"&&!public(&e.service,&e.host,e.unsure)&&!e.skipped{
                    if loaded&&offered.insert(e.service){rest.push(row("offer"));}
                }else if (web||loaded)&&e.plain{rest.push(row("plain"));}
            }
            shown.extend(rest.into_iter().take(2));
            shown
        }
        /// Fall back to a plain preview only when the link can be public and no supplied reader owns it.
        pub fn work_card_fallback(service:&str,host:&str,unsure:bool,supplied:bool,item:bool,trouble:&str)->bool {
            !item&&!supplied&&public(service,host,unsure)&&matches!(trouble,"hidden"|"signedOut")
        }
        /// Whose accounts to use, and whether a connected one is needed.
        pub fn work_page_source(service:&str,web:bool,github:bool)->String {
            reader(service,web,github).into()
        }
        /// A cancelled request must never start another read under the circle's account.
        pub fn work_circle_source(mine:bool, trouble:Option<&str>)->String {
            match trouble {Some("cancelled")=>"stop",None if mine=>"mine",_=>"circle"}.into()
        }
        /// Start a read without showing data belonging to the previous account.
        pub fn work_watch_plan(source:bool,ready:bool,reads:bool,kept:bool,error:bool)->WorkWatchPlan {
            let clear=!source||ready&&!reads;
            WorkWatchPlan{next:if clear{"stop"}else if ready{"read"}else{"prepare"}.into(),waiting:!clear&&!kept&&!error,clear:clear||kept}
        }
        /// An older account's completion must not replace the current item or
        /// start a refresh. Preparing an empty vault can still finish a wait.
        pub fn work_watch_finish(request: i64, current: i64, prepared: Option<bool>, trouble: Option<&str>, moving: bool) -> WorkWatchReply {
            use WorkWatchAction::*;
            let action = match (prepared, trouble) {
                _ if request != current => Ignore,
                (Some(true), _) => Read,
                (Some(false), _) => Idle,
                (_, Some("cancelled")) => Ignore,
                (_, Some(_)) => Error,
                _ => Item,
            };
            let refresh = crate::panels::work_panel_refresh(action == Item && moving);
            WorkWatchReply { action, refresh }
        }
        /// Oldest first, by inclusive index in the newest-first input. Only runs of at least two are grouped.
        pub fn work_post_runs(rows:Vec<WorkRunInput>)->Vec<WorkPostRun> {
            let mut runs=vec![];
            let mut oldest=None;
            let mut day=0;
            for (i,r) in rows.iter().enumerate().rev(){
                if (!r.post || r.boundary || r.day != day)
                    && let Some(start) = oldest.take().filter(|&s| s > i + 1)
                {
                    runs.push(WorkPostRun { oldest: start as u32, newest: (i + 1) as u32 });
                }
                if r.post {oldest.get_or_insert(i);day=r.day;}
            }
            if let Some(start)=oldest.filter(|&s|s>0){runs.push(WorkPostRun{oldest:start as u32,newest:0});}
            runs
        }
        /// The words preceding a bot's post, without the separator added by the bot.
        pub fn work_post_said(text:&str)->String{
            units::trim(text.trim_end_matches(|c:char|c=='·'||c=='|'||crate::text::is_gap(c))).into()
        }
        /// Visible wording and the action for swapping it back.
        pub fn work_translation(text:String,original:Option<String>,busy:bool,flipped:bool,note:Option<String>,flip_note:Option<String>,show_shown:String,show_original:String)->WorkTranslation {
            let can_flip=original.is_some()&&!busy;
            let swapped=flipped&&can_flip;
            WorkTranslation{can_flip,swapped,bubble:if swapped{original.unwrap_or(text)}else{text},heading:if swapped{flip_note.or(note)}else{note},word:if swapped{show_shown}else{show_original}}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reader_rows_and_late_replies_match_the_work_page() {
        let before: serde_json::Value = serde_json::from_str(include_str!("../../vectors/rooms_work_v1.json")).unwrap();
        for row in before["settings"].as_array().unwrap() {
            let accounts = [("sentry", "Team B", false), ("notion", "Design", false), ("sentry", "Team A", true)]
                .map(|(service, name, expired)| WorkSettingsAccount { service: service.into(), name: name.into(), expired })
                .to_vec();
            let logins = row[1].as_array().unwrap().iter().map(|s| s.as_str().unwrap().to_owned()).collect();
            let settings = work_settings_rows(accounts, row[0].as_bool().unwrap(), logins);
            let actual: Vec<_> = settings.into_iter().map(|s| serde_json::json!([s.service, s.off, s.public_only, s.expired, s.names])).collect();
            assert_eq!(row[2], serde_json::json!(actual));
        }
        for row in before["read"].as_array().unwrap() {
            let result = row[1].as_str().unwrap();
            let prepared = match result {
                "ready" => Some(true),
                "unready" => Some(false),
                _ => None,
            };
            let trouble = matches!(result, "cancelled" | "error").then_some(result);
            let current = if row[0].as_bool().unwrap() { 1 } else { 2 };
            let reply = work_watch_finish(1, current, prepared, trouble, result == "moving");
            assert_eq!(row[2], format!("{:?}", reply.action).to_lowercase());
            assert_eq!(row[3], reply.refresh.is_some());
        }
    }

    #[test]
    fn account_changes_and_cancellation() {
        assert_eq!(work_page_source("github", true, true), "github");
        assert_eq!(work_page_source("github", false, false), "none");
        assert_eq!(work_page_source("linear", true, true), "none");
        assert_eq!(work_circle_source(true, Some("cancelled")), "stop");
        assert_eq!(work_circle_source(true, Some("hidden")), "circle");
        assert!(!work_card_fallback("notion", "notion.site", false, false, false, "hidden"));
        assert!(work_card_fallback("notion", "x.notion.site", false, false, false, "hidden"));
        assert!(!work_card_fallback("notion", "x.notion.site", false, true, false, "hidden"));
        assert_eq!(work_watch_plan(true, true, false, true, false).next, "stop");
        assert_eq!(work_page_preferences("xx", "linear,linear,old", "expo", Some(true)).skipped, "expo,linear");
    }
    #[test]
    fn card_limits_and_order() {
        let row = |s: &str, k: &str| WorkCardCandidate { service: s.into(), key: k.into(), url: k.into(), supplied: false, embed: true };
        let mut links = vec![row("", "a"), row("github", "b"), row("github", "b"), row("", "c"), row("", "d")];
        links.extend((0..15).map(|i| row("notion", &format!("page{i}"))));
        let order = work_card_order(links, false, true, Some(false));
        assert_eq!(order.plain, [0, 3]);
        assert_eq!(order.place, 1);
        assert_eq!(order.work.len(), 12);
        assert_eq!(order.work[1], 5);
        assert_eq!(work_post_said(" Hello · |  "), "Hello");
    }
}
#[test]
fn bot_runs_from_the_ledger() {
    let known = crate::json::Json::read(include_str!("../../vectors/work_runs_v1.json")).unwrap();
    for (i, answer) in known.list().unwrap().iter().enumerate() {
        let rows = (0..6).map(|j| WorkRunInput { day: if j >= i % 7 { 1 } else { 2 }, post: i & (1 << j) != 0, boundary: j == i / 8 % 8 }).collect();
        let runs = work_post_runs(rows).into_iter().map(|r| crate::json!([r.oldest as i64, r.newest as i64])).collect::<Vec<_>>();
        assert_eq!(answer.list().unwrap(), runs.as_slice(), "case {i}");
    }
}

#[cfg(test)]
mod host_tests {
    use super::*;
    use crate::{json, json::Json};
    #[test]
    fn account_access_and_inbox_card_order() {
        let cases = Json::read(include_str!("../../vectors/work_inbox_hosts_v1.json")).unwrap();
        let indices = |v: Vec<u32>| v.into_iter().map(i64::from).collect::<Vec<_>>();
        for case in cases.list().unwrap() {
            let row = case.list().unwrap();
            let got = match row[0].str().unwrap() {
                "work" => {
                    let bit = |b: i64| row[1].int().unwrap() & b != 0;
                    let entry = |github, still, copy, supplied| WorkEntrySource {
                        service: if bit(github) { "github" } else { "notion" }.into(),
                        still: bit(still),
                        copy: bit(copy),
                        supplied: bit(supplied),
                    };
                    let p = work_embed_plan(bit(1), vec![entry(2, 4, 8, 16), entry(32, 64, 128, 8)]);
                    json!([p.observe, p.check_loaded, indices(p.readers)])
                }
                "cards" => {
                    let p = work_inbox_order(row[1].list().unwrap().iter().map(|v| v.str()).collect());
                    json!([indices(p.work), indices(p.plain), i64::from(p.place)])
                }
                _ => panic!("unrecorded {case}"),
            };
            assert_eq!(&got, &row[2], "{case}");
        }
    }
}
