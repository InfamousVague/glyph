//! Turn the phone's answer or a space's messages into export lines. The device
//! retains dates and file handles and does the reads only when packing a zip.
use crate::api::export::{export_attachment, export_file, export_fits};
use crate::open_chat::words::sent_with;
use crate::{calls, wire};
use std::collections::HashMap;

wire! {
    pub struct ExportContact {
        pub address: String,
        pub label: String,
    }
    pub struct ExportPart {
        pub id: i64,
        pub mime: String,
        pub name: Option<String>,
    }
    pub struct ExportText {
        pub address: String,
        pub body: String,
        pub outgoing: bool,
        pub notice: bool,
        pub files: Vec<ExportPart>,
    }
    pub struct ExportPartName {
        pub id: i64,
        pub label: String,
        pub name: String,
    }
    pub struct ExportTextLine {
        pub index: u32,
        pub who: String,
        pub text: String,
        pub files: Vec<ExportPartName>,
    }
    pub struct ExportSpacePost {
        pub author: String,
        pub name: String,
        pub text: String,
        pub poll: bool,
        pub sticker: bool,
        pub thread: bool,
        pub reply_name: Option<String>,
        pub reply_text: Option<String>,
    }
    pub struct ExportSpaceLine {
        pub who: Option<String>,
        pub text: String,
        pub reply_to: Option<String>,
    }
    pub struct ExportZipMember {
        pub path: String,
        pub reserve: String,
        pub total: i64,
    }
    pub struct ExportZipResult {
        pub line: i64,
        pub file: i64,
        pub path: Option<String>,
    }
    pub struct ExportZipLink {
        pub line: i64,
        pub file: i64,
        pub path: String,
    }
    pub struct ExportZipReport {
        pub links: Vec<ExportZipLink>,
        pub packed: u32,
        pub named: u32,
    }
}

