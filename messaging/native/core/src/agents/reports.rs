//! What a person tells those who look after the app. A report of someone is signed by the reporter and sealed to the keys
//! of its reviewers, so that the relay that keeps it can't read it. Feedback goes to the relay as it is. Both are sent as
//! signed requests ([`crate::relays::request`]): `POST /market/abuse` with `{"sealed": ...}`, and `POST /feedback`.
use crate::crypto::p256::conversation_key;
use crate::crypto::{BOUND, derive, new_key, public_key, random, seal, sha256, unseal, verify};
use crate::files::hex;
use crate::json;
use crate::json::{Json, Map};
use crate::spaces::{put, said};
use crate::text::{base64, units};
use std::collections::BTreeSet;
use zeroize::Zeroizing;

pub const REASONS: [&str; 5] = ["spam", "harassment", "impersonation", "illegal", "other"];
/// The most that is told of what was said around a message, on each side of it, and the longest each part of a report is.
const AROUND: usize = 5;
const WORDS: usize = 1000;
const NAME: usize = 80;
/// The most bytes of a report: sealed and in base64 it is then under the most the relay takes.
const MOST: usize = 34_000;
/// The most reports that are remembered as made.
const MOST_MADE: usize = 100;

/// What is told of someone, or of a message of theirs.
#[derive(Clone, Default)]
pub struct Report {
    pub of_message: bool,
    /// One of [`REASONS`].
    pub reason: String,
    /// The reporter's own words.
    pub note: String,
    /// Who is reported: their id where it is known, their username, and their name as the reporter sees it.
    pub id: String,
    pub username: String,
    pub name: String,
    /// Where: `chat`, `space` or `profile`, and what it is called.
    pub place: String,
    pub place_name: String,
    pub messages: Vec<Message>,
    /// The reporter's username.
    pub by: String,
    pub at: i64,
    pub platform: String,
    pub version: String,
}

/// A message in a report. Those around the one that is reported only show how it was meant.
#[derive(Clone, Default)]
pub struct Message {
    pub from: String,
    pub name: String,
    pub at: i64,
    pub text: String,
    pub is_reported: bool,
    /// The reporter's own.
    pub is_mine: bool,
}

impl Message {
    fn read(j: &Json) -> Option<Self> {
        let (of, yes) = (|key, most| Some(cut(&j.get_text(key)?, most)), |key| j.get(key) == Some(&true.into()));
        let (from, name, text) = (of("f", NAME)?, of("n", NAME)?, of("t", WORDS)?);
        Some(Self { from, name, at: j.get("a")?.int()?, text, is_reported: yes("r"), is_mine: yes("m") })
    }

    fn json(&self) -> Json {
        let mut out = json!({"f": &*self.from, "n": &*self.name, "a": self.at, "t": &*self.text}).into_map();
        put(&mut out, "r", self.is_reported.then_some(true));
        put(&mut out, "m", self.is_mine.then_some(true));
        out.into()
    }
}

/// The message at a place among others, as a report tells of it: with those around it.
pub fn around(all: &[Message], at: usize) -> Vec<Message> {
    let some = if at < all.len() { &all[at.saturating_sub(AROUND)..all.len().min(at + AROUND + 1)] } else { &[] };
    let first = at.saturating_sub(AROUND);
    some.iter().enumerate().map(|(i, it)| Message { text: cut(&it.text, WORDS), is_reported: first + i == at, ..it.clone() }).collect()
}

impl Report {
    /// Each part of it cut to its most, as whoever wrote it should have.
    pub fn read(j: &Json) -> Option<Self> {
        let of = |from: &Json, key, most| from.get_text(key).map_or_else(String::new, |it| cut(&it, most));
        let (who, place) = (j.get("who").filter(|it| it.map().is_some())?, j.get("where").filter(|it| it.map().is_some())?);
        let kind = j.get_str("k").filter(|it| matches!(*it, "message" | "person") && j.get("v").is_some_and(Json::is_one))?;
        let messages = j.get("msgs").and_then(Json::list).unwrap_or_default();
        Some(Self {
            of_message: kind == "message",
            reason: j.get_str("why").filter(|it| REASONS.contains(it))?.into(),
            note: of(j, "note", WORDS),
            id: of(who, "i", NAME),
            username: of(who, "u", 40),
            name: of(who, "n", NAME),
            place: of(place, "k", 20),
            place_name: of(place, "n", 120),
            messages: messages.iter().take(2 * AROUND + 1).filter_map(Message::read).collect(),
            by: of(j, "by", 40),
            at: j.get("at")?.int()?,
            platform: of(j, "p", 20),
            version: of(j, "ver", 40),
        })
    }

