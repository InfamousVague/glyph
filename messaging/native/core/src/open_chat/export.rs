//! Open-chat export recordings use the same document writer as the local API.
use crate::api::export::{ExportAttachment, ExportMessage, export_chat, export_file, export_fits};
use crate::json::Json;

#[test]
fn both_documents_keep_their_words_and_order() {
    let data = Json::read(include_str!("../../vectors/format_v1.json")).unwrap();
    let expected = data.get("export").unwrap().list().unwrap();
    let now = "2026-01-02T03:04:00.000";
    let files = vec![
        ExportAttachment { name: "test 2.png".into(), path: Some("files/test 2.png".into()) },
        ExportAttachment { name: "3.pdf".into(), path: None },
    ];
    let lines = vec![
        ExportMessage {
            time: 2,
            at: now.into(),
            who: "A*_[x]".into(),
            text: " hello  \nthere ".into(),
            files,
            reply_to: Some("1\n2".into()),
            edited: true,
        },
        ExportMessage {
            time: 1,
            at: "2025-12-31T20:12:00.000".into(),
            who: "😀".into(),
            text: "**hello**".into(),
            files: vec![],
            reply_to: None,
            edited: false,
        },
        ExportMessage {
            time: 2,
            at: now.into(),
            who: "Friend".into(),
            text: String::new(),
            files: vec![],
            reply_to: Some(String::new()),
            edited: false,
        },
    ];
    for (i, want) in expected.iter().enumerate() {
        assert_eq!(export_chat("One", now, Some("Here"), lines.clone(), i == 1), want.str().unwrap());
    }
    assert_eq!(export_file("A.pdf", vec!["a.pdf".into(), "a (2).pdf".into()]), "A (3).pdf");
    assert_eq!(export_file("..", vec![]), "file");
    assert!(!export_fits(i64::MAX, 1, i64::MAX));
}
