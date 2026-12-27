//! Shared choices for linked accounts and combining previews from the GitHub and circle Notion readers.
use super::{Link, api, github::WorkGitPreview, notion, notion::WorkNotionFact};
use crate::{calls, json, json::Json, names, text::units, wire};

names! {
    pub enum WorkGitStatus { Open, Merged, Closed, Draft, Archived }
}

wire! {
    pub struct WorkSetupLink {
        pub page: String, pub example: String,
    }
    pub struct WorkGitDetails {
        pub title: String, pub place: String, pub note: String,
        pub status: Option<WorkGitStatus>, pub tone: Option<String>,
        pub facts: Vec<String>, pub owner: Option<String>, pub date: Option<String>,
    }
    pub struct WorkSharedPage {
        pub stage: Option<u32>, pub owner: Option<String>, pub tones: Vec<Option<String>>,
        pub note: String, pub rows: u32,
    }
    pub struct WorkAccountData {
        pub service: String, pub id: String, pub name: String, pub token: String,
        pub who: String, pub who_id: String, pub places: String,
    }
}

fn shared_page(fields: &[WorkNotionFact]) -> WorkSharedPage {
    let (mut stage, mut owner) = (None, None);
    let tones: Vec<_> = fields
        .iter()
        .enumerate()
        .map(|(i, fact)| {
            if notion::work_field_is(&fact.name, "priority") {
                return Some(notion::work_priority(&fact.value));
            }
            if let Some(colour) = &fact.colour {
                if notion::work_field_is(&fact.name, "stage") {
                    stage.get_or_insert(i);
                }
                return Some(notion::work_notion_colour(colour));
            }
            if owner.is_none() && notion::work_field_is(&fact.name, "owner") {
                owner = Some(fact.value.clone());
            }
            None
        })
        .collect();
    // WorkState equality includes both the displayed name and tone. With no stage it also skips unstated fields.
    let state = |i: usize| tones[i].as_ref().map(|tone| (&fields[i].value, tone));
    let selected = stage.and_then(state);
    let note = (0..fields.len()).filter(|i| state(*i) != selected).take(2).map(|i| fields[i].value.as_str()).collect::<Vec<_>>().join(", ");
    WorkSharedPage { stage: stage.map(|i| i as u32), owner, tones, note, rows: 4 }
}

fn git_details(repo: &str, kind: &str, reference: &str, preview: WorkGitPreview) -> WorkGitDetails {
    let repository = kind == "repository";
    let author = preview.facts.iter().find(|f| f.starts_with('@'));
    let lines = preview.facts.iter().find(|f| f.starts_with('+'));
    let updated = preview.facts.iter().find(|f| f.starts_with("Updated "));
    let mut facts = preview.facts.iter().filter(|f| Some(*f) != author && Some(*f) != updated).cloned().collect::<Vec<_>>();
    let mut note = if repository {
        preview.summary
    } else {
        facts.push(preview.visibility.clone());
        let number = if reference.is_empty() {
            String::new()
        } else if kind == "commit" {
            units::start(reference, 7)
        } else {
            format!("#{reference}")
        };
        units::trim(&format!("{} {number}", repo.rsplit('/').next().unwrap_or_default())).to_owned()
    };
    if let Some(lines) = lines {
        if !note.is_empty() {
            note.push_str(", ");
        }
        note.push_str(lines);
    }
    let state = match preview.state.as_str() {
        "Open" => Some((WorkGitStatus::Open, "going")),
        "Merged" => Some((WorkGitStatus::Merged, "good")),
        "Closed" => Some((WorkGitStatus::Closed, "quiet")),
        "Draft" => Some((WorkGitStatus::Draft, "quiet")),
        "Archived" => Some((WorkGitStatus::Archived, "quiet")),
        _ => None,
    };
    WorkGitDetails {
        title: if repository { repo.into() } else { preview.title },
        place: if repository { preview.visibility } else { repo.into() },
        note,
        status: state.map(|(id, _)| id),
        tone: state.map(|(_, tone)| tone.into()),
        facts,
        owner: author.map(|s| s[1..].into()),
        date: updated.map(|s| s["Updated ".len()..].into()),
    }
}

