//! Decisions a sign-in window makes. The host owns text controllers, navigation and opening other apps.
use crate::text::units;
use crate::{calls, names, wire};

names! {
    pub enum LoginWay { Code, Page, Browser }
    pub enum LoginStage { Error, Check, Approved, Who, App, Scan }
    pub enum LoginArrival { Leave, Passcode, Stay }
}

wire! {
    pub struct LoginOfferInput<'a> {
        pub service: &'a str,
        pub client: &'a str,
        pub supports_code: bool,
        pub has_app: bool,
        pub has_page: bool,
        pub pages: bool,
        pub ready: bool,
        pub own_session: bool,
        pub workspaces: bool,
        pub passcode: bool,
    }
    pub struct LoginOffer {
        pub computer: bool, pub code: bool, pub page: bool,
        pub extension_available: bool, pub from_computer: bool, pub waits: bool,
        pub method: LoginWay, pub warning: LoginWay, pub add_workspace: bool,
        pub passcode_pattern: Option<String>,
    }
    pub struct LoginChoice { pub leave: bool, pub stop: bool, pub begin: bool }
    pub struct LoginFields {
        pub busy: bool, pub complete: bool, pub got: bool, pub pasted: bool, pub synced: bool,
        pub ready: bool, pub workspaces: bool, pub agreed: bool, pub method: LoginWay,
        pub alone: bool, pub from_computer: bool, pub computer: bool, pub extension_available: bool,
    }
    pub struct LoginForm {
        pub page: bool, pub finish: bool, pub paste: bool, pub use_synced: bool,
        pub error: bool, pub leave: bool, pub suggest: bool, pub wait: bool,
    }
    pub struct LoginCode { pub stage: LoginStage, pub other: bool }
    pub struct LoginTelegram {
        pub step: String, pub field: String, pub first: bool, pub phone: bool, pub scan: bool,
        pub request: bool, pub restart: bool, pub update: bool, pub leave: bool,
    }
    pub struct LoginLaunch { pub apps: Vec<String>, pub link: String, pub clipboard: String }
    pub struct LoginDevice { pub phone: bool, pub scan: bool, pub app: Option<String> }
    pub struct LoginPairing {
        pub begin: bool, pub draw: bool, pub share: bool, pub code_first: bool, pub phone: bool,
    }
    pub struct LoginWindow { pub leave: bool, pub cancel: bool, pub waiting: bool, pub unavailable: bool }
    pub struct LoginShare { pub refresh: bool, pub computer: bool, pub share: bool, pub done: bool }
}

fn number_step(step: &str) -> &str {
    if step == "elsewhere" { "phone" } else { step }
}

