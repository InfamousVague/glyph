//! TDLib is loaded by Flutter. These are the session, directory and own-device
//! rules recorded by inbox_telegram_test.dart (128–229, 368, 584–710),
//! telegram_actions_test.dart and telegram_approval_test.dart.
use crate::helpers::telegram::{LinkedCodeWay, LinkedRough, LinkedSeen, LinkedStep};
use crate::helpers::{LinkedStage, LinkedTrouble};
use crate::linked::LinkedStanding;
use crate::sign_ins::exchanges::Approval;
use crate::sign_ins::help::{HelpChoice, sign_in_choice};
use crate::{names, wire};
use serde_json::{Value, json};

names! {
    pub enum TdLibrary { Download, Android, Framework, Checkout }
    pub enum TdApproval { Ignore, Heard, Say }
    pub enum TdAction { Ignore, Status, Approve }
    pub enum TdFailure { Text, Denied, Refused, Wait }
    pub enum TdClientChange { Keep, Close, Replace }
    pub enum TdMark { Skip, Resolve, Mark }
}
wire! {
    pub struct TdSettings {
        pub used: String, pub was: String, pub saved: String, pub kind: String,
        pub retry: i64, pub tries: u32, pub patience: i64, pub closing: i64,
        pub wait: f64, pub after_close: f64, pub batch: u32,
        pub stop: i64, pub close: String, pub quiet: String, pub reactions: Vec<String>,
    }
    pub struct TdInput<'a> {
        pub state: &'a str, pub client: bool, pub stage: Option<LinkedStage>, pub was_closed: bool,
        pub signing: bool, pub link: Option<&'a str>, pub standing: Option<LinkedStanding>, pub failed: bool,
    }
    pub struct TdView {
        pub step: Option<LinkedStep>, pub code_by: Option<LinkedCodeWay>, pub code_to: Option<String>,
        pub hint: Option<String>, pub link: Option<String>, pub client: TdClientChange,
        pub answered: bool, pub phone: bool, pub got_link: bool, pub restart: bool, pub approve: bool,
    }
    pub struct TdChoice<'a> {
        pub android: bool, pub configured: bool, pub connect: bool, pub off: &'a str,
        pub on: i64, pub syncing: bool, pub was: bool, pub saved: &'a str, pub remember: bool,
    }
    pub struct TdAnswer {
        pub action: TdAction, pub link: String, pub response: String,
    }
    pub struct TdDelivery {
        pub client: i64, pub closed: bool,
    }
    pub struct TdPresence {
        pub online: bool, pub seen: Option<i64>, pub rough: Option<LinkedRough>,
    }
    pub struct TdFace<'a> {
        pub id: &'a str, pub picture: &'a str, pub phone: &'a str,
    }
    pub struct TdNumber {
        pub key: String, pub who: String,
    }
    pub struct TdChanges {
        pub reset: Vec<String>, pub numbers: Vec<TdNumber>, pub files: Vec<String>, pub presence: bool,
    }
}

/// A release only opens the pinned download. The host resolves each
/// platform's actual library location when the corresponding step is reached.
pub fn libraries(os: &str, release: bool, fetched: bool) -> Vec<TdLibrary> {
    use TdLibrary::*;
    let mut paths = Vec::new();
    if fetched {
        paths.push(Download);
    }
    if !release {
        match os {
            "macos" => paths.extend([Framework, Checkout]),
            "android" => paths.push(Android),
            _ => {}
        }
    }
    paths
}

pub fn settings() -> TdSettings {
    TdSettings {
        used: "tg_used".into(),
        was: Approval::WAS_IN.into(),
        saved: Approval::IN_ON.into(),
        kind: Approval::KIND.into(),
        retry: Approval::AGAIN,
        tries: Approval::TRIES,
        patience: Approval::PATIENCE,
        closing: 10_000,
        // TDLib takes fractional seconds. Yield regularly so a flood of updates
        // does not keep a waiting shutdown from running.
        wait: 1.0,
        after_close: 0.02,
        batch: 64,
        stop: 3_000,
        close: json!({"@type":"close"}).to_string(),
        quiet: json!({"@type":"setLogVerbosityLevel","new_verbosity_level":1}).to_string(),
        reactions: ["❤️", "👍", "👎", "🤣", "😱", "😢", "🙏", "🔥", "🎉"].map(String::from).into(),
    }
}

