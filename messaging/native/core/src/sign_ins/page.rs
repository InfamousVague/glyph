//! The web view receives the page to open, the allowed sites, and how to recognize completion.
use crate::{calls, wire};

wire! {
    pub struct LoginDetour { pub pattern: String, pub take: String, pub target: String }
    pub struct LoginPage {
        pub url: String, pub site: String, pub hosts: Vec<String>, pub done: Option<String>,
        pub kept: Vec<String>, pub from: Option<String>, pub teams: bool, pub detour: Option<LoginDetour>,
    }
}

fn page(url: &str, site: &str, hosts: &[&str], done: Option<&str>, kept: &[&str]) -> LoginPage {
    LoginPage {
        url: url.into(),
        site: site.into(),
        hosts: hosts.iter().map(|s| (*s).to_owned()).collect(),
        done: done.map(str::to_owned),
        kept: kept.iter().map(|s| (*s).to_owned()).collect(),
        from: None,
        teams: false,
        detour: None,
    }
}

calls! {
    now {
        pub fn login_page(service: &str) -> Option<LoginPage> {
            Some(match service {
                "messenger" => LoginPage {
                    from: Some("facebook".into()),
                    ..page(
                        "https://www.facebook.com/", "facebook.com", &["facebook.com", "messenger.com", "meta.com", "fbsbx.com"],
                        Some(r"^https://(www|web)\.facebook\.com/(home\.php|messages(/[^?#]*)?)?([?#].*)?$"), &["datr"],
                    )
                },
                "instagram" => page(
                    "https://www.instagram.com/accounts/login/", "instagram.com", &["instagram.com", "facebook.com", "meta.com", "fbsbx.com"],
                    Some(r"^https://www\.instagram\.com/(accounts/onetap/?|direct/[^?#]*)?([?#].*)?$"), &["mid", "ig_did", "datr"],
                ),
                "twitter" => page(
                    "https://x.com/i/flow/login", "x.com", &["x.com", "twitter.com", "accounts.google.com", "appleid.apple.com"], None, &["guest_id"],
                ),
                "google" => page(
                    "https://accounts.google.com/AccountChooser?continue=https://messages.google.com/web/config", "google.com", &[],
                    Some(r"^https://messages\.google\.com/"), &[],
                ),
                "slack" => LoginPage {
                    teams: true,
                    detour: Some(LoginDetour {
                        pattern: r"^slack:|^https://[^/?#]+/ssb/redirect".into(),
                        take: r"(?:^slack://|[?&]team=)([TE][A-Z0-9]+)".into(),
                        target: "https://app.slack.com/client/".into(),
                    }),
                    ..page("https://slack.com/signin", "slack.com", &[], Some(r"^https://app\.slack\.com/"), &[])
                },
                _ => return None,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_and_completion_rules_are_specific_to_the_service() {
        assert_eq!(login_page("messenger").unwrap().from.as_deref(), Some("facebook"));
        assert!(login_page("twitter").unwrap().done.is_none());
        let slack = login_page("slack").unwrap();
        assert!(slack.teams && slack.hosts.is_empty());
        assert_eq!(slack.detour.unwrap().target, "https://app.slack.com/client/");
        assert!(login_page("unknown").is_none());
    }
}
