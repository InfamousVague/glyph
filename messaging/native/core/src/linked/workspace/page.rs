//! Sidebar sections, menus, and the messages a person asked to see in a workspace.
use crate::linked::layout::{ChannelGroup, PlacedChannel, channel_groups};
use crate::linked::{LinkedChannel, LinkedKind};
use crate::text::units;
use crate::{calls, wire};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

wire! {
    pub struct WorkspaceMoves {
        pub groups: Vec<u32>,
        pub ungrouped: bool,
    }
    pub struct WorkspacePlugin {
        pub form: bool,
        pub paused: bool,
        pub enabled: bool,
    }
    pub struct WorkspaceOriginal {
        pub id: String,
        pub mine: bool,
    }
    pub struct WorkspaceFoldRow {
        pub unread:i64,
        pub muted:bool,
        pub selected:bool,
    }
    pub struct WorkspaceFold {
        pub shown:bool,
        pub children:Vec<u32>,
    }
    pub struct WorkspaceActionsMenu {
        pub read:bool,
        pub directory:bool,
        pub hide:bool,
        pub address:bool,
    }
    pub struct WorkspaceSlot<'a> {
        pub category_position: i64,
        pub category_id: &'a str,
        pub position: i64,
        pub parent: &'a str,
        pub chat: &'a str,
        pub thread: bool,
        pub name: &'a str,
    }
    pub struct WorkspaceBadgeRow<'a> {
        pub team: Option<&'a str>,
        pub unread: i64,
        pub muted: bool,
        pub kind: &'a str,
        pub mentions: i64,
    }
    pub struct WorkspaceBadgeCount {
        pub team: String,
        pub unread: i64,
        pub mentions: i64,
    }

    /// Chats come first. A joined channel known only to the directory has no chat yet.
    pub struct WorkspaceRow {
        pub id:String,
        pub name:String,
        pub kind:LinkedKind,
        pub at:i64,
        pub directory:bool,
        pub revoked:bool,
        pub channel:Option<LinkedChannel>,
    }
    pub struct WorkspaceVoice {
        pub id:String,
        pub name:String,
        pub category:String,
        pub category_id:String,
        pub category_position:i64,
        pub position:i64,
    }
    pub struct WorkspaceChildren {
        pub parent:String,
        pub threads:Vec<String>,
    }
    pub struct WorkspacePage {
        pub groups:Vec<ChannelGroup>,
        pub children:Vec<WorkspaceChildren>,
        pub direct:Vec<String>,
    }
    pub struct WorkspaceMemberRow {
        pub id:String,
        pub me:bool,
        pub owner:bool,
        pub admin:bool,
        pub phone:Option<String>,
    }
    pub struct WorkspacePerson {
        pub id:String,
        pub role:String,
        pub actions:Vec<String>,
    }
    pub struct WorkspaceTexted {
        pub id:String,
        pub number:Option<String>,
        pub texter:bool,
        pub me:bool,
    }
    pub struct WorkspaceMention {
        pub id:String,
        pub mine:bool,
        pub event:bool,
        pub blocked:bool,
        pub thread:Option<String>,
        pub reply:Option<String>,
        pub author:Option<String>,
        pub mentioned:bool,
        pub unread:bool,
    }
}

impl<'a> From<&'a LinkedChannel> for WorkspaceSlot<'a> {
    fn from(c: &'a LinkedChannel) -> Self {
        Self {
            category_position: c.category_position,
            category_id: &c.category_id,
            position: c.position,
            parent: &c.parent,
            chat: &c.chat,
            thread: c.thread,
            name: &c.name,
        }
    }
}

/// A Discord thread follows its channel at the same service position.
fn channel_order(a: WorkspaceSlot<'_>, b: WorkspaceSlot<'_>) -> std::cmp::Ordering {
    fn base<'a>(c: &WorkspaceSlot<'a>) -> &'a str {
        if c.thread { c.parent } else { c.chat }
    }
    a.category_position
        .cmp(&b.category_position)
        .then_with(|| units::order(a.category_id, b.category_id))
        .then_with(|| a.position.cmp(&b.position))
        .then_with(|| units::order(base(&a), base(&b)))
        .then_with(|| a.thread.cmp(&b.thread))
        .then_with(|| units::order(&a.name.to_lowercase(), &b.name.to_lowercase()))
}

