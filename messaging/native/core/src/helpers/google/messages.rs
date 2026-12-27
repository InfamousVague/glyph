//! Joining Google Messages, notifications and provider copies, and deciding which rows are news.
use crate::time::MINUTE;
use crate::{calls, wire};
use std::collections::{BTreeMap, HashMap};

wire! {
    pub struct GmCopy {
        pub outgoing: bool,
        pub text: String,
        pub time: i64,
        pub media: bool,
    }
    pub struct GmMatch {
        pub provider: Option<u32>,
    }
    /// A row as far as the helper can update it.
    pub struct GmStored {
        pub status: Option<String>,
        pub media: Option<String>,
        pub reactions: Option<String>,
        pub read: bool,
        pub text: Option<String>,
    }
    /// Message and sync facts in the order GoogleCore.news supplies them.
    pub struct GmNewsInput {
        pub fresh: bool,
        pub outgoing: bool,
        pub read: bool,
        pub live: bool,
        pub time: i64,
        pub before: i64,
        pub read_here: i64,
        pub now: i64,
        pub changed: bool,
    }
    pub struct GmNews {
        pub alert: bool,
        pub unarchive: bool,
        pub changed: bool,
    }
    pub struct GmContent {
        pub text: String,
        pub state: String,
        pub read: bool,
    }
}

fn placeholder(text: &str) -> bool {
    let plain = text.replace(['📷', '🎥', '📎', '🎤', '🖼', '\u{fe0f}'], "").trim().to_lowercase();
    let words = plain.strip_suffix('.').unwrap_or(&plain);
    let file = |s: &str| {
        matches!(s, "attachment" | "photo" | "picture" | "image" | "gif" | "sticker" | "video" | "audio" | "voice message" | "audio message" | "file")
    };
    if file(words) || matches!(words, "picture message" | "multimedia message" | "mms" | "mms message" | "photo message" | "image attachment") {
        return true;
    }
    if let Some(kind) = words.strip_prefix("sent a ").or_else(|| words.strip_prefix("sent an ")) {
        return file(kind);
    }
    words.split_once(" message from ").is_some_and(|(kind, from)| {
        matches!(kind, "sms" | "mms" | "rcs" | "picture" | "multimedia") && !from.is_empty() && !from.contains(['\r', '\n'])
    })
}

fn state(status: &str, outgoing: bool, elapsed: Option<i64>) -> &'static str {
    let has = |values: &[&str]| values.iter().any(|v| status.contains(v));
    if !outgoing {
        "received"
    } else if has(&["fail", "error", "canceled"]) {
        "failed"
    } else if has(&["sending", "yet_to_send"]) {
        if elapsed.is_some_and(|at| at > 15 * MINUTE) { "sent" } else { "sending" }
    } else if has(&["display", "read"]) {
        if elapsed.is_some() { "read" } else { "delivered" }
    } else if status.contains("delivered") {
        "delivered"
    } else {
        "sent"
    }
}

