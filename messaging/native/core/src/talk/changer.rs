//! Voice list, request format, retry limits and live effect transitions.
//! The audio buffers stay with the platform, aside from the WAV envelope.
use crate::json::Json;
use crate::text::units;
use crate::{names, wire};

const MODEL: &str = "eleven_multilingual_sts_v2";
const FORMAT: &str = "mp3_44100_64";
const LIVE: u32 = 24000;

names! {
    pub enum ChangerIssue { Quota, Missing, Key, Busy, Message, Other }
}
wire! {
    pub struct ChangerFailure { pub kind: ChangerIssue, pub message: String }
    pub struct ChangerOption {
        pub id: String, pub name: String, pub about: String, pub preview: Option<String>,
    }
    pub struct ChangerPage {
        pub voices: Vec<ChangerOption>, pub next: Option<String>, pub invalid: bool,
    }
    pub struct ChangerConfig {
        pub model: String, pub format: String, pub most: u32, pub patience: u32, pub live_rate: u32,
        pub connect: u32, pub wait: u32, pub path: String, pub size: String, pub header: String,
    }
    pub struct ChangerForm {
        pub head: String, pub tail: String, pub boundary: String, pub path: String, pub format: String,
        pub wait: u32, pub minimum: u32,
    }
    pub struct ChangerState {
        pub ready: bool, pub active: bool, pub call_ready: bool, pub live_active: bool,
    }
    pub struct ChangerStart {
        pub phrases: bool, pub effect: Option<String>, pub interval: Option<u32>,
    }
    pub struct ChangerSaved {
        pub voice: Option<ChangerOption>, pub voices: Vec<ChangerOption>, pub clean: bool, pub paused: bool,
        pub live: bool, pub way: String, pub effect: String,
    }
}

pub(super) fn config() -> ChangerConfig {
    ChangerConfig {
        model: MODEL.into(),
        format: FORMAT.into(),
        most: 20 * 1024 * 1024,
        patience: 90,
        live_rate: LIVE,
        connect: 15,
        wait: 30,
        path: "/v2/voices".into(),
        size: "100".into(),
        header: "xi-api-key".into(),
    }
}

pub(super) fn option(j: &Json, api: bool) -> Option<ChangerOption> {
    let (key, photo) = if api { ("voice_id", "preview_url") } else { ("id", "p") };
    let id = j.get_str(key)?;
    if !(8..=64).contains(&id.len()) || !id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')) {
        return None;
    }
    let preview = j.get_text(photo).filter(|p| p.starts_with("https://"));
    let (name, about) = if api {
        let labels = j.get("labels");
        let words: Vec<_> = ["gender", "age", "accent", "descriptive"]
            .into_iter()
            .filter_map(|k| labels?.get_text(k))
            .filter(|s| !s.is_empty())
            .map(|s| s.replace('_', " "))
            .collect();
        let name = j.get_text("name").unwrap_or_default();
        let name = units::trim(&name);
        (if name.is_empty() { "Voice".into() } else { units::start(name, 60) }, words.join(" · "))
    } else {
        (j.get_text("n")?, j.get_text("a").unwrap_or_default())
    };
    Some(ChangerOption { id: id.into(), name, about, preview })
}

pub(super) fn saved(data: &str) -> Option<ChangerSaved> {
    let j = Json::read(data)?;
    j.map()?;
    let voice = j.get("voice").and_then(|v| option(v, false));
    let voices = j.get("voices").and_then(Json::list).unwrap_or_default().iter().filter_map(|v| option(v, false)).collect();
    let way = if j.get_str("way") == Some("elevenlabs") { "elevenlabs" } else { "device" };
    const EFFECTS: &[&str] = &["feminine", "masculine", "deeper", "higher", "child", "older", "monster", "chipmunk", "robot", "radio"];
    let effect = j.get_str("effect").filter(|name| EFFECTS.contains(name)).unwrap_or("deeper");
    Some(ChangerSaved {
        voice,
        voices,
        clean: j.get("clean").and_then(Json::bool) != Some(false),
        paused: j.get("paused").and_then(Json::bool) == Some(true),
        live: j.get("live").and_then(Json::bool) == Some(true),
        way: way.into(),
        effect: effect.into(),
    })
}

pub(super) fn page(data: &str, page: u32) -> Option<ChangerPage> {
    let j = Json::read(data)?;
    let Some(list) = j.get("voices").and_then(Json::list) else {
        return Some(ChangerPage { invalid: true, voices: vec![], next: None });
    };
    let voices = list.iter().filter_map(|v| option(v, true)).collect();
    let next = if page < 2 && j.get("has_more").and_then(Json::bool) == Some(true) { j.get_text("next_page_token") } else { None };
    Some(ChangerPage { voices, next, invalid: false })
}