fn page(layout: &str, rows: Vec<WorkspaceRow>, voice: Vec<WorkspaceVoice>) -> WorkspacePage {
    let mut direct = vec![];
    let mut channels = vec![];
    let mut listed = HashSet::new();
    let mut categorized = false;
    for r in rows {
        if r.revoked {
            continue;
        }
        if matches!(r.kind, LinkedKind::Group | LinkedKind::Direct) {
            if !r.directory {
                direct.push((r.id, r.at))
            }
            continue;
        }
        if let Some(ch) = &r.channel {
            if ch.chat != r.id || !ch.member || r.directory && ch.archived {
                continue;
            }
            categorized |= !ch.category_id.is_empty();
        } else if r.directory {
            continue;
        }
        if listed.insert(r.id.clone()) {
            channels.push(r)
        }
    }
    direct.sort_by_key(|r| Reverse(r.1));
    if categorized {
        channels.sort_by(|a, b| match (&a.channel, &b.channel) {
            (Some(a), Some(b)) => channel_order(a.into(), b.into()),
            _ => b.channel.is_some().cmp(&a.channel.is_some()),
        });
    } else {
        channels.sort_by_cached_key(|c| c.name.to_lowercase().encode_utf16().collect::<Vec<_>>());
    }
    let mut items = vec![];
    let mut threads: HashMap<String, Vec<String>> = HashMap::new();
    for row in channels {
        let channel = row.channel.as_ref();
        if let Some(ch) = channel.filter(|v| v.thread && listed.contains(&v.parent) && v.parent != row.id) {
            threads.entry(ch.parent.clone()).or_default().push(row.id);
            continue;
        }
        items.push(PlacedChannel {
            id: row.id,
            name: row.name,
            voice: false,
            group: channel.filter(|_| categorized).map(|c| c.category_id.clone()).unwrap_or_default(),
            group_name: channel.map(|c| c.category.clone()).unwrap_or_default(),
            group_position: channel.map_or(-1, |c| c.category_position),
            position: channel.map_or(1 << 30, |c| c.position),
        });
    }
    for v in voice {
        if listed.insert(v.id.clone()) {
            items.push(PlacedChannel {
                id: v.id,
                name: v.name,
                voice: true,
                group: v.category_id,
                group_name: v.category,
                group_position: v.category_position,
                position: v.position,
            })
        }
    }
    let mut children = vec![];
    let groups = channel_groups(layout, items);
    for group in &groups {
        for parent in &group.channels {
            if let Some(threads) = threads.remove(parent) {
                children.push(WorkspaceChildren { parent: parent.clone(), threads });
            }
        }
    }
    WorkspacePage { groups, children, direct: direct.into_iter().map(|it| it.0).collect() }
}

fn person(p: WorkspaceMemberRow, admins: bool, remove: bool) -> WorkspacePerson {
    let mut actions = vec![];
    if !p.owner && !p.me {
        if admins {
            actions.push(if p.admin { "unadmin" } else { "admin" }.into())
        }
        if remove {
            actions.push("remove".into())
        }
    }
    if p.phone.is_some() {
        actions.push("copy".into())
    }
    let role = if p.owner {
        "owner"
    } else if p.admin {
        "admin"
    } else {
        "member"
    };
    WorkspacePerson { id: p.id, role: role.into(), actions }
}

