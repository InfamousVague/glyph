//! Picture messages on the wire. Android takes care of the radio and the carrier's HTTP.
//! A length-delimited WSP field has its own reader so its parameters never eat the next field.
use crate::{calls, wire};
use std::fmt::Write;

const TYPES: &[(u8, &str)] = &[
    (0, "*/*"),
    (1, "text/*"),
    (2, "text/html"),
    (3, "text/plain"),
    (6, "text/x-vcalendar"),
    (7, "text/x-vcard"),
    (8, "text/vnd.wap.wml"),
    (0x1c, "image/*"),
    (0x1d, "image/gif"),
    (0x1e, "image/jpeg"),
    (0x1f, "image/tiff"),
    (0x20, "image/png"),
    (0x21, "image/vnd.wap.wbmp"),
    (0x22, "application/vnd.wap.multipart.*"),
    (0x23, "application/vnd.wap.multipart.mixed"),
    (0x24, "application/vnd.wap.multipart.form-data"),
    (0x25, "application/vnd.wap.multipart.byteranges"),
    (0x26, "application/vnd.wap.multipart.alternative"),
    (0x33, "application/vnd.wap.multipart.related"),
    (0x3e, "application/vnd.wap.mms-message"),
    (0x0c, "multipart/mixed"),
    (0x0d, "multipart/related"),
    (0x0e, "multipart/alternative"),
    (0x10, "application/octet-stream"),
];

wire! {
    /// One part of a picture message, with its IANA charset number.
    pub struct MmsPart {
        pub content_type: String,
        pub data: Vec<u8>,
        pub charset: i32,
        pub name: Option<String>,
        pub location: Option<String>,
        pub content_id: Option<String>,
    }
    /// A notification, a downloaded picture message or a report from the carrier.
    pub struct MmsMessage {
        pub kind: u8,
        pub transaction: Option<String>,
        pub location: Option<String>,
        pub message_id: Option<String>,
        pub from: Option<String>,
        pub to: Vec<String>,
        pub cc: Vec<String>,
        pub subject: Option<String>,
        /// Seconds since 1970, as in the phone's store.
        pub date: Option<i64>,
        pub content_type: Option<String>,
        pub status: Option<u8>,
        pub parts: Vec<MmsPart>,
        pub read_status: Option<u8>,
        pub response_status: Option<u8>,
        pub response_text: Option<String>,
    }
}

