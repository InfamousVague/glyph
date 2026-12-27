//! Work links in a message. One identity for all the addresses of a thing, and the original address for a tap.
pub(crate) mod adapter;
mod api;
pub mod github;
pub mod notion;
pub mod services;
pub use api::CALLS;
pub mod accounts;
mod address;
mod answers;
mod cards;
mod links;
mod reads;
pub(crate) mod requests;

use crate::text::{is_gap, units};
use address::Address;
use std::collections::HashSet;

struct Link<'a> {
    service: &'static str,
    kind: &'static str,
    id: String,
    url: &'a str,
    place: String,
    part: String,
    unsure: bool,
}

impl<'a> Link<'a> {
    fn new(url: &'a str, service: &'static str, kind: &'static str, id: impl Into<String>, place: &str, part: &str) -> Self {
        Self { url, service, kind, id: id.into(), place: place.to_ascii_lowercase(), part: part.into(), unsure: false }
    }

    fn key(&self) -> String {
        let mut key = format!("{}:{}", self.service, self.id);
        if self.kind == "file" {
            key.push('#');
            key.push_str(&self.part);
        }
        key.make_ascii_lowercase();
        key
    }

    fn parse(url: &'a str) -> Option<Self> {
        let url = units::trim(url);
        links::identify(url, &Address::read(url, false)?)
    }

    fn all_in(mut text: &'a str, most: usize) -> Vec<Self> {
        let mut found = Vec::new();
        let mut seen = HashSet::new();
        // A URL takes the rest of its word, including any other scheme in the query.
        while let Some(at) = text.find("://") {
            let scheme = ["https", "http"]
                .into_iter()
                .find(|scheme| at.checked_sub(scheme.len()).and_then(|start| text.get(start..at)).is_some_and(|s| s.eq_ignore_ascii_case(scheme)));
            let Some(scheme) = scheme else {
                text = &text[at + 3..];
                continue;
            };
            let tail = &text[at + 3..];
            let len = tail.find(|c: char| is_gap(c) || "<>()[]\"".contains(c)).unwrap_or(tail.len());
            let url = text[at - scheme.len()..at + 3 + len].trim_end_matches(['.', ',', ';', ':', '!', '?', '…']);
            text = &tail[len..];
            if let Some(link) = Self::parse(url)
                && seen.insert(link.key())
            {
                found.push(link);
                if found.len() >= most {
                    break;
                }
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{json, json::Json};

    #[test]
    fn addresses_and_messages() {
        let cases = Json::read(include_str!("../../vectors/work_v1.json")).unwrap();
        for row in cases.get("addresses").unwrap().list().unwrap() {
            let row = row.list().unwrap();
            let input = row[0].str().unwrap();
            let answer = Link::parse(input).map(|l| {
                assert_eq!(l.url, units::trim(input));
                json!([l.service, l.kind, l.id.as_str(), l.place.as_str(), l.part.as_str(), l.unsure, l.key()])
            });
            assert_eq!(Json::from(answer), row[1], "{input}");
        }
        for row in cases.get("messages").unwrap().list().unwrap() {
            let row = row.list().unwrap();
            let input = row[0].str().unwrap();
            let links = Link::all_in(input, row[1].int().unwrap() as usize);
            assert_eq!(Json::from(links.iter().map(Link::key).collect::<Vec<_>>()), row[2], "{input}");
        }
    }
}
