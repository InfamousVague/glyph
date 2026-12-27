//! The helper's workspace replies. The UI draws the rows and supplies localized errors.
mod adapter;
mod archive;
mod helper;
use super::Cookie;
use super::directory::{DirectChoice, RosterContact};
use adapter::{
    HelperAttempt, HelperChange, HelperDirect, HelperNotice, HelperPageResult, HelperProfile, HelperRevision, HelperSave, HelperScope, HelperSetting,
    HelperUpdate, HelperVoiceList,
};
mod voice;
use super::LinkedRefusal;
use super::directory::DirectoryQuery;
use super::{Account, LinkedService, flag, word};
use crate::json::Json;
use crate::{calls, names, wire};
use helper::{HelperDestination, HelperOffer, HelperResult, HelperSession};
use voice::{DiscordAction, DiscordCall, DiscordChannel, DiscordPerson, DiscordResult, DiscordSignal};

names! {
    pub enum ArchiveFault { Invalid, Repeated }
    pub enum HelperRequest { Roles, Threads, Emoji, Voice }
    pub enum VoiceRefresh { Change, Finish }
    pub enum HelperTransfer { Send, Check, Unsupported, Changed, Incomplete, Done }
}
wire! {
    pub struct HelperVoicePlan {
        pub read: bool, pub again: bool,
    }
    pub struct HelperRole {
        pub id: String, pub name: String,
    }
    pub struct HelperGuard {
        pub disposed: bool, pub session: bool, pub ready: bool, pub access: bool, pub allowed: bool,
    }
    pub struct ThreadAccess<'a> {
        pub actions: bool,
        pub ready: bool,
        pub current: bool,
        pub revoked: bool,
        pub member: Option<bool>,
        pub actor: &'a str,
        pub me: &'a str,
        pub connected: bool,
        pub synced: bool,
        pub hidden: bool,
    }
    pub struct ThreadChannel {
        pub network: Option<LinkedService>,
        pub member: bool,
        pub writable: bool,
        pub thread: bool,
        pub archived: bool,
        pub normal: bool,
        pub restricted: bool,
        pub announce: bool,
        pub private: bool,
    }
    pub struct LinkedWorkspaceQueries {
        pub roles: bool,
        pub threads: bool,
        pub voice: bool,
    }
    pub struct ThreadArchiveRow {
        pub id: String,
        pub name: String,
        pub locked: bool,
        pub can_reopen: bool,
    }
    pub struct ThreadArchive {
        pub request: u32,
        pub loading: bool,
        pub private: bool,
        pub cursor: String,
        pub rows: Vec<ThreadArchiveRow>,
    }
    pub struct ThreadPage {
        pub fault: Option<ArchiveFault>,
        pub threads: Vec<String>,
        pub next: String,
    }
    pub struct WorkspaceIcon {
        pub name: String,
        pub url: String,
        pub alias: String,
    }
    pub struct WorkspaceNotice {
        pub chat: String,
        pub message: String,
        pub change: String,
        pub revision: String,
        pub account: String,
        pub team: String,
        pub purge: bool,
        pub allowed: bool,
    }
    pub struct WorkspaceRead {
        pub id: String,
        pub team: Option<String>,
        pub unread: u32,
        pub member: Option<bool>,
        pub archived: bool,
    }
}

fn profile_clock(zone: &str, utc_minutes: i64) -> Option<String> {
    let hours = match zone {
        "America/Los_Angeles" => -8,
        "America/Denver" | "America/Phoenix" => -7,
        "America/Chicago" | "America/Mexico_City" => -6,
        "America/New_York" | "America/Toronto" => -5,
        "America/Sao_Paulo" => -3,
        "Europe/London" | "Europe/Dublin" | "Europe/Lisbon" | "UTC" => 0,
        "Europe/Paris" | "Europe/Berlin" | "Europe/Madrid" | "Europe/Rome" | "Europe/Amsterdam" | "Europe/Stockholm" | "Europe/Warsaw" => 1,
        "Europe/Athens" | "Europe/Kiev" | "Europe/Kyiv" => 2,
        "Europe/Istanbul" | "Europe/Moscow" => 3,
        "Asia/Dubai" => 4,
        "Asia/Kolkata" | "Asia/Calcutta" => 5,
        "Asia/Singapore" | "Asia/Shanghai" | "Asia/Hong_Kong" => 8,
        "Asia/Tokyo" | "Asia/Seoul" => 9,
        "Australia/Sydney" => 11,
        "Pacific/Auckland" => 13,
        _ => return None,
    };
    let here = (utc_minutes.rem_euclid(1440) + hours * 60).rem_euclid(1440);
    let city = zone.rsplit('/').next()?.replace('_', " ");
    Some(format!("{:02}:{:02}, {city}", here / 60, here % 60))
}

