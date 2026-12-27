//! The device's recordings.json. The host checks paths and owns the files and OS leases.
use crate::json::Json;
use crate::{calls, json, wire};

wire! {
    pub struct RecordingEntry {
        pub id: String, pub path: String, pub space: String, pub at: i64, pub seconds: i64,
        pub people: Vec<String>, pub by: String, pub seed: String, pub markers: Vec<f64>,
        pub mixed_from: Option<String>, pub video: bool,
    }
    pub struct RecordingIndex { pub order: Vec<u32>, pub body: String }
}

fn read(raw: &str) -> Option<Vec<RecordingEntry>> {
    let mut out = Vec::new();
    let doc = Json::read(raw)?;
    for row in doc.list()? {
        let (Some(id), Some(path), Some(at)) = (row.get_text("id"), row.get_text("path"), row.get("at").and_then(Json::int)) else { continue };
        if !(-8_640_000_000_000_000..=8_640_000_000_000_000).contains(&at) {
            return None;
        }
        let field = |name: &str| row.get(name).filter(|it| !it.is_null());
        let label = |name| field(name).map(Json::displayed).unwrap_or_default();
        let list = |name| field(name).map_or(Some(&[][..]), Json::list);
        let seconds = field("seconds").map_or(Some(0), Json::whole)?;
        out.push(RecordingEntry {
            id,
            path,
            at,
            seconds,
            space: label("space"),
            by: label("by"),
            seed: label("seed"),
            people: list("people")?.iter().map(Json::displayed).collect(),
            markers: list("markers")?.iter().filter_map(Json::real).collect(),
            mixed_from: row.get_text("from"),
            video: row.get("video").and_then(Json::bool).unwrap_or_default(),
        });
    }
    Some(out)
}

fn written(r: RecordingEntry) -> Json {
    json!({"id":r.id,"path":r.path,"space":r.space,"at":r.at,"seconds":r.seconds,
           "people":r.people,"by":r.by,"seed":r.seed})
    .and("markers", (!r.markers.is_empty()).then_some(r.markers))
    .and("from", r.mixed_from)
    .and("video", r.video.then_some(true))
}

calls! {
    now {
        pub fn recording_read_index(raw: &str) -> Option<Vec<RecordingEntry>> { read(raw) }
        /// Insert the new take first, irrespective of device clock changes. Return indices
        /// in the host's existing list followed by the optional new handle.
        pub fn recording_index(current: Vec<RecordingEntry>, add: Option<RecordingEntry>, remove: Option<&str>) -> RecordingIndex {
            let end = current.len();
            let mut order = Vec::new();
            let mut rows = Vec::new();
            for (i, row) in add.map(|r| (end, r)).into_iter().chain(current.into_iter().enumerate()) {
                if remove == Some(row.id.as_str()) { continue; }
                order.push(i as u32);
                rows.push(written(row));
            }
            RecordingIndex { order, body: Json::List(rows).to_string() }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_recording_index() {
        let tape: serde_json::Value = serde_json::from_str(include_str!("../../vectors/recordings_0166.json")).unwrap();
        let rows = |key: &str| recording_read_index(tape[key].as_str().unwrap()).unwrap();
        let kept = recording_index(rows("input"), None, None);
        assert_eq!(tape["same"], kept.body);
        let first = rows("added").remove(0);
        let next = recording_index(rows("same"), Some(first), None);
        assert_eq!(next.order, [3, 0, 1, 2]);
        assert_eq!(tape["added"], next.body);
        let gone = recording_index(rows("added"), None, Some("rec1"));
        assert_eq!(gone.order, [0, 1]);
        assert_eq!(tape["gone"], gone.body);
        assert!(recording_read_index("[").is_none());
        assert!(recording_read_index(r#"[{"id":"r","path":"a","at":1,"markers":0}]"#).is_none());
    }
}
