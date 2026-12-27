//! Desktop and tab decisions captured from the Dart adapters before moving them.
use super::{Json, LazyLock, list, number, text, yes};
use crate::shared_files::{folder::*, screen::*, send::UploadState, store::*};

static DATA: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../../vectors/file_choices_v1.json")).unwrap());

fn rows(key: &str) -> impl Iterator<Item = &'static [Json]> {
    list(DATA.get(key).unwrap()).iter().map(list)
}

#[test]
fn preview_routes_preserve_browser_limits_and_look_inside_local_recordings() {
    for r in rows("routes") {
        let name = text(&r[0]);
        let route = files_open_route(name, "", yes(&r[2]), true, yes(&r[3]), name == "rec9.MP4", yes(&r[1]));
        assert_eq!(route, FilesOpenRoute::named(text(&r[4])).unwrap());
    }
    for r in rows("sources") {
        let (cached, browser, admitted) = (yes(&r[1]), yes(&r[2]), yes(&r[3]));
        let name = match text(&r[0]) {
            "text" => "a.txt",
            "code" => "code.rs",
            "video" => "v.mp4",
            "image" => "i.jpg",
            "audio" => "a.wav",
            _ if admitted && browser && !cached => continue, // A fresh tab can't auto-open an unknown kind.
            _ => "other",
        };
        let source = files_view_source(name, "", if admitted { 1 } else { 1 << 31 }, browser, cached, true);
        assert_eq!(source, FilesViewSource::named(text(&r[4])).unwrap());
    }
    assert_eq!(files_view_source("a.wav", "", 0, false, false, false), FilesViewSource::Fetch);
}

#[test]
fn standalone_viewer_keeps_partial_utf8_and_counts_bytes() {
    for r in rows("texts") {
        let bytes = list(&r[0]).iter().map(|n| number(n) as u8).collect::<Vec<_>>();
        let view = files_view_text(&bytes, bytes.len() as i64);
        assert_eq!(view.text, text(&r[1]));
        assert!(!view.more);
    }
    let mut bytes = vec![b'x'; (256 << 10) - 1];
    bytes.extend("ø".as_bytes());
    let view = files_view_text(&bytes, bytes.len() as i64);
    assert!(view.more);
    assert!(view.text.ends_with('�'));
    assert_eq!(view.text.chars().count(), 256 << 10);
}

#[test]
fn browser_picture_stacks_keep_all_attachment_chips() {
    use crate::circles::space_views::{SpacePhotoInfo, space_auto_fetch, space_file_parts};
    use crate::shared_files::{Kind, kinds};
    let names = ["a.svg", "b.heic", "c.jpg", "v.mp4", "other"];
    let item = |name: &str, heic| SpacePhotoInfo {
        name: name.into(),
        picture: kinds::is_drawn(name, "", heic),
        video: Kind::of(name, "") == Kind::Video,
        waiting: None,
        error: None,
    };
    for r in rows("groups") {
        let heic = yes(&r[0]);
        let actual = if yes(&r[1]) {
            let parts = names.into_iter().map(|s| FilesChatItem { name: s.into(), mime: String::new(), thumb: s != "c.jpg" && s != "other" });
            [files_browser_pictures(parts.collect(), heic), vec![], (0..names.len() as u32).collect()]
        } else {
            let parts = space_file_parts(names.into_iter().map(|s| item(s, heic)).collect(), true, None);
            [parts.photos, parts.clips, parts.others]
        };
        for (ids, expected) in actual.iter().zip(list(&r[2])) {
            let found: Vec<_> = ids.iter().map(|&i| names[i as usize]).collect();
            assert_eq!(found, list(expected).iter().map(text).collect::<Vec<_>>());
        }
    }
    let sticker = item("ghost-sticker-mcp-reaction-012345678901234567890123.png", false);
    assert_eq!(space_file_parts(vec![sticker.clone()], true, None).sticker.as_deref(), Some("reaction"));
    assert!(space_file_parts(vec![sticker], false, None).sticker.is_none());
    assert!(space_auto_fetch(false, 12 << 20));
    assert!(!space_auto_fetch(false, (12 << 20) + 1));
    assert!(!space_auto_fetch(true, 1));
    assert!(!kinds::is_drawn("b.heic", "", false));
}