calls! {
    now {
        pub fn linked_helper_attempts(network: Option<LinkedService>, values: Vec<String>, cookies: Vec<Cookie>, passcode: Option<String>) -> Vec<HelperAttempt> {
            adapter::attempts(network,values,cookies,passcode)
        }
        pub fn linked_helper_results(attempts: Vec<HelperPageResult>) -> HelperPageResult { adapter::result(attempts) }
        pub fn linked_helper_update(previous: Option<HelperRevision>, change: HelperChange, whole: bool, count: u32, presence: bool) -> HelperUpdate {
            adapter::update(previous,change,whole,count,presence)
        }
        pub fn linked_helper_scope(choose: bool, ready: bool, teams: Vec<String>, off: &str, hidden: &str) -> HelperScope {
            adapter::scope(choose,ready,teams,off,hidden)
        }
        pub fn linked_helper_save(choose: bool, setting: HelperSetting, kept: &str, team: &str, on: bool) -> Option<HelperSave> {
            adapter::set(choose,setting,kept,team,on)
        }
        pub fn linked_helper_contacts(rows: Vec<HelperDirect>) -> Vec<RosterContact> { rows.into_iter().map(adapter::contact).collect() }
        pub fn linked_helper_open(input: HelperProfile) -> Option<DirectChoice> { adapter::open(input) }
        pub fn linked_helper_opened(current: bool, refusal: Option<LinkedRefusal>, directory: bool, ready: bool, hidden: bool) -> bool {
            current && refusal != Some(LinkedRefusal::Unsure) && (!directory || ready && !hidden)
        }
        pub fn linked_helper_observes(workspaces: bool, empty: bool, leaving: bool, active: bool) -> bool {
            workspaces && !empty && !leaving && active
        }
        pub fn linked_helper_event(event: &str, team: Option<&str>) -> HelperNotice {
            HelperNotice { cloned:event=="clone_wait", changed:(event=="voice_states").then(||team.unwrap_or_default().into()) }
        }
        pub fn linked_helper_voice(raw: &str) -> HelperVoiceList { adapter::channels(raw) }
        pub fn linked_helper_personal(workspaces: bool, personal: Option<bool>, usual: bool) -> bool {
            if workspaces {personal.unwrap_or(false)} else {usual}
        }
        pub fn linked_helper_search(query: &str) -> bool { !crate::text::units::trim(query).is_empty() }
        pub fn linked_helper_offer(network: Option<LinkedService>) -> HelperOffer { helper::offer(network) }
        pub fn linked_helper_session(input: HelperSession) -> HelperResult { helper::session(input) }
        pub fn linked_helper_destination(check: HelperDestination) -> Option<LinkedRefusal> { helper::destination(check) }
        /// An asynchronous read belongs to the same account, access epoch and still enabled scope.
        pub fn linked_helper_current(guard: HelperGuard) -> bool {
            !guard.disposed && guard.session && guard.ready && guard.access && guard.allowed
        }
        pub fn linked_helper_transfer(workspaces: bool, reply: bool, current: bool, accepted: Option<bool>) -> HelperTransfer {
            use HelperTransfer::*;
            match accepted {
                Some(false) if !current => Incomplete,
                Some(true) if !current => Done,
                Some(_) => Send,
                None if !workspaces && reply => Unsupported,
                None if !current => Changed,
                None if workspaces => Check,
                None => Send,
            }
        }
        pub fn linked_helper_self(network: Option<LinkedService>, member: Option<&str>, me: Option<&str>) -> Option<String> {
            member.filter(|s| network == Some(LinkedService::Slack) && !s.is_empty()).or(me).map(Into::into)
        }
        pub fn linked_helper_page(page: Option<&str>, id: &str, ready: bool, deleted: bool) -> Option<String> {
            super::accounts::linked_page(page.filter(|_| ready && !deleted)?, id)
        }
        pub fn linked_helper_request(kind: HelperRequest, team: &str) -> DirectoryQuery {
            use HelperRequest::*;
            let op = match kind { Roles => "mention_roles", Threads => "thread_directory", Emoji => "emoji", Voice => "voice_channels" };
            DirectoryQuery { op: op.into(), team: Some(team.into()), args: crate::json!({"team":team}).to_string() }
        }
        pub fn linked_helper_archive(team: &str, actor: &str, parent: &str, private: bool, cursor: &str) -> DirectoryQuery {
            let mut body = crate::json!({"team":team, "actor":actor, "to":parent, "private":private}).into_map();
            if !cursor.is_empty() { body.set("cursor", cursor); }
            DirectoryQuery { op: "archived_threads".into(), team: Some(team.into()), args: Json::Map(body).to_string() }
        }
        pub fn linked_helper_roles(raw: &str) -> Vec<HelperRole> {
            let Ok(serde_json::Value::Object(roles)) = serde_json::from_str(raw) else { return vec![] };
            roles.into_iter().filter_map(|(id, name)| Some(HelperRole { id, name: name.as_str()?.into() })).collect()
        }
        /// Keep just one follow-up request for any number of voice changes during a read.
        pub fn linked_voice_refresh(event: VoiceRefresh, reading: bool, listed: bool, changed: bool) -> HelperVoicePlan {
            match event {
                VoiceRefresh::Change => HelperVoicePlan { read: !reading && listed, again: reading },
                VoiceRefresh::Finish => HelperVoicePlan { read: changed, again: false },
            }
        }
        pub fn linked_helper_child(team: Option<&str>, message: &str) -> String {
            format!("guild:{}:{message}", team.unwrap_or("null"))
        }
        pub fn linked_helper_access(chat: &str, team: Option<&str>, lost: Vec<&str>) -> bool {
            lost.contains(&chat) || team.is_some_and(|t| lost.contains(&t))
        }
        pub fn linked_helper_files(several: bool) -> String {
            if several { "sessions.json" } else { "session.json" }.into()
        }
        pub fn linked_helper_channels(channels: Vec<&str>, members: Vec<bool>, all: bool) -> Vec<String> {
            channels.into_iter().zip(members).filter(|(_, member)| all || *member).map(|(id, _)| id.to_owned()).collect()
        }
        pub fn discord_member(user: &str) -> String { voice::member(user) }
        pub fn discord_user(member: &str) -> Option<String> { voice::user(member).map(Into::into) }
        pub fn discord_join(guild: &str, channel: &str) -> DiscordAction { voice::join(guild, channel) }
        pub fn discord_call(guild: &str, channel: &str) -> DiscordCall { voice::call(guild, channel) }
        pub fn discord_person(raw: &str) -> DiscordPerson { voice::from_json(raw) }
        pub fn discord_channels(raw: &str) -> Vec<DiscordChannel> { voice::channels(raw) }
        pub fn discord_full(limit: i64, users: Vec<&str>, me: &str) -> bool {
            limit > 0 && users.len() as i64 >= limit && !users.contains(&me)
        }
        pub fn discord_signal(input: DiscordSignal) -> DiscordResult { voice::advance(input) }

        /// Hiding a server takes it off the rail. A voice channel there can still be in use.
        pub fn linked_workspace_queries(
            network: Option<LinkedService>, mentions: bool, synced: bool, hidden: bool, ready: bool,
        ) -> LinkedWorkspaceQueries {
            let visible = mentions && synced && !hidden;
            let discord = network == Some(LinkedService::Discord);
            LinkedWorkspaceQueries {
                roles: visible && network.is_some_and(LinkedService::has_workspaces),
                threads: visible && discord,
                voice: discord && synced && ready,
            }
        }
        /// Check the account that owns the channel before and after asking for a thread.
        pub fn linked_thread_access(check: ThreadAccess) -> bool {
            check.actions && check.ready && check.current && !check.revoked && check.member != Some(false)
                && !check.actor.is_empty() && check.actor == check.me && check.connected && check.synced && !check.hidden
        }
        /// Check the full draft before the first upload. Its mentions travel only
        /// on the last file and its author notification only on the first.
        pub fn linked_composition(known: bool, mentions: bool, notify: bool, broadcast: bool) -> bool {
            known || !(mentions || notify || broadcast)
        }
        pub fn linked_can_broadcast(threads: bool, target: Option<&str>, channel: bool) -> bool {
            threads && target.is_some() && channel
        }
        /// Restarting a helper would interrupt a call or a server copy between requests.
        pub fn linked_talking(voice: bool, cloned_ago: Option<i64>) -> bool {
            voice || cloned_ago.is_some_and(|age| age < 120_000)
        }
        /// A channel in the directory need not have a loaded conversation yet.
        pub fn linked_can_start(channel: ThreadChannel) -> bool {
            channel.network == Some(LinkedService::Discord) && channel.member && channel.writable && !channel.thread
                && !channel.archived && if channel.private { channel.restricted && !channel.announce } else { channel.normal }
        }
        pub fn linked_unread_in(
            network: Option<LinkedService>,
            team: &str,
            active: bool,
            chats: Vec<WorkspaceRead>,
            lost: Vec<String>,
        ) -> Vec<String> {
            if !active || network != Some(LinkedService::Slack) || lost.iter().any(|id| id == team) {
                return vec![];
            }
            let lost: std::collections::HashSet<_> = lost.into_iter().collect();
            chats
                .into_iter()
                .filter(|c| {
                    c.unread > 0 && c.team.as_deref() == Some(team) && !lost.contains(&c.id) && c.member.is_none_or(|member| member && !c.archived)
                })
                .map(|c| c.id)
                .collect()
        }
        /// Fixed offsets used by the workspace profile, including the release's city aliases.
        pub fn workspace_profile_clock(zone: &str, utc_minutes: i64) -> Option<String> {
            profile_clock(zone, utc_minutes)
        }
        /// A dialog must still belong to the original account after the child chat opens.
        pub fn linked_thread_result(epoch: u32, active: u32, actor: &str, current: Option<&str>, member: Option<bool>) -> bool {
            epoch == active && current == Some(actor) && member == Some(true)
        }
        /// A refresh can supersede a running load. Pagination must wait for the current cursor.
        pub fn linked_archive_start(held: Option<ThreadArchive>, reset: bool, private: Option<bool>) -> Option<ThreadArchive> {
            archive::start(held, reset, private)
        }
        /// No cursor means the query failed. Keep the last page and cursor for retry.
        pub fn linked_archive_finish(held: ThreadArchive, request: u32, next: Option<&str>, rows: Vec<ThreadArchiveRow>) -> Option<ThreadArchive> {
            archive::finish(held, request, next, rows)
        }
        pub fn linked_archive_reopened(held: ThreadArchive, id: &str) -> ThreadArchive {
            let mut archive = held;
            archive.rows.retain(|row| row.id != id);
            archive
        }
        pub fn linked_archive_page(page: &str, team: &str, parent: &str, private: bool, cursor: &str) -> ThreadPage {
            let page = Json::read(page).unwrap_or(Json::Null);
            let Some(rows) = page.get("threads").and_then(Json::list) else {
                return ThreadPage { fault: Some(ArchiveFault::Invalid), threads: vec![], next: String::new() };
            };
            let next = word(page.get("next"));
            let fault = (!next.is_empty() && next == cursor).then_some(ArchiveFault::Repeated);
            let threads = rows
                .iter()
                .filter(|r| {
                    r.get_str("kind") == Some("thread")
                        && flag(r.get("archived"))
                        && flag(r.get("private")) == private
                        && r.get_str("id").is_some_and(|id| (1..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit()))
                        && format!("guild:{team}:{}", word(r.get("parent"))) == parent
                })
                .map(Json::to_string)
                .collect();
            ThreadPage { fault, threads, next }
        }
        pub fn linked_thread_directory(page: &str) -> Vec<String> {
            let Some(Json::List(rows)) = Json::read(page) else { return vec![] };
            rows.iter().filter(|r| r.get_str("id").is_some()).map(Json::to_string).collect()
        }
        pub fn linked_workspace_icons(page: &str) -> Vec<WorkspaceIcon> {
            let Some(Json::List(rows)) = Json::read(page) else { return vec![] };
            rows.iter()
                .filter(|r| r.map().is_some())
                .map(|r| WorkspaceIcon { name: word(r.get("name")), url: word(r.get("url")), alias: word(r.get("alias")) })
                .collect()
        }
    }
}