calls! {
    now {
        pub fn work_setup_link(service: &str) -> Option<WorkSetupLink> {
            let (page, example) = match service {
                "notion" => ("https://www.notion.so/developers/tokens", "ntn_…"),
                "sentry" => ("https://sentry.io/settings/account/api/auth-tokens/", "sntryu_…"),
                "vercel" => ("https://vercel.com/account/tokens", "vcp_…"),
                "expo" => ("https://expo.dev/settings/access-tokens", ""),
                "linear" => ("https://linear.app/settings/account/security", "lin_api_…"),
                "figma" => ("https://www.figma.com/settings", "figd_…"),
                _ => return None,
            };
            Some(WorkSetupLink {page:page.into(),example:example.into()})
        }
        pub fn work_known_service(service: &str) -> bool {
            matches!(service, "notion" | "sentry" | "vercel" | "expo" | "linear" | "figma" | "github")
        }
        pub fn work_opening(service: &str, url: &str) -> bool {
            Link::parse(url).is_some_and(|link|link.service==service)
        }
        pub fn work_connect_value(service: &str, text: &str) -> Option<String> {
            let token = units::trim(text);
            api::work_token(service,token).then(||token.into())
        }
        pub fn work_account_key(service: &str, id: &str) -> String { format!("{service}:{id}") }
        pub fn work_service_accounts(services: Vec<&str>, service: &str) -> Vec<u32> {
            services.iter().enumerate().filter_map(|(i, s)| (*s==service).then_some(i as u32)).collect()
        }
        pub fn work_keep_account(it: WorkAccountData) -> String {
            let places = Json::read(&it.places).filter(|j| !j.members().is_empty());
            json!({"service":it.service,"id":it.id,"name":it.name,"token":it.token})
                .and("who",(!it.who.is_empty()).then_some(it.who))
                .and("whoId",(!it.who_id.is_empty()).then_some(it.who_id))
                .and("places",places).to_string()
        }
        pub fn work_needs(explicit: Option<bool>, tone: Option<&str>, owned: bool) -> bool {
            explicit.unwrap_or(tone == Some("bad") && !owned)
        }
        pub fn work_elapsed(start: Option<i64>, end: Option<i64>, finished: bool) -> Option<i64> {
            let elapsed = end?.checked_sub(start?)?;
            (finished && elapsed>0).then_some(elapsed)
        }
        pub fn work_git_details(repo: &str, kind: &str, reference: &str, preview: WorkGitPreview) -> WorkGitDetails {
            git_details(repo,kind,reference,preview)
        }
        pub fn work_shared_page(fields: Vec<WorkNotionFact>) -> WorkSharedPage { shared_page(&fields) }
        pub fn work_preview_trouble(service: &str, issue: &str) -> String {
            match (service,issue) {
                ("github","missing")=>"hidden", ("github","refused")=>"signedOut", ("github","cancelled")=>"cancelled",
                ("github","limited")|("notion","busy")=>"busy", ("notion","token"|"notShared")=>"odd", _=>"offline",
            }.into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn github_status_keeps_the_original_label_and_tone() {
        // Recorded from work_github.dart at cd3efbe1, before Work moved to the core.
        let rows: Vec<(String, Option<String>, Option<String>)> =
            serde_json::from_str(include_str!("../../vectors/work_github_states_v1.json")).unwrap();
        for (state, label, tone) in rows {
            let preview = WorkGitPreview { title: "topic".into(), summary: String::new(), visibility: "Public".into(), state, facts: vec![] };
            let card = work_git_details("team/repo", "pull", "17", preview);
            assert_eq!(card.status.map(|s| format!("{s:?}")), label);
            assert_eq!(card.tone, tone);
        }
    }

    #[test]
    fn app_before_the_work_migration() {
        // Work adapters first shipped after v0.16.6. Recorded with cd3efbe1 before the Rust switch.
        let old = Json::read(include_str!("../../vectors/work_adapter_v1.json")).unwrap();
        let github = [("repository", "", "Archived"), ("issue", "17", "Open"), ("pull", "17", "Merged"), ("commit", "0123456789", "other")]
            .map(|(kind, reference, state)| {
                let preview = WorkGitPreview {
                    title: "subject".into(),
                    summary: "notes".into(),
                    visibility: "Public".into(),
                    state: state.into(),
                    facts: ["@m", "+3", "Updated 2026-03-01", "@a", "+7", "@m"].map(String::from).into(),
                };
                let card = work_git_details("team/thing", kind, reference, preview);
                assert_eq!(card.date.as_deref(), Some("2026-03-01"));
                let year = card.date.unwrap()[..4].parse::<i64>().unwrap();
                json!([card.title, card.place, card.note, card.tone, card.facts, card.owner, year])
            })
            .to_vec();
        let notion = [4, 2]
            .map(|n| {
                let entries = [("Owner", "A", None), ("Priority", "High", Some("green")), ("Status", "Ready", Some("blue")), ("Owner", "B", None)];
                let fields = entries
                    .iter()
                    .take(n)
                    .map(|&(name, value, colour)| WorkNotionFact { name: name.into(), value: value.into(), colour: colour.map(String::from) })
                    .collect();
                let page = work_shared_page(fields);
                assert_eq!(page.rows, 4);
                json!([page.stage.map(|i| entries[i as usize].1), page.owner, page.tones, page.note])
            })
            .to_vec();
        let tokens = super::super::requests::work_network()
            .services
            .into_iter()
            .map(|name| {
                let info = work_setup_link(&name).unwrap();
                json!([name, info.page, info.example])
            })
            .collect::<Vec<_>>();
        assert_eq!(old, json!({"github":github,"notion":notion,"tokens":tokens}));
    }

    #[test]
    fn account_order_and_choices() {
        assert_eq!(work_service_accounts(vec!["linear", "github", "linear"], "linear"), [0, 2]);
        assert!(work_known_service("github"));
        assert!(!work_known_service("Github"));
        assert!(work_opening("github", "https://github.com/org/name"));
        assert!(!work_opening("notion", "https://github.com/org/name"));
        assert_eq!(work_account_key("notion", "42"), "notion:42");
        let account = WorkAccountData {
            service: "notion".into(),
            id: "42".into(),
            name: "local".into(),
            token: "placeholder".into(),
            who: "".into(),
            who_id: "".into(),
            places: "{}".into(),
        };
        let said = work_keep_account(account);
        assert_eq!(said, r#"{"service":"notion","id":"42","name":"local","token":"placeholder"}"#);
        assert_eq!(super::super::accounts::work_account(&said), Some(said));
        assert!(work_needs(None, Some("bad"), false));
        assert!(!work_needs(Some(false), Some("bad"), false));
        assert_eq!(work_elapsed(Some(22), Some(25), true), Some(3));
        assert_eq!(work_elapsed(Some(22), Some(25), false), None);
        assert_eq!(work_elapsed(Some(22), Some(22), true), None);
        assert_eq!(work_preview_trouble("notion", "notShared"), "odd");
        assert_eq!(work_preview_trouble("github", "refused"), "signedOut");
    }
}
