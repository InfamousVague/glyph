//! The Discord helper's request and response formats, including legacy numeric cursors.
use super::{list, text};
use crate::json::Json;
use crate::{calls, json, wire};

wire! {
    pub struct CloneHelperPage { pub messages:String,pub more:bool,pub next:String }
}

fn query(chat: &str, after: Option<i64>, before: Option<i64>, cursor: Option<&str>) -> String {
    json!({"chat":chat}).and("after_ts", after).and("before_ts", before).and("before", cursor.filter(|s| !s.is_empty())).to_string()
}

fn reply(body: &str) -> CloneHelperPage {
    let row = Json::read(body).unwrap_or_default();
    let messages = list(&row, "messages").iter().filter(|m| m.map().is_some()).cloned().collect();
    CloneHelperPage { messages: Json::List(messages).to_string(), more: row.get("more").and_then(Json::bool) == Some(true), next: text(&row, "next") }
}

fn temp_name(name: &str) -> String {
    // The non-Unicode expression in the original helper replaces each UTF-16 unit.
    let cleaned: String = name
        .encode_utf16()
        .map(|u| {
            let c = char::from_u32(u.into()).unwrap_or('_');
            if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' }
        })
        .collect();
    cleaned[cleaned.len().saturating_sub(60)..].to_owned()
}

calls! {
    now {
        pub fn clone_helper_query(chat:&str,after:Option<i64>,before:Option<i64>,cursor:Option<&str>)->String{
            query(chat,after,before,cursor)
        }
        pub fn clone_helper_reply(body:&str)->CloneHelperPage{reply(body)}
        pub fn clone_temp_name(name:&str)->String{temp_name(name)}
        pub fn clone_upload_name(name:&str)->String{name.replace(['/','\\',':'],"_")}
        pub fn clone_archive_words(body:&str,names:Vec<String>)->String{
            let mut words=body.to_owned();
            for name in names {words.push('\n');words.push_str(&name);}
            words
        }
        pub fn clone_archive_count(counts:Vec<i64>)->i64{counts.into_iter().fold(0,i64::wrapping_add)}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recorded_helper_pages() {
        let rows = Json::read(include_str!("../../vectors/clone_helper_v1.json")).unwrap();
        for (i, couple) in rows.list().unwrap().chunks_exact(2).enumerate() {
            let ask = couple[0].list().unwrap();
            let cursor = [None, Some(""), Some("42")][i % 3];
            assert_eq!(query("room", cursor.map(|_| 1), cursor.map(|_| 3), cursor), ask[1].to_string());
            let given = couple[1].list().unwrap();
            let result = reply(&given[0].to_string());
            assert_eq!(result.messages, given[1].to_string());
            assert_eq!(Some(result.more), given[2].bool());
            assert_eq!(Some(result.next.as_str()), given[3].str());
        }
    }
    #[test]
    fn temporary_paths_keep_safe_suffix() {
        assert_eq!(temp_name("a/😀.txt"), "a___.txt");
        assert_eq!(temp_name(&format!("a{}", "b".repeat(60))), "b".repeat(60));
        assert_eq!(clone_upload_name("a/b:c\\e"), "a_b_c_e");
    }
}
