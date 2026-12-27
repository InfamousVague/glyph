//! A service's existing conversations, the local roster and an explicit remote lookup.
//! Only the last may disclose the query outside this device. Results never add trusted contacts.
use super::accounts::LinkedView;
use super::lists::{DirectChat, RosterTeam, linked_accepts_lookup, linked_directory, linked_directs, linked_matches};
use super::{LinkedGroupChange, LinkedService, flag, word};
use crate::json::Json;
use crate::text::units;
use crate::{calls, json, wire};
use std::collections::{HashMap, HashSet};

wire! {
    pub struct LocalConversation<'a> {
        pub id: &'a str,
        pub target: Option<&'a str>,
        pub group: bool,
        pub service: bool,
        pub stranger: bool,
        pub cold: bool,
    }
    pub struct LinkedIdentity {
        pub name: String,
        pub username: String,
    }
    pub struct LinkedContactFields<'a> {
        pub name: &'a str,
        pub handle: Option<&'a str>,
        pub number: Option<&'a str>,
    }
    pub struct DirectoryReply<'a> {
        pub view: LinkedView,
        pub before: Option<&'a str>,
        pub current: Option<&'a str>,
        pub hidden: Vec<&'a str>,
        pub people: Vec<&'a str>,
    }
    pub struct LinkedCheck {
        pub active: bool,
        pub original: i64,
        pub current: i64,
        pub ready: bool,
        pub allowed: bool,
    }

    pub struct LinkedListRow {
        pub at: i64,
        pub off: bool,
        pub archived: bool,
    }
    pub struct LinkedListName {
        pub id: String,
        pub name: String,
        pub contact: bool,
    }
    pub struct RosterBook {
        pub network: LinkedService,
        pub me: Option<String>,
        pub teams: Vec<RosterTeam>,
        pub chats: Vec<DirectChat>,
        pub hidden: Vec<String>,
    }
    pub struct RosterContact {
        pub id: String,
        pub team: Option<String>,
        pub name: String,
        pub handle: Option<String>,
        pub avatar: Option<String>,
        pub number: Option<String>,
    }
    pub struct RosterPage {
        pub team: Option<String>,
        pub rows: String,
    }
    pub struct DirectoryQuery {
        pub op: String,
        pub args: String,
        pub team: Option<String>,
    }
    pub struct DirectChoice {
        /// No existing conversation. Ask the service to open one.
        pub chat: Option<String>,
    }
}

type Key = (Option<String>, String);

impl RosterBook {
    fn directs(&self) -> Vec<DirectChat> {
        linked_directs(self.network == LinkedService::Slack, self.teams.clone(), self.chats.clone(), self.hidden.clone(), self.me.as_deref())
    }
    fn mine(&self, team: Option<&str>) -> Option<&str> {
        let team = team?;
        self.teams.iter().find(|t| t.id == team)?.me.as_deref()
    }
    fn has_team(&self, team: Option<&str>) -> bool {
        team.is_none_or(|id| self.teams.iter().any(|t| t.id == id))
    }
    fn excluded(&self) -> HashSet<Key> {
        self.directs().into_iter().filter(|r| r.chat.is_none()).map(|r| (r.team, r.who)).collect()
    }
}

fn handle(name: &str) -> Option<String> {
    let name = units::trim(name);
    (!name.is_empty()).then(|| if name.starts_with('@') { name.into() } else { format!("@{name}") })
}

impl LocalConversation<'_> {
    fn direct(&self) -> bool {
        !(self.group || self.service || self.stranger || self.cold)
    }
}

