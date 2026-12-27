//! The links and shared posts that can be drawn before the device has opened a connection.
use super::{Address, Link, accounts, answers, cards, links, units};
use crate::json::Json;
use crate::linked::LinkedCard;
use crate::{calls, patterns, wire};

patterns! {
    SENTRY_TOKEN = r"^(?:sntryu_[A-Za-z0-9_=+/-]{20,400}|[0-9a-f]{64})$";
    VERCEL_TOKEN = r"^[A-Za-z0-9_]{20,200}$";
    NOTION_TOKEN = r"^(?:secret_|ntn_)[A-Za-z0-9_]{20,}$";
    EXPO_TOKEN = r"^[A-Za-z0-9_-]{20,200}$";
    LINEAR_TOKEN = r"^lin_api_[A-Za-z0-9]{20,100}$";
    FIGMA_TOKEN = r"^figd_[A-Za-z0-9_-]{20,200}$";
    GITHUB_TOKEN = r"^[A-Za-z0-9_]{10,512}$";
}

pub(super) fn words(text: &str) -> String {
    text.split(crate::text::is_gap).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")
}

wire! {
    pub struct WorkAddress {
        pub service: String, pub kind: String, pub id: String, pub url: String, pub key: String,
        pub place: String, pub part: String, pub unsure: bool,
    }
    pub struct WorkRepo { pub repo: String, pub path: String, pub base: String, pub kind: String, pub reference: String }
    pub struct WorkDetail { pub name: String, pub value: String, pub tone: Option<String> }
    pub struct WorkPost {
        pub link: WorkAddress, pub title: String, pub words: String, pub place: String,
        pub owner: Option<String>, pub ownable: bool, pub needs: bool, pub edits: u32,
        pub fields: Vec<WorkDetail>, pub state: Option<String>, pub tone: Option<String>,
        pub translated: bool, pub picture: Option<String>, pub at: Option<i64>,
    }
    pub struct WorkContext {
        pub mine: bool, pub event: bool, pub cards: u32, pub media: bool, pub reactions: bool,
        pub replies: i64, pub thread: bool, pub reply: bool, pub mentioned: bool, pub pinned: bool, pub edited: bool, pub versions: bool,
    }
    pub struct WorkReply { pub error: Option<String>, pub wait: Option<i64>, pub body: Option<String> }
}

impl Link<'_> {
    pub(super) fn give(&self) -> WorkAddress {
        WorkAddress {
            service: self.service.into(),
            kind: self.kind.into(),
            id: self.id.clone(),
            url: self.url.into(),
            place: self.place.clone(),
            part: self.part.clone(),
            unsure: self.unsure,
            key: self.key(),
        }
    }
}

impl From<Result<answers::Reply, answers::Trouble>> for WorkReply {
    fn from(answer: Result<answers::Reply, answers::Trouble>) -> Self {
        let mut out = Self { error: None, wait: None, body: None };
        match answer {
            Ok(answers::Reply::Answer(j)) => out.body = Some(j.to_string()),
            Ok(answers::Reply::Wait(ms)) => out.wait = Some(ms),
            Err(error) => out.error = Some(error.name().into()),
        }
        out
    }
}

calls! {
    now {
        pub fn work_token(service: &str, value: &str) -> bool {
            match service {
                "sentry" => SENTRY_TOKEN.is_in(value), "notion" => NOTION_TOKEN.is_in(units::trim(value)),
                "vercel" => VERCEL_TOKEN.is_in(value), "expo" => EXPO_TOKEN.is_in(value),
                "linear" => LINEAR_TOKEN.is_in(value), "figma" => FIGMA_TOKEN.is_in(value),
                "github" => GITHUB_TOKEN.is_in(value), _ => false,
            }
        }
        pub fn work_words(value: &str, most: u32) -> String {
            let body = words(&units::start(value, most as usize * 3));
            if units::length(&body) <= most as usize { body }
            else { format!("{}…", units::start(&body, most.saturating_sub(1) as usize).trim_end_matches(crate::text::is_gap)) }
        }
        pub fn work_url(value: &str) -> String {
            let url = units::trim(value);
            if Address::read(url, false).is_some_and(|a| !a.host.is_empty()) { url.into() } else { String::new() }
        }
        pub fn work_link(url: &str) -> Option<WorkAddress> { Some(Link::parse(url)?.give()) }
        /// An attachment may already display this exact address or another address of the same subject.
        pub fn work_attached(url:&str, addresses:Vec<&str>, subjects:Vec<&str>)->bool{
            addresses.contains(&url)||(!subjects.is_empty()&&Link::parse(url).is_some_and(|v|subjects.contains(&v.key().as_str())))
        }
        pub fn work_github_text(text:&str)->bool{
            crate::text::format::web_links(text).iter().any(|l|work_github(&l.address).is_some())
        }
        pub fn work_links(text: &str, most: i64) -> Vec<WorkAddress> {
            Link::all_in(text, most.max(1) as usize).iter().map(Link::give).collect()
        }
        pub fn work_notion_links(text: &str, most: i64) -> Vec<WorkAddress> {
            Link::all_in(text, usize::MAX).iter().filter(|l| l.service == "notion").take(most.max(1) as usize).map(Link::give).collect()
        }
        pub fn work_github(url: &str) -> Option<WorkRepo> {
            let link = links::identify(url, &Address::read(url, true)?)?;
            if link.service != "github" { return None; }
            let parts = link.id.strip_prefix("/repos/")?.split('/').collect::<Vec<_>>();
            let repo = format!("{}/{}", parts[0], parts[1]);
            let reference = parts.get(3).unwrap_or(&"").to_string();
            Some(WorkRepo { base: format!("/repos/{repo}"), repo, reference, path: link.id, kind: link.kind.into() })
        }
        pub fn work_subject(card: LinkedCard) -> Option<WorkAddress> { Some(cards::subject(&card)?.give()) }
        pub fn work_post(card: Option<LinkedCard>, said: &str, at: Option<i64>, context: Option<WorkContext>) -> Option<WorkPost> {
            let card = card?;
            let mut said = said;
            if let Some(c) = context {
                if c.mine || c.event || c.cards != 1 || c.media || c.reactions || c.replies > 0 || c.thread || c.reply || c.mentioned || c.pinned || c.edited && c.versions {
                    return None;
                }
                said = units::trim(said);
                if units::length(said) > 160 || said.split('\n').count() > 2 { return None; }
                if let Some(source) = &card.source && (said.contains(source) || !Link::all_in(said, 1).is_empty()) {
                    return None;
                }
            }
            cards::item::show(&card, said, at)
        }
        pub fn work_vault_key(user: &str) -> String { accounts::vault_key(user) }
        pub fn work_http(method: &str, status: i64, body: &str, delay: Option<i64>, retried: bool) -> WorkReply {
            answers::http(method, status, body, delay, retried).into()
        }
        pub fn work_graph(words: &str, body: &str) -> WorkReply {
            answers::graph(words, &Json::read(body).unwrap_or_default()).map(answers::Reply::Answer).into()
        }
    }
}

#[cfg(test)]
mod host_tests {
    use super::*;
    #[test]
    fn supplied_address_or_same_subject() {
        let url = "https://github.com/rust-lang/rust/issues/1";
        let key = work_link(url).unwrap().key;
        assert!(work_github_text(&format!("See {url} today")));
        assert!(!work_github_text("See https://example.org/ today"));
        assert!(work_attached(url, vec![], vec![&key]));
        assert!(work_attached("image", vec!["image"], vec![]));
        assert!(!work_attached("other", vec!["image"], vec![&key]));
    }
}
