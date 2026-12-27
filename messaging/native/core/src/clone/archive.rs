//! The v1 archive, including the order of fields and messages in each file.
use super::{list, text};
use crate::json;
use crate::json::{Json, Map};
use crate::spaces::file::mime_of;
use std::collections::{HashMap, VecDeque};

pub const CHUNK: usize = 500;
pub const FILES: u32 = 9000;
const FACES: usize = 2000;

pub struct Asset {
    pub name: String,
    pub mime: String,
    pub pointer: Json,
    pub slot: Option<usize>,
}

pub struct Post {
    pub body: Map,
    pub files: Vec<Map>,
    pub assets: VecDeque<Asset>,
    pub brought: u32,
    pub author: String,
}

fn some(out: &mut Map, key: &str, word: String) {
    if !word.is_empty() {
        out.set(key, word);
    }
}

fn reply(id: &str, source: &Json, keys: [&str; 3]) -> Json {
    let mut out = json!({"i": id}).into_map();
    for (field, source_key) in ["u", "n", "x"].into_iter().zip(keys) {
        some(&mut out, field, text(source, source_key));
    }
    out.into()
}

fn attachment(name: &str, mime: &str, size: i64, width: i64, height: i64) -> Map {
    let mut out = json!({"n": name}).into_map();
    if size > 0 {
        out.set("z", size);
    }
    some(&mut out, "m", mime.to_owned());
    if width > 0 {
        out.set("w", width);
    }
    if height > 0 {
        out.set("h", height);
    }
    out
}

#[derive(Default)]
pub struct People {
    positions: HashMap<String, usize>,
    rows: Map,
}

impl People {
    pub fn read(&mut self, row: &Json, thread: Option<&str>, files: bool, stored: u32) -> Option<Post> {
        let id = row.get_str("id")?;
        let at = row.get("ts")?.whole()?;
        let who = row.get("author").unwrap_or(&Json::Null);
        let author = text(who, "id");
        let mut assets = VecDeque::new();
        if !author.is_empty() && !self.positions.contains_key(&author) {
            let handle = text(who, "handle");
            let name = if who.get("name").is_none_or(Json::is_null) { handle.clone() } else { text(who, "name") };
            let mut person = json!({"n": name}).into_map();
            some(&mut person, "h", handle);
            if who.get("bot") == Some(&Json::Bool(true)) {
                person.set("b", 1_i64);
            }
            let url = text(who, "avatar");
            if files && !url.is_empty() && self.positions.len() < FACES && stored < FILES {
                assets.push_back(Asset { name: "face.png".into(), mime: "image/png".into(), pointer: json!({"url": url}), slot: None });
            }
            self.positions.insert(author.clone(), self.rows.0.len());
            self.rows.0.push((author.clone(), person.into()));
        }
        let mut body = json!({"i": id, "t": at, "u": author.as_str()}).into_map();
        some(&mut body, "x", text(row, "text"));
        if let Some(edit) = row.get("edited").and_then(Json::whole) {
            body.set("e", edit);
        }
        let to = text(row, "reply_to");
        if !to.is_empty() {
            body.set("r", reply(&to, row.get("reply").unwrap_or(&Json::Null), ["from", "name", "text"]));
        }
        let mut entries = vec![];
        for file in list(row, "attachments").iter().filter(|item| item.map().is_some()) {
            let name = if file.get("name").is_none_or(Json::is_null) { "file".into() } else { text(file, "name") };
            let mime = text(file, "mime");
            let n = |key| file.get(key).and_then(Json::whole).unwrap_or(0);
            if files {
                let kind = if mime.is_empty() { mime_of(&name).to_owned() } else { mime.clone() };
                assets.push_back(Asset {
                    name: name.clone(),
                    mime: kind,
                    pointer: file.get("pointer").cloned().unwrap_or_default(),
                    slot: Some(entries.len()),
                });
            }
            entries.push(attachment(&name, &mime, n("size"), n("width"), n("height")));
        }
        if !entries.is_empty() {
            body.set("f", Json::Null);
        }
        let reactions =
            list(row, "reactions").iter().filter_map(|r| Some(json!([r.get_str("emoji")?, r.get("count")?.whole()?]))).collect::<Vec<_>>();
        if !reactions.is_empty() {
            body.set("re", reactions);
        }
        if row.get("pinned") == Some(&Json::Bool(true)) {
            body.set("p", 1_i64);
        }
        if let Some(thread) = thread {
            body.set("th", thread);
        }
        Some(Post { body, files: entries, assets, brought: 0, author })
    }

