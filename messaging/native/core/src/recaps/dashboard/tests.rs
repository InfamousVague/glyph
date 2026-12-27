use super::{launcher::*, view::*, *};
use crate::time::{DAY, MINUTE};

fn scope() -> DashboardScope {
    DashboardScope { key: None, network: false, dms: true }
}

fn edit(previous: Option<DashboardEditor>, action: DashboardAction, key: &str) -> DashboardEditor {
    dashboard_edit(scope(), "", previous, DashboardChange { action, key, x: 0, y: 0, narrowest: 3, options: "{}" })
}

#[test]
fn cancellation_undo_and_saving_are_separate() {
    use DashboardAction::*;
    let initial = edit(None, Edit, "");
    let edited = edit(Some(initial.clone()), Add, "feed");
    assert_eq!(edited.reveal.as_deref(), Some("feed"));
    assert_eq!(edit(Some(edited.clone()), Undo, ""), initial);
    let cancelled = edit(Some(edited.clone()), Cancel, "");
    assert_eq!(cancelled.saved, initial.saved);
    assert_eq!((cancelled.editing, cancelled.write), (None, None));
    let saved = edit(Some(edited), Save, "");
    assert_ne!(initial.saved, saved.saved);
    assert_eq!(saved.write, Some(saved.saved));
    assert!(saved.undo.is_empty());
}

#[test]
fn scope_and_undo_history_do_not_cross_workspaces() {
    use DashboardAction::*;
    let mut editor = edit(None, Edit, "");
    for i in 0..62 {
        editor = edit(Some(editor), if i % 2 == 0 { Add } else { Remove }, "feed");
    }
    assert_eq!(editor.undo.len(), 50);
    let next = dashboard_edit(
        DashboardScope { key: Some("space".into()), network: true, dms: false },
        "",
        Some(editor),
        DashboardChange { action: Undo, key: "", x: 0, y: 0, narrowest: 0, options: "" },
    );
    assert_eq!(next.preference, "tldr_layout_v1:space");
    assert!(next.undo.is_empty() && next.editing.is_none());
    assert!(!next.available.iter().any(|k| matches!(k.as_str(), "dms" | "chats" | "callRewind" | "planChanges")));
}

const DAY_ROWS: &str = r#"[{"source":"text:1","kind":"dm","title":"Ada","last":99,"unread":1,"lines":[{"id":"m","text":"Hi","at":99}]},{"source":"text:2","title":"Room","last":95,"unread":2,"mentioned":true},{"source":"text:3","title":"Ben","last":94},{"source":"text:4","title":"Sue","last":90,"blocked":true}]"#;

#[test]
fn selected_preview_is_anchored_by_both_identity_and_read_state() {
    let select = |missed| DashboardSelection { source: None, unread_only: false, picked: Some("text:3".into()), missed, browse_mentions: false };
    let run = |s| dashboard_threads(DAY_ROWS, &Layout::usual(false).written(), s, 100).unwrap();
    let page = run(select(false));
    assert_eq!(page.selected.as_deref(), Some("text:3"));
    assert_eq!(page.queue, ["text:3"]);
    assert_eq!(page.inbox, ["text:2"]);
    assert_eq!(run(select(true)).selected.as_deref(), Some("text:1"));
    let mut selected = select(false);
    selected.source = Some("dm".into());
    assert_eq!(run(selected).visible, ["text:1"]);
}