calls! {
    now {
        /// Reads the carrier's bytes. None for an unreadable message, which the phone puts aside.
        pub fn pdu_read(bytes: &[u8]) -> Option<MmsMessage> {
            Reader(bytes).message()
        }
        /// Acknowledges that the picture message of this transaction was retrieved.
        pub fn pdu_ack(transaction: &str) -> Vec<u8> {
            let mut out = vec![0x8c, 0x83, 0x98];
            text(&mut out, transaction);
            out.extend([0x8d, 0x92, 0x95, 0x81]);
            out
        }
        /// A send request with a SMIL slide, and the reports to ask for.
        pub fn pdu_send(recipients: Vec<&str>, parts: Vec<MmsPart>, subject: Option<&str>, delivery: bool, read: bool, now: i64) -> Vec<u8> {
            let mut out = vec![0x8c, 0x80, 0x98];
            text(&mut out, &format!("T{now:x}"));
            out.extend([0x8d, 0x92, 0x89, 1, 0x81]);
            for address in recipients {
                out.push(0x97);
                if address.contains('@') {
                    text(&mut out, address);
                } else {
                    let mut number: String = address.chars().filter(|c| super::phone::digit(*c).is_some() || *c == '+').collect();
                    number.push_str("/TYPE=PLMN");
                    text(&mut out, &number);
                }
            }
            if let Some(subject) = subject.filter(|it| !it.trim().is_empty()) {
                out.push(0x96);
                text(&mut out, subject);
            }
            out.extend([0x86, if delivery { 0x80 } else { 0x81 }, 0x90, if read { 0x80 } else { 0x81 }, 0x84]);
            value(&mut out, b"\xb3\x89application/smil\0\x8a<smil>\0");
            uintvar(&mut out, parts.len() + 1);
            for part in std::iter::once(&smil(&parts)).chain(&parts) {
                part.write(&mut out);
            }
            out
        }
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (bytes, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(bytes)
    }
    fn byte(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn peek(&self) -> Option<u8> {
        self.0.first().copied()
    }

    fn uintvar(&mut self) -> Option<usize> {
        let mut value = 0u32;
        for _ in 0..5 {
            let c = self.byte()?;
            value = value.checked_mul(128)? | u32::from(c & 127);
            if c < 128 {
                return Some(value as usize);
            }
        }
        None
    }
    fn field(&mut self) -> Option<Self> {
        let n = match self.byte()? {
            n @ 0..=30 => n as usize,
            31 => self.uintvar()?,
            _ => return None,
        };
        Some(Self(self.take(n)?))
    }
    fn integer(&mut self) -> Option<i64> {
        match self.byte()? {
            n @ 128..=255 => Some((n & 127).into()),
            n @ 0..=8 => Some(self.take(n as usize)?.iter().fold(0i64, |v, &c| (v << 8) | i64::from(c))),
            _ => None,
        }
    }
    fn line(&mut self) -> &'a [u8] {
        let end = self.0.iter().position(|&c| c == 0).unwrap_or(self.0.len());
        let (bytes, rest) = self.0.split_at(end);
        self.0 = rest.get(1..).unwrap_or_default();
        bytes
    }
    fn text(&mut self) -> String {
        let bytes = self.line();
        let bytes = bytes.strip_prefix(&[127]).unwrap_or(bytes);
        String::from_utf8_lossy(bytes.strip_prefix(b"\"").unwrap_or(bytes)).into_owned()
    }
    fn skip(&mut self) -> Option<()> {
        match self.peek()? {
            0..=31 => {
                self.field()?;
            }
            32..=127 => {
                self.line();
            }
            _ => {
                self.byte()?;
            }
        }
        Some(())
    }
    fn encoded(&mut self) -> Option<String> {
        if self.peek()? >= 32 {
            return Some(self.text());
        }
        let mut field = self.field()?;
        if field.0.is_empty() {
            return Some(String::new());
        }
        let charset = field.integer()?;
        let bytes = field.line();
        Some(match charset {
            3 => bytes.iter().map(|&c| if c.is_ascii() { c as char } else { char::REPLACEMENT_CHARACTER }).collect(),
            4 => bytes.iter().map(|&c| c as char).collect(),
            1000 | 1013..=1015 => {
                let auto = matches!(charset, 1000 | 1015);
                let little = charset == 1014 || (auto && bytes.starts_with(&[255, 254]));
                let bytes = if auto && (little || bytes.starts_with(&[254, 255])) { &bytes[2..] } else { bytes };
                let (pairs, odd) = bytes.as_chunks();
                let units = pairs.iter().copied().map(if little { u16::from_le_bytes } else { u16::from_be_bytes });
                char::decode_utf16(units.chain((!odd.is_empty()).then_some(0xfffd))).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect()
            }
            _ => String::from_utf8_lossy(bytes).into_owned(),
        })
    }
    fn address(&mut self) -> Option<String> {
        Some(self.encoded()?.split("/TYPE=").next()?.trim().into())
    }
    fn media(&mut self) -> Option<String> {
        if (32..128).contains(&self.peek()?) {
            return Some(self.text());
        }
        let index = self.integer()?;
        Some(TYPES.iter().find(|(n, _)| i64::from(*n) == index).map_or("application/octet-stream", |(_, t)| *t).into())
    }
    fn content(&mut self) -> Option<(String, i32, Option<String>)> {
        if self.peek()? >= 32 {
            return Some((self.media()?, 106, None));
        }
        let mut field = self.field()?;
        let media = field.media()?;
        let mut charset = 106;
        let mut name = None;
        while let Some(c) = field.peek() {
            if c < 128 {
                field.line();
                field.skip()?;
                continue;
            }
            match field.byte()? {
                0x81 => {
                    let n = field.integer()?;
                    charset = if n == 0 { 106 } else { n as i32 };
                }
                0x85 | 0x97 => name = Some(field.text()),
                0x86 | 0x98 | 0x89 | 0x8a | 0x99 | 0x9a => {
                    field.line();
                }
                _ => field.skip()?,
            }
        }
        Some((media, charset, name))
    }
    fn part(&mut self) -> Option<MmsPart> {
        let headers = self.uintvar()?;
        let size = self.uintvar()?;
        let mut field = Self(self.take(headers)?);
        let (content_type, charset, name) = field.content()?;
        let (mut location, mut content_id) = (None, None);
        while let Some(c) = field.peek() {
            if c < 128 {
                field.line();
                field.line();
                continue;
            }
            match field.byte()? {
                0x8e => location = Some(field.text()),
                0xc0 => content_id = Some(field.text().trim_matches(['<', '>']).into()),
                _ => field.skip()?,
            }
        }
        let data = self.take(size.min(self.0.len()))?.to_vec();
        Some(MmsPart { content_type, data, charset, name, location, content_id })
    }
    fn message(&mut self) -> Option<MmsMessage> {
        let mut m = MmsMessage {
            kind: 0,
            transaction: None,
            location: None,
            message_id: None,
            from: None,
            to: vec![],
            cc: vec![],
            subject: None,
            date: None,
            content_type: None,
            status: None,
            parts: vec![],
            read_status: None,
            response_status: None,
            response_text: None,
        };
        while let Some(c) = self.peek() {
            if c < 128 {
                self.line();
                self.line();
                continue;
            }
            match self.byte()? {
                0x8c => m.kind = self.byte()?,
                0x98 => m.transaction = Some(self.text()),
                0x83 => m.location = Some(self.text()),
                0x8b => m.message_id = Some(self.text()),
                0x96 => m.subject = Some(self.encoded()?),
                0x97 => m.to.push(self.address()?),
                0x82 => m.cc.push(self.address()?),
                0x81 => {
                    self.encoded()?;
                }
                0x85 => m.date = Some(self.integer()?),
                0x95 => m.status = Some(self.byte()?),
                0x9b => m.read_status = Some(self.byte()?),
                0x92 => m.response_status = Some(self.byte()?),
                0x93 => m.response_text = Some(self.encoded()?),
                0x89 => {
                    let mut field = self.field()?;
                    if field.byte()? == 0x80 && !field.0.is_empty() {
                        m.from = Some(field.address()?);
                    }
                }
                0x84 => {
                    let (media, _, _) = self.content()?;
                    if media.contains("multipart") && !self.0.is_empty() {
                        for _ in 0..self.uintvar()? {
                            if self.0.is_empty() {
                                break;
                            }
                            if m.parts.len() >= 4096 {
                                return None;
                            }
                            m.parts.push(self.part()?);
                        }
                    }
                    m.content_type = Some(media);
                    break;
                }
                _ => self.skip()?,
            }
        }
        Some(m)
    }
}

fn text(out: &mut Vec<u8>, s: &str) {
    if s.as_bytes().first().is_some_and(|&c| c >= 128) {
        out.push(127)
    }
    out.extend_from_slice(s.as_bytes());
    out.push(0);
}
fn uintvar(out: &mut Vec<u8>, n: usize) {
    if n >= 128 {
        let start = out.len();
        uintvar(out, n >> 7);
        if out.len() > start {
            *out.last_mut().unwrap() |= 128;
        }
    }
    out.push((n & 127) as u8);
}
fn value(out: &mut Vec<u8>, bytes: &[u8]) {
    if bytes.len() < 31 {
        out.push(bytes.len() as u8)
    } else {
        out.push(31);
        uintvar(out, bytes.len())
    }
    out.extend_from_slice(bytes);
}

impl MmsPart {
    fn write(&self, out: &mut Vec<u8>) {
        let mut ct = Vec::new();
        if let Some((index, _)) = TYPES.iter().find(|(_, mime)| *mime == self.content_type) {
            ct.push(index | 128);
        } else {
            text(&mut ct, &self.content_type);
        }
        if self.content_type.starts_with("text/") {
            ct.extend([0x81, 0xea]);
        }
        if let Some(name) = &self.name {
            ct.push(0x85);
            text(&mut ct, name);
        }
        let mut headers = Vec::new();
        value(&mut headers, &ct);
        let cid = self.content_id.as_deref().or(self.location.as_deref()).unwrap_or("part");
        headers.extend([0xc0, b'"', b'<']);
        headers.extend_from_slice(cid.as_bytes());
        headers.extend([b'>', 0, 0x8e]);
        text(&mut headers, self.location.as_deref().unwrap_or(cid));
        uintvar(out, headers.len());
        uintvar(out, self.data.len());
        out.extend(headers);
        out.extend_from_slice(&self.data);
    }
}

fn smil(parts: &[MmsPart]) -> MmsPart {
    let mut body = String::from(concat!(
        r#"<smil><head><layout><root-layout/><region id="Image" fit="meet" top="0" left="0" height="80%" width="100%"/>"#,
        r#"<region id="Text" top="80%" left="0" height="20%" width="100%"/></layout></head><body><par dur="5000ms">"#
    ));
    for part in parts {
        let Some(src) = &part.location else { continue };
        let (tag, region) = match part.content_type.as_str() {
            t if t.starts_with("image/") => ("img", r#" region="Image""#),
            t if t.starts_with("video/") => ("video", r#" region="Image""#),
            t if t.starts_with("audio/") => ("audio", ""),
            t if t.starts_with("text/plain") => ("text", r#" region="Text""#),
            _ => ("ref", ""),
        };
        let _ = write!(body, r#"<{tag} src="{src}"{region}/>"#);
    }
    body.push_str("</par></body></smil>");
    MmsPart {
        content_type: "application/smil".into(),
        data: body.into_bytes(),
        charset: 106,
        name: None,
        location: Some("smil.xml".into()),
        content_id: Some("smil".into()),
    }
}