#[test]
fn uncompleted_uploads_keep_their_sources_and_fetches_share_downloads() {
    for r in rows("busy") {
        let transfer = FilesBusyTransfer {
            up: yes(&r[0]),
            blob: r[1].str().map(str::to_owned),
            path: r[2].str().map(str::to_owned),
            state: UploadState::ALL[number(&r[3]) as usize],
        };
        assert_eq!(files_cache_busy("abc", false, false, vec![transfer]), yes(&r[4]));
    }
    assert!(files_cache_busy("abc", true, false, vec![]));
    assert!(files_cache_busy("abc", false, true, vec![]));
    for r in rows("fetch") {
        assert_eq!(files_fetch_path(yes(&r[0]), yes(&r[1]), yes(&r[2]), yes(&r[3])), FilesFetchPath::named(text(&r[4])).unwrap());
    }
}

#[test]
fn a_folder_rechecks_the_previous_stamp_and_keeps_report_order() {
    for r in rows("stamps") {
        let before = yes(&r[0]).then_some(LocalStamp { size: 5, modified: 8 });
        let current = r[1].int().map(|size| LocalStamp { size, modified: number(&r[2]) });
        assert_eq!(folder_unchanged(before, current, yes(&r[3])), yes(&r[4]));
    }
    assert_eq!(folder_copy(9, 8, "", None), FolderCopy::Partial);
    assert_eq!(folder_copy(9, 9, "", None), FolderCopy::Whole);
    assert_eq!(folder_copy(9, 9, "ABC", None), FolderCopy::Check);
    assert_eq!(folder_copy(9, 9, "ABC", Some("abc")), FolderCopy::Whole);
    assert_eq!(folder_copy(9, 9, "ABC", Some("abd")), FolderCopy::Partial);
    for r in rows("reports") {
        let mut skips = Vec::<FolderSkipCount>::new();
        for why in list(&r[3]).iter().map(text) {
            if let Some(s) = skips.iter_mut().find(|s| s.why == why) {
                s.count += 1;
            } else {
                skips.push(FolderSkipCount { why: why.into(), count: 1 });
            }
        }
        let held = number(&r[1]) as u32;
        assert_eq!(folder_status(r[0].str(), held / 2, held - held / 2, yes(&r[2]), skips), text(&r[4]));
    }
}

#[test]
fn a_watcher_that_finishes_installing_after_account_exit_is_released() {
    use FolderWatch::*;
    use FolderWatchEvent::*;
    for r in rows("watch") {
        let chosen = yes(&r[0]);
        let opening = yes(&r[1]);
        let active = yes(&r[2]);
        let old = if active {
            Active
        } else if opening {
            Opening
        } else {
            Idle
        };
        assert_eq!(old == Idle && folder_watch(old, Need, chosen) == Opening, yes(&r[4]));
        if !active {
            let pending = if yes(&r[3]) { folder_watch(Opening, Gone, chosen) } else { Opening };
            assert_eq!(folder_watch(pending, Attached, chosen) == Active, yes(&r[5]));
        }
    }
    assert_eq!(folder_watch(Active, Stop, false), Idle);
    assert_eq!(folder_watch(Opening, Failed, true), Idle);
    assert_eq!(folder_watch(Retiring, Need, true), Retiring);
}

#[test]
fn only_a_completed_pass_offers_removal_and_uploads_retry_the_list_once() {
    use crate::shared_files::folder::{FolderUpload, folder_uploaded};
    use crate::shared_files::screen::{files_sync_over, files_sync_start};
    let data = crate::json::Json::read(include_str!("../../../vectors/folder_target_v1.json")).unwrap();
    for row in data.get("reviews").unwrap().list().unwrap() {
        let [stop, here, there, show] = row.list().unwrap() else { panic!() };
        let core = &mut crate::running::Core::default();
        assert!(files_sync_start(core, 1).is_some());
        let names = |flag: &crate::json::Json| if flag.bool().unwrap() { vec!["a".to_owned()] } else { vec![] };
        let review = files_sync_over(core, 1, names(here), names(there), stop.bool().unwrap());
        assert_eq!(review.is_some(), show.bool().unwrap());
    }
    for row in data.get("refresh").unwrap().list().unwrap() {
        let [found, again, refresh] = row.list().unwrap() else { panic!() };
        let files = if found.bool().unwrap() { vec![FolderUpload { folder: None, name: "a".into(), sha: "a".into(), at: 1 }] } else { vec![] };
        let read = folder_uploaded(files, "a", None, Some("a"), again.bool().unwrap());
        assert_eq!(read.index.is_some(), found.bool().unwrap());
        assert_eq!(read.refresh, refresh.bool().unwrap());
    }
}
