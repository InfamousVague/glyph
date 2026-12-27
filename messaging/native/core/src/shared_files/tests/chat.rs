use super::{at, list, text, yes};
use crate::json::Json;
use crate::shared_files::incoming::*;
use std::sync::LazyLock;

static DATA: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../../vectors/files_chat_v1.json")).unwrap());

#[test]
fn drive_files_require_a_chat_and_both_roles() {
    let chosen = FileChatRoom { seed: "same", circle: None };
    assert!(files_chat_room(chosen.clone(), vec![chosen.clone()]));
    assert!(!files_chat_room(chosen, vec![FileChatRoom { seed: "same", circle: Some("moved") }]));

    for (bits, expected) in list(at(&DATA, "roles")).iter().enumerate() {
        let chat = FileSpaceChat {
            seed: "id".into(),
            circle: None,
            name: "room".into(),
            hangout: bits & 1 != 0,
            write: bits & 2 != 0,
            files: bits & 4 != 0,
        };
        assert_eq!(!files_chat_spaces(vec![chat]).is_empty(), yes(expected));
    }
}

#[test]
fn only_the_same_accepted_friend_can_receive_the_file() {
    let states = vec!["yes", "out", "no", "YES", "yes"];
    let accepted = files_chat_friends(states.clone());
    assert_eq!(accepted, vec![0, 4]);
    assert_eq!(accepted.iter().map(|i| states[*i as usize]).collect::<Vec<_>>(), list(at(&DATA, "states")).iter().map(text).collect::<Vec<_>>());
    let chosen = FileFriendChat { id: "a", username: "@alice", key: "A", state: "yes" };
    for (bits, expected) in list(at(&DATA, "current")).iter().enumerate() {
        let now = FileFriendChat {
            id: if bits & 1 == 0 { "a" } else { "b" },
            username: if bits & 2 == 0 { "@alice" } else { "@bob" },
            key: if bits & 4 == 0 { "A" } else { "B" },
            state: if bits & 8 == 0 { "yes" } else { "out" },
        };
        assert_eq!(files_chat_recipient(chosen.clone(), vec![now]), yes(expected));
    }
}

#[test]
fn the_outgoing_row_can_leave_on_completion_or_cancellation() {
    for row in list(at(&DATA, "outcomes")) {
        let [queued, confirmed, failed, expected] = list(row) else { panic!() };
        let got = files_chat_state((!yes(queued)).then(|| yes(confirmed)), yes(failed));
        assert_eq!(format!("{got:?}").to_lowercase(), text(expected));
    }
}
