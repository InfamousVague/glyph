//! A page only changes the archive it was requested from. Preserve insertion
//! order when a later page updates a thread, just like the original keyed list.
use super::{ThreadArchive, ThreadArchiveRow};
use std::collections::HashMap;

pub(super) fn start(held: Option<ThreadArchive>, reset: bool, private: Option<bool>) -> Option<ThreadArchive> {
    let mut archive = held.unwrap_or(ThreadArchive { request: 0, loading: false, private: false, cursor: String::new(), rows: vec![] });
    if reset {
        archive.private = private.unwrap_or(archive.private);
        archive.cursor.clear();
        archive.rows.clear();
    } else if archive.loading {
        return None;
    }
    archive.request = archive.request.wrapping_add(1);
    archive.loading = true;
    Some(archive)
}

pub(super) fn finish(mut archive: ThreadArchive, request: u32, next: Option<&str>, rows: Vec<ThreadArchiveRow>) -> Option<ThreadArchive> {
    if archive.request != request || !archive.loading {
        return None;
    }
    archive.loading = false;
    if let Some(next) = next {
        archive.cursor = next.to_owned();
        let mut slots: HashMap<_, _> = archive.rows.iter().enumerate().map(|(i, row)| (row.id.clone(), i)).collect();
        for row in rows {
            let i = *slots.entry(row.id.clone()).or_insert(archive.rows.len());
            if i == archive.rows.len() {
                archive.rows.push(row);
            } else {
                archive.rows[i] = row;
            }
        }
    }
    Some(archive)
}

#[cfg(test)]
mod tests {
    use super::super::{linked_archive_finish, linked_archive_reopened, linked_archive_start, linked_thread_result, workspace_profile_clock};
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn recorded_rows_retry_selection_and_stale_replies() {
        let data: Value = serde_json::from_str(include_str!("../../../vectors/rooms_workspace_v1.json")).unwrap();
        let mut rows = data["steps"].as_array().unwrap().iter();
        let mut check = |s: &ThreadArchive| {
            let names: Vec<_> = s.rows.iter().map(|r| &r.name).collect();
            assert_eq!(rows.next().unwrap(), &json!([s.request, s.loading, s.private, s.cursor, names]));
        };
        let page = |state: ThreadArchive, request, next, names: &[&str]| {
            let entries =
                names.iter().map(|name| ThreadArchiveRow { id: name[..1].into(), name: name.to_string(), locked: false, can_reopen: true }).collect();
            linked_archive_finish(state, request, next, entries)
        };
        let s = linked_archive_start(None, true, None).unwrap();
        check(&s);
        assert!(linked_archive_start(Some(s.clone()), false, None).is_none());
        check(&s);
        let s = page(s, 1, Some("next"), &["2a", "1a"]).unwrap();
        check(&s);
        let s = linked_archive_start(Some(s), false, None).unwrap();
        check(&s);
        let s = page(s, 2, None, &[]).unwrap();
        check(&s);
        let s = linked_archive_start(Some(s), false, None).unwrap();
        check(&s);
        let s = page(s, 3, Some("third"), &["1b", "3a", "2b", "1c"]).unwrap();
        check(&s);
        let s = linked_archive_start(Some(s), false, None).unwrap();
        check(&s);
        let s = linked_archive_start(Some(s), true, Some(true)).unwrap();
        check(&s);
        assert!(page(s.clone(), 4, Some("wrong"), &["1x"]).is_none());
        check(&s);
        let s = page(s, 5, Some(""), &["9a", "4a"]).unwrap();
        check(&s);
        check(&linked_archive_reopened(s, "9"));
        assert!(rows.next().is_none());

        for row in data["open"].as_array().unwrap() {
            let open = linked_thread_result(1, row[0].as_u64().unwrap() as u32, "a", row[1].as_str(), row[2].as_bool());
            assert_eq!(row[3], open);
        }
        for row in data["zones"].as_array().unwrap() {
            assert_eq!(workspace_profile_clock(row[0].as_str().unwrap(), 22 * 60 + 38).as_deref(), row[1].as_str());
        }
    }
}
