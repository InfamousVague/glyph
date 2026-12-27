//! Picker calls were recorded with a host standing in for the system dialogs.
//! The other rows are the old Dart predicates evaluated over fixed snapshots.
use super::*;
use crate::shared_files::incoming::{
    files_action_error, files_chat_choices, files_chat_upload, files_share_drop, files_share_plugins, files_share_target, files_shared_name,
};

fn recorded() -> Json {
    Json::read(include_str!("../../../vectors/files_ui_v1.json")).unwrap()
}
fn rows<'a>(row: &'a Json, key: &str) -> &'a [Json] {
    row.get(key).unwrap().list().unwrap()
}
fn texts(row: &Json, key: &str) -> Vec<String> {
    rows(row, key).iter().map(|v| v.str().unwrap().to_owned()).collect()
}
fn flag(row: &Json, key: &str) -> bool {
    row.get(key).unwrap().bool().unwrap()
}
fn number(row: &Json, key: &str) -> i64 {
    row.get(key).unwrap().int().unwrap()
}
fn numbers(values: &[Json]) -> Vec<u32> {
    values.iter().map(|v| v.int().unwrap() as u32).collect()
}

#[test]
fn picker_commands_and_results_match_the_devices() {
    for row in rows(&recorded(), "chooser") {
        let system = row.get_str("system").unwrap();
        let prompt = row.get_str("prompt").unwrap_or("Choose a folder to sync with Team");
        let choose =
            |reply| files_choose_folder(system, prompt, Some("/home/fiona"), r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe", reply);
        let mut state = choose(None);
        for call in rows(row, "calls") {
            let run = state.run.unwrap();
            let tool = call.get_str("program").unwrap();
            assert_eq!(run.program, tool);
            assert_eq!(run.args, texts(call, "args"));
            let (status, stdout) = match row.get_str("reply").unwrap() {
                "missing" if tool == "zenity" => (None, ""),
                "cancel" => (Some(1), "/ignore\n"),
                "empty" => (Some(0), "\n"),
                "error" => (None, ""),
                "crlf" => (Some(0), "/home/fiona/foo \r\n"),
                _ => (Some(0), "/home/fiona/bar \n"),
            };
            state = choose(Some(FileFolderReply { tool, status, stdout }));
        }
        assert!(state.run.is_none());
        assert_eq!(state.path.as_deref(), row.get_str("path"));
    }
}

#[test]
fn sidebar_refreshes_reveal_the_selected_folder_and_keep_other_disclosures() {
    for row in rows(&recorded(), "sidebar") {
        let index = files_drive_index(texts(row, "folders"), numbers(rows(row, "kinds")));
        assert_eq!(index.counts, numbers(rows(row, "counts")));
        assert_eq!(files_drive_types(index.counts, Some(2)), vec![0, 2, 3, 9]);
        let shown = files_drive_rows(index.branches, texts(row, "expanded"), row.get_str("folder"), row.get_str("toggle"), true);
        assert_eq!(shown.open, texts(row, "opened"));
        assert_eq!(shown.visible, texts(row, "visible"));
    }
    for row in rows(&recorded(), "selection") {
        assert_eq!(
            files_inspector_keep(
                row.get_str("folder"),
                row.get_str("here"),
                flag(row, "own"),
                flag(row, "searching"),
                flag(row, "kind"),
                flag(row, "listed")
            ),
            flag(row, "keep")
        );
    }
}

#[test]
fn cache_clear_results_and_confirmation_match_settings() {
    for row in rows(&recorded(), "cache") {
        let issue = files_cache_issue(flag(row, "inspect"), flag(row, "limits"), number(row, "errors"));
        assert_eq!(Some(issue), FileCacheIssue::named(row.get_str("issue").unwrap()));
        for (key, stream) in [("stream", Some(true)), ("download", Some(false)), ("save", None)] {
            let report = files_cache_report(number(row, "errors"), number(row, "removed"), number(row, "downloads"), number(row, "streams"), stream);
            assert_eq!(Some(report), FileCacheReport::named(row.get_str(key).unwrap()));
        }
    }
    let limits = |mib, days| cache::FilesLimits { mib, days };
    let off = limits(None, None);
    let on = limits(Some(1024), Some(30));
    assert_eq!(files_cache_choice(off.clone(), on.clone()), FileCacheChoice::Confirm);
    assert_eq!(files_cache_choice(on.clone(), on.clone()), FileCacheChoice::Stay);
    assert_eq!(files_cache_choice(on, off), FileCacheChoice::Apply);
}

#[test]
fn previews_respect_formats_browser_limits_and_missing_files() {
    for row in rows(&recorded(), "tiles") {
        let wait = |inspector| {
            files_picture_wait(
                row.get_str("name").unwrap(),
                "",
                number(row, "size"),
                flag(row, "browser"),
                flag(row, "ask"),
                flag(row, "gone"),
                inspector,
            )
        };
        assert_eq!(wait(false), flag(row, "tile").then_some(0));
        assert_eq!(wait(true), flag(row, "inspect").then_some(180));
        assert_eq!(files_tile_missing(number(row, "status")), flag(row, "remember"));
    }
    for row in rows(&recorded(), "tools") {
        let name = match row.get_str("kind").unwrap() {
            "audio" => "song.mp3",
            "image" => "person.heic",
            "code" => "hello.rs",
            "text" => "readme.txt",
            "pdf" => "manual.pdf",
            _ => unreachable!(),
        };
        let tools = files_preview_tools(FilePreviewInfo {
            name,
            mime: "",
            heic: flag(row, "picture"),
            chat: flag(row, "chat"),
            ready: flag(row, "ready"),
            listed: flag(row, "listed"),
            wide: flag(row, "wide"),
            save: flag(row, "save"),
            share: flag(row, "share"),
        });
        assert_eq!(
            tools,
            FilePreviewTools { gone: flag(row, "gone"), save: flag(row, "saving"), share: flag(row, "sharing"), menu: flag(row, "menu") }
        );
    }
}

#[test]
fn transfer_and_drive_controls_match_the_files_screen() {
    for row in rows(&recorded(), "transfers") {
        let tools = files_upload_tools(UploadState::named(row.get_str("state").unwrap()).unwrap(), flag(row, "retryable"), flag(row, "status"));
        assert_eq!(tools, FileUploadTools { retry: flag(row, "retry"), cancel: flag(row, "cancel"), progress: flag(row, "progress") });
    }
    assert!(files_drive_here(true, false, true));
    assert!(!files_drive_here(false, true, true));
    assert!(files_drive_sync(false, true));
    assert!(!files_drive_sync(true, true));
}

#[test]
fn names_and_link_actions_keep_their_original_meanings() {
    for row in rows(&recorded(), "names") {
        let raw = row.get_str("name").unwrap();
        assert_eq!(i64::from(files_name_selection(raw)), number(row, "selection"));
        assert_eq!(files_name_submission(raw).as_deref(), row.get_str("submit"));
    }
    for row in rows(&recorded(), "links") {
        let tools = files_link_tools(row.get_str("gone"), flag(row, "expires"));
        assert_eq!(Some(tools.state), FileDealState::named(row.get_str("state").unwrap()));
        assert_eq!(Some(tools.action), FileDealAction::named(row.get_str("action").unwrap()));
        assert_eq!(tools.views, 200);
        assert_eq!(files_link_title(row.get_str("title").unwrap(), "File.pdf"), row.get_str("shown").unwrap());
    }
    assert_eq!(files_link_defaults(), FileLinkDefaults { vault: "deal_links".into(), life: "week".into(), watermark: true, downloads: false });
}

#[test]
fn incoming_shares_require_the_original_space_and_valid_permission() {
    for row in rows(&recorded(), "destinations") {
        let available = if flag(row, "exists") { vec!["a", "b"] } else { vec!["c"] };
        assert_eq!(files_share_target(flag(row, "store"), "a", available) && flag(row, "permission"), flag(row, "allowed"));
        assert_eq!(files_share_plugins(flag(row, "developer"), flag(row, "mode")), flag(row, "plugins"));
    }
    for row in rows(&recorded(), "uris") {
        let leaf = row.get_str("part").unwrap();
        assert_eq!(files_shared_name(row.get_str("last").unwrap()), file::clean_name(leaf));
    }
    assert_eq!(files_chat_upload(r"C:\folder\report.txt", true, None), "report.txt");
    assert_eq!(files_chat_upload("/tmp/cache", false, Some(" Letter?.pdf ")), "Letter_.pdf");
    assert!(!files_chat_choices(0, 0));
    assert!(!files_action_error(-1));
    assert!(files_action_error(500));
}

#[test]
fn a_stale_page_cannot_grant_access_or_offer_removal_of_protected_contents() {
    let page = files_page_tools("activity", true, true, true, false, true);
    assert_eq!(page, FilePageTools { add: false, pick: false, empty: false, sort: false });
    assert!(!files_move_current(None, None, false));
    assert!(!files_move_current(None, Some("moved"), true));
    assert!(files_move_current(None, None, true));
    for row in rows(&recorded(), "removal") {
        let removal = files_folder_removal(number(row, "files") as u32, number(row, "folders") as u32, flag(row, "contents"));
        assert_eq!(Some(removal), FileFolderRemoval::named(row.get_str("action").unwrap()));
    }
    for row in rows(&recorded(), "controls") {
        let tools = files_page_tools(
            row.get_str("view").unwrap(),
            flag(row, "empty"),
            flag(row, "unread"),
            flag(row, "add"),
            flag(row, "allowed"),
            flag(row, "picker"),
        );
        assert_eq!(tools, FilePageTools { add: flag(row, "upload"), pick: flag(row, "pick"), empty: flag(row, "blank"), sort: flag(row, "sort") });
    }
}

#[test]
fn only_an_external_non_program_can_be_offered_to_the_system() {
    for (ending, program) in [(true, false), (false, true), (true, true)] {
        let tools = files_external_tools(false, false, true, ending, program);
        assert!(tools.warn);
        assert!(!tools.open);
    }
    assert!(!files_external_tools(false, false, false, false, false).open);
    assert!(files_external_tools(false, false, true, false, false).open);
    let play = files_external_tools(true, true, true, false, false);
    assert!(play.mixer && play.play && !play.open);
}

#[test]
fn header_and_cache_controls_follow_permissions_and_host_capabilities() {
    let drive = files_header_tools(true, false, true, None, true, false);
    assert!(!drive.chat && !drive.links && !drive.invite && !drive.settings && drive.up);
    let room = files_header_tools(false, true, false, Some(false), true, false);
    assert!(room.chat && room.settings && !room.invite && !room.links && !room.up);
    assert!(files_header_tools(false, false, false, None, false, false).invite);
    assert!(!files_cache_here(false, true));
    let tools = files_cache_tools(false, false, true, Some(3), Some(0));
    assert!(tools.limits && tools.downloads && !tools.streams);
    assert!(!files_cache_tools(true, false, true, Some(3), None).downloads);
    assert!(!files_share_drop(true, true));
    assert!(files_share_drop(true, false));
}
