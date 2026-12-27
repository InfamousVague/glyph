//! The exact questions asked of a local model and how its answers are read.
use super::asked::{self, Kind};
use super::{day, kept};
use crate::text::{is_gap, units};
use crate::{calls, wire};

pub(super) const PROGRESS_MICROS: u32 = 200_000;

wire! {
    pub struct LocalQuestion {
        pub system:String,pub user:String,pub recap:bool,pub brief:bool,
    }
    pub struct LocalActivity {
        pub waiting:bool,pub resting:bool,pub count:u32,
    }
    pub struct RecapKindPolicy {pub name:String,pub recap:bool,pub localized:bool}
    pub struct LocalSettings {
        pub kinds:Vec<RecapKindPolicy>,
        pub timeout:u32,pub poll:u32,pub show:u32,pub cache:u32,pub schema:String,pub batch:String,
        pub most:u32,pub fewest:u32,pub long:u32,pub replies:u32,pub background_rest:i64,
    }
    pub struct RecapMailbox {
        pub sending: bool,
        pub receiving: bool,
        pub inbox: Option<String>,
        pub outbox: Option<String>,
        pub forget: bool,
    }
    pub struct RecapUnreadState {
        pub unread:bool,pub ignored:bool,pub enabled:bool,pub front:bool,
        pub newest:i64,pub held:Option<i64>,pub reading:bool,pub digest:bool,pub saved:bool,pub available:bool,
    }
    pub struct RecapUnreadPlan {
        pub display:bool,pub read:bool,pub generate:bool,
    }
}
pub(super) const CACHE: u32 = 200;
const MESSAGE: &str = "Summarize the message below for me in one sentence of at most 25 words. Only use facts from the message. No preamble.";
const CHAT: &str = "Summarize the chat below for me in one sentence of at most 25 words. Each line is \"name: message\". Lines starting \"You:\" are mine; everyone else is someone else. Say who said what by name, and say plainly if anyone asked me for something. Only use facts from the chat. No preamble.";
const REPLY: &str = "Suggest three different short replies I could send next in the chat below, each at most 8 words, written casually like a text, in the chat's language. Each line is \"name: message\"; lines starting \"You:\" are mine. Reply to the newest messages from others. Do not start a reply with a name.";
const SCHEMA: &str = r#"{"type":"json_schema","json_schema":{"schema":{"type":"object","properties":{"replies":{"type":"array","items":{"type":"string","maxLength":60},"minItems":3,"maxItems":3}},"required":["replies"]}}}"#;