pub fn view(input: TdInput) -> TdView {
    let stage = input.stage.as_ref();
    let link = input.link.filter(|v| !v.is_empty()).map(String::from);
    let ready = input.state == "ready";
    let step = stage.and_then(|s| s.step);
    let detail = |s: &String| (!s.is_empty()).then(|| s.clone());
    TdView {
        step: step.filter(|_| input.state == "signingIn"),
        code_by: stage.and_then(|s| s.code_by),
        code_to: stage.and_then(|s| detail(&s.code_to)),
        hint: stage.and_then(|s| detail(&s.hint)),
        client: if input.was_closed || !stage.is_some_and(|s| s.closed) {
            TdClientChange::Keep
        } else if input.signing {
            TdClientChange::Replace
        } else {
            TdClientChange::Close
        },
        answered: stage.is_some_and(|s| !s.waits),
        phone: step == Some(LinkedStep::Phone),
        got_link: link.is_some() || input.failed || input.standing == Some(LinkedStanding::Ready),
        link,
        restart: input.client && !ready,
        approve: ready,
    }
}

pub fn choice(c: TdChoice) -> HelpChoice {
    sign_in_choice(c.android && c.configured && c.connect, c.off == "hand", c.on, c.syncing, c.was, c.saved, c.remember)
}

pub fn approval(sealed: bool, own: bool, me: Option<&str>, peer: &str, kind: &str, hello: &str) -> TdApproval {
    if !sealed || !own || me != Some(peer) {
        return TdApproval::Ignore;
    }
    match kind {
        Approval::KIND => TdApproval::Heard,
        _ if kind == hello => TdApproval::Say,
        _ => TdApproval::Ignore,
    }
}

pub fn answer(raw: &str, ready: bool, account: Option<&str>) -> TdAnswer {
    let body: Value = serde_json::from_str(raw).unwrap_or_default();
    let what = body.get("what").filter(|v| v.is_object()).unwrap_or(&body);
    match what["dir"].as_str() {
        Some("status") => TdAnswer { action: TdAction::Status, link: String::new(), response: json!({"ready":ready,"account":account}).to_string() },
        Some("approve") => TdAnswer {
            action: TdAction::Approve,
            link: what["link"].as_str().unwrap_or_default().into(),
            response: json!({"approved":true}).to_string(),
        },
        _ => TdAnswer { action: TdAction::Ignore, link: String::new(), response: String::new() },
    }
}

pub fn failure(words: Option<&str>) -> TdFailure {
    match words {
        Some("CHAT_WRITE_FORBIDDEN" | "USER_IS_BLOCKED") => TdFailure::Denied,
        Some("") => TdFailure::Refused,
        Some(v) if LinkedTrouble::of_telegram(v) == Some(LinkedTrouble::Wait) => TdFailure::Wait,
        _ => TdFailure::Text,
    }
}

pub fn delivery(raw: &str) -> Option<TdDelivery> {
    let line: Value = serde_json::from_str(raw).ok()?;
    Some(TdDelivery {
        client: line["@client_id"].as_i64()?,
        closed: line["@type"] == "updateAuthorizationState" && line["authorization_state"]["@type"] == "authorizationStateClosed",
    })
}

pub fn mark(path: &str, folder: &str, resolved: Option<&str>, marked: bool) -> TdMark {
    if marked {
        return TdMark::Skip;
    }
    let path = path.replace('\\', "/");
    let inside = |dir: &str| path.starts_with(&format!("{}/", dir.replace('\\', "/")));
    if inside(folder) || resolved.is_some_and(inside) {
        TdMark::Mark
    } else if resolved.is_none() {
        TdMark::Resolve
    } else {
        TdMark::Skip
    }
}

pub fn key(number: &str) -> String {
    let end = number.char_indices().rev().nth(9).map_or(0, |(i, _)| i);
    number[end..].into()
}

pub fn presence(it: &LinkedSeen, now: i64) -> TdPresence {
    let online = it.online && it.at.is_none_or(|at| at > now);
    TdPresence { online, seen: it.at.filter(|_| !online), rough: it.rough }
}

