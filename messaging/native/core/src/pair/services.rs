//! Desktop requests that depend on a phone capability. The same fallback is used for
//! a missing feature and a lost connection only when callers accept the same answer.
use super::texts::{PairIndex, PairReconnect, PairReplayStatus};
use crate::helpers::google::views::{GmRoute, GmRouteFacts, gm_route};
use crate::json::Json;
use crate::linked::{said, whole, word};
use crate::{calls, json, names, wire};
use std::collections::HashSet;

names! {
    pub enum PairCapabilityEffect { Assign, Refresh, Notify }
    pub enum PairInitialAction { Propagate, Queue, KeepRead, LocalDraft, Address, Empty }
    pub enum PairListFetch { Cache, Page, All, Refresh }
    pub enum PairUpdateTask { Skip, Check, Restart }
}

wire! {
    pub struct PairCapabilityChange {
        pub caps: Vec<String>,
        pub effects: Vec<PairCapabilityEffect>,
    }
    pub struct PairProviderPlan {
        pub route: GmRoute,
        pub dismiss: Option<i64>,
        pub limit: i64,
        pub archived: bool,
    }
    pub struct PairInstalledUpdate<'a> {
        pub app: &'a str,
        pub installed: Option<&'a str>,
        pub phase: Option<&'a str>,
        pub progress: Option<f64>,
        pub available: Option<&'a str>,
        pub error: Option<&'a str>,
        pub source: Option<&'a str>,
    }
    pub struct PairInitialError {
        pub action: PairInitialAction,
        pub state: Option<String>,
    }
    pub struct PairPartSlot {
        pub active: u32,
        pub wait: bool,
        pub wake: Option<u32>,
    }
    pub struct PairSentFile {
        pub upload: String,
        pub name: String,
        pub mime: String,
    }

    pub struct PairListPlan {
        pub fetch: PairListFetch,
        pub paged: bool,
        pub loaded: bool,
        pub archived: bool,
        pub offset: i64,
    }
    pub struct PairUpdateView {
        pub phase: String,
        pub progress: Option<f64>,
        pub can_install: bool,
    }
    pub struct PairAccountView {
        pub address: String,
        pub username: String,
        pub same: bool,
    }
    pub struct PairThreadGroup {
        pub own: bool,
        pub threads: Vec<i64>,
    }
    pub struct PairPhoneCall {
        pub method: String,
        pub args: Option<String>,
        pub timeout: u32,
        pub refresh: bool,
        pub answer: bool,
        pub disabled: bool,
        pub unsupported: Option<String>,
        pub offline: Option<String>,
        pub failed: Option<String>,
    }
    pub struct PairDeskDefaults {
        pub enter_sends: String,
        pub pictures: u32,
        pub files: u32,
        pub upload_bytes: u32,
    }
    pub struct PairPhoneEdit {
        pub method: String,
        pub batch: bool,
        pub refresh: bool,
        pub answer: bool,
    }
    pub struct PairService {
        pub method: String,
        pub timeout: u32,
        pub operation: Option<String>,
        pub no_args: bool,
        pub disabled: bool,
        pub unsupported: Option<String>,
        pub offline: Option<String>,
        pub failed: Option<String>,
    }
}

pub(super) fn text_request(key: &str, addresses: Vec<String>, body: &str, thread: Option<Json>) -> String {
    json!({"key":key,"addresses":addresses,"body":body}).and("thread", thread).to_string()
}

