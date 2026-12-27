//! Which services Connect and Settings offer, and how to summarize their state.
use super::MINUTE;
use crate::{calls, names, wire};

names! {
    pub enum LoginStatus { Soon, Download, Ready, Signing, Passcode, SignedOut, Setup, Unavailable }
    pub enum LoginPluginHint { Unavailable, Summary, OtherDevice, None }
    pub enum LoginNews { Hide, Account, Summary }
}

wire! {
    pub struct LoginWorkspaceChoice { pub synced: bool, pub hidden: bool }
    pub struct LoginApp { pub id: String, pub name: String }
    pub struct LoginCandidate { pub app: LoginApp, pub available: bool, pub ready: bool }
    pub struct LoginConnect { pub install: bool, pub skip: bool, pub unavailable: bool }
    pub struct LoginNetwork {
        pub official: bool, pub soon: bool, pub enabled: bool, pub state: String,
        pub can_ping: bool, pub wanting: bool, pub fetching: bool,
        pub finish: bool, pub troubled: bool, pub error: bool,
    }
    pub struct LoginGroups {
        pub connected: Vec<u32>, pub off: Vec<u32>, pub plugins: Vec<u32>,
        pub soon: Vec<u32>, pub checks: bool,
    }
    pub struct LoginCard {
        pub toggle: bool, pub show: bool, pub footer: bool, pub confirm: bool,
        pub publish: bool, pub mark: bool, pub signed_out: bool,
        pub display: LoginStatus, pub summary: LoginStatus, pub news: LoginNews,
    }
    pub struct LoginLink { pub state: String, pub checked: Option<i64> }
    pub struct LoginHealth { pub online: u32, pub total: u32, pub worst: String, pub oldest: Option<i64> }
    pub struct LoginClock { pub hours: bool, pub count: i64 }
}

impl LoginNetwork {
    fn summary(&self) -> LoginStatus {
        if self.soon {
            return LoginStatus::Soon;
        }
        if self.fetching {
            return LoginStatus::Download;
        }
        match self.state.as_str() {
            "ready" => LoginStatus::Ready,
            "signingIn" => LoginStatus::Signing,
            "unavailable" if self.wanting => LoginStatus::Setup,
            "unavailable" => LoginStatus::Unavailable,
            _ if self.finish => LoginStatus::Passcode,
            _ => LoginStatus::SignedOut,
        }
    }
}