    pub fn text(&self) -> String {
        self.text_with_kind(if self.of_message { "message" } else { "person" })
    }

    fn text_with_kind(&self, kind: &str) -> String {
        let there = |it: &str| Some(it.to_owned()).filter(|it| !it.is_empty());
        let mut out = Map::default();
        out.set("v", 1);
        out.set("k", kind);
        out.set("why", &*self.reason);
        put(&mut out, "note", there(&self.note));
        out.set("who", json!({"i": &*self.id, "u": &*self.username, "n": &*self.name}));
        out.set("where", json!({"k": &*self.place, "n": &*self.place_name}));
        put(&mut out, "msgs", (!self.messages.is_empty()).then(|| self.messages.iter().map(Message::json).collect::<Vec<_>>()));
        put(&mut out, "by", there(&self.by));
        out.set("at", self.at);
        put(&mut out, "p", there(&self.platform));
        put(&mut out, "ver", there(&self.version));
        Json::from(out).to_string()
    }

    /// As its reviewers would read it and no more than [`MOST`] bytes: what was said furthest from the message goes first, then
    /// of the note as much as has to, then of the message itself.
    pub fn fitted(&self) -> Option<Self> {
        let mut it = Self::read(&Json::read(&self.text())?)?;
        while it.text().len() > MOST {
            let half = |text: &str| cut(text, units::length(text) / 2);
            if it.messages.len() > 1 {
                let is_nearer_the_end = it.messages.iter().position(|it| it.is_reported).is_none_or(|at| at >= it.messages.len() - 1 - at);
                it.messages.remove(if is_nearer_the_end { 0 } else { it.messages.len() - 1 });
            } else if units::length(&it.note) > 100 {
                it.note = half(&it.note);
            } else {
                let message = it.messages.first_mut().filter(|it| units::length(&it.text) > 100)?;
                message.text = half(&message.text);
            }
        }
        Some(it)
    }
}

/// What the reporter signs, of a report's text.
pub fn words_to_sign(report: &[u8]) -> Vec<u8> {
    format!("ghost-abuse-report v1\n{}", hex(&sha256(report))).into_bytes()
}

const WRAP: &str = "abuse report wrap";
/// How long a key is in the envelope, and one with the report's own key sealed to it.
const KEY: usize = 33;
const TO: usize = KEY + 60;

/// A report's text and its reporter's signature, sealed to each of the reviewers' keys in base64: a version, a key made for
/// this, how many can open it, each one's key with the report's own sealed to it, and what that opens. None where no key is one.
pub fn seal_report(report: &str, key: &[u8; KEY], signature: &[u8; 64], reviewers: &[&str]) -> Option<String> {
    let (own, opens) = (Zeroizing::new(new_key()), Zeroizing::new(random::<32>()));
    let (mut seen, mut to) = (BTreeSet::new(), Vec::new());
    for public in reviewers.iter().filter(|it| seen.insert(**it)).filter_map(|it| base64::decode(it)) {
        if let Some(shared) = conversation_key(&own, &public).map(Zeroizing::new) {
            to.extend([public, seal(&derive(&shared, WRAP), BOUND, &opens[..])].concat());
        }
    }
    let count = u8::try_from(to.len() / TO).ok().filter(|count| *count > 0)?;
    let body = seal(&opens[..], BOUND, &[&signature[..], key, report.as_bytes()].concat());
    Some(base64::encode(&[&[1], &*public_key(&own)?, &[count], &to, &body].concat()))
}

/// What a reviewer reads: the report, the reporter's key, and whether they signed it.
pub struct Opened {
    pub report: Report,
    pub key: [u8; KEY],
    pub is_signed: bool,
}