pub fn changes(faces: Vec<TdFace>, files: Vec<&str>, seen: &[LinkedSeen], old: &[Option<LinkedSeen>], whole: bool, now: i64) -> TdChanges {
    let mut reset = vec![];
    let mut numbers = vec![];
    for face in faces {
        if face.picture.is_empty() {
            reset.push(face.id.into());
        }
        if face.phone.chars().count() > 7 {
            numbers.push(TdNumber { key: key(face.phone), who: face.id.into() });
        }
    }
    let files = files.into_iter().filter(|p| !crate::shared_files::screen::files_drawn(p)).map(Into::into).collect();
    let changed =
        whole || seen.len() != old.len() || old.iter().zip(seen).any(|(was, it)| was.as_ref().is_none_or(|v| presence(v, now) != presence(it, now)));
    TdChanges { reset, numbers, files, presence: changed }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_our_account_can_start_an_approval() {
        let kind = Approval::KIND;
        assert_eq!(approval(true, true, Some("a"), "a", kind, "here"), TdApproval::Heard);
        assert_eq!(approval(true, true, Some("a"), "a", "here", "here"), TdApproval::Say);
        assert_eq!(approval(true, true, Some("a"), "b", kind, "here"), TdApproval::Ignore);
        assert_eq!(approval(false, true, Some("a"), "a", kind, "here"), TdApproval::Ignore);
        assert_eq!(approval(true, false, Some("a"), "a", kind, "here"), TdApproval::Ignore);
        assert_eq!(answer(r#"{"what":{"dir":"approve","link":"tg://login?token=a"}}"#, true, None).link, "tg://login?token=a");
    }
    /// v0.16.6 native client loop and library search with stand-in paths.
    #[test]
    fn native_receiver_yields_and_tries_libraries_in_order() {
        use TdLibrary::*;
        let timing = settings();
        assert_eq!((timing.wait, timing.after_close, timing.batch), (1.0, 0.02, 64));
        for os in ["macos", "android", "windows"] {
            assert!(libraries(os, true, false).is_empty());
            assert_eq!(libraries(os, true, true), [Download]);
        }
        assert_eq!(libraries("macos", false, true), [Download, Framework, Checkout]);
        assert_eq!(libraries("android", false, true), [Download, Android]);
        assert_eq!(libraries("windows", false, true), [Download]);
    }

    #[test]
    fn delivery_is_per_client_and_closes_only_at_the_end() {
        assert!(delivery(r#"{"@type":"updateAuthorizationState"}"#).is_none());
        let row =
            delivery(r#"{"@client_id":4,"@type":"updateAuthorizationState","authorization_state":{"@type":"authorizationStateClosed"}}"#).unwrap();
        assert_eq!(row, TdDelivery { client: 4, closed: true });
        assert_eq!(failure(Some("FLOOD_WAIT_10")), TdFailure::Wait);
        assert_eq!(failure(Some("CHAT_WRITE_FORBIDDEN")), TdFailure::Denied);
    }
    #[test]
    fn expiry_and_symlink_rules() {
        let at = LinkedSeen { who: "x".into(), online: true, at: Some(5), rough: None };
        assert!(presence(&at, 4).online);
        assert_eq!(presence(&at, 5).seen, Some(5));
        assert_eq!(key("+441234567890"), "1234567890");
        assert_eq!(mark("/data/files/one", "/data/files", None, false), TdMark::Mark);
        assert_eq!(mark("/real/one", "/data/files", Some("/real"), false), TdMark::Mark);
        assert_eq!(mark("/data/files2/a", "/data/files", Some("/real"), false), TdMark::Skip);
    }
}

// Matrix's browser bridge is exercised in inbox_matrix_test.dart:224, including
// an unrelated request to the same local port with another person's token.
wire! {
    pub struct MatrixRedirect {
        pub path: String, pub url: String, pub wait_ms: i64,
    }
    pub struct MatrixCallback {
        pub status: u32, pub token: Option<String>,
    }
    pub struct MatrixDirect<'a> {
        pub id: &'a str, pub ready: bool, pub room: bool, pub stranger: bool, pub hidden: bool,
        pub same: bool,
    }
}
names! {
    pub enum MatrixDestination { Start, Open, Refuse }
}
pub fn redirect(port: u32) -> MatrixRedirect {
    let path = format!("/{}", crate::files::hex(&crate::crypto::random::<16>()));
    MatrixRedirect { url: format!("http://127.0.0.1:{port}{path}"), path, wait_ms: 600_000 }
}
pub fn callback(expected: &str, path: &str, token: Option<&str>) -> MatrixCallback {
    if expected != path {
        return MatrixCallback { status: 404, token: None };
    }
    MatrixCallback { status: 200, token: token.filter(|s| !s.is_empty()).map(Into::into) }
}
pub fn direct(c: MatrixDirect) -> MatrixDestination {
    if c.id.starts_with('@') {
        MatrixDestination::Start
    } else if c.ready && !c.room && !c.stranger && !c.hidden && c.same {
        MatrixDestination::Open
    } else {
        MatrixDestination::Refuse
    }
}

#[cfg(test)]
mod matrix_tests {
    use super::*;
    #[test]
    fn only_the_exact_callback_releases_a_nonempty_token() {
        let route = redirect(526);
        assert!(route.url.starts_with("http://127.0.0.1:526/"));
        assert_eq!(route.path.len(), 33);
        assert_eq!(callback(&route.path, "/", Some("wrong")), MatrixCallback { status: 404, token: None });
        assert!(callback(&route.path, &route.path, Some("")).token.is_none());
        assert_eq!(callback(&route.path, &route.path, Some("tok-123")).token.as_deref(), Some("tok-123"));
    }
}

// Phone sign-in projections. See inbox_signal_test.dart:130 and
// inbox_whatsapp_test.dart:199, including the first QR of a second round.
wire! {
    pub struct PhoneLink {
        pub prompt: bool, pub answered: bool, pub link: Option<String>, pub code: Option<String>,
    }
    pub struct SignalSource {
        pub path: String, pub directory: bool,
    }
}

pub fn phone(state: &str, signing: Option<crate::helpers::LinkedSigning>, failed: bool) -> PhoneLink {
    let signing_missing = signing.is_none();
    let (link, code) = signing.map(|s| (Some(s.link).filter(|v| !v.is_empty()), Some(s.code).filter(|v| !v.is_empty()))).unwrap_or_default();
    PhoneLink { prompt: matches!(state, "signedOut" | "signingIn"), answered: failed || signing_missing || code.is_some(), link, code }
}

// Signal writes its store and log before the device is linked. Only the
// account's chat file and avatars count as evidence of a previous session.
pub fn signal_sources(dir: &str) -> Vec<SignalSource> {
    vec![SignalSource { path: format!("{dir}/chats.json"), directory: false }, SignalSource { path: format!("{dir}/avatars"), directory: true }]
}

pub fn portable(jid: Option<&str>) -> Option<String> {
    jid.map(|s| s.split(['@', ':']).next().unwrap_or_default().to_owned())
}

#[cfg(test)]
mod phone_tests {
    use super::*;
    use crate::helpers::LinkedSigning;

    #[test]
    fn linking_waits_for_a_code_only_during_an_unanswered_attempt() {
        for (state, prompt) in [("signedOut", true), ("signingIn", true), ("unavailable", false), ("ready", false)] {
            assert_eq!(phone(state, None, false).prompt, prompt);
        }
        for failed in [false, true] {
            assert!(phone("signedOut", None, failed).answered);
            let mut sign = LinkedSigning::begun();
            sign.link = "sgnl://linkdevice?uuid=abc".into();
            let shown = phone("signingIn", Some(sign.clone()), failed);
            assert_eq!(shown.answered, failed);
            assert_eq!(shown.link, Some(sign.link.clone()));
            assert_eq!(shown.code, None);
            sign.code = "ABCD-EFGH".into();
            let shown = phone("signingIn", Some(sign), failed);
            assert!(shown.answered);
            assert_eq!(shown.code.as_deref(), Some("ABCD-EFGH"));
        }
    }

    #[test]
    fn portable_id_and_local_evidence_match_older_accounts() {
        assert!(portable(None).is_none());
        for (jid, id) in
            [("", ""), ("1555", "1555"), ("1555@s.whatsapp.net", "1555"), ("1555:4@s.whatsapp.net", "1555"), ("a@domain:sub", "a"), (":2@host", "")]
        {
            assert_eq!(portable(Some(jid)).as_deref(), Some(id));
        }
        assert_eq!(
            signal_sources("data"),
            [SignalSource { path: "data/chats.json".into(), directory: false }, SignalSource { path: "data/avatars".into(), directory: true },]
        );
    }
}