calls! {
    now {
        /// Keep the position of the first saved contact but the details of the last. Conversations
        /// fill gaps, never overwrite a saved contact. Both the chat and the person must be visible.
        pub fn linked_local_directory(contacts: Vec<String>, chats: Vec<LocalConversation>, hidden: Vec<&str>) -> Vec<u32> {
            let hidden: HashSet<_> = hidden.into_iter().collect();
            let mut slots = HashMap::new();
            let mut result = vec![];
            for (i, id) in contacts.iter().enumerate() {
                if hidden.contains(id.as_str()) { continue }
                let slot = *slots.entry(id.as_str()).or_insert_with(|| { result.push(0); result.len() - 1 });
                result[slot] = i as u32;
            }
            for (i, chat) in chats.iter().enumerate() {
                let Some(person) = chat.target else { continue };
                if !chat.direct() || hidden.contains(chat.id) || hidden.contains(person) || slots.contains_key(chat.id) { continue }
                slots.entry(person).or_insert_with(|| { result.push((contacts.len() + i) as u32); result.len() - 1 });
            }
            result
        }
        /// Archive affects the chat list only. A pending search uses the lists
        /// at the time its answer arrives, including changes made during the request.
        pub fn linked_directory_hidden(deleted: &str, blocked: &str, held: Vec<String>) -> Vec<String> {
            let mut ids = super::lists::linked_list(deleted);
            ids.extend(super::lists::linked_list(blocked));
            ids.extend(held);
            let mut seen = HashSet::new();
            ids.retain(|id| seen.insert(id.clone()));
            ids
        }
        pub fn linked_directory_matches(rows: Vec<LinkedContactFields>, query: &str) -> Vec<u32> {
            (0u32..).zip(rows).filter_map(|(i, row)| linked_matches(row.name, row.handle, row.number, query).then_some(i)).collect()
        }
        pub fn linked_query_allowed(view: LinkedView, supported: bool) -> bool {
            view == LinkedView::Ready && supported
        }
        pub fn linked_other_person(id: &str, me: Option<&str>) -> bool {
            Some(id) != me
        }
        pub fn linked_has_contact(id: &str, me: Option<&str>, contact: bool) -> bool {
            contact && linked_other_person(id, me)
        }
        pub fn linked_is_pinned(remote: bool, local: bool) -> bool {
            remote || local
        }
        pub fn linked_contact_allowed(view: LinkedView, network: &str, source: &str, hidden: bool) -> bool {
            view == LinkedView::Ready && network == source && !hidden
        }
        pub fn linked_existing_direct(chat: LocalConversation, same: bool) -> Option<String> {
            (same && chat.direct()).then(|| chat.id.into())
        }
        pub fn linked_direct_result(chat: Option<&str>, refused: bool, hidden: bool) -> Option<String> {
            chat.filter(|_| !refused && !hidden).map(str::to_owned)
        }
        pub fn linked_lookup_reply(reply: DirectoryReply) -> Vec<u32> {
            if reply.view != LinkedView::Ready || reply.before != reply.current { return vec![] }
            let hidden: HashSet<_> = reply.hidden.into_iter().collect();
            reply.people.iter().enumerate().filter(|(_, id)| !hidden.contains(**id)).map(|(i, _)| i as u32).collect()
        }
        pub fn linked_profile_allowed(supported: bool, view: LinkedView, user: &str, username: &str) -> bool {
            supported && view == LinkedView::Ready && !(user.is_empty() && username.is_empty())
        }
        pub fn linked_identity(name: &str, phone: &str, handle: &str) -> LinkedIdentity {
            LinkedIdentity { name: if name == phone { String::new() } else { name.into() }, username: handle.strip_prefix('@').unwrap_or(handle).into() }
        }
        pub fn linked_no_change(change: LinkedGroupChange) -> bool {
            change.title.is_none() && change.description.is_none() && change.picture.is_none() && change.timer.is_none()
                && change.add.is_empty() && change.remove.is_empty() && change.admin.is_empty() && change.unadmin.is_empty()
                && change.admins_write.is_none() && change.admins_edit.is_none() && change.admins_add.is_none() && !change.leave
        }
        pub fn linked_personal(network: &str) -> bool {
            !matches!(network, "slack" | "discord")
        }
        pub fn linked_enabled(official: bool, view: LinkedView, choice: &str) -> bool {
            official || super::start::linked_started_here(view) || choice == "on"
        }
        pub fn linked_can_connect(soon: bool, enabled: bool, view: LinkedView, wanting: bool, fetching: bool) -> bool {
            !soon && (enabled || view != LinkedView::Unavailable || wanting || fetching)
        }
        pub fn linked_wants_helper(view: LinkedView, offered: bool) -> bool {
            view == LinkedView::Unavailable && offered
        }
        /// Recheck on both sides of each asynchronous read, including the trip to the core.
        pub fn linked_snapshot_current(check: LinkedCheck) -> bool {
            check.active && check.original == check.current && check.ready && check.allowed
        }

        /// Use the displayed time, including any sub-millisecond part of a local message.
        pub fn linked_chat_order(rows: Vec<LinkedListRow>, archived: bool) -> Vec<u32> {
            let mut picked: Vec<_> = rows.iter().enumerate()
                .filter(|(_, r)| !r.off && r.archived == archived)
                .map(|(i, _)| i as u32)
                .collect();
            picked.sort_by_key(|i| std::cmp::Reverse(rows[*i as usize].at));
            picked
        }
        pub fn linked_unread_count(ids: Vec<&str>, unread: Vec<i64>, held: Vec<&str>) -> u32 {
            let held: HashSet<_> = held.into_iter().collect();
            ids.into_iter().zip(unread).filter(|(id, n)| *n > 0 && !held.contains(*id)).count() as u32
        }
        /// Account-owned contacts, separate from remote searches and workspace rosters.
        pub fn linked_contacts(rows: Vec<LinkedListName>, me: Option<&str>, nameless: &str) -> Vec<String> {
            let mut picked: Vec<_> = rows.into_iter()
                .filter(|r| linked_has_contact(&r.id, me, r.contact))
                .map(|r| {
                    let name = if r.name.is_empty() { nameless } else { &r.name };
                    (name.to_lowercase(), r.id)
                })
                .collect();
            picked.sort_by(|a,b| units::order(&a.0, &b.0));
            picked.into_iter().map(|(_,id)| id).collect()
        }
        pub fn roster_handle(name: Option<&str>) -> Option<String> {
            name.and_then(handle)
        }
        /// The arguments sent to a local roster. A service directory is only asked by roster_lookup.
        pub fn roster_queries(network: LinkedService, teams: Vec<String>, query: &str) -> Vec<DirectoryQuery> {
            let query = units::trim(query);
            super::lists::linked_rosters(Some(network), teams, query)
                .into_iter()
                .map(|r| {
                    let mut args = json!({"query":query}).into_map();
                    if r.op == "contacts" {
                        args.set("teams", Json::List(r.teams.into_iter().map(Json::from).collect()));
                    }
                    super::put(&mut args, "team", r.team.as_deref());
                    DirectoryQuery { op: r.op, team: r.team, args: Json::Map(args).to_string() }
                })
                .collect()
        }
        /// The order is the order the conversations came in, including archived chats.
        pub fn roster_directs(book: RosterBook) -> Vec<DirectChat> {
            book.directs()
        }

        /// The first DM needs either a local roster or an explicit lookup. A deleted, blocked or held
        /// conversation cannot be opened through a roster result, even if the result is older than the block.
        pub fn roster_choice(book: RosterBook, team: Option<String>, who: &str, lookup: bool) -> Option<DirectChoice> {
            if !book.has_team(team.as_deref()) || book.hidden.iter().any(|id| id == who) {
                return None;
            }
            if let Some(r) = book.directs().into_iter().find(|r| r.team == team && r.who == who) {
                return Some(DirectChoice { chat: Some(r.chat?) });
            }
            (book.network.has_workspaces() || (lookup && super::start::linked_offer(book.network).is_some())).then_some(DirectChoice { chat: None })
        }

        /// Called only for an explicit search. Slack ids belong to the workspace, Discord ids to the account.
        pub fn roster_lookup(network: LinkedService, query: &str, scope: Option<&str>, synced: Vec<&str>) -> Option<DirectoryQuery> {
            let query = units::trim(query);
            let query = query.strip_prefix('@').unwrap_or(query);
            if !linked_accepts_lookup(query) || super::start::linked_offer(network).is_none() {
                return None;
            }
            let mut args = json!({"query":query}).into_map();
            if network.has_workspaces() {
                let team = scope.filter(|id| synced.contains(id))?;
                args.set("team", team);
            }
            Some(DirectoryQuery {
                op: if network == LinkedService::Discord { "people" } else { "lookup" }.into(),
                team: scope.filter(|_| network == LinkedService::Slack).map(String::from),
                args: Json::Map(args).to_string(),
            })
        }

        pub fn roster_found(book: RosterBook, page: RosterPage) -> Vec<RosterContact> {
            let excluded = book.excluded();
            let mine = book.mine(page.team.as_deref());
            let hidden = book.hidden.iter().map(String::as_str).collect();
            linked_directory(&page.rows, book.me.as_deref(), hidden)
                .into_iter()
                .filter(|p| Some(p.id.as_str()) != mine && !excluded.contains(&(page.team.clone(), p.id.clone())))
                .map(|p| RosterContact {
                    id: p.id,
                    team: page.team.clone(),
                    name: p.name,
                    handle: p.handle,
                    avatar: None,
                    number: p.number.filter(|_| page.team.is_none()),
                })
                .collect()
        }

        /// A failed workspace does not discard the other workspaces or local DMs. Last matching name wins.
        pub fn roster_matches(book: RosterBook, query: &str, direct: Vec<RosterContact>, pages: Vec<RosterPage>) -> Vec<RosterContact> {
            let mut seen = HashMap::new();
            let mut matches = Vec::new();
            let mut add = |p: RosterContact| {
                if !linked_matches(&p.name, p.handle.as_deref(), p.number.as_deref(), query) {
                    return;
                }
                let at = *seen.entry((p.team.clone(), p.id.clone())).or_insert(matches.len());
                if at == matches.len() {
                    matches.push(p);
                } else {
                    matches[at] = p;
                }
            };
            direct.into_iter().for_each(&mut add);
            let hidden: HashSet<_> = book.hidden.iter().collect();
            let excluded = book.excluded();
            for RosterPage { team, rows } in pages {
                if !book.has_team(team.as_deref()) {
                    continue;
                }
                let mine = book.mine(team.as_deref());
                let Some(Json::List(rows)) = Json::read(&rows) else { continue };
                for row in rows {
                    let id = word(row.get("id"));
                    let name = units::trim(&word(row.get("name"))).to_owned();
                    if flag(row.get("bot"))
                        || id.is_empty()
                        || name.is_empty()
                        || mine == Some(id.as_str())
                        || book.me.as_ref() == Some(&id)
                        || hidden.contains(&id)
                        || excluded.contains(&(team.clone(), id.clone()))
                    {
                        continue;
                    }
                    let handle = row.get_str("handle").and_then(handle);
                    let avatar = row.get_str("avatar").filter(|s| !s.is_empty()).map(String::from);
                    add(RosterContact { id, team: team.clone(), name, handle, avatar, number: None });
                }
            }
            matches.sort_by_cached_key(|p| p.name.to_lowercase().encode_utf16().collect::<Vec<_>>());
            matches
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn archive_and_local_contact_lists_keep_their_own_members() {
        let rows = [(5, false, false), (8, true, false), (10, false, true), (6, false, false), (6, false, false)]
            .into_iter()
            .map(|(at, off, archived)| LinkedListRow { at, off, archived })
            .collect::<Vec<_>>();
        assert_eq!(linked_chat_order(rows.clone(), false), [3, 4, 0]);
        assert_eq!(linked_chat_order(rows, true), [2]);
        assert_eq!(linked_unread_count(vec!["one", "two", "three"], vec![5, 1, 0], vec!["two"]), 1);
        let names = [("1", "Bob", true), ("2", "amy", true), ("3", "Ali", false), ("4", "Me", true), ("5", "", true)]
            .into_iter()
            .map(|(id, name, contact)| LinkedListName { id: id.into(), name: name.into(), contact })
            .collect();
        assert_eq!(linked_contacts(names, Some("4"), "Ann"), ["2", "5", "1"]);
    }

    fn book() -> RosterBook {
        RosterBook { network: LinkedService::Discord, me: Some("me-1".into()), teams: vec![], chats: vec![], hidden: vec![] }
    }
    #[test]
    fn the_last_matching_name_in_the_local_roster_wins() {
        let rows = r#"[{"id":"a","name":"Avery"},{"id":"b","name":"Ada"},{"id":"a","name":"  Zara  ","handle":" @A "},{"id":"bot","name":"Ana","bot":true},{"id":"me-1","name":"Amy"}]"#;
        let got = roster_matches(book(), "a", vec![], vec![RosterPage { team: None, rows: rows.into() }]);
        assert_eq!(
            got.iter().map(|it| (it.id.as_str(), it.name.as_str(), it.handle.as_deref())).collect::<Vec<_>>(),
            [("b", "Ada", None), ("a", "Zara", Some("@A"))]
        );
    }
    #[test]
    fn unavailable_dms_cannot_be_reopened_by_an_old_result() {
        let mut book = book();
        book.chats.push(DirectChat { team: None, who: "a".into(), chat: Some("t".into()) });
        book.hidden.push("t".into());
        assert!(roster_found(book.clone(), RosterPage { team: None, rows: r#"[{"id":"a"}]"#.into() }).is_empty());
        assert_eq!(roster_choice(book, None, "a", true), None);
        assert!(roster_lookup(LinkedService::Discord, "@amy", Some("x"), vec!["a"]).is_none());
        assert_eq!(roster_lookup(LinkedService::Slack, " @amy ", Some("a"), vec!["a"]).unwrap().args, r#"{"query":"amy","team":"a"}"#);
    }
}

#[cfg(test)]
mod local_tests {
    use super::*;
    /// v0.16.6 resolved a delayed Signal lookup after "held" was released
    /// and "now" was held instead. Matching a name, handle or number keeps input order.
    #[test]
    fn directory_replies_consult_the_current_hidden_list() {
        let hidden = |held: &str| linked_directory_hidden("d", "b", vec![held.into(), "d".into()]);
        assert_eq!(hidden("held"), ["d", "b", "held"]);
        let current = hidden("now");
        let kept = linked_lookup_reply(DirectoryReply {
            view: LinkedView::Ready,
            before: Some("me"),
            current: Some("me"),
            hidden: current.iter().map(String::as_str).collect(),
            people: vec!["now", "held", "b", "d", "ok"],
        });
        assert_eq!(kept, [1, 4]);
        let rows = vec![
            LinkedContactFields { name: "Ada", handle: None, number: Some("+1 234") },
            LinkedContactFields { name: "May", handle: Some("@Add"), number: None },
            LinkedContactFields { name: "Ad", handle: None, number: None },
        ];
        for (query, found) in [(" aD ", vec![0, 1, 2]), ("@ad", vec![1]), ("234", vec![0]), ("23", vec![]), ("", vec![])] {
            assert_eq!(linked_directory_matches(rows.clone(), query), found);
        }
        assert!(!linked_query_allowed(LinkedView::SignedOut, true));
        assert!(!linked_has_contact("me", Some("me"), true));
        assert!(linked_is_pinned(true, false));
        assert!(linked_is_pinned(false, true));
    }

    #[test]
    fn local_directory_keeps_contact_order_and_rejects_hidden_or_cold_chats() {
        let chat = |id, target, cold| LocalConversation { id, target: Some(target), group: false, service: false, stranger: false, cold };
        let saved = vec!["a".into(), "b".into(), "a".into()];
        let chats = vec![chat("one", "a", false), chat("two", "c", true), chat("three", "d", false), chat("four", "e", false)];
        assert_eq!(linked_local_directory(saved, chats, vec!["b", "three"]), [2, 6]);
        assert!(!linked_contact_allowed(LinkedView::Ready, "a", "b", false));
        assert!(
            linked_lookup_reply(DirectoryReply { view: LinkedView::Ready, before: Some("a"), current: Some("b"), hidden: vec![], people: vec!["a"] })
                .is_empty()
        );
        let id = linked_identity("123", "123", "@@other");
        assert_eq!((id.name.as_str(), id.username.as_str()), ("", "@other"));
        assert!(!linked_snapshot_current(LinkedCheck { active: true, original: 0, current: 1, ready: true, allowed: true }));
        assert!(linked_enabled(false, LinkedView::SigningIn, ""));
        assert!(!linked_can_connect(true, true, LinkedView::Ready, true, true));
    }
}