/// None where it isn't sealed to the reviewer whose private key this is, or is no report.
pub fn open_report(sealed: &str, own: &[u8]) -> Option<Opened> {
    let sealed = base64::decode(sealed)?;
    let (head, rest) = sealed.split_at_checked(KEY + 2).filter(|(head, _)| head[0] == 1)?;
    let (to, body) = rest.split_at_checked(usize::from(head[KEY + 1]) * TO)?;
    let mine = public_key(own)?;
    let (_, wrapped) = to.chunks(TO).map(|it| it.split_at(KEY)).rfind(|(key, _)| *key == &mine[..])?;
    let shared = Zeroizing::new(conversation_key(own, &head[1..=KEY])?);
    let opens = Zeroizing::new(unseal(&derive(&shared, WRAP), BOUND, wrapped)?);
    let clear = unseal(&opens, BOUND, body).filter(|_| opens.len() == 32)?;
    let (signature, rest) = clear.split_at_checked(64)?;
    let (key, text) = rest.split_first_chunk::<KEY>()?;
    let report = Report::read(&Json::read(std::str::from_utf8(text).ok()?)?)?;
    Some(Opened { report, key: *key, is_signed: verify(key, &words_to_sign(text), signature) })
}

/// A report this person made, as it is remembered on the device alone: whom of, why and when, and none of its words.
#[derive(Clone, PartialEq)]
pub struct Made {
    pub id: String,
    /// `message` or `person`.
    pub kind: String,
    pub reason: String,
    pub who: String,
    pub place: String,
    pub at: i64,
    /// Whether they were blocked too.
    pub blocked: bool,
}

/// What is kept of them (`reports_made`), the newest first.
pub fn made(kept: &str) -> Vec<Made> {
    let one = |j: &Json| {
        let of = |key| j.get_text(key);
        let reason = of("why").filter(|it| REASONS.contains(&&**it))?;
        let blocked = j.get("b") == Some(&true.into());
        Some(Made { id: of("id")?, kind: of("k")?, reason, who: of("who")?, place: of("where")?, at: j.get("at")?.int()?, blocked })
    };
    Json::read(kept).and_then(|it| Some(it.list()?.iter().filter_map(one).collect())).unwrap_or_default()
}
/// What to keep with one more. What a later version wrote stays as it is.
pub fn with_made(kept: &str, new: &Made) -> String {
    let (id, who, place) = (&*new.id, &*new.who, &*new.place);
    let mut one = json!({"id": id, "k": &*new.kind, "why": &*new.reason, "who": who, "where": place, "at": new.at}).into_map();
    put(&mut one, "b", new.blocked.then_some(true));
    let had = Json::read(kept).and_then(|it| Some(it.list()?.to_vec())).unwrap_or_default();
    Json::from([vec![one.into()], had.into_iter().take(MOST_MADE - 1).collect()].concat()).to_string()
}

/// What someone thinks of the app, on its way to a relay, which hands it to those who make it.
pub struct Feedback<'a> {
    /// `bug`, `feature`, `confusing`, `praise` or `other`.
    pub kind: &'a str,
    pub title: &'a str,
    pub text: &'a str,
    /// Theirs, where they chose to say it.
    pub username: Option<&'a str>,
    pub platform: &'a str,
    pub version: &'a str,
    pub shots: &'a [Shot<'a>],
}

/// A picture that goes with it.
pub struct Shot<'a> {
    pub name: &'a str,
    pub mime: &'a str,
    pub bytes: &'a [u8],
}

/// Why it can't be sent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Unfit {
    TooManyShots,
    ShotTooLarge,
    Empty,
    TooLong,
    /// The pictures together.
    TooLarge,
}

impl Feedback<'_> {
    pub fn body(&self) -> Result<String, Unfit> {
        let text = units::trim(self.text);
        let checks = [
            (self.shots.len() > 3, Unfit::TooManyShots),
            (self.shots.iter().any(|it| it.bytes.len() > 3 << 20), Unfit::ShotTooLarge),
            (text.is_empty(), Unfit::Empty),
            (units::length(text) > 5000, Unfit::TooLong),
        ];
        if let Some((_, why)) = checks.into_iter().find(|(is_so, _)| *is_so) {
            return Err(why);
        }
        let mut out = json!({"type": self.kind, "title": units::trim(self.title), "text": text}).into_map();
        let username = self.username.map(units::trim).map(|it| it.strip_prefix('@').unwrap_or(it));
        put(&mut out, "username", username.filter(|it| !it.is_empty()));
        out.set("platform", self.platform);
        out.set("version", self.version);
        let shot = |it: &Shot| json!({"name": it.name, "mime": it.mime, "data": base64::encode(it.bytes)});
        out.set("shots", self.shots.iter().map(shot).collect::<Vec<_>>());
        Some(Json::from(out).to_string()).filter(|it| it.len() <= 10 << 20).ok_or(Unfit::TooLarge)
    }
}