calls! {
    now {
        pub fn pair_desk_defaults() -> PairDeskDefaults {
            let enter = crate::settings::settings_flag("enter_sends", None, None, true, false);
            PairDeskDefaults {
                enter_sends: if enter { "on" } else { "off" }.into(),
                pictures: 5, files: 10, upload_bytes: super::phone::FILE as u32,
            }
        }
        /// The transfer id names a byte buffer. A distinct, longer send key
        /// survives every retry and identifies one result in the phone's log.
        pub fn pair_transfer_id(upload: bool) -> String {
            use crate::{crypto::random, files::hex};
            if upload { hex(&random::<8>()) } else { hex(&random::<12>()) }
        }
        /// A malformed receipt reply is terminal for that receipt. A send
        /// stays pending on an unexpected failure, which the host propagates.
        pub fn pair_replay_error(phase: PairReconnect, offline: bool, refused: bool) -> Option<PairReplayStatus> {
            if offline { return Some(PairReplayStatus::Offline) }
            (refused || phase == PairReconnect::Reads).then_some(PairReplayStatus::Refused)
        }
        /// Dismiss a locally read notification even when the phone owns
        /// the thread or its mark request will fail. A Google page folds
        /// the entire phone page, while a missing message limit means 50.
        pub fn pair_provider_plan(method: &str, facts: GmRouteFacts, thread: Option<i64>, limit: Option<i64>, archived: bool) -> PairProviderPlan {
            let route = gm_route(method, facts);
            PairProviderPlan {
                route, dismiss: if method == "markRead" {thread} else {None},
                limit: if route == GmRoute::Messages { limit.unwrap_or(50) } else { 0 },
                archived: route == GmRoute::Page && archived,
            }
        }
        /// No reply means a lost connection. A JSON null reply means an
        /// older phone without the capabilities method. Only changes wake
        /// the translation cache and then the views that depend on it.
        pub fn pair_capability_change(previous: Vec<&str>, reply: Option<&str>) -> Option<PairCapabilityChange> {
            use PairCapabilityEffect::*;
            let caps = pair_capabilities(previous, reply?)?;
            Some(PairCapabilityChange { caps, effects: vec![Assign, Refresh, Notify] })
        }
        /// Desktop update state in the phone channel's original shape.
        /// An unavailable host has exactly the two disabled-state fields.
        pub fn pair_update_snapshot(update: PairInstalledUpdate<'_>) -> String {
            let (Some(current), Some(phase)) = (update.installed, update.phase) else {
                return json!({"phase":"disabled","current":update.app}).to_string()
            };
            let view = pair_update_view(phase, update.progress.unwrap_or_default());
            json!({
                "phase":view.phase, "current":current, "available":update.available,
                "progress":view.progress, "error":update.error, "auto":true, "canInstall":view.can_install, "source":update.source
            }).to_string()
        }
        /// Initial sends and receipts queue only after loss of the link.
        /// Refusals propagate here even though replay settles refused work.
        pub fn pair_initial_error(method: &str, offline: bool) -> PairInitialError {
            use PairInitialAction::*;
            let (action, state) = match method {
                "send" if offline => (Queue, None),
                "markRead" if offline => (KeepRead, None),
                "draft" if offline => (LocalDraft, None),
                "contact" if offline => (Address, None),
                "e2e" => (Address, Some("none".into())),
                "setDraft" | "photo" => (Empty, None),
                _ => (Propagate, None),
            };
            PairInitialError { action, state }
        }
        /// A released slot wakes the oldest waiter. A woken task checks
        /// capacity again because another transfer may already have started.
        pub fn pair_part_slot(active: u32, queued: u32, release: bool) -> PairPartSlot {
            if release {
                return PairPartSlot { active: active.saturating_sub(1), wait: false, wake: (active > 0 && queued > 0).then_some(0) }
            }
            let wait = !super::phone::pair_part_free(active);
            PairPartSlot { active: active + u32::from(!wait), wait, wake: None }
        }
        pub fn pair_part_again(attempt: u32, offline: bool) -> bool {
            !offline && super::phone::pair_part_retry(attempt)
        }
        /// Use the same text envelope on first send and on every reconnect.
        /// Attachment bytes are already on the phone under their upload ids.
        pub fn pair_submission(method:&str,key:&str,fields:&str,upload:Option<&str>,files:Vec<PairSentFile>) -> Option<String> {
            let value=Json::read(fields)?;
            let addresses=value.get("addresses").cloned().unwrap_or_default();
            let body=word(value.get("body"));
            match method {
                "send"=>{
                    let addresses=addresses.list().unwrap_or_default().iter().map(said).collect();
                    let thread=value.get("thread").filter(|v|!v.is_null()).cloned();
                    Some(text_request(key,addresses,&body,thread))
                }
                "sendGmGroup"=>Some(value.and("key",Some(key)).to_string()),
                "sendPictures"=>{
                    let files=files.into_iter().map(|file|json!({"upload":file.upload,"name":file.name,"type":file.mime})).collect::<Vec<_>>();
                    Some(json!({"key":key,"addresses":addresses,"body":body,"files":files}).to_string())
                }
                "sendVoice"|"sendSticker"=>{
                    let name=if method=="sendVoice" {Json::from("voice.m4a")} else {value.get("name").cloned().unwrap_or_default()};
                    let upload=upload?;
                    Some(json!({"key":key,"addresses":addresses,"name":name,"upload":upload}).to_string())
                }
                _=>None,
            }
        }

        /// Older phones with no capability list advertise nothing. Ignore
        /// reordering and duplicate entries without losing first-seen order.
        pub fn pair_capabilities(previous:Vec<&str>,reply:&str) -> Option<Vec<String>> {
            let response=Json::read(reply).unwrap_or_default();
            let mut seen=HashSet::new();
            let caps:Vec<_>=response.list().unwrap_or_default().iter().map(said).filter(|c|seen.insert(c.clone())).collect();
            (caps.len()!=previous.len() || previous.iter().any(|c|!seen.contains(*c))).then_some(caps)
        }
        pub fn pair_changed_thread(event:&str,thread:&str) -> Option<i64> {
            (event=="changed").then(||whole(Json::read(thread).as_ref()).unwrap_or(-1))
        }
        pub fn pair_save_reads(previous:Option<&str>,record:&str) -> bool {
            previous.unwrap_or("{}")!=record
        }
        /// Local pages expose all cached rows so the caller can merge them with other accounts.
        pub fn pair_list_plan(index: PairIndex, method: &str, local_only: bool, online: bool, archived: bool, offset: Option<i64>) -> PairListPlan {
            use PairListFetch::*;
            let paged = method == "conversationsPage";
            let local = paged && local_only;
            let fetch = if local { Cache } else if !index.whole {
                if paged { Page } else { All }
            } else if !index.current && online { Refresh } else { Cache };
            let filter = paged && !local;
            PairListPlan { fetch, paged, loaded:index.loaded, archived:filter && archived, offset: if filter { offset.unwrap_or_default() } else { 0 } }
        }
        pub fn pair_update_view(phase: &str, progress: f64) -> PairUpdateView {
            PairUpdateView {
                phase: match phase {"manual"=>"available","restarting"=>"installing",other=>other}.into(),
                progress: (phase=="downloading").then_some(progress), can_install:phase!="manual",
            }
        }
        pub fn pair_update_task(method: &str, phase: &str, install: bool, elapsed_micros: i64) -> PairUpdateTask {
            use PairUpdateTask::*;
            match method {
                "updateInstall"=>Restart,
                "updateCheck" if install && phase=="ready"=>Restart,
                "updateCheck"=>Check,
                "updateBackground" | "updatePage" if elapsed_micros >= 300_000_000 =>Check,
                _=>Skip,
            }
        }
        /// Forwarded calls include only the fields the wire method accepts.
        /// A one-thread deletion is a batch, but still returns no value.
        pub fn pair_phone_call(method: &str, caps: Vec<&str>, args: &str) -> Option<PairPhoneCall> {
            if let Some(edit) = pair_phone_edit(method) {
                let args = if edit.batch {
                    let thread = Json::read(args)?.get("thread").cloned().unwrap_or_default();
                    json!({"threads":vec![thread]}).to_string()
                } else {
                    args.to_owned()
                };
                return Some(PairPhoneCall {
                    method: edit.method, args: Some(args), timeout: (super::desktop::pair_timers().request / crate::time::SECOND) as u32,
                    refresh: edit.refresh, answer: edit.answer, disabled: false, unsupported: None, offline: None, failed: None,
                })
            }
            let service = pair_service(method, caps)?;
            let args = if service.disabled || service.no_args {
                None
            } else if let Some(op) = service.operation {
                let request = Json::read(args)?.and("op", Some(op));
                Some(json!({"what":request}).to_string())
            } else {
                Some(args.to_owned())
            };
            Some(PairPhoneCall {
                method: service.method, args, timeout: service.timeout, refresh: false, answer: true, disabled: service.disabled,
                unsupported: service.unsupported, offline: service.offline, failed: service.failed,
            })
        }
        pub fn pair_phone_edit(method: &str) -> Option<PairPhoneEdit> {
            let (refresh,answer) = match method {
                "deleteMessage"|"editMessage"|"setBlocked"|"e2eOff"|"e2eVerify"|"e2ePlainSeen"|"deleteThread"=>(true,false),
                "deleteThreads"|"resendMms"|"e2eOffer"=>(true,true),
                "threadFlag"|"threadName"|"archive"=>(false,false),
                "threadFor"|"searchContacts"=>(false,true),
                _=>return None,
            };
            let batch=method=="deleteThread";
            Some(PairPhoneEdit {method:if batch {"deleteThreads"} else {method}.into(),batch,refresh,answer})
        }
        pub fn pair_desktop_answer(method: &str) -> Option<String> {
            Some(match method {
                "status"=>r#"{"isDefault":true,"contacts":true,"notifications":true,"phone":true}"#,
                "arriving"=>"{}",
                "perfOn"|"keyboardHere"|"ghostPeers"|"deskUnrestricted"=>"false",
                "deskList"=>"[]",
                "deskState"=>r#"{"phase":"none"}"#,
                "openRequest"|"systemPalette"|"e2eMine"|"setAutoUpdate"=>"null",
                _=>return None,
            }.into())
        }
        pub fn pair_account_view(reply: &str, own_id: Option<&str>, own_address: Option<&str>) -> PairAccountView {
            let row=Json::read(reply).unwrap_or_default();
            let me=row.get("me");
            let account=row.get("account");
            let id=word(me.and_then(|v|v.get("id")));
            let address=word(account.and_then(|v|v.get("a")));
            let mut username=word(account.and_then(|v|v.get("u")));
            if username.is_empty() {username=word(me.and_then(|v|v.get("u")))}
            let same=(!id.is_empty() && Some(id.as_str())==own_id) || (!address.is_empty() && Some(address.as_str())==own_address);
            PairAccountView {address,username,same}
        }
        pub fn pair_account_due(busy: bool, online: bool, caps: Vec<&str>) -> bool {
            !busy && online && caps.contains(&"handover")
        }
        pub fn pair_own_page(offset: Option<i64>) -> bool {
            offset.unwrap_or_default()==0
        }
        /// Each owner sees its original order, including any duplicate ids.
        pub fn pair_delete_groups(threads: Vec<i64>, local: Vec<i64>) -> Vec<PairThreadGroup> {
            let local:std::collections::HashSet<_>=local.into_iter().collect();
            let (mine,theirs):(Vec<_>,Vec<_>)=threads.into_iter().partition(|id|local.contains(id));
            [(true,mine),(false,theirs)].into_iter().filter(|(_,ids)|!ids.is_empty())
                .map(|(own,threads)|PairThreadGroup{own,threads}).collect()
        }
        pub fn pair_service(method: &str, caps: Vec<&str>) -> Option<PairService> {
            let operation = match method {
                "translate" => Some("text"),
                "translateLanguages" => Some("languages"),
                "translateModel" => Some("model"),
                _ => None,
            };
            let capability = if operation.is_some() {"translate"} else {method};
            let timeout = match capability {
                "me" => 45,
                "telegram" | "buddies" | "handover" => 40,
                "rcs" | "voice" => 15,
                "signins" | "translate" | "ownNumber" | "mmsStatus" | "blockedNumbers" | "e2eList" => 20,
                _ => return None,
            };
            let unsupported = match method {
                "ownNumber" => Some("null"),
                "mmsStatus" => Some("{}"),
                "blockedNumbers" | "e2eList" | "translateLanguages" => Some("[]"),
                "translateModel" => Some("false"),
                "translate" => Some(r#"{"state":"unavailable"}"#),
                "signins" => Some(r#"{"entries":{}}"#),
                _ => None,
            };
            let offline = match method {
                "signins" => None,
                "translate" => Some(r#"{"state":"offline"}"#),
                _ => unsupported,
            };
            let failed = match method {
                "translate" => Some(r#"{"state":"failed"}"#),
                _ if operation.is_some() => unsupported,
                _ => None,
            };
            Some(PairService {
                method:capability.into(), timeout, operation:operation.map(str::to_owned), no_args:method=="ownNumber",
                disabled:!caps.contains(&capability), unsupported:unsupported.map(str::to_owned),
                offline:offline.map(str::to_owned), failed:failed.map(str::to_owned),
            })
        }
        pub fn pair_video_copy(id:i64, time:i64, ending:&str) -> String {
            let ending = ending.to_lowercase();
            let safe = if (1..=5).contains(&ending.len()) && ending.bytes().all(|c|c.is_ascii_alphanumeric()) {&ending} else {"mp4"};
            format!("{id}-{time}.{safe}")
        }
        pub fn pair_video_evict(kept: Vec<i64>) -> Vec<i64> {
            let excess = kept.len().saturating_sub(4);
            kept.into_iter().take(excess).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phone_submission_envelopes() {
        let fields = r#"{"addresses":["+11234567"],"body":"hi","thread":23,"name":"pic.webp"}"#;
        let post = |method, files| pair_submission(method, "k", fields, Some("u"), files).unwrap();
        assert_eq!(post("send", vec![]), r#"{"key":"k","addresses":["+11234567"],"body":"hi","thread":23}"#);
        assert_eq!(text_request("k", vec!["+11234567".into()], "hi", None), r#"{"key":"k","addresses":["+11234567"],"body":"hi"}"#);
        assert_eq!(post("sendVoice", vec![]), r#"{"key":"k","addresses":["+11234567"],"name":"voice.m4a","upload":"u"}"#);
        assert_eq!(post("sendSticker", vec![]), r#"{"key":"k","addresses":["+11234567"],"name":"pic.webp","upload":"u"}"#);
        let file = PairSentFile { upload: "u".into(), name: "a.png".into(), mime: "image/png".into() };
        assert_eq!(
            post("sendPictures", vec![file]),
            r#"{"key":"k","addresses":["+11234567"],"body":"hi","files":[{"upload":"u","name":"a.png","type":"image/png"}]}"#
        );
    }

    #[test]
    fn an_initial_refusal_never_queues_a_send_or_acknowledges_a_read() {
        use PairInitialAction::*;
        for (method, offline) in [("send", Queue), ("markRead", KeepRead), ("draft", LocalDraft), ("contact", Address)] {
            assert_eq!(pair_initial_error(method, true), PairInitialError { action: offline, state: None });
            assert_eq!(pair_initial_error(method, false).action, Propagate);
        }
        for offline in [true, false] {
            assert_eq!(pair_initial_error("sendPictures", offline).action, Propagate);
            assert_eq!(pair_initial_error("photo", offline).action, Empty);
            assert_eq!(pair_initial_error("setDraft", offline).action, Empty);
            assert_eq!(pair_initial_error("e2e", offline), PairInitialError { action: Address, state: Some("none".into()) });
        }
    }

    #[test]
    fn attachment_slots_wake_one_waiter_and_failed_reads_stop_when_offline() {
        for queued in 0..=2 {
            for active in 0..=2 {
                let slot = pair_part_slot(active, queued, false);
                assert_eq!(slot.wait, active == 2);
                assert_eq!(slot.active, (active + 1).min(2));
                assert_eq!(slot.wake, None);
                if active > 0 {
                    let release = pair_part_slot(active, queued, true);
                    assert_eq!(release.active, active - 1);
                    assert_eq!(release.wake, (queued > 0).then_some(0));
                }
            }
        }
        assert!(pair_part_again(0, false) && pair_part_again(1, false));
        assert!(!pair_part_again(2, false) && !pair_part_again(0, true));
    }

    #[test]
    fn older_capabilities_and_read_events() {
        let change = |reply| pair_capabilities(vec!["a", "b"], reply);
        assert_eq!(change("null"), Some(vec![]));
        assert!(change(r#"["b","a","a"]"#).is_none());
        assert_eq!(change(r#"["a",null,1,1]"#).unwrap(), ["a", "null", "1"]);
        assert_eq!(change(r#"["b","c"]"#).unwrap(), ["b", "c"]);
        assert_eq!(pair_changed_thread("other", "1"), None);
        assert_eq!(pair_changed_thread("changed", "null"), Some(-1));
        assert_eq!(pair_changed_thread("changed", "1.5"), Some(1));
        assert!(!pair_save_reads(None, "{}"));
        assert!(pair_save_reads(Some(r#"{"x":2}"#), "{}"));
    }

    #[test]
    fn desktop_pages_and_update_schedule() {
        let plan = |paged, local, whole| {
            pair_list_plan(
                PairIndex { loaded: false, whole, current: false, archived: 0 },
                if paged { "conversationsPage" } else { "conversations" },
                local,
                true,
                true,
                Some(4),
            )
        };
        assert_eq!(plan(true, true, false), PairListPlan { fetch: PairListFetch::Cache, paged: true, loaded: false, archived: false, offset: 0 });
        assert_eq!(plan(true, false, false).fetch, PairListFetch::Page);
        assert_eq!(plan(false, true, false).fetch, PairListFetch::All);
        let p = plan(true, false, true);
        assert!(p.fetch == PairListFetch::Refresh && p.archived && p.offset == 4);
        assert_eq!(pair_update_view("manual", 0.5), PairUpdateView { phase: "available".into(), progress: None, can_install: false });
        assert_eq!(pair_update_view("restarting", 0.5).phase, "installing");
        assert_eq!(pair_update_view("downloading", 0.5).progress, Some(0.5));
        assert_eq!(pair_update_task("updateCheck", "ready", true, 0), PairUpdateTask::Restart);
        assert_eq!(pair_update_task("updatePage", "ready", true, 299_999_999), PairUpdateTask::Skip);
        assert_eq!(pair_update_task("updateBackground", "ready", true, 300_000_000), PairUpdateTask::Check);
    }

    #[test]
    fn phone_edits_and_own_accounts() {
        let delete = pair_phone_edit("deleteThread").unwrap();
        assert!(delete.batch && delete.refresh && !delete.answer && delete.method == "deleteThreads");
        assert!(pair_phone_edit("deleteThreads").unwrap().answer);
        assert!(pair_phone_edit("identityExport").is_none());
        assert_eq!(pair_desktop_answer("e2eMine").as_deref(), Some("null"));
        assert_eq!(
            pair_delete_groups(vec![4, 2, 1, 4], vec![2, 4]),
            [PairThreadGroup { own: true, threads: vec![4, 2, 4] }, PairThreadGroup { own: false, threads: vec![1] }]
        );
        let a = pair_account_view(r#"{"me":{"id":"123","u":"u"},"account":{"a":"X","u":""}}"#, Some("123"), Some("Y"));
        assert!(a.same && a.username == "u" && a.address == "X");
        let b = pair_account_view(r#"{"me":{"u":"u"},"account":{"a":"Y","u":"v"}}"#, None, Some("Y"));
        assert!(b.same && b.username == "v");
        assert!(!pair_account_view("null", Some(""), None).same);
    }

    #[test]
    fn translation_fallbacks_and_older_phones() {
        let text = pair_service("translate", vec![]).unwrap();
        assert!(text.disabled);
        assert_eq!(text.unsupported.as_deref(), Some(r#"{"state":"unavailable"}"#));
        assert_eq!(text.offline.as_deref(), Some(r#"{"state":"offline"}"#));
        assert_eq!(text.failed.as_deref(), Some(r#"{"state":"failed"}"#));
        let languages = pair_service("translateLanguages", vec!["translate"]).unwrap();
        assert!(!languages.disabled);
        assert_eq!(languages.method, "translate");
        assert_eq!(languages.operation.as_deref(), Some("languages"));
        assert_eq!(languages.failed.as_deref(), Some("[]"));
        let signins = pair_service("signins", vec![]).unwrap();
        assert_eq!(signins.unsupported.as_deref(), Some(r#"{"entries":{}}"#));
        assert_eq!(signins.offline, None);
        assert_eq!(pair_service("me", vec!["me"]).unwrap().timeout, 45);
    }

    #[test]
    fn video_file_names_are_local() {
        assert_eq!(pair_video_copy(4, 10, "MOV"), "4-10.mov");
        assert_eq!(pair_video_copy(4, 10, "../x"), "4-10.mp4");
        assert_eq!(pair_video_evict(vec![2, 1, 4, 5, 7]), [2]);
    }

    #[test]
    fn linked_reads_dismiss_before_either_provider_and_pages_request_all_rows() {
        let facts = |owns| GmRouteFacts {
            paired: true,
            inactive: false,
            owns,
            part: false,
            direct: false,
            group: false,
            cached: None,
            files: false,
            selected: None,
            offset: 0,
            local: false,
        };
        for own in [false, true] {
            let plan = pair_provider_plan("markRead", facts(own), Some(5), None, false);
            assert_eq!(plan.dismiss, Some(5));
            assert_eq!(plan.route, if own { GmRoute::Read } else { GmRoute::Phone });
            let page = pair_provider_plan("conversationsPage", facts(own), None, Some(30), true);
            assert_eq!(page.route, GmRoute::Page);
            assert!(page.archived && page.dismiss.is_none());
            assert_eq!(page.limit, 0);
        }
        let messages = pair_provider_plan("messages", facts(true), Some(-1), None, true);
        assert_eq!(messages.route, GmRoute::Messages);
        assert_eq!(messages.limit, 50);
        assert!(messages.dismiss.is_none());
        assert_eq!(pair_provider_plan("messages", facts(true), Some(-1), Some(125), false).limit, 125);
    }

    #[test]
    fn desktop_updates_keep_the_phone_shape_and_capabilities_refresh_in_order() {
        use PairCapabilityEffect::*;
        assert!(pair_capability_change(vec!["a"], None).is_none());
        assert!(pair_capability_change(vec!["a"], Some(r#"["a"]"#)).is_none());
        let old = pair_capability_change(vec!["a"], Some("null")).unwrap();
        assert!(old.caps.is_empty());
        assert_eq!(old.effects, [Assign, Refresh, Notify]);
        let next = pair_capability_change(vec![], Some(r#"["translate"]"#)).unwrap();
        assert_eq!(next.caps, ["translate"]);
        assert_eq!(next.effects, old.effects);
        let mut update = PairInstalledUpdate {
            app: "app",
            installed: None,
            phase: None,
            progress: Some(0.5),
            available: Some("2"),
            error: None,
            source: Some("host"),
        };
        assert_eq!(pair_update_snapshot(update.clone()), r#"{"phase":"disabled","current":"app"}"#);
        update.installed = Some("1");
        update.phase = Some("manual");
        assert_eq!(
            pair_update_snapshot(update.clone()),
            r#"{"phase":"available","current":"1","available":"2","progress":null,"error":null,"auto":true,"canInstall":false,"source":"host"}"#
        );
        update.phase = Some("downloading");
        assert!(pair_update_snapshot(update).contains(r#""progress":0.5"#));
    }
}