calls! {
    now {
        /// Skip notices. A single contact also names messages with an old or missing address.
        pub fn export_text_lines(people: Vec<ExportContact>, messages: Vec<ExportText>) -> Vec<ExportTextLine> {
            let by_address:HashMap<_,_> = people.iter().map(|p|(p.address.as_str(),p.label.as_str())).collect();
            let only = if people.len()==1 { Some(people[0].label.as_str()) } else { None };
            messages.into_iter().enumerate().filter(|(_,m)|!m.notice).map(|(index,m)|{
                let who = if m.outgoing { "You" } else { by_address.get(m.address.as_str()).copied().or(only).unwrap_or(&m.address) };
                let files=m.files.into_iter().map(|a| {
                    let name=export_attachment(a.name.as_deref(),a.id,&a.mime);
                    ExportPartName {id:a.id,label:a.name.unwrap_or(a.mime),name}
                }).collect();
                ExportTextLine { index:index as u32,who:who.into(),text:sent_with(&m.body).text.into(),files }
            }).collect()
        }

        /// A missing display name asks the device to look up the author. An empty file-only post stays empty.
        pub fn export_space_lines(me: &str, posts: Vec<ExportSpacePost>) -> Vec<ExportSpaceLine> {
            posts.into_iter().map(|m|{
                let who=if m.author==me { Some("You".into()) } else { (!m.name.is_empty()).then_some(m.name) };
                let text=if m.poll { format!("📊 {}",m.text) } else if m.sticker && m.text.is_empty() { "Sticker".into() } else {m.text};
                let reply_to=m.reply_name.zip(m.reply_text).map(|(name,text)|{
                    let prefix=if m.thread {"In the thread on"} else {"Replying to"};
                    format!("{prefix} {name}: {text}")
                });
                ExportSpaceLine {who,text,reply_to}
            }).collect()
        }

        /// Reserve a name before writing. Commit the byte total only if the write succeeded.
        pub fn export_zip_member(total: i64, size: i64, most: i64, name: &str, taken: Vec<String>) -> Option<ExportZipMember> {
            if !export_fits(total,size,most) { return None; }
            let name=export_file(name,taken);
            Some(ExportZipMember { path:format!("files/{name}"), reserve:name.chars().map(crate::text::small).collect(), total:total+size })
        }

        /// The last successful write to a line and attachment position owns its link.
        pub fn export_zip_report(files: Vec<ExportZipResult>) -> ExportZipReport {
            let mut places = HashMap::new();
            let mut links=Vec::new();
            let mut named=0;
            for f in files {
                let Some(path)=f.path else {named+=1;continue};
                let item=ExportZipLink { line:f.line,file:f.file,path };
                if let Some(&index)=places.get(&(f.line,f.file)) {
                    links[index]=item;
                } else {
                    places.insert((f.line,f.file),links.len());
                    links.push(item);
                }
            }
            ExportZipReport {packed:links.len() as u32,links,named}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;

    #[test]
    fn recorded_exports() {
        let cases = Json::read(include_str!("../../vectors/settings_export_v1.json")).unwrap();
        for case in cases.list().unwrap() {
            let row = case.list().unwrap();
            match row[0].str().unwrap() {
                "sms" => {
                    let people = row[1]
                        .list()
                        .unwrap()
                        .iter()
                        .map(|pair| {
                            let p = pair.list().unwrap();
                            ExportContact { address: p[0].str().unwrap().into(), label: p[1].str().unwrap().into() }
                        })
                        .collect();
                    let messages = ["a", "b", "unknown", "b"]
                        .iter()
                        .enumerate()
                        .map(|(i, &address)| ExportText {
                            address: address.into(),
                            body: "Hello (sent with Spotlight)".into(),
                            outgoing: i == 3,
                            notice: i == 1,
                            files: vec![ExportPart { id: 42, mime: "image/jpeg;other".into(), name: None }],
                        })
                        .collect();
                    let got = export_text_lines(people, messages);
                    let want = row[2].list().unwrap();
                    assert_eq!(got.len(), want.len());
                    for (line, item) in got.iter().zip(want) {
                        let pair = item.list().unwrap();
                        assert_eq!(line.index as i64, pair[0].int().unwrap());
                        assert_eq!(line.who, pair[1].str().unwrap());
                        assert_eq!(line.text, "Hello");
                        assert_eq!(line.files[0].name, "attachment 42.jpeg");
                        assert_eq!(line.files[0].label, "image/jpeg;other");
                    }
                }
                "space" => {
                    for item in row[2].list().unwrap() {
                        let r = item.list().unwrap();
                        let text = |i: usize| r[i].str().unwrap().to_owned();
                        let post = ExportSpacePost {
                            author: text(0),
                            name: text(1),
                            text: text(2),
                            poll: r[3].bool().unwrap(),
                            sticker: r[4].bool().unwrap(),
                            thread: r[5].bool().unwrap(),
                            reply_name: r[6].str().map(String::from),
                            reply_text: r[7].str().map(String::from),
                        };
                        let line = export_space_lines("ours", vec![post]).pop().unwrap();
                        let who = line.who.unwrap_or_else(|| if row[1].bool().unwrap() { format!("Found {}", text(0)) } else { "Someone".into() });
                        assert_eq!((who, line.text, line.reply_to.as_deref()), (text(8), text(9), r[10].str()));
                    }
                }
                "zip" => {
                    let mut total = 0;
                    let files = row[1]
                        .list()
                        .unwrap()
                        .iter()
                        .map(|f| {
                            let f = f.list().unwrap();
                            let path = f[2].str().filter(|s| !s.is_empty()).map(|name| {
                                let entry = export_zip_member(total, f[3].int().unwrap(), 10, name, vec![]).unwrap();
                                total = entry.total;
                                entry.path
                            });
                            ExportZipResult { line: f[0].int().unwrap(), file: f[1].int().unwrap(), path }
                        })
                        .collect();
                    let report = export_zip_report(files);
                    assert_eq!(
                        (total, report.named as i64, report.packed as i64),
                        (row[2].int().unwrap(), row[3].int().unwrap(), row[4].int().unwrap())
                    );
                    for (link, item) in report.links.iter().zip(row[5].list().unwrap()) {
                        let item = item.list().unwrap();
                        assert_eq!(
                            (link.line, link.file, link.path.as_str()),
                            (item[0].int().unwrap(), item[1].int().unwrap(), item[2].str().unwrap())
                        );
                    }
                }
                _ => panic!(),
            }
        }
    }

    #[test]
    fn a_failed_write_reserves_the_name_but_does_not_cost_bytes() {
        let first = export_zip_member(0, 7, 7, "IMG 1.jpg", vec![]).unwrap();
        let next = export_zip_member(0, 7, 7, "IMG 1.jpg", vec![first.reserve]).unwrap();
        assert_eq!(next.path, "files/IMG 1 (2).jpg");
        assert!(export_zip_member(next.total, 1, 7, "more", vec![]).is_none());
    }
}