/// The relay's answer to feedback: the id it goes by there; or why it was not taken, in the relay's own words if it has any.
pub fn answer(status: i64, body: &[u8]) -> Result<String, Option<String>> {
    let it = std::str::from_utf8(body).ok().and_then(Json::read).unwrap_or(Json::Null);
    if status < 300 && it.get("ok") == Some(&true.into()) {
        return Ok(it.get("id").filter(|it| !it.is_null()).map(said).unwrap_or_default());
    }
    Err(it.get_text("error").filter(|it| !units::trim(it).is_empty()))
}
/// Whether the relay takes no feedback at all. It then goes to Uplink's own relay, except from a page, which may ask only
/// the relay it came from.
pub fn takes_none(status: i64) -> bool {
    matches!(status, 503 | 404)
}

fn cut(text: &str, most: usize) -> String {
    units::cut(text, most).into()
}

use crate::relays::request::{Base, headers, words_to_sign as request_words};
use crate::{calls, names, wire};

names! {
    pub enum FeedbackProblem { TooManyShots, ShotTooLarge, Empty, TooLong, TooLarge, NoRelay }
}
wire! {
    pub struct ReportLine {
        pub from: String,
        pub name: String,
        pub at: i64,
        pub text: String,
        pub reported: bool,
        pub mine: bool,
    }
    pub struct ReportRead {
        pub text: String,
        pub key: Vec<u8>,
        pub verified: bool,
    }
    pub struct ReportMade {
        pub id: String,
        pub kind: String,
        pub reason: String,
        pub who: String,
        pub place: String,
        pub at: i64,
        pub blocked: bool,
    }
    pub struct FeedbackImage<'a> {
        pub name: &'a str,
        pub mime: &'a str,
        pub bytes: &'a [u8],
    }
    pub struct FeedbackForm<'a> {
        pub kind: &'a str,
        pub title: &'a str,
        pub text: &'a str,
        pub username: Option<&'a str>,
        pub platform: &'a str,
        pub version: &'a str,
        pub shots: Vec<FeedbackImage<'a>>,
    }
    pub struct FeedbackRequest {
        pub problem: Option<FeedbackProblem>,
        pub body: Vec<u8>,
        pub url: String,
        pub words: Vec<u8>,
    }
    pub struct FeedbackReply {
        pub id: Option<String>,
        pub message: Option<String>,
        pub retry: bool,
    }
}

impl From<ReportLine> for Message {
    fn from(it: ReportLine) -> Self {
        Self { from: it.from, name: it.name, at: it.at, text: it.text, is_reported: it.reported, is_mine: it.mine }
    }
}
impl From<Message> for ReportLine {
    fn from(it: Message) -> Self {
        Self { from: it.from, name: it.name, at: it.at, text: it.text, reported: it.is_reported, mine: it.is_mine }
    }
}

wire! {

    pub struct ReportDraft {
        pub kind:String, pub reason:String, pub note:String,
        pub id:String, pub username:String, pub name:String,
        pub place:String, pub place_name:String, pub messages:Vec<ReportLine>,
        pub by:String, pub at:i64, pub platform:String, pub version:String,
    }

}