calls! {
    now {
        pub fn login_on_desktop(computer: bool, browser: bool) -> bool { computer && !browser }
        pub fn login_plugin_hint(available: bool, enabled: bool, android: bool, elsewhere: bool) -> LoginPluginHint {
            if !available { LoginPluginHint::Unavailable }
            else if enabled { LoginPluginHint::Summary }
            else if android && elsewhere { LoginPluginHint::OtherDevice }
            else { LoginPluginHint::None }
        }
        pub fn login_workspace_picker(choose: bool, ready: bool) -> bool { choose && ready }
        /// An unsynced server is absent from the rail even when its previous hidden flag is set.
        pub fn login_workspace_rows(rows: Vec<LoginWorkspaceChoice>) -> Vec<LoginWorkspaceChoice> {
            rows.into_iter().map(|mut row| {
                row.hidden &= row.synced;
                row
            }).collect()
        }
        pub fn login_apps(known: Vec<LoginApp>, networks: Vec<LoginCandidate>, texts: &str) -> Vec<LoginApp> {
            let here = |n: &LoginCandidate| n.available || n.ready;
            let mut apps: Vec<_> = known.iter()
                .filter(|k| k.id == texts || networks.iter().any(|n| n.app.id == k.id && here(n)))
                .cloned().collect();
            apps.extend(networks.into_iter().filter(|n| here(n) && !known.iter().any(|k| k.id == n.app.id)).map(|n| n.app));
            apps
        }
        pub fn login_connect(enabled: bool, state: &str) -> LoginConnect {
            let unavailable = state == "unavailable";
            LoginConnect { install: !enabled || unavailable, skip: state == "ready", unavailable }
        }
        /// The official list comes first. Each group keeps Settings' order.
        pub fn login_groups(networks: Vec<LoginNetwork>) -> LoginGroups {
            let mut groups = LoginGroups {
                connected: Vec::new(), off: Vec::new(), plugins: Vec::new(), soon: Vec::new(), checks: false,
            };
            for (index, n) in networks.iter().enumerate() {
                let i = index as u32;
                if !n.official && n.soon {
                    groups.soon.push(i);
                } else if n.state == "ready" || n.official && n.state == "signingIn" {
                    groups.connected.push(i);
                    groups.checks |= n.state == "ready" && n.can_ping;
                } else if n.official {
                    groups.off.push(i);
                } else {
                    groups.plugins.push(i);
                }
            }
            groups
        }
        pub fn login_card(network: LoginNetwork) -> LoginCard {
            let n = network;
            let plugin = !n.official && !n.soon;
            let ready = n.state == "ready";
            let signed_out = n.enabled && !n.soon && n.state == "signedOut" && n.error;
            let absent = n.state == "unavailable" && !n.wanting && !n.fetching;
            let summary = n.summary();
            // Refreshing a helper need not hide a live account's sign-out action.
            let display = if !n.soon && ready { LoginStatus::Ready } else { summary };
            let news = match summary {
                LoginStatus::Soon | LoginStatus::SignedOut => LoginNews::Hide,
                LoginStatus::Ready => LoginNews::Account,
                LoginStatus::Setup if !n.enabled => LoginNews::Hide,
                _ => LoginNews::Summary,
            };
            LoginCard {
                toggle: plugin && (!absent || n.enabled),
                show: !plugin || n.enabled || absent,
                footer: n.error && (!ready || n.troubled),
                confirm: ready || n.state == "signingIn", publish: plugin && ready,
                mark: ready && n.can_ping || signed_out, signed_out, display, summary, news,
            }
        }
        pub fn login_health(links: Vec<LoginLink>) -> LoginHealth {
            let worst = ["held", "down", "silent", "offline", "lost", "connecting"].into_iter()
                .find(|state| links.iter().any(|l| l.state == *state)).unwrap_or("up");
            // An unchecked network sorts before any known time.
            LoginHealth {
                total: links.len() as u32,
                online: links.iter().filter(|l| l.state == "up").count() as u32,
                worst: worst.into(), oldest: links.iter().map(|l| l.checked).min().flatten(),
            }
        }
        pub fn login_ago(at: i64, now: i64) -> LoginClock {
            let minutes = now.saturating_sub(at).max(0) / MINUTE;
            LoginClock { hours: minutes >= 60, count: if minutes >= 60 { minutes / 60 } else { minutes } }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connecting_elsewhere_and_showing_hidden_servers() {
        use LoginPluginHint::*;
        assert!(!login_on_desktop(false, false));
        assert!(login_on_desktop(true, false));
        assert!(!login_on_desktop(true, true));
        assert_eq!(login_plugin_hint(false, true, true, true), Unavailable);
        assert_eq!(login_plugin_hint(true, true, true, true), Summary);
        assert_eq!(login_plugin_hint(true, false, true, true), OtherDevice);
        assert_eq!(login_plugin_hint(true, false, false, true), None);
        assert_eq!(login_plugin_hint(true, false, true, false), None);
        let rows = || (0..4).map(|i| LoginWorkspaceChoice { synced: i & 1 != 0, hidden: i & 2 != 0 }).collect();
        assert!(!login_workspace_picker(true, false));
        assert!(!login_workspace_picker(false, true));
        assert!(login_workspace_picker(true, true));
        let choices = login_workspace_rows(rows());
        assert_eq!(
            choices.into_iter().map(|r| (r.synced, r.hidden)).collect::<Vec<_>>(),
            [(false, false), (true, false), (false, false), (true, true)]
        );
    }

    fn network(state: &str) -> LoginNetwork {
        LoginNetwork {
            official: false,
            soon: false,
            enabled: false,
            state: state.into(),
            can_ping: true,
            wanting: false,
            fetching: false,
            finish: false,
            troubled: false,
            error: false,
        }
    }

    #[test]
    fn a_pending_official_network_precedes_plugins() {
        let groups = login_groups(vec![
            LoginNetwork { official: true, ..network("signingIn") },
            network("signingIn"),
            network("ready"),
            LoginNetwork { soon: true, ..network("ready") },
        ]);
        assert_eq!(groups.connected, vec![0, 2]);
        assert_eq!(groups.plugins, vec![1]);
        assert_eq!(groups.soon, vec![3]);
        assert!(groups.checks);
        let absent = login_card(network("unavailable"));
        assert!(!absent.toggle && absent.show);
        let available = login_card(LoginNetwork { wanting: true, ..network("unavailable") });
        assert!(available.toggle && !available.show);
        let refresh = login_card(LoginNetwork { fetching: true, ..network("ready") });
        assert_eq!(refresh.display, LoginStatus::Ready);
        assert_eq!(refresh.summary, LoginStatus::Download);
    }

    #[test]
    fn unchecked_network_suppresses_age() {
        let mut links = vec![
            LoginLink { state: "up".into(), checked: Some(12) },
            LoginLink { state: "lost".into(), checked: Some(8) },
            LoginLink { state: "held".into(), checked: None },
        ];
        let health = login_health(links.clone());
        assert_eq!(health.worst, "held");
        assert_eq!(health.oldest, None);
        assert_eq!(health.online, 1);
        links.pop();
        assert_eq!(login_health(links).oldest, Some(8));
        assert_eq!(login_ago(0, 60 * MINUTE), LoginClock { hours: true, count: 1 });
    }
}