pub(super) fn failure(status: i64, body: &str) -> ChangerFailure {
    use ChangerIssue::*;
    let json = Json::read(body);
    let detail = json.as_ref().and_then(|j| j.get("detail"));
    let message = detail.and_then(|d| d.get_text("message").or_else(|| d.str().map(str::to_owned)));
    let kind = match detail.and_then(|d| d.get_str("status")) {
        Some("quota_exceeded") => Quota,
        Some("voice_not_found") => Missing,
        Some("invalid_api_key") => Key,
        _ if status == 401 => Key,
        _ if status == 404 => Missing,
        _ if status == 429 => Busy,
        _ if message.as_deref().is_some_and(|s| units::length(s) <= 160) => Message,
        _ => Other,
    };
    ChangerFailure { kind, message: message.filter(|_| kind == Message).unwrap_or_default() }
}

pub(super) fn form(id: &str, file: Option<&str>, clean: bool, micros: i64) -> ChangerForm {
    let boundary = format!("ghost-{micros:x}");
    let filename: String = file
        .unwrap_or("phrase.wav")
        .encode_utf16()
        .map(|u| match u8::try_from(u) {
            Ok(c) if c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-') => c as char,
            _ => '_',
        })
        .collect();
    let (format, mime, wait, minimum) = if file.is_some() {
        (FORMAT.to_owned(), "application/octet-stream", config().patience, 200)
    } else {
        (format!("pcm_{LIVE}"), "audio/wav", 20, 0)
    };
    let field = |name: &str, text: &str| format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{text}\r\n");
    let mut head = field("model_id", MODEL);
    head.push_str(&field("remove_background_noise", if clean && file.is_some() { "true" } else { "false" }));
    head.push_str(&format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"audio\"; filename=\"{filename}\"\r\nContent-Type: {mime}\r\n\r\n"
    ));
    ChangerForm { head, tail: format!("\r\n--{boundary}--\r\n"), boundary, path: format!("/v1/voice-changer/{id}"), format, wait, minimum }
}

pub(super) fn wave(pcm: &[u8], rate: u32) -> Vec<u8> {
    let size = pcm.len() as u32;
    let mut out = Vec::with_capacity(44 + pcm.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&size.wrapping_add(36).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&rate.wrapping_mul(2).to_le_bytes());
    out.extend_from_slice(b"\x02\0\x10\0data");
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(pcm);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // The stored names stay exactly as written. API names are trimmed and cut.
    #[test]
    fn list_capture_and_paging() {
        let data = r#"{"voices":[{"voice_id":"bad"},{"voice_id":"abc-1234","name":"  Rose ","labels":{"accent":"north_east","age":"young"},"preview_url":"http://bad"}],"has_more":true,"next_page_token":"more"}"#;
        let first = page(data, 0).unwrap();
        assert_eq!(first.voices.len(), 1);
        let it = &first.voices[0];
        assert_eq!(it.name, "Rose");
        assert_eq!(it.about, "young · north east");
        assert!(it.preview.is_none());
        assert_eq!(first.next.as_deref(), Some("more"));
        assert!(page(data, 2).unwrap().next.is_none());
        assert_eq!(failure(401, r#"{"detail":{"status":"quota_exceeded"}}"#).kind, ChangerIssue::Quota);
        assert_eq!(failure(404, r#"{"detail":{"status":"invalid_api_key"}}"#).kind, ChangerIssue::Key);
        assert_eq!(failure(400, r#"{"detail":"test"}"#).message, "test");
    }

    #[test]
    fn saved_effects_still_require_a_known_name() {
        assert_eq!(saved(r#"{"effect":"robot"}"#).unwrap().effect, "robot");
        assert_eq!(saved(r#"{"effect":"unknown"}"#).unwrap().effect, "deeper");
        assert_eq!(saved("{}").unwrap().effect, "deeper");
    }

    #[test]
    fn audio_forms_and_local_wav() {
        let voice = form("abc-1234", Some("a ?.m4a"), true, 15);
        assert_eq!(voice.boundary, "ghost-f");
        assert!(voice.head.contains("filename=\"a__.m4a\""));
        assert_eq!(voice.format, "mp3_44100_64");
        let live = form("abc-1234", None, true, 15);
        assert!(live.head.contains("filename=\"phrase.wav\""));
        assert!(live.head.contains("\r\nfalse\r\n"));
        assert_eq!(live.format, "pcm_24000");
        let wav = wave(&[0, 1], 16000);
        assert_eq!(wav.len(), 46);
        assert_eq!(&wav[24..28], &16000u32.to_le_bytes());
        assert_eq!(&wav[40..], &[2, 0, 0, 0, 0, 1]);
    }
}