calls! {
    now {

        pub fn report_line(raw:&str) -> Option<ReportLine> {
            Message::read(&Json::read(raw)?).map(Into::into)
        }
        pub fn report_line_text(line:ReportLine) -> String {
            Message::from(line).json().to_string()
        }
        pub fn report_draft(raw:&str) -> Option<ReportDraft> {
            let it=Report::read(&Json::read(raw)?)?;
            Some(ReportDraft {
                kind:if it.of_message {"message"} else {"person"}.into(), reason:it.reason, note:it.note,
                id:it.id, username:it.username, name:it.name, place:it.place, place_name:it.place_name,
                messages:it.messages.into_iter().map(Into::into).collect(), by:it.by, at:it.at, platform:it.platform, version:it.version,
            })
        }
        pub fn report_draft_text(it:ReportDraft) -> String {
            let report = Report { of_message:it.kind=="message", reason:it.reason, note:it.note, id:it.id, username:it.username, name:it.name,
                place:it.place, place_name:it.place_name, messages:it.messages.into_iter().map(Into::into).collect(),
                by:it.by, at:it.at, platform:it.platform, version:it.version };
            report.text_with_kind(&it.kind)
        }

        pub fn report_context(lines: Vec<ReportLine>, index: i64) -> Vec<ReportLine> {
            let Some(index) = usize::try_from(index).ok().filter(|i| *i < lines.len()) else { return vec![] };
            let all: Vec<_> = lines.into_iter().map(Message::from).collect();
            around(&all,index).into_iter().map(ReportLine::from).collect()
        }
        pub fn report_text(raw: &str, fit: bool) -> Option<String> {
            let one = Report::read(&Json::read(raw)?)?;
            Some(if fit { one.fitted()?.text() } else { one.text() })
        }
        pub fn report_open(sealed: &str, own: &[u8]) -> Option<ReportRead> {
            let it = open_report(sealed,own)?;
            Some(ReportRead {text:it.report.text(),key:it.key.to_vec(),verified:it.is_signed})
        }
        pub fn report_words(bytes: &[u8]) -> Vec<u8> { words_to_sign(bytes) }
        pub fn reports_made(kept: &str) -> Vec<ReportMade> {
            made(kept).into_iter().map(|it| ReportMade { id:it.id,kind:it.kind,reason:it.reason,who:it.who,place:it.place,at:it.at,blocked:it.blocked }).collect()
        }
        pub fn report_add(kept: &str, one: ReportMade) -> String {
            with_made(kept,&Made { id:one.id,kind:one.kind,reason:one.reason,who:one.who,place:one.place,at:one.at,blocked:one.blocked })
        }
        pub fn feedback_url(hub: &str) -> Option<String> {
            let base = Base::service(hub, "feedback")?;
            Some(format!("{}{}",base.origin,base.path))
        }
        pub fn feedback_headers(key: &[u8], time: i64, signature: &[u8]) -> String {
            let mut result = Map::default();
            result.set("content-type","application/json; charset=utf-8");
            for (name, value) in headers(key,time,signature) { result.set(name,value); }
            Json::Map(result).to_string()
        }
        pub fn feedback_retry(status: i64, hub: &str, ours: &str, may_leave: bool) -> bool {
            may_leave && hub != ours && takes_none(status)
        }
        pub fn feedback_answer(status: i64, body: &[u8]) -> FeedbackReply {
            let (id,message) = match answer(status,body) { Ok(id) => (Some(id),None),Err(message) => (None,message) };
            FeedbackReply { id, message, retry: takes_none(status) }
        }
    }
    aside {
        /// The device signs the fitted text and supplies the public key. Only this envelope goes to the relay.
        pub fn report_seal(text: &str, key: &[u8], signature: &[u8], reviewers: Vec<&str>) -> Option<String> {
            if text.len() > MOST || reviewers.len() > 255 { return None }
            seal_report(text,key.try_into().ok()?,signature.try_into().ok()?,&reviewers)
        }
        pub fn feedback_request(hub: &str, time: i64, form: FeedbackForm) -> FeedbackRequest {
            let bad = |why| FeedbackRequest { problem: Some(why), body: vec![], url: String::new(), words: vec![] };
            let shots: Vec<_> = form.shots.iter().map(|it| Shot { name:it.name,mime:it.mime,bytes:it.bytes }).collect();
            let feedback = Feedback { kind:form.kind,title:form.title,text:form.text,username:form.username,platform:form.platform,version:form.version,shots:&shots };
            let body = match feedback.body() {
                Ok(text) => text.into_bytes(),
                Err(why) => return bad(match why {
                    Unfit::TooManyShots => FeedbackProblem::TooManyShots,
                    Unfit::ShotTooLarge => FeedbackProblem::ShotTooLarge,
                    Unfit::Empty => FeedbackProblem::Empty,
                    Unfit::TooLong => FeedbackProblem::TooLong,
                    Unfit::TooLarge => FeedbackProblem::TooLarge,
                })
            };
            let Some(base) = Base::service(hub, "feedback") else { return bad(FeedbackProblem::NoRelay) };
            let words = request_words("feedback","POST",&base.path,time,&hex(&sha256(&body)));
            FeedbackRequest { problem:None, body, url:format!("{}{}",base.origin,base.path),words }
        }
    }
}

#[test]
fn draft_round_trip_matches_the_phone() {
    let answers: serde_json::Value = serde_json::from_str(include_str!("../../vectors/device_adapters_v1.json")).unwrap();
    for case in answers["reports"].as_array().unwrap() {
        let draft = report_draft(&case[0].to_string());
        let shown = if let Some(draft) = draft { serde_json::from_str(&report_draft_text(draft)).unwrap() } else { serde_json::Value::Null };
        assert_eq!(shown, case[1]);
    }
}