calls! {
    now {
        pub fn recap_local(kind:&str,text:&str,code:&str,language:&str,model:Option<&str>)->LocalQuestion{
            let lang=(!code.is_empty()).then_some((code,language));
            let summary=Kind::of(kind);
            let brief=summary==Some(Kind::Day) && model==Some("qwen25");
            let recap=summary.is_some_and(Kind::is_recap);
            let system=match summary{
                None=>REPLY.to_owned(),
                Some(_) if brief=>asked::in_brief(lang),
                Some(k) if recap=>asked::instructions(k,text,lang).unwrap_or_default(),
                Some(k)=>{
                    let prompt=if k==Kind::Message{MESSAGE}else{CHAT};
                    format!("{prompt} Write in {}.",asked::output(lang))
                }
            };
            let label=if summary==Some(Kind::Message){"Message"}else{"Chat"};
            LocalQuestion{system,user:format!("{label}:\n{text}"),recap,brief}
        }
        pub fn recap_local_result(answer:Option<&str>)->Option<String>{
            let raw=units::trim(answer?);
            let result=if raw.get(..8).is_some_and(|s|s.eq_ignore_ascii_case("summary:")){
                raw[8..].trim_start_matches(is_gap)
            }else{raw};
            (!result.is_empty()).then(||result.to_owned())
        }
        pub fn recap_local_settings()->LocalSettings {
            let kinds=Kind::ALL.into_iter().map(|kind|RecapKindPolicy{
                name:kind.word().into(),recap:kind.is_recap(),localized:kind.localized(),
            }).collect();
            LocalSettings{kinds,timeout:20_000,poll:250,show:PROGRESS_MICROS,cache:CACHE,schema:SCHEMA.into(),batch:super::device::BATCH.into(),
                most:asked::MOST as u32,fewest:day::FEWEST as u32,long:day::LONG as u32,replies:12,background_rest:kept::BACKGROUND_REST}
        }
        pub fn recap_body(line:&str)->String{asked::body(line).to_owned()}
        pub fn recap_language(selected:&str,app:&str,available:Vec<&str>)->String{
            if selected=="app"{app}else if available.contains(&selected){selected}else{""}.to_owned()
        }
        pub fn recap_activity(active:bool,waiting:bool,queued:u32,preparing:u32)->LocalActivity{
            LocalActivity{waiting:!active && (waiting || (queued==0 && preparing>0)),resting:!active && !waiting && queued>0,count:queued.saturating_add(preparing)}
        }
        pub fn recap_model_state(supported:bool,installed:bool,downloading:bool,failed:bool,individual:bool)->String{
            if individual && !supported {"unsupported"}else if installed{"ready"}else if downloading{"downloading"}
            else if failed{"failed"}else if supported{"absent"}else{"unsupported"}.to_owned()
        }
        /// The date identifies the last phone read. A read with no usable
        /// transcript stays empty until another message comes in. The same
        /// digest can be tried again when a model becomes available.
        pub fn recap_unread_plan(row:RecapUnreadState)->RecapUnreadPlan{
            let eligible = row.enabled && row.unread && !row.ignored;
            let current = row.held == Some(row.newest);
            let display = eligible && current && row.digest && row.saved;
            let generate = eligible && current && row.digest && !row.saved && row.available;
            let read = eligible && row.front && !row.reading && (!current || generate);
            RecapUnreadPlan { display, read, generate }
        }
        pub fn recap_ignore(muted:bool,blocked:bool,people:Vec<bool>)->bool{ muted || blocked || people.as_slice()==[true] }
        /// A phone reads the old inbox once, including when sharing has
        /// just been disabled. The queue checks each answer before use.
        pub fn recap_mailbox(owner: &str, desktop: bool, summaries: bool, shared: bool) -> RecapMailbox {
            let enabled = kept::sharing(owner, summaries, shared);
            RecapMailbox {
                sending: enabled && desktop,
                receiving: enabled && !desktop,
                inbox: (!owner.is_empty() && !desktop).then(|| format!("summary_inbox_{owner}")),
                outbox: (!owner.is_empty() && desktop).then(|| format!("summary_outbox_{owner}")),
                forget: !enabled,
            }
        }
        pub fn recap_old_keys(names:Vec<&str>)->Vec<String>{
            names.into_iter().filter(|k|{
                if let Some(number)=k.strip_prefix("summary_"){
                    let s=units::trim(number);
                    return s.parse::<i64>().is_ok() || s.strip_prefix("0x").or_else(||s.strip_prefix("0X")).is_some_and(|v|u64::from_str_radix(v,16).is_ok());
                }
                ["tldr_summaries_","tldr_week_","map_summaries_"].iter().any(|prefix|k.starts_with(prefix))
            }).map(str::to_owned).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;
    #[test]
    fn request_policy_matches_the_recorded_kind_and_language_changes() {
        let data = Json::read(include_str!("../../vectors/recap_kind_v8.json")).unwrap();
        let kinds = recap_local_settings().kinds;
        for row in data.list().unwrap() {
            let [name, recap, language, current, allowed] = row.list().unwrap() else { panic!() };
            let policy = kinds.iter().find(|p| Some(p.name.as_str()) == name.str()).unwrap();
            assert_eq!(Some(policy.recap), recap.bool());
            assert_eq!(Some(!policy.localized || language == current), allowed.bool());
        }
    }

    #[test]
    fn sharing_and_upgrade_match_the_device() {
        let cases = Json::read(include_str!("../../vectors/recap_sharing_v1.json")).unwrap();
        for row in cases.list().unwrap() {
            let [mask, sending, receiving, old] = row.list().unwrap() else { panic!() };
            let bit = |i: u32| mask.int().unwrap() & (1_i64 << i) != 0;
            let route = recap_mailbox(if bit(1) { "me" } else { "" }, bit(0), bit(3), bit(4));
            // A stale callback loses its handle on the device.
            assert_eq!(Some(bit(2) && route.sending), sending.bool());
            assert_eq!(Some(bit(2) && route.receiving), receiving.bool());
            assert_eq!(Some(route.inbox.as_deref().unwrap_or_default()), old.str());
        }
    }

    #[test]
    fn unread_rows_match_the_phone_and_keep_their_version() {
        let cases = Json::read(include_str!("../../vectors/recap_unread_admission_v1.json")).unwrap();
        for row in cases.list().unwrap() {
            let [mask, display, offered] = row.list().unwrap() else { panic!() };
            let bit = |i: u32| mask.int().unwrap() & (1_i64 << i) != 0;
            let state = RecapUnreadState {
                unread: bit(2),
                ignored: bit(1),
                enabled: bit(0),
                front: bit(3),
                newest: 100,
                held: bit(4).then_some(if bit(5) { 100 } else { 101 }),
                reading: false,
                digest: bit(4),
                saved: true,
                available: true,
            };
            let plan = recap_unread_plan(state);
            assert_eq!(Json::from(plan.display), *display);
            assert_eq!(plan.read, *offered == Json::from(true) && !plan.display);
            assert!(!plan.generate);
        }
        let check = |reading, digest, available| {
            recap_unread_plan(RecapUnreadState {
                unread: true,
                ignored: false,
                enabled: true,
                front: true,
                newest: 12,
                held: Some(12),
                reading,
                digest,
                saved: false,
                available,
            })
        };
        assert!(!check(false, false, true).read);
        assert!(!check(false, true, false).read);
        assert!(!check(true, true, true).read);
        assert!(check(true, true, true).generate);
        assert!(check(false, true, true).read);
    }

    #[test]
    fn original_questions_and_answers() {
        let data = Json::read(include_str!("../../vectors/recap_prompts_v1.json")).unwrap();
        for row in data.get("prompts").unwrap().list().unwrap() {
            let [kind, lang, answer] = row.list().unwrap() else { panic!() };
            let (code, name) = if lang.str().unwrap().ends_with("(es)") { ("es", "Español") } else { ("", "") };
            let request = recap_local(kind.str().unwrap(), "Jo: Hello", code, name, None);
            let answer = answer.list().unwrap();
            assert_eq!(request.system, answer[0].str().unwrap());
            assert_eq!(request.user, answer[1].str().unwrap());
            assert!(!request.recap && !request.brief);
        }
        let replies = recap_local("replies", "Jo: Hello", "", "", None);
        assert_eq!(replies.system, data.get("replies").unwrap().list().unwrap()[0].str().unwrap());
        assert_eq!(Json::read(SCHEMA).as_ref(), data.get("format"));
        for row in data.get("cleaned").unwrap().list().unwrap() {
            let [answer, result] = row.list().unwrap() else { panic!() };
            assert_eq!(recap_local_result(answer.str()).as_deref(), result.str());
        }
    }
    #[test]
    fn chooses_only_per_conversation_and_legacy_cache_names() {
        assert_eq!(
            recap_old_keys(vec!["summary_language", "summary_inbox_42", "summary_-7", "tldr_week_3", "summary_1.2", "map_summaries_a"]),
            ["summary_-7", "tldr_week_3", "map_summaries_a"]
        );
    }
}
