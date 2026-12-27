use super::*;
use crate::linked::{LinkedChannel, LinkedKind};
use collections::*;
use page::*;

fn access() -> WorkspaceAccess {
    WorkspaceAccess {
        provider: "slack".into(),
        account: "U".into(),
        team: "T".into(),
        chat: "C".into(),
        parent: String::new(),
        synced: true,
        hidden: false,
        ready: true,
        connected: true,
        member: true,
        thread: false,
        threads: true,
        muted: false,
        channel_muted: false,
        archived: false,
        can_send: true,
        slowmode: 10,
    }
}

fn target() -> WorkspaceAddress {
    workspace_capture(access(), "slack", "C", "root", "child", false).unwrap()
}

fn found() -> WorkspaceMessageState {
    WorkspaceMessageState { root_present: true, message_root: Some("root".into()), sending: false, latest_mine: None }
}

#[test]
fn saved_bytes_and_handles_match_the_device() {
    let core = &mut Core::default();
    core.now = 1_700_000_000_000;
    let vectors = Json::read(include_str!("../../../vectors/workspace_v1.json")).unwrap();
    workspace_session(core, "slack", Some("[]"));
    for row in vectors.get("cases").unwrap().list().unwrap() {
        let address = WorkspaceAddress::read(row.get("ref").unwrap()).unwrap();
        assert_eq!(address.handle(), row.get_str("id").unwrap());
        let outcome = workspace_save(core, "plugin", address, row.get_str("label").unwrap(), row.get("watch").unwrap().bool().unwrap());
        assert_eq!(format!("{outcome:?}").to_ascii_lowercase(), row.get_str("result").unwrap());
    }
    assert_eq!(workspace_kept(core, "slack").unwrap(), vectors.get("sources").unwrap().to_string());
    let collections = vectors.get_str("spaces").unwrap();
    assert_eq!(workspace_serialize(workspace_collections(collections)), collections);
}

#[test]
fn only_the_right_account_can_use_a_grant_and_only_once() {
    let core = &mut Core::default();
    workspace_session(core, "slack", Some("[]"));
    let grant = workspace_grant(core, "plugin".into(), target(), WorkspaceEffect::Draft).unwrap();
    let apply = |core: &mut Core, state| {
        workspace_use(
            core,
            grant,
            WorkspaceInvocation { caller: "plugin", operation: WorkspaceEffect::Draft, destination: target(), active: true },
            state,
            found(),
        )
    };
    assert_eq!(apply(core, WorkspaceAccess { account: "different".into(), ..access() }), Denied);
    assert_eq!(apply(core, WorkspaceAccess { archived: true, ..access() }), Denied);
    assert_eq!(apply(core, WorkspaceAccess { connected: false, ..access() }), Unavailable);
    assert_eq!(
        workspace_use(
            core,
            grant,
            WorkspaceInvocation { caller: "other", operation: WorkspaceEffect::Draft, destination: target(), active: true },
            access(),
            found()
        ),
        Denied
    );
    assert_eq!(apply(core, access()), Completed);
    assert_eq!(apply(core, access()), Denied);
    let second = workspace_grant(core, "plugin".into(), target(), WorkspaceEffect::Save).unwrap();
    core.now = 15 * MINUTE;
    assert_eq!(
        workspace_use(
            core,
            second,
            WorkspaceInvocation { caller: "plugin", operation: WorkspaceEffect::Save, destination: target(), active: true },
            access(),
            found()
        ),
        Denied
    );
    let third = workspace_grant(core, "plugin".into(), target(), WorkspaceEffect::Save).unwrap();
    workspace_session(core, "slack", None);
    assert_eq!(
        workspace_use(
            core,
            third,
            WorkspaceInvocation { caller: "plugin", operation: WorkspaceEffect::Save, destination: target(), active: true },
            access(),
            found()
        ),
        Denied
    );
}

#[test]
fn a_mute_stops_following_and_a_changed_thread_is_stale() {
    let check = |effect, access, found| workspace_check(target(), effect, access, found, 20000);
    assert_eq!(check(WorkspaceEffect::Follow, WorkspaceAccess { muted: true, ..access() }, found()), Denied);
    assert_eq!(check(WorkspaceEffect::Save, access(), WorkspaceMessageState { root_present: false, ..found() }), Stale);
    assert_eq!(check(WorkspaceEffect::Draft, access(), WorkspaceMessageState { latest_mine: Some(10000), ..found() }), Completed);
    assert_eq!(check(WorkspaceEffect::Draft, access(), WorkspaceMessageState { latest_mine: Some(10001), ..found() }), Unavailable);
    assert!(workspace_capture(access(), "discord", "C", "", "", false).is_none());
    assert!(workspace_capture(access(), "slack", "C", "", "m", true).is_none());
}

