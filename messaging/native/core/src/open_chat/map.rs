//! Choices on a chat's map. A fold identifies every message it covers, in order, including those on older pages.
use crate::calls;
use crate::json::Json;
use crate::recaps::sections;
use std::collections::{HashMap, HashSet};

calls! {
    now {
        /// Bookmarks in the order they were made.
        pub fn map_bookmarks(kept: &str) -> Vec<String> {
            let mut seen = HashSet::new();
            let list = Json::read(kept).unwrap_or_default();
            list.list().unwrap_or_default().iter().filter_map(Json::str).filter(|&id| seen.insert(id)).map(String::from).collect()
        }

        /// The new value of map_bookmarks_<chat> after pressing a bookmark.
        pub fn map_bookmark(kept: &str, id: &str) -> String {
            let mut marks = map_bookmarks(kept);
            if let Some(at) = marks.iter().position(|one| one == id) {
                marks.remove(at);
            } else if !id.is_empty() {
                marks.push(id.into());
            }
            Json::from(marks).to_string()
        }

        /// The groups of messages that were closed together, by their first message.
        pub fn map_folds(kept: &str) -> Vec<Vec<String>> {
            let mut folds = Vec::new();
            let mut places = HashMap::new();
            for group in sections::folds(kept) {
                let at = *places.entry(group[0].clone()).or_insert(folds.len());
                if at == folds.len() {
                    folds.push(group);
                } else {
                    folds[at] = group;
                }
            }
            folds
        }

        /// The new value of map_folds_<chat>. No members opens one, no id opens them all.
        pub fn map_fold(kept: &str, id: Option<&str>, members: Vec<String>) -> String {
            let Some(id) = id else { return String::new() };
            let mut folds = map_folds(kept);
            let index = folds.iter().position(|ids| ids[0] == id);
            if members.is_empty() {
                if let Some(i) = index {
                    folds.remove(i);
                }
            } else if members.len() > 1 && members[0] == id && members.iter().all(|id| !id.is_empty()) {
                if let Some(i) = index {
                    folds[i] = members;
                } else {
                    folds.push(members);
                }
            }
            sections::folds_written(&folds)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_pages_and_other_panes_keep_their_place() {
        let folded = map_fold(r#"[["a","b"],[],["c",3],["a","b","d"]]"#, Some("e"), vec!["e".into(), "f".into()]);
        assert_eq!(folded, r#"[["a","b","d"],["e","f"]]"#);
        assert_eq!(map_fold(&folded, Some("e"), vec![]), r#"[["a","b","d"]]"#);
        assert_eq!(map_fold(&folded, None, vec![]), "");
        assert_eq!(map_bookmark(r#"["c","a","b","a"]"#, "a"), r#"["c","b"]"#);
        assert_eq!(map_bookmark("none", "a"), r#"["a"]"#);
    }
}