calls! {
    now {
        /// A stand-in and what it describes.
        pub fn gm_stand_in(text: &str) -> Option<String> {
            if !placeholder(text) {
                return None;
            }
            let lower = text.to_lowercase();
            let has = |words: &[&str]| words.iter().any(|v| lower.contains(v));
            Some(
                if has(&["video"]) {
                    "Video"
                } else if has(&["audio", "voice"]) {
                    "Voice message"
                } else if has(&["photo", "picture", "image", "gif", "sticker"]) {
                    "Picture"
                } else if has(&["file"]) {
                    "Attachment"
                } else {
                    "Picture message"
                }
                .into(),
            )
        }
        /// Whether a notification and a web message within the same time window are one.
        pub fn gm_same_message(noted: &str, noted_media: bool, web: &str, web_media: bool) -> bool {
            let noted = noted.trim();
            (noted == web.trim() && (!noted.is_empty() || noted_media == web_media)) || (web_media && (noted_media || noted.is_empty() || placeholder(noted)))
        }
        /// What the conversation list says when there is no caption.
        pub fn gm_summary(text: &str, types: Vec<&str>) -> String {
            let words = text.trim();
            if !words.is_empty() && !placeholder(words) {
                return words.into();
            }
            if types.iter().any(|t| t.starts_with("image/") && *t != "image/svg+xml") {
                "Picture".into()
            } else if types.iter().any(|t| t.starts_with("video/")) {
                "Video".into()
            } else if types.iter().any(|t| t.starts_with("audio/")) {
                "Voice message".into()
            } else if !types.is_empty() {
                "Attachment".into()
            } else {
                gm_stand_in(words).unwrap_or_default()
            }
        }
        /// Still in progress. A later event supplies the real message.
        pub fn gm_downloading(status: &str) -> bool {
            let s = status.to_ascii_lowercase();
            s.starts_with("incoming_")
                && ["downloading", "retrying_auto_download", "retrying_manual_download", "awaiting_auto_download"].iter().any(|term| s.contains(term))
        }
        /// A terminal status as it is kept in the phone's bridge.
        pub fn gm_not_downloaded(status: &str) -> Option<String> {
            Some(
                match status.to_ascii_lowercase().as_str() {
                    "incoming_yet_to_manual_download" => "Picture message not downloaded: open it in Google Messages to download it",
                    "incoming_download_failed" | "incoming_download_canceled" => "Picture message could not be downloaded",
                    "incoming_download_failed_too_large" => "Picture message too large to download",
                    "incoming_download_failed_sim_has_no_data" => "Picture message not downloaded: no mobile data",
                    "incoming_expired_or_not_available" => "Picture message expired before it was downloaded",
                    _ => return None,
                }
                .into(),
            )
        }
        /// The visible message, if any. On the phone an old pending update counts as sent.
        pub fn gm_content(status: &str, words: &str, media: bool, outgoing: bool, unread: Option<bool>, elapsed: Option<i64>) -> Option<GmContent> {
            let status = status.to_ascii_lowercase();
            if status.contains("tombstone") || gm_downloading(&status) {
                return None;
            }
            let text = gm_not_downloaded(&status).unwrap_or_else(|| words.to_string());
            if !media && text.trim().is_empty() {
                return None;
            }
            Some(GmContent { text, state: state(&status, outgoing, elapsed).into(), read: outgoing || unread == Some(false) })
        }
        /// Tells the store what to replace, retaining a download and earlier words when an update omits them.
        pub fn gm_told_again(have: GmStored, next: GmStored) -> Option<GmStored> {
            let mut next = next;
            if next.media.is_none() {
                next.media = have.media.clone();
            }
            if next.text.as_deref().is_none_or(|s| s.trim().is_empty()) {
                next.text = have.text.clone();
            }
            next.read |= have.read;
            (next != have).then_some(next)
        }
        /// Pairs each bridge row once with the closest still available provider row on the same side.
        pub fn gm_android_copies(have: Vec<GmCopy>, bridge: Vec<GmCopy>) -> Vec<GmMatch> {
            let mut by_word = HashMap::new();
            for (i, row) in have.iter().enumerate() {
                by_word.entry((row.outgoing, row.text.trim(), row.media)).or_insert_with(BTreeMap::new).insert((row.time, i), ());
            }
            bridge
                .iter()
                .map(|row| {
                    let mut best = None;
                    let words = row.text.trim();
                    for picture in [false, true] {
                        let Some(times) = by_word.get(&(row.outgoing, words, picture)) else { continue };
                        let limit = if picture && (row.media || words.is_empty()) { 15 * MINUTE } else { 3 * MINUTE };
                        let before = times.range(..(row.time, 0)).next_back().and_then(|(&(t, _), _)| times.range((t, 0)..).next());
                        let after = times.range((row.time, 0)..).next();
                        for (&(time, i), _) in before.into_iter().chain(after) {
                            let gap = time.abs_diff(row.time);
                            if gap < limit as u64 && best.is_none_or(|previous| (gap, i) < previous) {
                                best = Some((gap, i));
                            }
                        }
                    }
                    let provider = best.map(|(_, i)| {
                        let kept = &have[i];
                        if let Some(times) = by_word.get_mut(&(row.outgoing, words, kept.media)) {
                            times.remove(&(kept.time, i));
                        }
                        i as u32
                    });
                    GmMatch { provider }
                })
                .collect()
        }
        /// A first sync is history. Subsequent readings allow five minutes of clock skew.
        pub fn gm_news(input: GmNewsInput) -> GmNews {
            let GmNewsInput { fresh, outgoing, read, live, time, before, read_here, now, changed } = input;
            let alert = live && fresh && !outgoing && now.saturating_sub(time) < 5 * MINUTE;
            let since = before > 0 && time > before.saturating_sub(5 * MINUTE) && time > read_here;
            GmNews { alert, unarchive: fresh && !outgoing && (alert || !read) && (live || since), changed: changed || fresh }
        }
    }
}