/// A Discord child can refer both to a message in the child and to the message in the parent.
fn linked_observed(line: &str, fresh: bool) -> Vec<WorkspaceNotice> {
    let Some(m) = Json::read(line) else { return vec![] };
    let chat = word(m.get("chat"));
    let value = |name: &str| m.get(name).cloned().unwrap_or(Json::Null);
    let target = word(m.get("target"));
    let change = |message: String, kind: &str, revision: Vec<Json>| WorkspaceNotice {
        chat: chat.clone(),
        message,
        change: kind.into(),
        revision: Json::List(revision).to_string(),
        account: String::new(),
        team: String::new(),
        purge: false,
        allowed: false,
    };
    let event = word(m.get("ev"));
    match event.as_str() {
        "message" if fresh => {
            let root = m.get("thread").filter(|it| !it.is_null()).or_else(|| m.get("quote")?.get("id"));
            let root = word(root);
            let revision = vec!["reply".into(), value("id")];
            let mut out = vec![];
            if !root.is_empty() && root != word(m.get("id")) {
                out.push(change(root, "reply", revision.clone()));
            }
            out.push(change(String::new(), "reply", revision));
            out
        }
        "edited" | "cards" if fresh => {
            vec![change(target, "edited", vec![event.into(), value("text"), value("cards"), value("preview"), value("media")])]
        }
        "reaction" => vec![change(target, "reaction", vec!["reaction".into(), value("from"), value("emoji"), value("remove")])],
        "deleted" => vec![change(target, "deleted", vec![])],
        _ => vec![],
    }
}