#[test]
fn capacity_is_per_tool_and_account_and_deletion_is_terminal() {
    let core = &mut Core::default();
    workspace_session(core, "slack", Some("[]"));
    for i in 0..50 {
        assert_eq!(workspace_save(core, "a", WorkspaceAddress { message: i.to_string(), ..target() }, "name", true), Completed);
    }
    assert_eq!(workspace_save(core, "a", target(), "name", true), Full);
    assert_eq!(workspace_save(core, "b", target(), "name", true), Completed);
    let observe = |core: &mut Core, change| {
        workspace_observe(
            core,
            "slack",
            WorkspaceObservation { account: "U", team: "T", chat: "C", message: "child", allowed: true, change, revision: Some("1") },
        )
    };
    let state = |core: &Core| workspace_saved(core, "slack", "U", "T", Some("b"))[0].change;
    observe(core, WorkspaceChange::Edited);
    observe(core, WorkspaceChange::Reply);
    assert_eq!(state(core), WorkspaceChange::Edited);
    let bytes = workspace_kept(core, "slack").unwrap();
    workspace_session(core, "slack", Some(&bytes));
    assert_eq!(state(core), WorkspaceChange::Gap);
    observe(core, WorkspaceChange::Deleted);
    observe(core, WorkspaceChange::Edited);
    assert_eq!(state(core), WorkspaceChange::Deleted);
    assert_eq!(workspace_save(core, "b", target(), "name", true), Stale);
    core.now = 90 * DAY;
    expire(core);
    assert_eq!(workspace_kept(core, "slack").unwrap(), "[]");
}

#[test]
fn editing_a_collection_checks_the_features_and_the_snapshot() {
    let edit = |action, value: &str| WorkspaceEdit { action, space: 0, row: 0, value: value.into() };
    let raw = workspace_edit("[]", "[]", true, vec![], edit(WorkspaceEditKind::Create, "name")).unwrap();
    assert!(workspace_edit("[]", &raw, true, vec![], edit(WorkspaceEditKind::Remove, "")).is_none());
    assert!(workspace_edit(&raw, &raw, true, vec![], edit(WorkspaceEditKind::Quiet, "")).is_none());
    let channels = workspace_edit(&raw, &raw, true, vec![], edit(WorkspaceEditKind::Channel, "id")).unwrap();
    let quiet = workspace_edit(&channels, &channels, true, vec!["quiet"], edit(WorkspaceEditKind::Quiet, "")).unwrap();
    assert_eq!(workspace_quiet(vec![&channels, &quiet]), ["id"]);
}

fn channel(id: &str) -> LinkedChannel {
    LinkedChannel {
        chat: id.into(),
        name: id.into(),
        topic: String::new(),
        purpose: String::new(),
        private: false,
        archived: false,
        member: true,
        members: 1,
        unread: 0,
        mentions: 0,
        at: None,
        category: "Group".into(),
        category_id: "g".into(),
        category_position: 0,
        position: 1,
        can_send: true,
        can_start_thread: true,
        can_start_private_thread: true,
        can_browse_threads: true,
        slowmode: 0,
        nsfw: false,
        announce: false,
        muted: false,
        thread: false,
        parent: String::new(),
        parent_name: String::new(),
    }
}