calls! {
    now {
        pub fn workspace_compare(a: WorkspaceSlot, b: WorkspaceSlot) -> i64 {
            channel_order(a, b) as i64
        }
        pub fn workspace_is_muted(muted: bool, until: Option<i64>, now: i64) -> bool {
            muted && until.is_none_or(|end| end > now)
        }
        pub fn workspace_only(network: &str, synced: bool, hidden: bool, kind: &str) -> bool {
            network != "slack" || !synced || hidden || !matches!(kind, "dm" | "group")
        }
        pub fn workspace_rail(enabled: bool, ready: bool, hidden: Vec<bool>) -> Vec<u32> {
            if !enabled || !ready { return Vec::new() }
            hidden.iter().enumerate().filter(|(_, h)| !**h).map(|(i, _)| i as u32).collect()
        }
        /// One unread per chat. A direct message counts towards mentions in full.
        pub fn workspace_badges(rows: Vec<WorkspaceBadgeRow>) -> Vec<WorkspaceBadgeCount> {
            let mut counts = std::collections::BTreeMap::new();
            for row in rows {
                let Some(team) = row.team else { continue };
                if row.unread <= 0 || row.muted { continue }
                let count = counts.entry(team).or_insert_with(|| WorkspaceBadgeCount { team: team.into(), unread: 0, mentions: 0 });
                count.unread += 1;
                count.mentions += if matches!(row.kind, "dm" | "group") { row.unread } else { row.mentions };
            }
            counts.into_values().collect()
        }

        /// A Slack channel's name is limited in UTF-16 units.
        pub fn workspace_channel_name(words: &str) -> String {
            let lower = units::trim(words).to_lowercase();
            let mut name = String::new();
            let mut space = false;
            for c in lower.strip_prefix('#').unwrap_or(&lower).chars() {
                if c.is_whitespace() || c == '\u{feff}' {
                    if !space {
                        name.push('-')
                    }
                    space = true;
                } else {
                    if c.is_ascii_alphanumeric() || c == '_' || c == '-' || c >= '\u{c0}' {
                        name.push(c)
                    }
                    space = false;
                }
            }
            units::start(&name, 80)
        }
        pub fn workspace_moves(drawn:Vec<ChannelGroup>,channel:Option<&str>)->WorkspaceMoves{
            let current=channel.and_then(|id|drawn.iter().find(|g|g.channels.iter().any(|c|c==id)).map(|g|g.id.as_str()));
            let groups=drawn.iter().enumerate().filter_map(|(i,g)|(Some(g.id.as_str())!=current).then_some(i as u32)).collect();
            WorkspaceMoves{groups,ungrouped:!drawn.iter().any(|g|g.id.is_empty())}
        }
        pub fn workspace_move_before(rows:Vec<String>,moving:&str)->Option<String>{rows.into_iter().find(|id|id!=moving)}
        pub fn workspace_open_count(archived:Vec<bool>)->u32{archived.into_iter().filter(|a|!*a).count() as u32}
        pub fn workspace_forms(plugins:Vec<WorkspacePlugin>)->Vec<u32>{
            plugins.iter().enumerate().filter_map(|(i,p)|(p.form&&!p.paused&&p.enabled).then_some(i as u32)).collect()
        }
        pub fn workspace_pinners(features:Vec<Vec<String>>)->Vec<u32>{
            features.iter().enumerate().filter_map(|(i,items)|items.iter().any(|s|s=="pins").then_some(i as u32)).collect()
        }
        pub fn workspace_origin_mine(id:&str,rows:Vec<WorkspaceOriginal>)->bool{rows.iter().any(|m|m.mine&&m.id==id)}
        pub fn workspace_fold(folded:bool, parent:WorkspaceFoldRow, rows:Vec<WorkspaceFoldRow>)->WorkspaceFold{
            let visible=|row:&WorkspaceFoldRow| !folded || (row.unread>0 && !row.muted) || row.selected;
            let children:Vec<_>=rows.iter().enumerate().filter_map(|(i,r)|visible(r).then_some(i as u32)).collect();
            WorkspaceFold{shown:visible(&parent)||!children.is_empty(),children}
        }
        pub fn workspace_stream(stage:bool,connect:bool)->bool{!stage && connect}
        pub fn workspace_actions(provider:Option<&str>,threads:bool,allows_hide:bool,hidden:bool,url:&str)->WorkspaceActionsMenu{
            WorkspaceActionsMenu{read:provider==Some("slack"),directory:provider==Some("discord")&&threads,
                hide:allows_hide&&!hidden,address:!url.is_empty()}
        }
        pub fn workspace_tools(mounted:bool, current:bool, authorized:bool, fresh:bool)->bool{
            mounted && current && authorized && fresh
        }
        pub fn workspace_emoji(text:&str,names:Vec<&str>)->Vec<u32>{
            let query=units::trim(text).to_lowercase().replace(':',"");
            names.into_iter().enumerate().filter_map(|(i,name)|name.contains(&query).then_some(i as u32)).collect()
        }
        pub fn workspace_write(channel: Option<LinkedChannel>) -> bool {
            channel.is_none_or(|c| c.member && !c.archived && c.can_send)
        }
        /// Service support and membership must both allow an operation.
        pub fn workspace_menu(network: &str, features: Vec<&str>, channel: LinkedChannel, threads: bool, connected: bool) -> Vec<String> {
            let mut actions = vec![];
            let c = channel;
            let slack = network == "slack";
            let discord = network == "discord";
            if (!slack && !discord) || !connected {
                return vec![];
            }
            if slack && c.member && !c.archived && c.unread > 0 {
                actions.push("read")
            }
            if discord && threads && !c.thread && c.member && !c.archived {
                if c.can_send && !c.announce {
                    if c.can_start_thread {
                        actions.push("thread")
                    }
                    if c.can_start_private_thread {
                        actions.push("privateThread")
                    }
                }
                if c.can_browse_threads {
                    actions.push("archives")
                }
            }
            if features.contains(&"people") {
                actions.push("people")
            }
            if features.contains(&"pins") && c.member {
                actions.push("pins")
            }
            if c.member && !c.archived {
                if features.contains(&"topic") && !c.thread {
                    actions.push("topic")
                }
                if features.contains(&"purpose") {
                    actions.push("purpose")
                }
            }
            if slack && features.contains(&"browse") && (c.member || !c.archived) {
                actions.push(if c.member { "leave" } else { "join" })
            }
            actions.into_iter().map(str::to_owned).collect()
        }
        /// Tapping an established call opens it. A second tap while joining does nothing.
        pub fn workspace_voice(here: bool, joining: bool, connect: bool, full: bool, speak: bool) -> String {
            if here {
                "show"
            } else if !connect {
                "denied"
            } else if full {
                "full"
            } else if joining {
                "wait"
            } else if speak {
                "join"
            } else {
                "listen"
            }
            .into()
        }
        /// An owner also marked admin appears only once. Preserve service order inside each section.
        pub fn workspace_people(people: Vec<WorkspaceMemberRow>, features: Vec<&str>, can_admin: bool, can_remove: bool, drawer: bool) -> Vec<WorkspacePerson> {
            let mut people = people;
            people.sort_by_key(|p| {
                if p.owner || drawer && p.admin {
                    0
                } else if p.admin {
                    1
                } else {
                    2
                }
            });
            let admins = can_admin && features.contains(&"admins");
            let remove = can_remove && features.contains(&"removePeople");
            people.into_iter().map(|p| person(p, admins, remove)).collect()
        }
        pub fn workspace_invite(contacts: Vec<String>, members: Vec<&str>, pending: Vec<&str>) -> Vec<String> {
            let occupied: HashSet<_> = members.into_iter().chain(pending).collect();
            contacts.into_iter().filter(|id| !occupied.contains(id.as_str())).collect()
        }
        /// Only the device sending the texts knows the other members' numbers.
        pub fn workspace_texted(people: Vec<WorkspaceMemberRow>, sender: Option<&str>, mine: &str, number: &str) -> Vec<WorkspaceTexted> {
            let mut people = people;
            people.sort_by_key(|p| !p.me);
            let sending = sender == Some(mine);
            people
                .into_iter()
                .map(|p| {
                    let texter = if p.me { sending } else { sender == Some(&p.id) };
                    let number = if p.me {
                        (!number.is_empty()).then(|| number.to_owned())
                    } else if sending && !texter {
                        p.phone
                    } else {
                        None
                    };
                    WorkspaceTexted { id: p.id, number, texter, me: p.me }
                })
                .collect()
        }
        /// The enabled choices, in the same order as the settings.
        /// One row per thread. An unread reply takes precedence over a later, already read one.
        pub fn workspace_mentions(
            messages: Vec<WorkspaceMention>,
            me: &str,
            followed: Vec<&str>,
            mine_at_origin: bool,
            watch_origin: bool,
            filter: u32,
        ) -> Vec<String> {
            let mine: HashSet<_> = messages.iter().filter(|m| m.mine).map(|m| m.id.as_str()).collect();
            let watched: HashSet<_> = followed.into_iter().collect();
            let mut rows: Vec<&WorkspaceMention> = vec![];
            let mut positions = HashMap::new();
            for m in &messages {
                if m.mine || m.event || m.blocked {
                    continue;
                }
                let parent = m.thread.as_deref().or(m.reply.as_deref());
                let reply = mine_at_origin || parent.is_some_and(|id| mine.contains(id)) || m.author.as_deref() == Some(me);
                let follow = watch_origin || parent.is_some_and(|id| watched.contains(id));
                if !match filter {
                    1 => m.mentioned,
                    2 => reply,
                    3 => follow,
                    _ => m.mentioned || reply || follow,
                } {
                    continue;
                }
                let key = m.thread.as_deref().unwrap_or(&m.id);
                let at = *positions.entry(key).or_insert(rows.len());
                if at == rows.len() {
                    rows.push(m)
                } else if !rows[at].unread {
                    rows[at] = m
                }
            }
            rows.into_iter().rev().map(|m| m.id.clone()).collect()
        }
        pub fn workspace_guarded(on: bool, choices: Vec<&str>) -> Vec<String> {
            if !on {
                return vec![];
            }
            ["telegram", "signal", "whatsapp", "matrix", "teams", "googlechat", "messenger", "instagram", "discord", "twitter", "slack"]
                .into_iter()
                .filter(|name| choices.contains(name))
                .map(str::to_owned)
                .collect()
        }
    }
    aside {
        pub fn workspace_page(layout: &str, rows: Vec<WorkspaceRow>, voice: Vec<WorkspaceVoice>) -> WorkspacePage {
            page(layout, rows, voice)
        }
        /// Channel browser results, with the largest memberships first.
        pub fn workspace_browse(channels: Vec<LinkedChannel>, query: &str, archived: bool) -> Vec<String> {
            let query = units::trim(query).to_lowercase();
            let mut results = channels
                .into_iter()
                .filter(|c| {
                    (archived || !c.archived) && (query.is_empty() || [&c.name, &c.topic, &c.purpose].iter().any(|s| s.to_lowercase().contains(&query)))
                })
                .collect::<Vec<_>>();
            results.sort_by_key(|c| Reverse(c.members));
            results.into_iter().map(|c| c.chat).collect()
        }
    }
}

