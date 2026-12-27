//! Browser sessions and helper effects, including a legacy LinkedIn cleanup entry.
//! Before traces in test/inbox/inbox_account_helper_test.dart cover cookie selection,
//! page and synced sign-ins, passcodes, session removal and Slack account identities.
use crate::helpers::{LinkedSigning, LinkedTrouble};
use crate::linked::start::{LinkedOffer, linked_destination, linked_offer};
use crate::linked::{LinkedRefusal, LinkedService};
use crate::{names, wire};

names! {
    pub enum HelperIntent { Inspect, Begin, End, Update, Refresh, Forget, Login }
    pub enum HelperCode { Keep, Start, Leave, Show, Clear, Unavailable, Stopped, Refused }
    pub enum HelperLookup { User, Person, Member, Server }
}
wire! {
    pub struct HelperOffer {
        pub offer: LinkedOffer,
        pub taken: Option<Vec<String>>,
        pub voice: bool,
        pub timeline: bool,
        pub lookup: Option<HelperLookup>,
        pub off: String,
        pub hidden: String,
    }
    pub struct HelperSession<'a> {
        pub intent: HelperIntent, pub state: &'a str, pub was: Option<&'a str>, pub available: bool,
        pub disposed: bool, pub has_code: bool, pub failed: bool, pub has_error: bool,
        pub news: bool, pub signing: Option<LinkedSigning>, pub previous_signing: bool,
        pub why: Option<LinkedTrouble>, pub own: bool, pub waits: bool, pub share: bool, pub success: bool,
    }
    pub struct HelperResult {
        pub state: String, pub code: HelperCode, pub link: Option<String>, pub who: Option<String>,
        pub agreed: bool, pub check: Option<String>, pub retry: bool,
        pub own: bool, pub waits: bool, pub clear_wait: bool, pub credentials: bool, pub removed: bool,
        pub unshare: bool, pub share: bool, pub missing: bool, pub session: bool,
    }
    pub struct HelperDestination<'a> {
        pub disposed: bool, pub ready: bool, pub revoked: bool, pub away: bool,
        pub writes: Option<bool>, pub target: Option<&'a str>, pub deleted: bool,
    }
}

pub fn offer(network: Option<LinkedService>) -> HelperOffer {
    use LinkedService::*;
    let offer = network.and_then(linked_offer).unwrap_or_else(|| LinkedOffer {
        id: "linkedin".into(),
        url: "https://www.linkedin.com/messaging/".into(),
        needed: vec!["li_at".into(), "JSESSIONID".into()],
        optional: vec![],
        passcode: false,
        by_code: false,
        workspaces: false,
        threads: false,
        presence: false,
        features: vec![],
    });
    HelperOffer {
        taken: network.map(|_| offer.needed.iter().chain(&offer.optional).cloned().collect()),
        voice: network == Some(Discord),
        timeline: network == Some(Slack),
        lookup: match network {
            Some(Instagram | Twitter) => Some(HelperLookup::User),
            Some(Messenger) => Some(HelperLookup::Person),
            Some(Slack) => Some(HelperLookup::Member),
            Some(Discord) => Some(HelperLookup::Server),
            _ => None,
        },
        off: format!("{}_workspaces_off", offer.id),
        hidden: format!("{}_workspaces_hidden", offer.id),
        offer,
    }
}

