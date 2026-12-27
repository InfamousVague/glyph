//! Read a weekly snapshot without opening a chat, changing read marks or moving the live history cursor.
//! The client holds an independent plan for each reader. No cursor or pending thread survives cancellation.
use super::{Account, LinkedChat, LinkedMessage, LinkedService, flag, put, word};
use crate::json::Json;
use crate::{json, names, wire};

names! {
    pub enum SnapshotKind { Directory, Roots, History, Thread }
    pub enum SnapshotError { Incomplete, Repeated, Unavailable }
}

wire! {
    pub struct SnapshotRoot {
        pub chat: String,
        pub id: String,
    }
    pub struct SnapshotPlan {
        pub kind: SnapshotKind,
        pub team: Option<String>,
        pub chat: String,
        pub since: i64,
        pub roots: Vec<String>,
        pub cursors: Vec<String>,
    }
    pub struct SnapshotQuery {
        pub op: String,
        pub args: String,
    }
    pub struct SnapshotPage {
        pub chats: Vec<LinkedChat>,
        pub messages: Vec<LinkedMessage>,
        pub roots: Vec<SnapshotRoot>,
        pub next: Option<SnapshotPlan>,
        pub fault: Option<SnapshotError>,
    }
}

impl SnapshotPlan {
    pub(super) fn query(&self) -> SnapshotQuery {
        use SnapshotKind::*;
        let (op, mut args) = match self.kind {
            Directory => ("recap_chats", json!({}).into_map()),
            Roots => ("recap_roots", json!({"before_ts":self.since}).into_map()),
            History => ("history", json!({"chat":self.chat.as_str(),"quiet":true,"paged":true}).into_map()),
            Thread => {
                let around = format!("{:.6}", self.since as f64 / 1000.0);
                let root = self.roots.first().map(String::as_str).unwrap_or_default();
                ("thread", json!({"to":self.chat.as_str(),"target":root,"paged":true,"around":around}).into_map())
            }
        };
        put(&mut args, "team", self.team.as_deref());
        put(&mut args, if self.kind == History { "before" } else { "cursor" }, self.cursors.last().map(String::as_str));
        SnapshotQuery { op: op.into(), args: Json::Map(args).to_string() }
    }

    /// Report a cursor fault after delivering this page's valid rows, just as the stream did.
    fn advance(mut self, network: LinkedService, cursor: String, more: bool) -> Result<Option<Self>, SnapshotError> {
        use SnapshotKind::*;
        let repeated = !cursor.is_empty() && self.cursors.contains(&cursor);
        if !super::start::linked_more(&cursor, more, repeated) {
            return Err(if cursor.is_empty() {
                SnapshotError::Incomplete
            } else if self.kind == History {
                SnapshotError::Repeated
            } else {
                SnapshotError::Unavailable
            });
        }
        if !cursor.is_empty() {
            self.cursors.push(cursor);
            return Ok(Some(self));
        }
        if network == LinkedService::Slack && matches!(self.kind, History | Thread) {
            if self.kind == Thread && !self.roots.is_empty() {
                self.roots.remove(0);
            }
            if !self.roots.is_empty() {
                self.kind = Thread;
                self.cursors.clear();
                return Ok(Some(self));
            }
        }
        Ok(None)
    }

    pub(super) fn read(
        mut self,
        account: &mut Account,
        now: i64,
        network: LinkedService,
        line: &str,
        mut deleted: Vec<String>,
    ) -> Option<SnapshotPage> {
        let page = Json::read(line)?;
        page.map()?;
        let mut out = SnapshotPage { chats: vec![], messages: vec![], roots: vec![], next: None, fault: None };
        let mut next = word(page.get("next"));
        let mut more = flag(page.get("more"));
        match self.kind {
            SnapshotKind::Directory => {
                for row in page.get("chats")?.list()? {
                    let id = word(row.get("id"));
                    if !id.is_empty()
                        && account.team_of(&id) == self.team
                        && row.get("member") != Some(&Json::Bool(false))
                        && !flag(row.get("archived"))
                    {
                        out.chats.push(account.drawn_row(now, row.map()?));
                    }
                }
            }
            SnapshotKind::Roots => {
                let roots = page.get("roots")?;
                roots.map()?;
                for (chat, ids) in roots.members() {
                    if account.team_of(chat) != self.team {
                        continue;
                    }
                    for id in ids.list()?.iter().filter_map(Json::str).filter(|id| !id.is_empty()) {
                        out.roots.push(SnapshotRoot { chat: chat.clone(), id: id.into() });
                    }
                }
            }
            SnapshotKind::History | SnapshotKind::Thread => {
                deleted.extend(account.deleted_in(&self.chat));
                let deleted: std::collections::HashSet<_> = deleted.into_iter().collect();
                let mut oldest = None;
                for row in page.get("messages")?.list()? {
                    let id = word(row.get("id"));
                    if id.is_empty() || deleted.contains(&id) || row.get("chat").is_some_and(|c| !c.is_null() && c.str() != Some(&self.chat)) {
                        continue;
                    }
                    let m = account.found(&self.chat, row.map()?).message;
                    if self.kind == SnapshotKind::Thread {
                        if m.thread.as_ref() != self.roots.first() {
                            continue;
                        }
                    } else if m.thread.is_none() {
                        if oldest.as_ref().is_none_or(|(at, _)| m.at < *at) {
                            oldest = Some((m.at, m.id.clone()));
                        }
                        if network == LinkedService::Slack
                            && (m.replies > 0 || m.last_reply.is_some())
                            && m.last_reply.is_none_or(|at| at >= self.since)
                            && !self.roots.contains(&m.id)
                        {
                            self.roots.push(m.id.clone());
                            out.roots.push(SnapshotRoot { chat: self.chat.clone(), id: m.id.clone() });
                        }
                    }
                    if m.at >= self.since {
                        out.messages.push(m);
                    }
                }
                if self.kind == SnapshotKind::History {
                    more &= oldest.as_ref().is_none_or(|(at, _)| *at >= self.since);
                    next = if !more {
                        String::new()
                    } else if let Some(v) = page.get("before").filter(|v| !v.is_null()) {
                        super::said(v)
                    } else {
                        oldest.map(|(_, id)| id).unwrap_or_default()
                    };
                }
            }
        }
        match self.advance(network, next, more) {
            Ok(plan) => out.next = plan,
            Err(fault) => out.fault = Some(fault),
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pages_and_threads_do_not_share_cursors() {
        let history = SnapshotPlan {
            kind: SnapshotKind::History,
            team: None,
            chat: "ch".into(),
            since: 4000,
            roots: vec!["one".into(), "two".into()],
            cursors: vec![],
        };
        let slack = LinkedService::Slack;
        let previous = history.advance(slack, "c".into(), true).unwrap().unwrap();
        assert_eq!(previous.clone().advance(slack, "c".into(), true), Err(SnapshotError::Repeated));
        assert_eq!(previous.clone().advance(slack, "".into(), true), Err(SnapshotError::Incomplete));
        assert_eq!(previous.clone().advance(LinkedService::Discord, "".into(), false), Ok(None));
        let first = previous.advance(slack, "".into(), false).unwrap().unwrap();
        assert_eq!(first.query().args, r#"{"to":"ch","target":"one","paged":true,"around":"4.000000"}"#);
        let next = first.advance(slack, "c".into(), true).unwrap().unwrap();
        let second = next.advance(slack, "".into(), false).unwrap().unwrap();
        assert_eq!(second.roots, ["two"]);
        assert!(second.cursors.is_empty());
        assert_eq!(second.advance(slack, "".into(), false), Ok(None));
    }
}
