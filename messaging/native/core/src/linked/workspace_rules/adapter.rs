//! The remaining workspace state transitions. Before traces in
//! inbox_account_helper_test.dart cover partial sign-ins and directory access,
//! while discord_voice_test.dart covers coalesced refreshes and presence.
use super::voice::{self, DiscordChannel};
use crate::linked::accounts::LinkedFace;
use crate::linked::directory::{self, DirectChoice, RosterBook, RosterContact};
use crate::linked::lists::{linked_workspace_set, linked_workspaces_in};
use crate::linked::start::linked_page_logins;
use crate::linked::{Cookie, LinkedService};
use crate::{names, wire};

names! {
    pub enum HelperChange { Begin, End, Feed, Remove, Disable, SignOut }
    pub enum HelperSetting { Synced, Hidden }
}
wire! {
    pub struct HelperRevision {
        pub first: bool, pub access: i64, pub session: i64,
    }
    pub struct HelperUpdate {
        pub revision: HelperRevision, pub purge: bool, pub presence: bool,
    }
    pub struct HelperScope {
        pub off: Vec<String>, pub hidden: Vec<String>,
        pub visible: Vec<String>, pub all: Vec<String>, pub last: bool,
    }
    pub struct HelperSave {
        pub value: String, pub disable: bool,
    }
    pub struct HelperAttempt {
        pub cookies: Vec<Cookie>, pub passcode: Option<String>,
    }
    pub struct HelperPageResult {
        pub success: bool, pub issue: Option<String>,
    }
    pub struct HelperNotice {
        pub cloned: bool, pub changed: Option<String>,
    }
    pub struct HelperVoiceList {
        pub channels: Vec<DiscordChannel>, pub faces: Vec<LinkedFace>,
    }
    pub struct HelperDirect {
        pub team: Option<String>, pub id: String, pub title: String, pub avatar: Option<String>,
        pub name: String, pub picture: Option<String>, pub handle: Option<String>,
    }
    pub struct HelperProfile<'a> {
        pub ready: bool, pub service: &'a str, pub book: RosterBook, pub team: Option<String>, pub who: &'a str, pub lookup: bool,
    }
}

pub fn update(previous: Option<HelperRevision>, change: HelperChange, whole: bool, count: u32, presence: bool) -> HelperUpdate {
    use HelperChange::*;
    let mut revision = previous.unwrap_or(HelperRevision { first: true, access: 0, session: 0 });
    let purge = match change {
        Begin => {
            revision.first = true;
            false
        }
        Feed => {
            let reset = whole && !revision.first;
            revision.access = revision.access.saturating_add(i64::from(count) + i64::from(whole));
            revision.first &= !whole;
            reset
        }
        End | Remove | Disable | SignOut => {
            revision.access = revision.access.saturating_add(1);
            if change == SignOut {
                revision.session = revision.session.saturating_add(1);
            }
            matches!(change, Remove | SignOut)
        }
    };
    HelperUpdate { revision, purge, presence: whole || presence }
}

pub fn scope(choose: bool, ready: bool, teams: Vec<String>, off: &str, hidden: &str) -> HelperScope {
    let read = |s| if choose { linked_workspaces_in(s) } else { vec![] };
    let off = read(off);
    let last = teams.len() <= 1;
    let all = if ready { teams } else { vec![] };
    let visible = all.iter().filter(|team| !off.contains(team)).cloned().collect();
    HelperScope { off, hidden: read(hidden), visible, all, last }
}

pub fn set(choose: bool, setting: HelperSetting, kept: &str, team: &str, on: bool) -> Option<HelperSave> {
    if !choose {
        return None;
    }
    let sync = setting == HelperSetting::Synced;
    let value = linked_workspace_set(kept, team, if sync { !on } else { on })?;
    Some(HelperSave { value, disable: sync && !on })
}

pub fn attempts(network: Option<LinkedService>, values: Vec<String>, cookies: Vec<Cookie>, passcode: Option<String>) -> Vec<HelperAttempt> {
    linked_page_logins(network, values, passcode)
        .into_iter()
        .map(|attempt| {
            let mut cookies = cookies.clone();
            if let Some(token) = attempt.token {
                if let Some(cookie) = cookies.iter_mut().find(|c| c.name == "token") {
                    cookie.value = token;
                } else {
                    cookies.push(Cookie { name: "token".into(), value: token });
                }
            }
            HelperAttempt { cookies, passcode: attempt.passcode }
        })
        .collect()
}
pub fn result(attempts: Vec<HelperPageResult>) -> HelperPageResult {
    let success = attempts.iter().any(|r| r.success);
    let issue = if success { attempts.into_iter().rev().find(|r| !r.success).and_then(|r| r.issue) } else { None };
    HelperPageResult { success, issue }
}

pub fn channels(raw: &str) -> HelperVoiceList {
    let channels = voice::channels(raw);
    let faces = channels
        .iter()
        .flat_map(|c| &c.people)
        .map(|v| LinkedFace {
            id: v.id.clone(),
            name: String::new(),
            handle: String::new(),
            picture: v.avatar.clone().unwrap_or_default(),
            phone: String::new(),
            contact: false,
        })
        .collect();
    HelperVoiceList { channels, faces }
}

pub fn contact(r: HelperDirect) -> RosterContact {
    let name = if r.team.is_none() && !r.name.is_empty() { r.name } else { r.title };
    RosterContact {
        id: r.id,
        team: r.team,
        name,
        handle: directory::roster_handle(r.handle.as_deref()),
        avatar: r.picture.or(r.avatar),
        number: None,
    }
}
pub fn open(p: HelperProfile) -> Option<DirectChoice> {
    if !p.ready || p.service != p.book.network.id() {
        return None;
    }
    directory::roster_choice(p.book, p.team, p.who, p.lookup)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn revisions_distinguish_a_fresh_view_and_a_replacement() {
        let first = update(None, HelperChange::Feed, true, 0, false);
        assert!(!first.purge);
        let reset = update(Some(first.revision), HelperChange::Feed, true, 2, false);
        assert!(reset.purge);
        assert_eq!(reset.revision.access, 4);
        let gone = update(Some(reset.revision), HelperChange::SignOut, false, 0, false);
        assert_eq!(gone.revision.session, 1);
        assert_eq!(gone.revision.access, 5);
    }
    #[test]
    fn switched_off_and_hidden_are_distinct() {
        let view = scope(true, true, vec!["one".into(), "two".into()], "one", "two");
        assert_eq!(view.visible, ["two"]);
        assert_eq!(view.hidden, ["two"]);
        assert!(set(true, HelperSetting::Synced, "", "one", false).unwrap().disable);
        assert!(!set(true, HelperSetting::Hidden, "", "one", true).unwrap().disable);
        assert!(set(false, HelperSetting::Synced, "", "one", false).is_none());
    }
    #[test]
    fn a_failed_workspace_does_not_discard_the_accepted_ones() {
        let all =
            attempts(Some(LinkedService::Slack), vec!["one".into(), "two".into()], vec![Cookie { name: "token".into(), value: "old".into() }], None);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].cookies.len(), 1);
        assert_eq!(all[1].cookies[0].value, "two");
        let answer =
            result(vec![HelperPageResult { success: false, issue: Some("refused".into()) }, HelperPageResult { success: true, issue: None }]);
        assert!(answer.success);
        assert_eq!(answer.issue.as_deref(), Some("refused"));
    }
}
