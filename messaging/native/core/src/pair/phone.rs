//! Requests on the phone. The device supplies its contacts, provider rows, file bytes and send receipts.
use crate::json::Json;
use crate::running::Core;
use crate::text::{base64, units};
use crate::time::MINUTE;
use crate::{calls, json, names, wire};
use std::collections::{HashSet, VecDeque};

pub const PIECE: usize = 384 * 1024;
pub(super) const FILE: usize = 12 * 1024 * 1024;
const HELD: usize = 36 * 1024 * 1024;
const PARTS: usize = 64 * 1024 * 1024;
const CAPS: &str = "threadName deleteMessage deleteThread deleteThreads editMessage resendMms setBlocked blockedNumbers e2eOffer e2eOff e2eVerify e2ePlainSeen e2eList mmsStatus voiceLimit put putWindow drop sendPictures sendVoice sendSticker ownNumber me voice telegram translate buddies handover rcs signins";

#[derive(Default)]
pub struct Phone {
    uploads: VecDeque<Upload>,
    parts: VecDeque<(i64, bool, Vec<u8>)>,
    sending: HashSet<String>,
}

struct Upload {
    owner: String,
    id: String,
    total: usize,
    touched: i64,
    bytes: Vec<u8>,
    ahead: Option<Vec<u8>>,
}

type Answer<T> = Result<T, &'static str>;

fn number(m: &Json, key: &str, default: i64) -> i64 {
    m.get(key).and_then(Json::whole).unwrap_or(default)
}

fn yes(m: &Json, key: &str) -> bool {
    m.get(key).and_then(Json::bool) == Some(true)
}

fn field<'a>(m: &'a Json, key: &str) -> Answer<&'a str> {
    m.get_str(key).ok_or("Missing argument")
}

fn safe(text: &str, fallback: &str) -> String {
    let last = text.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean = last.chars().filter(|c| c.len_utf16() == 1 && (c.is_alphanumeric() || ".-_".contains(*c))).take(80).collect::<String>();
    let name = clean.trim_start_matches('.');
    if name.is_empty() { fallback.into() } else { name.into() }
}

