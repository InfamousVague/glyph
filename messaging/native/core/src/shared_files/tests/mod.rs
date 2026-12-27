//! What the app's Dart did before the core had its files (vectors/shared_files_v1.json), done again, and each rule that a
//! recording does not show, in its own words.
mod cache;
mod chat;
mod choices;
mod device;
mod flush;
mod grants;
mod model;
mod odd;
mod pane;
mod panel;
mod permits;
mod platform;
mod refresh;
mod relay;
mod replayed;
mod rules;
mod scope;
mod sidecars;
mod sync;
mod transfer;

use crate::json::Json;
use crate::text::base64;
use std::sync::LazyLock;

static FILE: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../../vectors/shared_files_v1.json")).unwrap());

fn all(key: &str) -> &'static [Json] {
    list(at(&FILE, key))
}
fn at<'a>(from: &'a Json, key: &str) -> &'a Json {
    from.get(key).unwrap_or(&Json::Null)
}
fn list(from: &Json) -> &[Json] {
    from.list().unwrap_or_else(|| panic!("a list, not {from}"))
}
fn text(from: &Json) -> &str {
    from.str().unwrap_or_else(|| panic!("a text, not {from}"))
}
fn number(from: &Json) -> i64 {
    from.int().unwrap_or_else(|| panic!("a number, not {from}"))
}
fn yes(from: &Json) -> bool {
    from.bool().unwrap()
}
fn bytes(from: &Json) -> Vec<u8> {
    base64::decode(text(from)).unwrap()
}
/// A recorded file. Eight bytes that stand many times in a row are said once, with how often.
fn film(said: &Json) -> Vec<u8> {
    let piece = |it: &Json| it.list().map_or_else(|| bytes(it), |it| bytes(&it[1]).repeat(number(&it[0]) as usize));
    list(said).iter().flat_map(piece).collect()
}
fn or_null(it: Option<impl Into<Json>>) -> Json {
    it.map_or(Json::Null, Into::into)
}