#[cfg(test)]
mod panel_tests {
    use super::*;
    use crate::{json, json::Json, packs::author_panel::*};

    #[test]
    fn recorded_market_and_workspace_choices() {
        let cases = Json::read(include_str!("../../../vectors/market_review_panels_v1.json")).unwrap();
        for case in cases.list().unwrap() {
            let row = case.list().unwrap();
            let bit = |n: i64| row[1].int().unwrap() & n != 0;
            let strings = || row[1].list().unwrap().iter().map(|s| s.str().unwrap().to_owned()).collect::<Vec<_>>();
            let indices = |v: Vec<u32>| v.into_iter().map(i64::from).collect::<Vec<_>>();
            let got = match row[0].str().unwrap() {
                "queue" => {
                    let view = if bit(16) {
                        "reports"
                    } else if bit(2) {
                        "recent"
                    } else {
                        "open"
                    };
                    let p = review_queue_view(bit(1), view, vec![false, bit(4), false], bit(2), bit(8));
                    json!([p.empty, p.reports, p.people, p.decided])
                }
                "updates" => {
                    let p = author_updates(if bit(1) { "find" } else { "" }, vec![bit(2), bit(4), bit(8), bit(16)]);
                    json!([indices(p.quiet), p.offer])
                }
                "failure" => Json::from(author_failure(bit(1).then_some("invalid"), u32::from(bit(4)), vec![true, !bit(2)])),
                "workspace" => {
                    let forms = workspace_forms(vec![WorkspacePlugin { form: bit(1), paused: bit(2), enabled: bit(4) }]);
                    let mine = workspace_origin_mine("id", vec![WorkspaceOriginal { id: if bit(8) { "other" } else { "id" }.into(), mine: bit(16) }]);
                    json!([!forms.is_empty(), mine])
                }
                "diff" => Json::from(review_history_view(vec![], vec![], Some(strings()), vec!["one".into(), "three".into()]).differences),
                "copy" => Json::from(author_paste(row[1].str()).map(|v| v.into_iter().map(i64::from).collect::<Vec<_>>())),
                "move" => {
                    let groups = strings()
                        .into_iter()
                        .map(|id| ChannelGroup { id: id.clone(), channels: vec![id], name: String::new(), own: false })
                        .collect();
                    let p = workspace_moves(groups, row[2].str());
                    json!([indices(p.groups), p.ungrouped])
                }
                _ => panic!("unrecorded {case}"),
            };
            assert_eq!(&got, row.last().unwrap(), "{case}");
        }
    }