impl Phone {
    fn put(&mut self, owner: &str, a: &Json, now: i64) -> Answer<Json> {
        let id = field(a, "upload")?;
        if !(8..=32).contains(&id.len()) || !id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            return Err("Not a name for what is handed over");
        }
        let total = number(a, "total", 0);
        if !(1..=FILE as i64).contains(&total) {
            return Err("That is too large to hand over (12 MB at most)");
        }
        let total = total as usize;
        let data = base64::decode(field(a, "data")?).filter(|d| (1..=PIECE).contains(&d.len())).ok_or("Not a piece")?;
        let offset = number(a, "offset", 0);
        if offset < 0 || offset > total as i64 - data.len() as i64 {
            return Err("Invalid piece offset");
        }
        let offset = offset as usize;
        self.uploads.retain(|u| now.saturating_sub(u.touched) <= 5 * MINUTE);
        let found = self.uploads.iter().position(|u| u.owner == owner && u.id == id);
        let u = if let Some(i) = found {
            &mut self.uploads[i]
        } else {
            if offset != 0 {
                return Err("That did not start at its beginning");
            }
            while self.uploads.len() >= 8 || self.uploads.iter().map(|u| u.total).sum::<usize>() + total > HELD {
                self.uploads.pop_front();
            }
            self.uploads.push_back(Upload { owner: owner.into(), id: id.into(), total, touched: now, bytes: vec![], ahead: None });
            self.uploads.back_mut().expect("just put")
        };
        if total != u.total {
            return Err("Its length changed on the way");
        }
        let have = u.bytes.len();
        if offset == have {
            if u.ahead.is_some() && data.len() != PIECE {
                return Err("A piece came out of its turn");
            }
            u.bytes.extend(data);
            if let Some(rest) = u.ahead.take() {
                u.bytes.extend(rest)
            }
        } else if yes(a, "window") && have > 0 && offset == have + PIECE && u.ahead.is_none() {
            u.ahead = Some(data);
        } else if offset + data.len() > have {
            return Err("A piece came out of its turn");
        }
        u.touched = now;
        Ok(json!({"have":u.bytes.len() as i64}))
    }

    fn send(&mut self, owner: &str, method: &str, mut a: Json, receipt: Option<i64>, now: i64) -> Answer<Json> {
        let key = field(&a, "key")?.to_owned();
        if key.trim().is_empty() || units::length(&key) > 64 {
            return Err("What is sent needs a name");
        }
        if method == "send" && field(&a, "body")?.trim().is_empty() {
            return Err("Nothing to send");
        }
        if method == "sendGmGroup" {
            a.get("thread").and_then(Json::int).ok_or("Missing argument")?;
            field(&a, "conv")?;
            field(&a, "body")?;
        } else {
            a.get("addresses").and_then(Json::list).filter(|v| v.iter().all(|it| it.str().is_some())).ok_or("Missing argument")?;
        }
        let mut files = vec![];
        match method {
            "sendPictures" => {
                let list = a.get("files").and_then(Json::list).filter(|v| (1..=5).contains(&v.len())).ok_or("A message takes up to 5 pictures")?;
                for f in list {
                    let kind = field(f, "type")?;
                    if !kind.starts_with("image/") {
                        return Err("Only pictures can be sent from a computer for now");
                    }
                    files.push(json!({"name":safe(f.get_str("name").unwrap_or_default(),"picture"),"type":kind,"upload":field(f,"upload")?}));
                }
            }
            "sendSticker" => {
                let name = field(&a, "name")?;
                if !name.starts_with("ghost-sticker") || name != safe(name, "") {
                    return Err("That is not one of the app's stickers");
                }
                files.push(json!({"name":name,"type":"image/png","upload":field(&a,"upload")?}));
            }
            "sendVoice" => {
                files.push(json!({"name":safe(a.get_str("name").unwrap_or_default(),"voice.m4a"),"type":"audio/mp4","upload":field(&a,"upload")?}))
            }
            _ => {}
        }
        if let Some(thread) = receipt.filter(|&v| v != -1) {
            return Ok(json!({"r":json!({"thread":thread,"again":true})}));
        }
        if self.sending.contains(&key) {
            return Ok(json!({"wait":key}));
        }
        if self.sending.len() >= 500 {
            return Err("Too many sends");
        }
        let mut found = HashSet::new();
        for file in &files {
            let name = field(file, "upload")?;
            let u = self
                .uploads
                .iter()
                .find(|u| u.id == name && u.owner == owner && now.saturating_sub(u.touched) <= 5 * MINUTE)
                .ok_or("That was not handed over, or was let go: send it again")?;
            if u.bytes.len() != u.total || !found.insert(name) {
                return Err("That did not arrive whole");
            }
        }
        if !files.is_empty() {
            a = a.and("files", Some(files))
        }
        self.sending.insert(key);
        Ok(json!({"method":method,"args":a}))
    }

    fn dispatch(&mut self, owner: &str, method: &str, mut a: Json, receipt: Option<i64>, now: i64) -> Answer<Json> {
        let direct = |value: Json| Ok(json!({"r":value}));
        match method {
            "ping" => return direct(Json::Null),
            "caps" => return direct(CAPS.split_whitespace().collect::<Vec<_>>().into()),
            "put" => return self.put(owner, &a, now).and_then(direct),
            "drop" => {
                let name = field(&a, "upload")?;
                self.uploads.retain(|u| u.owner != owner || u.id != name);
                return direct(Json::Null);
            }
            "send" | "sendVoice" | "sendSticker" | "sendPictures" | "sendGmGroup" => return self.send(owner, method, a, receipt, now),
            "conversationsPage" => {
                let limit = if yes(&a, "archived") { 0 } else { number(&a, "limit", 250).clamp(1, 250) };
                a = json!({"limit":limit,"offset":number(&a,"offset",0).max(0),"pinned":yes(&a,"pinned"),"archived":yes(&a,"archived")});
            }
            "messages" => {
                let limit = number(&a, "limit", 300).clamp(1, 1000);
                a = a.and("limit", Some(limit));
            }
            "threadFlag" if !matches!(a.get_str("name"), Some("pinned" | "muted")) => return Err("Not something a computer can change"),
            "editMessage" | "deleteMessage" if !matches!(a.get_str("kind"), Some("sms" | "mms")) => return Err("Not a kind of message"),
            "deleteThread" => {
                return Ok(
                    json!({"method":"deleteThreads","args":json!({"threads":json!([a.get("thread").and_then(Json::int).ok_or("Missing argument")?])})}),
                );
            }
            "part" => {
                let id = a.get("id").and_then(Json::int).ok_or("Missing argument")?;
                let jpeg = yes(&a, "jpeg");
                if let Some(i) = self.parts.iter().position(|it| it.0 == id && it.1 == jpeg) {
                    let (_, _, bytes) = self.parts.remove(i).expect("found");
                    return direct(self.piece(&a, id, jpeg, bytes));
                }
            }
            "conversations" | "conversation" | "archivedCount" | "people" | "threadFor" | "searchContacts" | "contact" | "photo" | "markRead"
            | "threadFlag" | "threadName" | "archive" | "draft" | "setDraft" | "e2e" | "ownNumber" | "me" | "buddies" | "handover" | "voice"
            | "rcs" | "signins" | "telegram" | "translate" | "deleteMessage" | "deleteThreads" | "editMessage" | "resendMms" | "setBlocked"
            | "blockedNumbers" | "e2eOffer" | "e2eOff" | "e2eVerify" | "e2ePlainSeen" | "e2eList" | "mmsStatus" | "voiceLimit" => {}
            _ => return Err("That is done on the phone."),
        }
        Ok(json!({"method":method,"args":a}))
    }

    fn piece(&mut self, a: &Json, id: i64, jpeg: bool, bytes: Vec<u8>) -> Json {
        let from = number(a, "offset", 0).clamp(0, bytes.len() as i64) as usize;
        let to = (from + number(a, "max", PIECE as i64).clamp(1, PIECE as i64) as usize).min(bytes.len());
        let answer = json!({"data":base64::encode(&bytes[from..to]),"total":bytes.len() as i64});
        if to < bytes.len() && bytes.len() <= PARTS {
            self.parts.retain(|it| it.0 != id || it.1 != jpeg);
            while self.parts.len() >= 6 || self.parts.iter().map(|it| it.2.len()).sum::<usize>() + bytes.len() > PARTS {
                self.parts.pop_front();
            }
            self.parts.push_back((id, jpeg, bytes));
        }
        answer
    }
}

