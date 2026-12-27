//! Files offered by another app or dropped onto a window. References are positions in the device's lists.
use super::screen::{FilesDestination, files_targets};
use crate::text::{small, units};
use crate::{calls, names, wire};

names! {
    pub enum FileChatState { Waiting, Sent, Cancelled, Failed }
}

wire! {
    pub struct FileChatRoom<'a> {
        pub seed: &'a str,
        pub circle: Option<&'a str>,
    }
    pub struct FileSpaceChat {
        pub seed: String,
        pub circle: Option<String>,
        pub name: String,
        pub hangout: bool,
        pub write: bool,
        pub files: bool,
    }
    pub struct FileFriendChat<'a> {
        pub id: &'a str,
        pub username: &'a str,
        pub key: &'a str,
        pub state: &'a str,
    }
    pub struct FileShareSpace {
        pub circle: Option<String>,
        pub title: String,
        pub allowed: bool,
    }
    pub struct FileShareList {
        pub shown: u32,
        pub more: u32,
        pub bytes: Option<i64>,
        pub partial: bool,
    }
    pub struct FileShareKinds {
        pub plugins: Vec<u32>,
        pub others: Vec<u32>,
    }
    pub struct FileShareResult {
        pub discard: bool,
        pub send: bool,
        pub open: bool,
        pub missed: u32,
    }
}