#[test]
fn threads_follow_their_parent_and_the_directory_never_restores_a_revoked_channel() {
    let row = |ch: LinkedChannel, revoked| WorkspaceRow {
        id: ch.chat.clone(),
        name: ch.name.clone(),
        kind: LinkedKind::Channel,
        at: 0,
        directory: true,
        revoked,
        channel: Some(ch),
    };
    let rows =
        vec![row(channel("C"), false), row(LinkedChannel { thread: true, parent: "C".into(), ..channel("T") }, false), row(channel("D"), true)];
    let page = workspace_page(r#"{"placed":{"C":"local"},"own":{"local":"Mine"}}"#, rows, vec![]);
    assert_eq!(page.groups.len(), 1);
    assert_eq!(page.groups[0].name, "Mine");
    assert_eq!(page.groups[0].channels, ["C"]);
    assert_eq!(page.children[0].threads, ["T"]);
    assert_eq!(workspace_channel_name(" #New  Channel! "), "new-channel");
    assert_eq!(workspace_menu("discord", vec!["browse"], LinkedChannel { announce: true, ..channel("C") }, true, true), ["archives"]);
    assert_eq!(workspace_menu("slack", vec!["browse"], channel("C"), true, true), ["leave"]);
    assert_eq!(workspace_voice(false, false, true, false, false), "listen");
}

#[test]
fn group_members_are_not_allowed_to_edit_the_owner_or_themselves() {
    let member = |id: &str, me, owner| WorkspaceMemberRow { id: id.into(), me, owner, admin: owner, phone: Some("number".into()) };
    let members = vec![member("member", false, false), member("owner", false, true), member("me", true, false)];
    let people = workspace_people(members.clone(), vec!["admins", "removePeople"], true, true, false);
    assert_eq!(people[0].actions, ["copy"]);
    assert_eq!(people[1].actions, ["admin", "remove", "copy"]);
    assert_eq!(people[2].actions, ["copy"]);
    let people = workspace_texted(members, Some("owner"), "me", "my number");
    assert!(people[0].me);
    assert!(people[1..].iter().all(|p| p.number.is_none()));
}

#[test]
fn helper_projection_never_restores_a_watch_without_a_gap() {
    let saved = workspace_projection(WorkspaceProjectionInput {
        provider: "slack",
        saved: "[]",
        now: 10,
        update: WorkspaceUpdate::Save,
        plugin: Some("tool"),
        account: None,
        team: None,
        chat: None,
        message: None,
        handle: None,
        address: Some(target()),
        label: Some("Label"),
        follow: true,
        allowed: false,
        change: None,
        revision: None,
    });
    assert_eq!(saved.result, Completed);
    assert!(saved.effect.notify && saved.effect.replace && !saved.empty);
    assert!(!plugin_workspace_effect(WorkspaceUpdate::Restore, true).notify);
    assert!(!plugin_workspace_effect(WorkspaceUpdate::List, true).replace);
    assert!(plugin_workspace_effect(WorkspaceUpdate::Save, true).notify);
    assert_eq!(saved.items[0].change, WorkspaceChange::Following);
    let list = |provider: &str, update| {
        workspace_projection(WorkspaceProjectionInput {
            provider,
            saved: &saved.kept,
            now: 11,
            update,
            plugin: Some("tool"),
            account: Some("U"),
            team: Some("T"),
            chat: None,
            message: None,
            handle: None,
            address: None,
            label: None,
            follow: false,
            allowed: false,
            change: None,
            revision: None,
        })
        .items
    };
    assert_eq!(list("slack", WorkspaceUpdate::List)[0].change, WorkspaceChange::Following);
    assert_eq!(list("slack", WorkspaceUpdate::Restore)[0].change, WorkspaceChange::Gap);
    assert!(list("discord", WorkspaceUpdate::List).is_empty());
}

#[test]
fn workspace_panel_choices() {
    let labels = ["abc", "custom", "emoji", "x", "XYZ", "abc xyz"];
    let samples = Json::read(include_str!("../../../vectors/market_workspaces_v1.json")).unwrap();
    for sample in samples.list().unwrap() {
        let r = sample.list().unwrap();
        let bit = |n: i64| r[1].int().unwrap() & n != 0;
        let answer = match r[0].str().unwrap() {
            "fold" => {
                let row = WorkspaceFoldRow { unread: if bit(2) { 3 } else { 0 }, muted: bit(4), selected: bit(8) };
                let parent = WorkspaceFoldRow { unread: 0, muted: false, selected: bit(16) };
                let fold = workspace_fold(bit(1), parent, vec![row]);
                json!([!fold.children.is_empty(), fold.shown, workspace_stream(bit(32), bit(8))])
            }
            "menu" => {
                let provider = bit(1).then_some(if bit(2) { "discord" } else { "slack" });
                let menu = workspace_actions(provider, bit(4), bit(8), bit(16), if bit(32) { "address" } else { "" });
                json!([menu.read, menu.directory, menu.hide, menu.address])
            }
            "grant" => {
                let available = workspace_tools(bit(1), bit(2), bit(4), bit(8));
                let form = workspace_form("", if bit(32) { vec!["pins"] } else { vec![] }, bit(8).then_some(0), bit(16), true, false);
                json!([available, form.can_pin])
            }
            "field" => {
                let form = workspace_form(r[1].str().unwrap(), vec![], None, true, false, false);
                json!([i64::from(form.limit), form.action.is_some()])
            }
            "source" => Json::from(workspace_collection_sources(r[1].str().unwrap(), r[2].bool().unwrap())),
            "emoji" => Json::from(workspace_emoji(r[1].str().unwrap(), labels.to_vec()).into_iter().map(i64::from).collect::<Vec<_>>()),
            "channel" => {
                let rows = labels
                    .into_iter()
                    .map(|k| CollectionChannel { handle: k.into(), label: k.into(), muted: false, team_muted: true, unread: 5 })
                    .collect();
                let plan = workspace_collection_rows(true, vec![], r[1].str().unwrap(), rows);
                assert!(plan.iter().all(|e| e.unread == 0));
                Json::from(plan.into_iter().filter_map(|e| e.matches.then_some(i64::from(e.index))).collect::<Vec<_>>())
            }
            other => panic!("{other}"),
        };
        assert_eq!(answer, *r.last().unwrap(), "{sample}");
    }
    assert_eq!(workspace_collection_channels("one", vec![Some("two"), Some("one"), None]), [1]);
    assert_eq!(workspace_collection_pins(vec![WorkspaceChange::Deleted, WorkspaceChange::Saved]), [1]);
    let create = WorkspaceEdit { action: WorkspaceEditKind::Create, space: 0, row: 0, value: "one".into() };
    let first = workspace_apply("[]", "[]", true, vec![], create.clone()).unwrap();
    assert_eq!(first.selected, Some(0));
    assert!(workspace_apply("[]", &first.kept, true, vec![], create).is_none());
}