pub fn session(q: HelperSession) -> HelperResult {
    use HelperCode::*;
    use HelperIntent::*;
    let ready = q.state == "ready";
    let own = q.own && ready;
    let mut result = HelperResult {
        state: q.state.into(),
        code: Keep,
        link: None,
        who: None,
        agreed: false,
        check: None,
        retry: true,
        own,
        waits: q.waits && q.state == "signedOut",
        clear_wait: ready,
        credentials: matches!(q.state, "signingIn" | "signedOut"),
        removed: q.was == Some("ready") && q.state == "signedOut" && q.why == Some(LinkedTrouble::Removed),
        unshare: q.intent == Forget && q.share && !own && !q.has_code,
        share: q.intent == Login && q.success && q.share,
        missing: q.intent == Login && !q.success && !q.available && !q.has_error,
        session: ready,
    };
    match q.intent {
        Begin if !q.disposed && !ready => {
            if q.available {
                result.state = "signingIn".into();
                result.code = Start;
            } else if q.state == "unavailable" && q.has_error {
                result.code = Unavailable;
            } else {
                result.code = Stopped;
            }
        }
        End if !q.disposed && q.has_code => {
            result.code = Leave;
            if q.state == "signingIn" {
                result.state = if q.available { "signedOut" } else { "unavailable" }.into();
            }
        }
        Update | Refresh if q.has_code && !q.failed && q.news && (q.intent == Update || ready || q.previous_signing) => {
            if ready {
                result.code = Clear;
            } else if let Some(s) = q.signing {
                result.code = Show;
                result.link = (!s.link.is_empty()).then_some(s.link);
                result.who = s.scanned.then_some(s.who);
                result.agreed = s.agreed;
                result.check = (!s.page.is_empty()).then_some(s.page);
            } else {
                result.retry = q.why != Some(LinkedTrouble::Wait);
                result.code = if q.why.is_some() { Refused } else { Stopped };
            }
        }
        Login if q.state == "signingIn" => result.state = "signedOut".into(),
        _ => {}
    }
    result
}

pub fn destination(q: HelperDestination) -> Option<LinkedRefusal> {
    linked_destination(!q.disposed && q.ready && !q.revoked, q.away || q.writes != Some(false), q.target, q.deleted)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn user(intent: HelperIntent) -> HelperSession<'static> {
        HelperSession {
            intent,
            state: "signingIn",
            was: None,
            available: true,
            disposed: false,
            has_code: true,
            failed: false,
            has_error: false,
            news: true,
            signing: None,
            previous_signing: true,
            why: None,
            own: false,
            waits: false,
            share: true,
            success: false,
        }
    }
    #[test]
    fn current_and_legacy_cookie_selection() {
        let legacy = offer(None);
        assert_eq!(legacy.offer.id, "linkedin");
        assert_eq!(legacy.offer.needed, ["li_at", "JSESSIONID"]);
        assert_eq!(legacy.taken, None);
        let discord = offer(Some(LinkedService::Discord));
        assert!(discord.voice && discord.offer.by_code);
        assert_eq!(discord.off, "discord_workspaces_off");
    }
    #[test]
    fn local_code_sessions_do_not_sign_out_other_devices() {
        let own = HelperSession { own: true, state: "ready", has_code: false, ..user(HelperIntent::Forget) };
        assert!(!session(own).unshare);
        assert!(!session(user(HelperIntent::Forget)).unshare);
        assert!(session(HelperSession { has_code: false, ..user(HelperIntent::Forget) }).unshare);
        let waiting = session(HelperSession { why: Some(LinkedTrouble::Wait), ..user(HelperIntent::Refresh) });
        assert_eq!(waiting.code, HelperCode::Refused);
        assert!(!waiting.retry);
        let done = session(HelperSession { state: "ready", ..user(HelperIntent::Refresh) });
        assert_eq!(done.code, HelperCode::Clear);
        assert!(done.clear_wait);
    }
    #[test]
    fn close_and_reopen_are_distinct_from_revocation() {
        let closed = session(HelperSession { available: false, ..user(HelperIntent::End) });
        assert_eq!(closed.state, "unavailable");
        let gone =
            session(HelperSession { was: Some("ready"), state: "signedOut", why: Some(LinkedTrouble::Removed), ..user(HelperIntent::Refresh) });
        assert!(gone.removed);
        assert!(!session(HelperSession { success: true, share: false, ..user(HelperIntent::Login) }).share);
    }
}