calls! {
    now {
        /// The OS provider has already decoded one path segment. Some providers
        /// escape the document id twice. '+' is literal, not a query space.
        pub fn files_shared_name(last: &str) -> String {
            let second = || {
                let mut parts = last.split('%');
                let mut bytes = parts.next()?.as_bytes().to_vec();
                for part in parts {
                    bytes.extend(crate::files::unhex(part.get(..2)?)?);
                    bytes.extend_from_slice(&part.as_bytes()[2..]);
                }
                String::from_utf8(bytes).ok()
            };
            let decoded = second();
            let tail = decoded.as_deref().unwrap_or(last).rsplit('/').next().unwrap_or_default();
            crate::spaces::file::clean_name(tail)
        }
        pub fn files_chat_upload(path: &str, windows: bool, name: Option<&str>) -> String {
            name.map(crate::spaces::file::clean_name).unwrap_or_else(|| super::store::files_upload_name(path, windows, false, None).name)
        }
        /// The development sheet must leave all files untouched in a release build or with developer mode off.
        pub fn files_share_plugins(developer: bool, mode: bool) -> bool {
            developer && mode
        }
        /// Check the selected space before asking its captured upload permission.
        pub fn files_share_target(same: bool, seed: &str, available: Vec<&str>) -> bool {
            same && available.contains(&seed)
        }
        pub fn files_chat_choices(rooms: u32, friends: u32) -> bool {
            rooms > 0 || friends > 0
        }
        pub fn files_action_error(status: i64) -> bool {
            status != -1
        }
        /// A visible Files space already takes this drop.
        pub fn files_share_drop(active: bool, showing: bool) -> bool {
            active && !showing
        }

        /// A direct file share requires a real chat and both permissions.
        pub fn files_chat_spaces(spaces: Vec<FileSpaceChat>) -> Vec<String> {
            files_targets(spaces.into_iter().map(|s| FilesDestination {
                id: s.seed, circle: s.circle, name: s.name, allowed: s.hangout && s.write && s.files, remote: false,
            }).collect(), false)
        }
        pub fn files_chat_room(chosen: FileChatRoom, available: Vec<FileChatRoom>) -> bool {
            available.contains(&chosen)
        }
        /// Ask about relay membership only for accepted friends.
        pub fn files_chat_friends(states: Vec<&str>) -> Vec<u32> {
            states.into_iter().enumerate().filter_map(|(i, state)| (state == "yes").then_some(i as u32)).collect()
        }
        /// Usernames may be reassigned while fetching the file. Check the original key and identity as well.
        pub fn files_chat_recipient(chosen: FileFriendChat, friends: Vec<FileFriendChat>) -> bool {
            friends.iter().any(|f| f.state == "yes" && f.id == chosen.id && f.username == chosen.username && f.key == chosen.key)
        }
        /// A message leaving the outgoing list is not proof of delivery. Only then look for it among sent messages.
        pub fn files_chat_state(confirmed: Option<bool>, failed: bool) -> FileChatState {
            match confirmed {
                Some(true) => FileChatState::Sent,
                Some(false) => FileChatState::Cancelled,
                None if failed => FileChatState::Failed,
                None => FileChatState::Waiting,
            }
        }

        /// Only ask about permissions for Files spaces. Their presence alone enables the window's drop target.
        pub fn files_share_spaces(kinds: Vec<&str>) -> Vec<u32> {
            kinds.iter().enumerate().filter_map(|(i, &kind)| (kind == "files").then_some(i as u32)).collect()
        }
        /// Personal spaces precede circles. Keep the channel order within a circle, even for equal names.
        pub fn files_share_order(spaces: Vec<FileShareSpace>) -> Vec<u32> {
            let mut choices: Vec<_> = spaces.into_iter().enumerate().filter(|(_, s)| s.allowed).map(|(i, s)| {
                let key = s.circle.map(|circle| format!("1{}\0{circle}", s.title.chars().map(small).collect::<String>())).unwrap_or_default();
                (key, i as u32)
            }).collect();
            choices.sort_by(|a, b| units::order(&a.0, &b.0));
            choices.into_iter().map(|(_, i)| i).collect()
        }
        /// The last row gives the undisplayed count. Unknown sizes do not contribute to the sum.
        pub fn files_share_list(sizes: Vec<i64>, most: Option<u32>) -> FileShareList {
            let count = sizes.len() as u32;
            let limit = most.unwrap_or(5);
            let shown = if count > limit { limit.saturating_sub(1) } else { count };
            let partial = sizes.iter().any(|n| *n < 0);
            let bytes = sizes.into_iter().filter(|n| *n >= 0).reduce(i64::wrapping_add);
            FileShareList { shown, more: count - shown, bytes, partial }
        }
        /// The host must have permission to load development plugins before acting on this split.
        pub fn files_share_kinds(names: Vec<&str>) -> FileShareKinds {
            let mut kinds = FileShareKinds { plugins: vec![], others: vec![] };
            for (i, name) in names.into_iter().enumerate() {
                let lower: String = name.chars().map(small).collect();
                if lower.ends_with(".uplinkplugin") || lower.ends_with(".ghostplugin") {
                    kinds.plugins.push(i as u32);
                } else {
                    kinds.others.push(i as u32);
                }
            }
            kinds
        }
        /// A revoked selection never uploads. Losing just its page doesn't strand copies on disk.
        pub fn files_share_result(count: u32, kept: u32, allowed: bool, owned: bool, copied: bool, mounted: bool) -> FileShareResult {
            let send = allowed && kept > 0;
            FileShareResult {
                discard: !allowed && owned && copied,
                send,
                open: send && mounted,
                missed: count.saturating_sub(kept),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;

    fn recorded() -> Json {
        Json::read(include_str!("../../vectors/files_incoming_v1.json")).unwrap()
    }

    #[test]
    fn choices_match_the_share_sheet() {
        let names = [Some("z"), None, Some("p"), Some("p"), None, Some("q"), Some("z"), Some("p"), Some("d"), Some("e"), None, Some("missing")];
        let rows = files_share_spaces((0..names.len()).map(|i| if i == 2 { "voice" } else { "files" }).collect());
        let spaces = rows
            .iter()
            .map(|&i| {
                let circle = names[i as usize];
                let title = match circle {
                    Some("z") => "Zoo",
                    Some("q") => "books",
                    Some("p") => "Books",
                    Some("d") => "😀",
                    Some("e") => "\u{e000}",
                    _ => "",
                };
                FileShareSpace { circle: circle.map(String::from), title: title.into(), allowed: i != 4 }
            })
            .collect();
        let found: Vec<_> = files_share_order(spaces).into_iter().map(|i| i64::from(rows[i as usize])).collect();
        let data = recorded();
        let want: Vec<_> = data.get("order").unwrap().list().unwrap().iter().map(|n| n.int().unwrap()).collect();
        assert_eq!(found, want);
        let kinds = data.get("plugins").unwrap().list().unwrap();
        let split = files_share_kinds(kinds.iter().map(|v| v.list().unwrap()[0].str().unwrap()).collect());
        for (i, row) in kinds.iter().enumerate() {
            let yes = row.list().unwrap()[1].bool().unwrap();
            assert_eq!(split.plugins.contains(&(i as u32)), yes);
            assert_eq!(split.others.contains(&(i as u32)), !yes);
        }
    }

    #[test]
    fn rows_and_totals_match_the_device() {
        for row in recorded().get("totals").unwrap().list().unwrap() {
            let [sizes, most, shown, more, text] = row.list().unwrap() else { panic!() };
            let list = files_share_list(sizes.list().unwrap().iter().map(|n| n.int().unwrap()).collect(), Some(most.int().unwrap() as u32));
            assert_eq!(i64::from(list.shown), shown.int().unwrap());
            assert_eq!(i64::from(list.more), more.int().unwrap());
            let suffix = text.str().unwrap().split_once(" · ").map(|(_, s)| s.to_owned());
            assert_eq!(list.bytes.map(|n| if list.partial { format!("over {n}") } else { n.to_string() }), suffix);
        }
    }

    #[test]
    fn the_page_can_go_away_but_the_permission_cannot() {
        for row in recorded().get("outcomes").unwrap().list().unwrap() {
            let [mounted, kept, allowed, owned, sent, opened, removed] = row.list().unwrap() else { panic!() };
            let n = kept.int().unwrap();
            let result = files_share_result(6, n as u32, allowed.bool().unwrap(), owned.bool().unwrap(), true, mounted.bool().unwrap());
            assert_eq!(result.send, sent.bool().unwrap());
            assert_eq!(result.open, opened.bool().unwrap());
            assert_eq!(if result.discard { n } else { 0 }, removed.int().unwrap());
            assert_eq!(i64::from(result.missed), 6 - n);
        }
        assert!(!files_share_result(1, 1, false, true, false, true).discard);
    }
}