    #[test]
    fn extra_section_and_review_fallbacks() {
        let tabs = author_sections(
            vec![AuthorTab { key: "x".into(), kind: "kind".into(), leaves: false }, AuthorTab { key: "y".into(), kind: "tab".into(), leaves: false }],
            Some("y"),
        );
        assert_eq!((tabs.first, tabs.extra, tabs.tabs, tabs.kinds), (Some(1), true, 1, 1));
        assert_eq!(author_disabled(vec![false, false, true]), 2);
        assert_eq!(review_login("  hello ").user, "hello");
        assert_eq!(review_login_error(false, None).as_deref(), Some("That isn't right."));
        assert!(review_clear(Some("team_unavailable")));
        assert!(!review_clear(Some("unreachable")));
        let review = review_history_view(vec![false, true], vec!["review", "developer"], None, vec!["new".into()]);
        assert_eq!((review.current, review.note), (Some(1), Some(1)));
        assert!(review.differences.is_empty());
        assert_eq!(workspace_move_before(vec!["a".into(), "b".into()], "a").as_deref(), Some("b"));
        assert_eq!(workspace_open_count(vec![true, false, false]), 2);
        assert_eq!(workspace_pinners(vec![vec![], vec!["pins".into()]]), vec![1]);
    }
}

#[cfg(test)]
mod sidebar_tests {
    use super::*;

    #[test]
    fn muted_channels_direct_counts_and_hidden_slack_groups() {
        let row = |kind, unread, muted| WorkspaceBadgeRow { team: Some("team"), unread, muted, kind, mentions: 1 };
        let counts = workspace_badges(vec![row("dm", 2, false), row("channel", 3, false), row("dm", 7, true), row("group", 0, false)]);
        assert_eq!((counts[0].unread, counts[0].mentions), (2, 3));
        assert_eq!(workspace_rail(true, true, vec![true, false, true]), [1]);
        assert!(!workspace_is_muted(true, Some(12), 12));
        assert!(workspace_is_muted(true, None, 12));
        assert!(workspace_only("discord", true, false, "dm"));
        assert!(workspace_only("slack", true, true, "dm"));
        assert!(!workspace_only("slack", true, false, "group"));
    }
}