#[test]
fn a_filtered_panel_names_the_original_line() {
    let raw = format!(r#"{{"day":{DAY_ROWS}}}"#);
    let panel = dashboard_panels(&raw, r#"[["feed",0,0,6,4,{"keywords":"Hi"}]]"#, vec!["feed", "absent"], 100).unwrap();
    assert_eq!(panel, r#"{"feed":[["text:1",0]]}"#);
}

#[test]
fn filters_and_badges_use_the_whole_source_list() {
    let rows = ["Z", "A", "A"].into_iter().enumerate().map(|(i, n)| DashboardWeekRow { source: n.into(), direct: i == 1 }).collect();
    let week = dashboard_week(rows, Some("A"), Some(true));
    assert_eq!(week.apps, ["A", "Z"]);
    assert_eq!(week.rows, [1]);
    let topics = (0..4).map(|i| DashboardTopic { name: i.to_string(), suggest: i != 0, changes: i % 2, suggestions: 5 }).collect();
    let badges = dashboard_topics(topics, true);
    assert_eq!(badges.len(), 3);
    assert_eq!(badges[0].label.as_deref(), Some("paused"));
    assert_eq!((badges[1].label.as_deref(), badges[1].count), (Some("changes"), 1));
}

fn access() -> HomeAccess {
    HomeAccess { owner: Some("me".into()), generation: 7, locked: false, previews: true }
}

#[test]
fn only_current_unlocked_previews_may_be_published_or_opened() {
    let data = format!(r#"{{"owner":"me","day":{DAY_ROWS}}}"#);
    let sheet = |access| home_widgets(access, vec!["chats".into(), "unread".into()], &data, 100);
    let made = sheet(access()).unwrap();
    assert!(!made.payload.contains("text:1"));
    assert!(!made.payload.contains("Sue"));
    let payload = Json::read(&made.payload).unwrap();
    let tap = payload.get("chats").unwrap().list().unwrap()[0].get_str("tap").unwrap();
    assert_eq!(home_open(access(), access(), &made.destinations, tap).as_deref(), Some(r#"["chat","text:1"]"#));
    for denied in [HomeAccess { locked: true, ..access() }, HomeAccess { previews: false, ..access() }, HomeAccess { owner: None, ..access() }] {
        assert!(sheet(denied.clone()).is_none());
        assert_eq!(home_open(access(), denied, &made.destinations, tap), None);
    }
    assert!(!home_current(access(), HomeAccess { generation: 8, ..access() }));
}

#[test]
fn launcher_reloads_cannot_disclose_extra_rows() {
    let payload = r#"{"generatedAt":1,"unread":[{"name":"dm","count":1}],"localUnread":[{"thread":1,"name":"dm","count":1}],"chats":[{"thread":1,"tap":"a","count":3}]}"#;
    let live = |thread| HomeLocal { thread, blocked: false, archived: thread == 1, unread: true };
    assert!(!home_valid(payload, 0, true, true));
    assert!(!home_valid(payload, 1 + DAY, true, true));
    assert_eq!(home_refresh(payload, 1, false, vec![]), None);
    let updated = home_refresh(payload, 1, true, vec![live(1), live(5)]).unwrap();
    assert_eq!(home_rows(&updated, "chats", Some("a"), 1, true), r#"[{"thread":1,"tap":"a"}]"#);
    assert_eq!(home_rows(&updated, "chats", Some("missing"), 1, true), "[]");
    assert_eq!(home_rows(&updated, "unread", None, 1, true), r#"[{"name":"dm","count":0}]"#);
}

#[test]
fn launcher_expiry_and_network_choices() {
    let payload = r#"{"generatedAt":0,"lounge":[{"count":2}],"next":[{"at":15}],"networks":[{"tap":"a"},{"tap":"b"},{"tap":"c"}]}"#;
    assert_eq!(home_rows(payload, "next", None, 15, true), "[]");
    assert_eq!(home_rows(payload, "lounge", None, 30 * MINUTE, true), "[]");
    assert_eq!(home_rows(payload, "networks", Some("c,a"), 1, true), r#"[{"tap":"c"},{"tap":"a"},{"tap":"b"}]"#);
}

#[test]
fn android_widgets_only_query_admitted_threads_and_pick_by_token() {
    let data = r#"{"generatedAt":10,"people":[{"thread":3}]}"#;
    assert_eq!(home_local_limit(data, vec!["map"], true, 10), None);
    assert_eq!(home_local_limit(data, vec!["people"], false, 10), None);
    assert_eq!(home_local_limit(data, vec!["people"], true, 10 + DAY), None);
    assert_eq!(home_local_limit(data, vec!["people"], true, 10), Some(80));
    assert!(!home_choice("space", true, true, "A").unwrap().show);
    assert!(home_choice("people", false, true, "").is_none());
    let picked = home_pick("networks", "A,B", Some("A")).unwrap();
    assert!(!picked.save);
    assert_eq!(picked.selection.as_deref(), Some("B"));
    let saved = home_pick("networks", "B,C", None).unwrap();
    assert!(saved.save);
    assert_eq!(saved.selection.as_deref(), Some("B,C"));
    assert_eq!(home_pick("space", "A", None).unwrap().selection, None);
}