    pub fn attach(&mut self, post: &mut Post, file: Json) {
        match post.assets.front().and_then(|a| a.slot) {
            Some(slot) => {
                post.files[slot].set("f", file);
                post.brought += 1;
            }
            None => {
                let i = self.positions[&post.author];
                if let Json::Map(person) = &mut self.rows.0[i].1 {
                    person.set("f", file);
                }
            }
        }
    }

    pub fn index(&self, name: &str, from: Option<i64>, to: Option<i64>, at: i64, rooms: Map) -> Json {
        json!({"v": 1, "g": name}).and("fr", from).and("to", to).and("at", Some(at)).and("sp", Some(rooms)).and("pp", Some(self.rows.clone()))
    }
}

impl Post {
    pub fn finish(mut self) -> Json {
        if !self.files.is_empty() {
            self.body.set("f", self.files);
        }
        self.body.into()
    }
}

pub fn at(row: &Json) -> i64 {
    row.get("t").and_then(Json::whole).unwrap_or(0)
}

pub fn chunk(rows: &mut [Json]) -> String {
    rows.sort_by_key(at);
    json!({"v": 1, "m": rows.to_vec()}).to_string()
}

/// Read the earlier format as it stood, including invalid optional fields older clients skipped.
pub fn message(row: &Json) -> Option<Json> {
    let mut body = json!({"i": row.get_str("i")?, "t": row.get("t")?.whole()?, "u": row.get_str("u")?}).into_map();
    some(&mut body, "x", row.get_text("x").unwrap_or_default());
    if let Some(edited) = row.get("e").and_then(Json::whole) {
        body.set("e", edited);
    }
    if let Some(r) = row.get("r")
        && let Some(id) = r.get_str("i")
    {
        body.set("r", reply(id, r, ["u", "n", "x"]));
    }
    let files = list(row, "f")
        .iter()
        .filter_map(|f| {
            let n = |key| f.get(key).and_then(Json::whole).unwrap_or(0);
            let entry = attachment(f.get_str("n")?, f.get_str("m").unwrap_or_default(), n("z"), n("w"), n("h"));
            Some(Json::from(entry).and("f", f.get("f").cloned()))
        })
        .collect::<Vec<_>>();
    if !files.is_empty() {
        body.set("f", files);
    }
    let reactions = list(row, "re")
        .iter()
        .filter_map(|r| {
            let [emoji, count] = r.list()? else { return None };
            Some(json!([emoji.str()?, count.whole()?]))
        })
        .collect::<Vec<_>>();
    if !reactions.is_empty() {
        body.set("re", reactions);
    }
    if row.get("p").is_some_and(Json::is_one) {
        body.set("p", 1_i64);
    }
    if let Some(thread) = row.get_str("th") {
        body.set("th", thread);
    }
    Some(body.into())
}

pub fn read_index(index: &Json) -> Option<Json> {
    index.get("v")?.is_one().then_some(())?;
    let mut rooms = Map::default();
    for (id, space) in index.get("sp").into_iter().flat_map(Json::members).filter(|(_, j)| j.map().is_some()) {
        let n = space.get("n").and_then(Json::whole).unwrap_or(0);
        let mut part = json!({"ch": text(space, "ch"), "n": n, "c": list(space, "c").to_vec()}).into_map();
        some(&mut part, "tp", text(space, "tp"));
        rooms.0.push((id.clone(), part.into()));
    }
    let mut people = People::default();
    for (id, p) in index.get("pp").into_iter().flat_map(Json::members) {
        let Some(name) = p.get_str("n") else { continue };
        let mut person = json!({"n": name}).into_map();
        some(&mut person, "h", text(p, "h"));
        if p.get("b").is_some_and(Json::is_one) {
            person.set("b", 1_i64);
        }
        if let Some(face) = p.get("f") {
            person.set("f", face.clone());
        }
        people.rows.0.push((id.clone(), person.into()));
    }
    let n = |key| index.get(key).and_then(Json::whole);
    Some(people.index(&text(index, "g"), n("fr"), n("to"), n("at").unwrap_or(0), rooms))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_v1_chunk_and_index_are_kept_in_order() {
        let examples = Json::read(include_str!("../../vectors/clone_archive_v1.json")).unwrap();
        let mut people = People::default();
        let mut rows =
            list(&examples, "messages").iter().filter_map(|m| people.read(m, m.get_str("thread"), false, 0).map(Post::finish)).collect::<Vec<_>>();
        assert_eq!(chunk(&mut rows), examples.get("chunk").unwrap().to_string());
        assert_eq!(Json::from(people.rows), *examples.get("people").unwrap());
        let index = examples.get("emptyIndex").unwrap();
        assert_eq!(read_index(index).unwrap(), *index);
    }
}