calls! {
    now {
        pub fn login_offer(input: LoginOfferInput) -> LoginOffer {
            let LoginOfferInput { service, client, supports_code, has_app, has_page, pages, ready, own_session, workspaces, passcode } = input;
            let computer = !matches!(client, "android" | "iphone");
            let code = supports_code && (computer || client == "android" && has_app);
            let page = has_page && pages;
            let from_computer = client == "android" && !supports_code;
            let method = if code { LoginWay::Code } else if page { LoginWay::Page } else { LoginWay::Browser };
            LoginOffer {
                computer, code, page, from_computer, waits: from_computer && !ready, method,
                extension_available: matches!(service, "messenger" | "instagram" | "discord" | "twitter" | "slack"),
                warning: if !ready { method } else if own_session { LoginWay::Code } else { LoginWay::Browser },
                add_workspace: workspaces && ready,
                passcode_pattern: passcode.then(|| r"^[0-9]{4}$".into()),
            }
        }
        /// A synced sign-in can finish while the user is reading a warning or choosing another way.
        pub fn login_choose(ready: bool, supports_code: bool, previous: LoginWay, next: LoginWay) -> LoginChoice {
            let leave = ready && supports_code;
            LoginChoice {
                leave, stop: !leave && previous == LoginWay::Code && next != LoginWay::Code,
                begin: !leave && next == LoginWay::Code,
            }
        }
        pub fn login_incoming(ready: bool, passcode: bool, finishing: bool) -> LoginArrival {
            if ready { LoginArrival::Leave }
            else if passcode && !finishing { LoginArrival::Passcode }
            else { LoginArrival::Stay }
        }
        /// The host reports field presence and validity. No field contents are needed here.
        pub fn login_form(fields: LoginFields) -> LoginForm {
            let enabled = !fields.busy && fields.complete;
            LoginForm {
                page: fields.agreed && fields.method == LoginWay::Page && !fields.got,
                finish: enabled && fields.got,
                paste: enabled && fields.pasted,
                use_synced: enabled && fields.synced,
                error: !fields.ready || fields.workspaces,
                leave: fields.agreed && fields.method == LoginWay::Code && fields.ready,
                suggest: fields.computer && fields.extension_available && !fields.synced,
                wait: fields.from_computer && !fields.alone,
            }
        }
        /// A retryable failure reopens the choice, even after approval has begun.
        pub fn login_code(error: bool, again: bool, who: bool, approved: bool, check: bool, app: bool, drawn: bool) -> LoginCode {
            let stage = if error { LoginStage::Error }
                else if check { LoginStage::Check }
                else if approved { LoginStage::Approved }
                else if who { LoginStage::Who }
                else if app && !drawn { LoginStage::App }
                else { LoginStage::Scan };
            LoginCode { stage, other: if error { again } else { !who && !approved && !check } }
        }
        pub fn login_telegram(
            step: &str, shown: &str, ready: bool, by_code: bool, asked: bool, remote: bool, phone_ready: bool,
        ) -> LoginTelegram {
            // The closing window keeps the last prompt. Commands still follow Telegram's current step.
            let visible = if ready { shown } else { step };
            let first = number_step(visible) == "phone" || visible == "none" && by_code;
            LoginTelegram {
                step: visible.into(), field: number_step(step).into(), first,
                phone: remote && phone_ready && first, scan: by_code && first,
                request: by_code && !asked && step == "phone",
                restart: !by_code && step == "elsewhere",
                update: !ready && step != shown, leave: ready,
            }
        }
        pub fn login_error(message: &str) -> String {
            let text = message.strip_prefix("PlatformException(")
                .and_then(|s| s.strip_suffix(')'))
                .and_then(|s| s.split_once(','))
                .and_then(|(_, rest)| rest.strip_prefix(' '))
                .and_then(|s| s.split_once(", "))
                .map(|(words, _)| words)
                .unwrap_or(message);
            text.strip_prefix("Bad state: ").unwrap_or(text).to_owned()
        }
        /// Distinguish an empty server, which Matrix accepts, from an incomplete form.
        pub fn login_matrix(server: &str, user: &str, has_password: bool) -> Option<String> {
            if units::trim(user).is_empty() || !has_password { return None; }
            Some(if units::trim(server).is_empty() && units::trim(user).starts_with('@') { user } else { server }.to_owned())
        }
        pub fn login_window(state: &str, active: bool) -> LoginWindow {
            let signing = state == "signingIn";
            LoginWindow {
                leave: active && state == "ready", cancel: signing, waiting: active && signing,
                unavailable: state == "unavailable",
            }
        }
        pub fn login_device(client: &str, app: Option<&str>) -> LoginDevice {
            let phone = client == "android";
            LoginDevice { phone, scan: client == "desktop", app: app.filter(|_| phone).map(str::to_owned) }
        }
        pub fn login_pairing(
            phone: bool, by_number: bool, drawn: bool, qr: bool, code: bool, available: bool,
        ) -> LoginPairing {
            LoginPairing {
                begin: !by_number, draw: !qr, share: qr && available, code_first: phone && code,
                phone: phone && !drawn,
            }
        }
        pub fn login_number(current: &str, suggested: Option<&str>) -> Option<String> {
            suggested.filter(|s| current.is_empty() && s.starts_with('+')).map(str::to_owned)
        }
        pub fn login_whatsapp(code: &str) -> LoginLaunch {
            LoginLaunch {
                apps: vec!["com.whatsapp".into(), "com.whatsapp.w4b".into()],
                link: "https://wa.me/settings/linked_devices".into(),
                clipboard: code.replace('-', ""),
            }
        }
        pub fn login_signal() -> LoginLaunch {
            LoginLaunch {
                apps: vec!["org.thoughtcrime.securesms".into()],
                link: "sgnl://linkdevice".into(),
                clipboard: String::new(),
            }
        }
        pub fn login_share(
            closed: bool, code: bool, asking: bool, sharing: bool, open: bool, linked: bool,
        ) -> LoginShare {
            LoginShare {
                refresh: !closed && code && open, computer: !closed && code && !asking,
                share: !closed && !sharing, done: !closed && linked && open,
            }
        }
        pub fn login_ask(pending: Vec<&str>, raised: Vec<&str>) -> Option<u32> {
            pending.iter().position(|a| !raised.contains(a)).map(|i| i as u32)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn methods_follow_the_host_and_current_session() {
        let discord = |client, app| {
            login_offer(LoginOfferInput {
                service: "discord",
                client,
                supports_code: true,
                has_app: app,
                has_page: false,
                pages: true,
                ready: false,
                own_session: false,
                workspaces: false,
                passcode: false,
            })
        };
        assert_eq!(discord("desktop", false).method, LoginWay::Code);
        assert_eq!(discord("android", true).method, LoginWay::Code);
        assert_eq!(discord("android", false).method, LoginWay::Browser);
        assert_eq!(discord("iphone", true).method, LoginWay::Browser);
        assert!(!discord("android", false).waits);
        let slack = login_offer(LoginOfferInput {
            service: "slack",
            client: "android",
            supports_code: false,
            has_app: false,
            has_page: true,
            pages: true,
            ready: true,
            own_session: false,
            workspaces: true,
            passcode: false,
        });
        assert!(slack.add_workspace && !slack.waits);
        assert_eq!(slack.method, LoginWay::Page);
        assert_eq!(slack.warning, LoginWay::Browser);
        assert!(login_choose(true, true, LoginWay::Code, LoginWay::Browser).leave);
        assert!(login_choose(false, true, LoginWay::Code, LoginWay::Browser).stop);
    }

    #[test]
    fn approval_and_retries() {
        let approved = login_code(false, true, true, true, true, false, false);
        assert_eq!(approved.stage, LoginStage::Check);
        assert!(!approved.other);
        assert!(login_code(true, true, true, true, true, false, false).other);
        assert!(!login_code(true, false, false, false, false, false, false).other);
        assert_eq!(login_ask(vec!["b", "a", "c"], vec!["b", "c"]), Some(1));
        assert_eq!(login_ask(vec!["a"], vec!["a"]), None);
    }

    #[test]
    fn changing_methods_restarts_only_the_pending_scan() {
        let page = login_telegram("elsewhere", "phone", false, false, true, true, true);
        assert!(page.restart && page.update && page.phone && !page.scan);
        assert_eq!(page.field, "phone");
        let ending = login_telegram("none", "password", true, true, true, true, true);
        assert!(ending.leave && !ending.update && !ending.first);
        assert_eq!(ending.step, "password");
        assert_eq!(login_error("PlatformException(failed, Bad state: no, details)"), "no");
    }

    #[test]
    fn input_and_pairing() {
        let mut fields = LoginFields {
            busy: false,
            complete: false,
            got: true,
            pasted: true,
            synced: true,
            ready: false,
            workspaces: false,
            agreed: true,
            method: LoginWay::Page,
            alone: false,
            from_computer: true,
            computer: false,
            extension_available: true,
        };
        let incomplete = login_form(fields.clone());
        assert!(!incomplete.finish && !incomplete.paste && !incomplete.use_synced);
        fields.complete = true;
        let complete = login_form(fields);
        assert!(complete.wait && complete.finish && complete.paste && complete.use_synced);
        assert!(!complete.page && !complete.suggest);
        assert_eq!(login_matrix("", " @name:host ", true).as_deref(), Some(" @name:host "));
        assert_eq!(login_matrix("elsewhere", "@name:host", true).as_deref(), Some("elsewhere"));
        assert_eq!(login_matrix("", "name", true).as_deref(), Some(""));
        assert!(login_matrix("host", " ", true).is_none());
        assert!(login_number("12", Some("+123")).is_none());
        assert_eq!(login_whatsapp("ABCD-EFGH").clipboard, "ABCDEFGH");
        let closed = login_share(true, true, false, false, true, true);
        assert!(!closed.share && !closed.computer && !closed.refresh && !closed.done);
    }
}
