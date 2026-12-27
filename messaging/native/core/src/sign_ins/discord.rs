//! The desktop identity check. Each attempt asks for the same single profile scope.
use crate::crypto::{random, sha256};
use crate::json::Json;
use crate::text::{base64, units};
use crate::{calls, json, wire};

wire! {
    pub struct ProfileLimits {
        pub connect: u32, pub open: u32, pub authorize: u32, pub verify: u32,
    }

    pub struct ProfileAttempt {
        pub state: String, pub verifier: String, pub query: String,
    }
    pub struct ProfileArrival {
        pub finished: bool, pub received: bool,
        pub method: String, pub host: Option<String>, pub port: Option<i64>, pub path: String,
        pub states: Vec<String>, pub codes: Option<Vec<String>>, pub refused: bool,
    }
}

const CALLBACK: &str = "/discord/callback";
const LOOPBACK: &str = "127.0.0.1";

calls! {
    now {
        pub fn profile_limits() -> ProfileLimits {
            ProfileLimits { connect: 12, open: 15, authorize: 300, verify: 30 }
        }
        pub fn profile_accepts(status: i64, size: i64) -> bool {
            status == 200 && (0..=128 * 1024).contains(&size)
        }

        pub fn profile_client(client: &str) -> bool {
            (15..=22).contains(&client.len()) && client.bytes().all(|c| c.is_ascii_digit())
        }
        pub fn profile_attempt(client: &str, redirect: &str) -> ProfileAttempt {
            let verifier = base64::for_link(&random::<32>());
            let state = base64::for_link(&random::<32>());
            let challenge = base64::for_link(&sha256(verifier.as_bytes()));
            let query = json!({
                "client_id": client, "response_type": "code", "redirect_uri": redirect, "state": state.as_str(),
                "code_challenge": challenge, "code_challenge_method": "S256", "scope": "identify",
            });
            ProfileAttempt { state, verifier, query: query.to_string() }
        }
        /// None leaves the attempt open. A refusal is the empty result and closes the listener.
        pub fn profile_arrived(port: i64, state: &str, arrival: ProfileArrival) -> Option<String> {
            if arrival.finished || arrival.received || arrival.method != "GET" || arrival.host.as_deref() != Some(LOOPBACK)
                || arrival.port != Some(port) || arrival.path != CALLBACK || arrival.states.len() != 1 || arrival.states[0] != state {
                return None;
            }
            if arrival.refused { return arrival.codes.is_none().then(String::new); }
            let mut codes = arrival.codes?;
            if codes.len() != 1 { return None; }
            codes.pop().filter(|c| !c.is_empty())
        }
        pub fn profile_exchange(client: &str, verifier: &str, redirect: &str, code: &str) -> String {
            json!({
                "grant_type": "authorization_code", "client_id": client, "code_verifier": verifier, "redirect_uri": redirect, "code": code,
            }).to_string()
        }
        pub fn profile_bearer(response: &str) -> Option<String> {
            let grant = Json::read(response)?;
            if !grant.get_str("token_type")?.eq_ignore_ascii_case("bearer") || grant.get_str("scope") != Some("identify") { return None; }
            grant.get_text("access_token").filter(|t| !t.is_empty())
        }
        pub fn profile_label(response: &str) -> Option<String> {
            let profile = Json::read(response)?;
            if profile.get_str("id")?.is_empty() { return None; }
            let raw = profile.get_text("username")?;
            if units::trim(&raw).is_empty() || units::length(&raw) > 64 || raw.chars().any(|c| c.is_ascii_control()) { return None; }
            Some(format!("@{}", units::trim(&raw)))
        }
        pub fn profile_available(configured: bool, desktop: bool, standalone: bool) -> bool { configured && desktop && standalone }
        pub fn profile_return(problem: &str) -> bool { matches!(problem, "denied" | "verification") }
        pub fn profile_restore(owner: Option<&str>, current: Option<&str>, changed: bool, busy: bool, name: Option<&str>) -> bool {
            owner.is_some() && owner == current && !changed && !busy && name.is_some_and(|n| n.starts_with('@'))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_result_for_one_attempt() {
        let mut arrival = ProfileArrival {
            received: false,
            finished: false,
            method: "GET".into(),
            host: Some(LOOPBACK.into()),
            port: Some(5000),
            path: CALLBACK.into(),
            states: vec!["a".into()],
            codes: Some(vec!["ok".into()]),
            refused: false,
        };
        assert_eq!(profile_arrived(5000, "a", arrival.clone()).as_deref(), Some("ok"));
        assert_eq!(profile_arrived(5001, "a", arrival.clone()), None);
        assert_eq!(profile_arrived(5000, "b", arrival.clone()), None);
        arrival.refused = true;
        assert_eq!(profile_arrived(5000, "a", arrival.clone()), None);
        arrival.codes = None;
        assert_eq!(profile_arrived(5000, "a", arrival.clone()).as_deref(), Some(""));
        arrival.received = true;
        assert_eq!(profile_arrived(5000, "a", arrival), None);
    }
}

#[cfg(test)]
mod response_tests {
    use super::*;

    #[test]
    fn only_bounded_complete_successes_are_profile_responses() {
        assert!(profile_accepts(200, 131072));
        assert!(!profile_accepts(200, 131073));
        assert!(!profile_accepts(302, 0));
        assert_eq!(profile_limits().authorize, 300);
    }
}