names! {
    pub enum PairUploadIssue { Empty, Large, Incomplete }
}

wire! {
    pub struct PairPictureFile {
        pub name: String,
        pub mime: Option<String>,
    }
    pub struct PairPartRead {
        pub jpeg: bool,
        pub timeout: u32,
    }
    pub struct PairPartSize {
        pub total: i64,
        pub length: i64,
    }
    pub struct PairDownload {
        pub offsets: Vec<i64>,
        pub window: bool,
        pub have: i64,
        pub first: i64,
        pub total: Option<i64>,
    }
    pub struct PairUploadPlan {
        pub batch: Option<PairBatch>,
        pub issue: Option<PairUploadIssue>,
    }
    pub struct PairPiece {
        pub total:i64,
        pub bytes:Vec<u8>,
    }
    pub struct PairRange {
        pub start:i64,
        pub end:i64,
    }
    pub struct PairBatch {
        pub ranges:Vec<PairRange>,
        pub window:bool,
    }
}

fn upload_args(upload: &str, offset: i64, total: i64, window: bool, bytes: &[u8]) -> String {
    json!({"upload":upload,"offset":offset,"total":total}).and("window", window.then_some(true)).and("data", Some(base64::encode(bytes))).to_string()
}

calls! {
    now {
        /// Only a file chosen locally may be opened by the desktop adapter.
        pub fn pair_local_photo(uri:&str, bytes:Option<i64>) -> bool {
            uri.starts_with('/') && bytes.is_none_or(|size|size<=FILE as i64)
        }
        pub fn pair_picture_file(path:&str) -> PairPictureFile {
            let name=path.rsplit('/').next().unwrap_or_default();
            PairPictureFile{name:name.into(),mime:pair_picture(name)}
        }
        pub fn pair_part_read(attempt:u32,heic:bool) -> Option<PairPartRead> {
            if attempt>0 && !pair_part_retry(attempt-1) {return None}
            Some(PairPartRead{jpeg:!heic,timeout:40})
        }
        /// The first piece establishes the total. Subsequent windows are
        /// validated before appending any bytes and before deciding to read on.
        pub fn pair_download() -> PairDownload {
            PairDownload {offsets:vec![0],window:false,have:0,first:0,total:None}
        }
        pub fn pair_received(previous:PairDownload, parts:Vec<PairPartSize>, window:bool, active:u32, queued:bool) -> Option<PairDownload> {
            if parts.len()!=previous.offsets.len() || parts.is_empty() {return None}
            let mut have=previous.have;
            let mut total=previous.total;
            let mut first=previous.first;
            for (asked,part) in previous.offsets.into_iter().zip(parts) {
                if asked!=have || !pair_part_valid(have,total,part.total,part.length,previous.window){return None}
                if total.is_none(){first=part.length}
                total=Some(part.total);
                have=have.checked_add(part.length)?;
            }
            let offsets=pair_part_offsets(have,total?,first,window,active,queued);
            Some(PairDownload{window:offsets.len()>1,offsets,have,total,first})
        }
        /// Keep the original upload id and send no more data after a broken
        /// acknowledgement. Legacy single-piece writes have no offset reply.
        pub fn pair_upload_plan(total:i64, window:bool, previous:Option<PairBatch>, replies:Vec<String>) -> PairUploadPlan {
            use PairUploadIssue::*;
            let error=|issue|PairUploadPlan{batch:None,issue:Some(issue)};
            // The phone accepts the mode with the first piece. A refreshed
            // capability list cannot renegotiate an upload in progress.
            let window = previous.as_ref().map_or(window, |batch| batch.window);
            let have=match previous {
                None=>0,
                Some(batch)=>match pair_uploaded(batch,replies){Some(next)=>next,None=>return error(Incomplete)},
            };
            let Some(batch)=pair_upload_batch(total,have,window) else {return error(if total==0 {Empty} else {Large})};
            PairUploadPlan{batch:(!batch.ranges.is_empty()).then_some(batch),issue:None}
        }
        /// At most two reads are in flight, with queued independent requests ahead of readahead.
        pub fn pair_part_free(active: u32) -> bool {
            active < 2
        }
        pub fn pair_part_retry(attempt: u32) -> bool {
            attempt < 2
        }
        pub fn pair_part_offsets(have:i64,total:i64,first:i64,window:bool,active:u32,queued:bool) -> Vec<i64> {
            pair_offsets(have,total,window && first == PIECE as i64 && pair_part_free(active) && !queued)
        }
        /// A window requires exact boundaries. A serial transfer may have short chunks.
        pub fn pair_part_valid(offset:i64,total:Option<i64>,returned:i64,length:i64,window:bool) -> bool {
            let Some(left) = returned.checked_sub(offset) else {return false};
            total.is_none_or(|expected|expected == returned) && offset >= 0 && length >= 0 && length <= left &&
                (length > 0 || returned == 0) && (!window || length == left.min(PIECE as i64))
        }
        pub fn pair_upload_batch(total:i64, have:i64, window:bool) -> Option<PairBatch> {
            if !(1..=FILE as i64).contains(&total) || !(0..=total).contains(&have) { return None }
            let window = window && total > 2*PIECE as i64;
            let ranges = pair_offsets(have,total,window).into_iter().map(|start|PairRange{ start,end:(start+PIECE as i64).min(total) }).collect();
            Some(PairBatch {ranges,window})
        }
        /// Older phones have no offset acknowledgement. In a window either reply can report the contiguous prefix.
        pub fn pair_uploaded(batch:PairBatch, replies:Vec<String>) -> Option<i64> {
            if replies.len() != batch.ranges.len() { return None }
            let end = batch.ranges.last()?.end;
            if batch.window {
                let have = replies.iter().map(|s| Json::read(s)?.get("have")?.whole()).collect::<Option<Vec<_>>>()?;
                if have.into_iter().max()? != end { return None }
            }
            Some(end)
        }

        /// A receipt in Android's existing order and k: entries. The oldest goes past 500.
        pub fn pair_receipt(order: &str, key: &str) -> String {
            let mut all = order.split('\n').filter(|it| !it.is_empty()).collect::<Vec<_>>();
            all.push(key);
            let start = all.len().saturating_sub(500);
            json!({"order":all[start..].join("\n"),"remove":all[..start].to_vec()}).to_string()
        }
        /// The pieces to ask for next. A pair is used only after a whole first piece, where two can go.
        pub fn pair_offsets(have: i64, total: i64, window: bool) -> Vec<i64> {
            if have < 0 || have >= total {
                return vec![];
            }
            let mut offsets = vec![have];
            if window && have > 0 && total - have > PIECE as i64 {
                offsets.push(have + PIECE as i64)
            }
            offsets
        }
        /// The image type accepted for computer uploads.
        pub fn pair_picture(path: &str) -> Option<String> {
            Some(
                match path.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
                    "jpg" | "jpeg" => "image/jpeg",
                    "png" => "image/png",
                    "gif" => "image/gif",
                    "webp" => "image/webp",
                    "heic" | "heif" => "image/heic",
                    "bmp" => "image/bmp",
                    _ => return None,
                }
                .into(),
            )
        }
    }
    aside {
        pub fn pair_part_bytes(total:i64, encoded:&str) -> Option<PairPiece> {
            Some(PairPiece {total,bytes:base64::from_link(encoded)?})
        }
        /// The adapter lends just the selected slice, never a full 12 MB file for each 384 KB piece.
        pub fn pair_upload_args(upload:&str, offset:i64, total:i64, window:bool, bytes:&[u8]) -> String {
            upload_args(upload,offset,total,window,bytes)
        }
        /// A batch of one or two requests for the phone to take pieces of this upload.
        pub fn pair_put(upload: &str, bytes: &[u8], have: i64, window: bool) -> Vec<String> {
            if bytes.is_empty() || bytes.len() > FILE {
                return vec![];
            }
            let window = window && bytes.len() > 2 * PIECE;
            pair_offsets(have, bytes.len() as i64, window)
                .into_iter()
                .map(|offset| {
                    let from = offset as usize;
                    upload_args(upload,offset,bytes.len() as i64,window,&bytes[from..(from+PIECE).min(bytes.len())])
                })
                .collect()
        }
    }
    turn {
        /// A phone handles one authenticated request. It returns r, e, wait for a send already under way, or a device method with its arguments.
        pub fn pair_phone(core: &mut Core, owner: &str, method: &str, args: &str, receipt: Option<i64>) -> String {
            let a = Json::read(args).unwrap_or(Json::Null);
            core.pair.phone.dispatch(owner, method, a, receipt, core.now).unwrap_or_else(|e| json!({"e":e})).to_string()
        }
        /// Takes a completed upload once for the Android sender.
        pub fn pair_take(core: &mut Core, owner: &str, upload: &str) -> Option<Vec<u8>> {
            let held = &mut core.pair.phone.uploads;
            let i = held
                .iter()
                .position(|u| u.owner == owner && u.id == upload && u.total == u.bytes.len() && core.now.saturating_sub(u.touched) <= 5 * MINUTE)?;
            Some(held.remove(i)?.bytes)
        }
        /// A named send ended. Write its receipt before releasing anyone waiting on it.
        pub fn pair_sent(core: &mut Core, key: &str) {
            core.pair.phone.sending.remove(key);
        }
        /// A picture or video from the device, in the format this computer asked for.
        pub fn pair_piece(core: &mut Core, args: &str, bytes: Vec<u8>) -> Option<String> {
            let a = Json::read(args)?;
            let id = a.get("id")?.int()?;
            Some(core.pair.phone.piece(&a, id, yes(&a, "jpeg"), bytes).to_string())
        }
    }
}