pub(super) fn notices(account: &Account, now: i64, line: &str, fresh: bool) -> Vec<WorkspaceNotice> {
    linked_observed(line, fresh)
        .into_iter()
        .filter_map(|mut notice| {
            if notice.change == "reply" && notice.message.is_empty() {
                (notice.chat, notice.message) = account.thread_origin(&notice.chat)?;
            }
            let workspace = account.workspace_of(&notice.chat)?;
            let channel = account.channel(now, &notice.chat);
            notice.team = workspace.id.clone();
            notice.account = workspace.me.clone();
            notice.purge = channel.as_ref().is_none_or(|c| !c.member) || !account.is_synced(&workspace.id);
            let muted = workspace.muted && super::workspaces::holds(workspace.muted_until, now);
            notice.allowed = !notice.purge && workspace.connected && !account.is_hidden(&workspace.id) && !muted && channel.is_some_and(|c| !c.muted);
            Some(notice)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recorded_account_helper_eligibility() {
        let cases: serde_json::Value = serde_json::from_str(include_str!("../../vectors/account_helper_v1.json")).unwrap();
        for row in cases["queries"].as_array().unwrap() {
            let network = LinkedService::named(row[0].as_str().unwrap());
            let flags = row[1].as_i64().unwrap();
            let q = linked_workspace_queries(network, flags & 1 == 0, flags & 2 == 0, flags & 4 != 0, flags & 8 == 0);
            assert_eq!(q.roles, row[2].as_bool().unwrap());
            assert_eq!(q.threads, row[3].as_bool().unwrap());
            assert_eq!(q.voice, row[4].as_bool().unwrap());
        }
        for row in cases["threads"].as_array().unwrap() {
            let case = row[0].as_str().unwrap();
            let actor = match case {
                "noTeam" | "guest" => "",
                "notMe" => "other",
                _ => "me",
            };
            let allowed = linked_thread_access(ThreadAccess {
                actions: case != "noActions",
                ready: case != "out",
                current: case != "stale",
                revoked: case == "gone",
                member: (case != "unknown").then_some(case != "notMember"),
                actor,
                me: if case == "guest" { "" } else { "me" },
                connected: case != "away",
                synced: case != "off",
                hidden: case == "hidden",
            });
            assert_eq!(allowed, row[1].as_bool().unwrap(), "{case}");
        }
        for row in cases["busy"].as_array().unwrap() {
            assert_eq!(linked_talking(false, row[0].as_i64()), row[1].as_bool().unwrap());
        }
        assert!(linked_talking(true, None));
        for row in cases["broadcast"].as_array().unwrap() {
            let may = linked_can_broadcast(row[0].as_bool().unwrap(), row[1].as_str(), row[2].as_bool().unwrap());
            assert_eq!(may, row[3].as_bool().unwrap());
        }
    }

    #[test]
    fn a_page_has_one_parent_and_one_visibility() {
        let page = r#"{"threads":[{"id":"2","parent":"3","private":false,"archived":true,"kind":"thread"},{"id":"12x","parent":"3","archived":true,"kind":"thread"},{"id":"4","parent":"3","private":true,"archived":true,"kind":"thread"},{"id":"5","parent":"6","archived":true,"kind":"thread"}],"next":"2"}"#;
        for (private, id) in [(false, "2"), (true, "4")] {
            let got = linked_archive_page(page, "1", "guild:1:3", private, "");
            assert_eq!(got.threads.len(), 1);
            assert_eq!(Json::read(&got.threads[0]).unwrap().get_str("id"), Some(id));
            assert_eq!(got.next, "2");
        }
        assert_eq!(linked_archive_page(page, "1", "guild:1:3", false, "2").fault, Some(ArchiveFault::Repeated));
        assert_eq!(linked_archive_page("{}", "1", "guild:1:3", false, "").fault, Some(ArchiveFault::Invalid));
    }
    #[test]
    fn only_a_new_reply_reaches_its_parent() {
        let said = r#"{"ev":"message","chat":"c","id":"8","quote":{"id":"7"}}"#;
        let got = linked_observed(said, true);
        assert_eq!((got[0].message.as_str(), got[0].revision.as_str()), ("7", r#"["reply","8"]"#));
        assert!(linked_observed(said, false).is_empty());
    }
}

#[cfg(test)]
mod helper_requests {
    use super::*;
    #[test]
    fn one_follow_up_even_when_the_first_list_is_pending() {
        let first = linked_voice_refresh(VoiceRefresh::Change, true, false, false);
        assert!(first.again && !first.read);
        let second = linked_voice_refresh(VoiceRefresh::Change, true, false, first.again);
        assert!(second.again && !second.read);
        let done = linked_voice_refresh(VoiceRefresh::Finish, false, true, second.again);
        assert!(done.read && !done.again);
    }
    #[test]
    fn a_legacy_helper_only_gets_plain_batches() {
        // v0.16.6 AccountHelper.sendFiles with two paths, varying conversationV2,
        // entities and notify. A refusal occurs before either upload.
        let mut accepted = String::new();
        for known in [false, true] {
            for mentions in [false, true] {
                for notify in [false, true] {
                    accepted.push(if linked_composition(known, mentions, notify, false) { '2' } else { '0' });
                }
            }
        }
        assert_eq!(accepted, "20002222");
        assert!(!linked_composition(false, false, false, true));
        assert!(linked_composition(true, false, false, true));
    }

    #[test]
    fn requests_and_transfer_boundaries() {
        let request = linked_helper_archive("1", "me", "guild:1:2", false, "");
        assert_eq!(request.op, "archived_threads");
        assert!(Json::read(&request.args).unwrap().get("cursor").is_none());
        assert_eq!(linked_helper_transfer(true, true, false, Some(false)), HelperTransfer::Incomplete);
        assert_eq!(linked_helper_transfer(true, true, false, Some(true)), HelperTransfer::Done);
        assert_eq!(linked_helper_transfer(false, true, true, None), HelperTransfer::Unsupported);
        assert!(linked_helper_access("guild:1:2", Some("1"), vec!["1"]));
        assert_eq!(linked_helper_self(Some(LinkedService::Slack), Some("local"), Some("me")).as_deref(), Some("local"));
    }
}