#[cfg(test)]
mod transfer_tests {
    use super::*;

    #[test]
    fn files_are_validated_before_the_next_window() {
        let part = |length| PairPartSize { total: 990000, length };
        let whole = PIECE as i64;
        let plan = |queued| pair_received(pair_download(), vec![part(whole)], true, 1, queued).unwrap();
        assert_eq!(plan(true).offsets, [whole]);
        assert_eq!(plan(false).offsets, [whole, whole * 2]);
        assert!(pair_received(plan(false), vec![part(whole)], true, 1, false).is_none());
        assert!(pair_received(plan(false), vec![part(whole - 1), part(203568)], true, 1, false).is_none());
        let done = pair_received(plan(false), vec![part(whole), part(203568)], true, 1, false).unwrap();
        assert_eq!((done.have, done.first, done.total), (990000, whole, Some(990000)));
        assert!(done.offsets.is_empty());
        assert!(pair_part_read(2, false).unwrap().jpeg && pair_part_read(3, true).is_none());
        assert!(!pair_local_photo("content:x", None));
        assert!(pair_local_photo("/a", Some(12582912)) && !pair_local_photo("/a", Some(12582913)));
        let picture = pair_picture_file("/a/b.JPG");
        assert_eq!(picture.name, "b.JPG");
        assert_eq!(picture.mime.as_deref(), Some("image/jpeg"));
    }

    #[test]
    fn old_phones_finish_without_an_offset_and_windowed_writes_must_acknowledge() {
        let first = |n| pair_upload_plan(n, true, None, vec![]);
        assert_eq!(first(0).issue, Some(PairUploadIssue::Empty));
        assert_eq!(first(12582913).issue, Some(PairUploadIssue::Large));
        let old = pair_upload_plan(1, true, first(1).batch, vec!["null".into()]);
        assert!(old.issue.is_none() && old.batch.is_none());
        assert_eq!(pair_upload_plan(990000, true, first(990000).batch, vec!["null".into()]).issue, Some(PairUploadIssue::Incomplete));
    }
}
